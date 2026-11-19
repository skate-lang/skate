//! The `skate run` program: runs a file's `main` once, as a script
//! (decisions: *Scripts: …*).
//!
//! `skate run <script> [arguments…]` names the script by a path (one
//! with a `/` or ending in `.sk8`, from the shell's directory) or by its
//! name under `[scripts]` in the nearest `skate.toml`, and `skate run
//! app.sk8r <name>` runs one built into a program. The script is
//! compiled, its command line read against `main`'s parameters, its
//! top-level constants computed, and then `main` is called with the
//! arguments. Nothing runs until the whole line has been read.
//!
//! Exit status: 0 when `main` succeeds; 1 when the script didn't
//! compile, a top-level value failed, `main` returned a failure, or the
//! run panicked or met its memory limit; 2 when the command line was
//! wrong and nothing ran; and by the signal for SIGINT and SIGTERM. A
//! reader of standard output that has gone ends it quietly, by SIGPIPE.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_log::{Entry, Level, Log, Reference};
use skate_program::script::{self, Line};
use skate_program::{Compiled, CompiledScript, LoadError};
use skate_semantics::Project;
use skate_vm::{Limits, Logging, Trap, TrapKind};

/// Run a script: a file's `main`, once
///
/// SCRIPT is a path to a `.sk8` file that exports `main` (anything with
/// a `/` or ending in `.sk8`), the name of a script under `[scripts]`
/// in the nearest `skate.toml`, or a built `.sk8r` followed by such a
/// name. Everything after it is the script's: `main`'s parameters are
/// its arguments, and `<script> --help` describes them.
#[derive(Parser)]
#[command(
    name = "skate run",
    bin_name = "skate run",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The profile it runs under: its parameters, grants, working
    /// directory and limits
    #[arg(long, value_name = "NAME", default_value = "production")]
    profile: String,

    /// The script, then its arguments
    #[arg(
        value_name = "SCRIPT",
        trailing_var_arg = true,
        allow_hyphen_values = true,
        num_args = 0..
    )]
    script: Vec<String>,

    #[command(flatten)]
    common: CommonArgs,
}

/// The signal that interrupted the run, once one has.
static SIGNALLED: AtomicI32 = AtomicI32::new(0);

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    match run(&args, &output) {
        Ok(()) => ExitCode::from(exit::SUCCESS),
        Err(Stop::Usage(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::USAGE)
        }
        Err(Stop::Failed(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::FAILURE)
        }
        Err(Stop::Reported(code)) => ExitCode::from(code),
    }
}

/// Why the command stops: a mistake in how it was called (2), one in the
/// project (1), or one already reported, with its status.
enum Stop {
    Usage(String),
    Failed(String),
    Reported(u8),
}

/// The script, found and compiled, with what it runs under.
struct Found {
    compiled: Compiled,
    program: Option<skate_semantics::Program>,
    script: CompiledScript,
    /// The script as it was named, for its usage line.
    invoked: String,
    config: skate_config::Config,
    /// Where relative paths start by default: the project's folder, or
    /// the one holding the `.sk8r`.
    folder: PathBuf,
    /// No `skate.toml` above it: no grants and no working directory.
    standalone: bool,
}

fn run(args: &Args, output: &Output) -> Result<(), Stop> {
    let Some((first, rest)) = args.script.split_first() else {
        return Err(Stop::Usage(no_script()));
    };
    let (found, words) = if first.ends_with(".sk8r") {
        let Some((name, words)) = rest.split_first() else {
            return Err(Stop::Usage(format!(
                "name the script to run from {first}: `skate run {first} <name>`, a name under its `[scripts]`; `skate check {first}` lists them"
            )));
        };
        (built(first, name, output)?, words)
    } else {
        (from_source(first, output)?, rest)
    };
    let script = found.script.clone();
    let line = script::read(&script, words).map_err(|refusal| refused(&found, refusal))?;
    let given = match line {
        Line::Help => {
            print!("{}", script::help(&script, &found.invoked));
            return Ok(());
        }
        Line::Arguments(given) => given,
    };
    let Some(profile) = found.config.profile(&args.profile) else {
        let names: Vec<String> = found
            .config
            .profile_names()
            .iter()
            .map(|name| format!("`{name}`"))
            .collect();
        return Err(Stop::Usage(format!(
            "there's no profile `{}`; the profiles are {}",
            args.profile,
            names.join(", ")
        )));
    };
    let profile = match script
        .name
        .as_deref()
        .and_then(|name| found.config.script(name))
    {
        Some(declared) => profile.for_script(declared),
        None => profile.clone(),
    };
    execute(found, given, &profile, output)
}

/// What a bare `skate run` says, with the scripts the project here
/// declares.
fn no_script() -> String {
    let declared = std::env::current_dir()
        .ok()
        .and_then(|dir| Project::find_config(&dir).ok().flatten())
        .and_then(|config| skate_config::read(&config).ok())
        .map(|read| {
            read.config
                .scripts
                .iter()
                .map(|s| format!("`{}`", s.name))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut message =
        "name the script to run: `skate run <script> [arguments…]`, where <script> is a path to a `.sk8` file that exports `main`, or a name under `[scripts]` in `skate.toml`".to_string();
    if !declared.is_empty() {
        message.push_str(&format!(
            ". This project's scripts are {}",
            declared.join(", ")
        ));
    }
    message
}

/// A command line that doesn't fit `main`: status 2, nothing run.
fn refused(found: &Found, refusal: script::Refusal) -> Stop {
    eprintln!("error: {}", refusal.message);
    if let Some(help) = &refusal.help {
        eprintln!("  {help}");
    }
    eprintln!();
    eprintln!("Usage: {}", script::usage(&found.script, &found.invoked));
    eprintln!(
        "Nothing was run. `skate run {} --help` describes each argument.",
        found.invoked
    );
    Stop::Reported(exit::USAGE)
}

/// A script named by its path or by its name in the nearest `skate.toml`,
/// compiled from source.
fn from_source(named: &str, output: &Output) -> Result<Found, Stop> {
    let by_path = named.contains('/') || named.ends_with(".sk8");
    let (path, config_path, name) = if by_path {
        let path = PathBuf::from(named);
        if !path.is_file() {
            return Err(Stop::Usage(format!(
                "there's no file {named}: a path is read from the folder you're in, {}",
                shown_cwd()
            )));
        }
        let config = Project::find_config(&path).map_err(Stop::Failed)?;
        (path, config, None)
    } else {
        let here = std::env::current_dir().map_err(|e| Stop::Failed(e.to_string()))?;
        let Some(config) = Project::find_config(&here).map_err(Stop::Failed)? else {
            return Err(Stop::Usage(format!(
                "there's no script `{named}`: a name is looked up under `[scripts]` in the `skate.toml` of this folder or one above it, and there's none. To run a file, give its path: `skate run ./{named}.sk8`"
            )));
        };
        (PathBuf::new(), Some(config), Some(named.to_string()))
    };
    if path.to_string_lossy().ends_with(".test.sk8") {
        return Err(Stop::Usage(format!(
            "{named} is a test file, run by `skate test`: a script is an ordinary `.sk8` file that exports `main`"
        )));
    }
    let Some(config_path) = config_path else {
        return standalone(&path, named, output);
    };
    let read = skate_config::read(&config_path).map_err(Stop::Failed)?;
    if !read.diagnostics.is_empty() {
        report_check(&read.diagnostics, &read.files, output);
        return Err(Stop::Reported(exit::FAILURE));
    }
    let project = Project::from_settings(&config_path, &read.config).map_err(Stop::Failed)?;
    let (path, name) = match name {
        Some(name) => {
            let Some(declared) = project.scripts.iter().find(|s| s.settings.name == name) else {
                return Err(Stop::Usage(unknown_name(&name, &read.config, &config_path)));
            };
            (declared.path.clone(), Some(name))
        }
        None => {
            // A declared script run by its path is still that script,
            // with its grants.
            let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            let name = project
                .scripts
                .iter()
                .find(|s| s.path.canonicalize().ok().as_ref() == Some(&canonical))
                .map(|s| s.settings.name.clone());
            let source = project
                .source_root
                .canonicalize()
                .unwrap_or_else(|_| project.source_root.clone());
            if !canonical.starts_with(&source) {
                return Err(Stop::Usage(format!(
                    "{named} is outside the project's source folder, {}: a script is one of the project's files, under it, so it can import the rest. Move it there, for example to {}",
                    project.source_root.display(),
                    project
                        .source_root
                        .join("scripts")
                        .join(path.file_name().unwrap_or_default())
                        .display()
                )));
            }
            (path, name)
        }
    };
    let (compiled, program) = match skate_program::compile_script(&project, &path, name) {
        Ok(compiled) => compiled,
        Err(error) => return Err(compile_failed(error, output)),
    };
    let script = compiled.scripts[0].clone();
    Ok(Found {
        compiled,
        program: Some(program),
        script,
        invoked: named.to_string(),
        config: read.config,
        folder: project.root,
        standalone: false,
    })
}

/// A script with no `skate.toml` above it: a program of one file, under
/// the built-in profiles, with no grants.
fn standalone(path: &Path, named: &str, output: &Output) -> Result<Found, Stop> {
    let (compiled, program) = match skate_program::compile_file(path) {
        Ok(compiled) => compiled,
        Err(error) => return Err(compile_failed(error, output)),
    };
    let script = compiled.scripts[0].clone();
    let config = skate_config::read_text(&format!(
        "[project]\nskate = '{}'\n",
        skate_config::toolchain()
    ))
    .config;
    Ok(Found {
        compiled,
        program: Some(program),
        script,
        invoked: named.to_string(),
        config,
        folder: path.parent().map(PathBuf::from).unwrap_or_default(),
        standalone: true,
    })
}

/// A script built into a `.sk8r`, by its name.
fn built(file: &str, name: &str, output: &Output) -> Result<Found, Stop> {
    let path = PathBuf::from(file);
    let bytes = std::fs::read(&path)
        .map_err(|error| Stop::Usage(format!("couldn't read {file}: {error}")))?;
    let compiled =
        Compiled::from_bytes(&bytes).map_err(|error| Stop::Failed(format!("{file}: {error}")))?;
    let Some(carried) = &compiled.config else {
        return Err(Stop::Failed(format!(
            "{file} carries no `skate.toml`: build it again with `skate build`"
        )));
    };
    let read = skate_config::read_text(&carried.text);
    if !read.diagnostics.is_empty() {
        report_check(&read.diagnostics, &read.files, output);
        return Err(Stop::Reported(exit::FAILURE));
    }
    if name.contains('/') || name.ends_with(".sk8") {
        return Err(Stop::Usage(format!(
            "a script in {file} is named, not given by its path: {}",
            names_in(&compiled)
        )));
    }
    let Some(script) = compiled
        .scripts
        .iter()
        .find(|s| s.name.as_deref() == Some(name))
        .cloned()
    else {
        return Err(Stop::Usage(format!(
            "{file} has no script `{name}`: {}",
            names_in(&compiled)
        )));
    };
    Ok(Found {
        compiled,
        program: None,
        script,
        invoked: format!("{file} {name}"),
        config: read.config,
        folder: path
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(".")),
        standalone: false,
    })
}

/// The scripts a `.sk8r` holds, for a refusal.
fn names_in(compiled: &Compiled) -> String {
    let names: Vec<String> = compiled
        .scripts
        .iter()
        .filter_map(|s| s.name.as_ref().map(|n| format!("`{n}`")))
        .collect();
    if names.is_empty() {
        "it holds none, since its `skate.toml` declares none under `[scripts]`".to_string()
    } else {
        format!("its scripts are {}", names.join(", "))
    }
}

/// A name `[scripts]` doesn't declare, with the names it does and, when
/// a file of that name is here, its path.
fn unknown_name(name: &str, config: &skate_config::Config, config_path: &Path) -> String {
    let declared: Vec<String> = config
        .scripts
        .iter()
        .map(|s| format!("`{}`", s.name))
        .collect();
    let mut message = format!(
        "there's no script `{name}` under `[scripts]` in {}",
        config_path.display()
    );
    if declared.is_empty() {
        message.push_str(", which declares none");
    } else {
        message.push_str(&format!("; its scripts are {}", declared.join(", ")));
    }
    let file = format!("{name}.sk8");
    if Path::new(&file).is_file() {
        message.push_str(&format!(
            ". To run the file here, give its path: `skate run ./{file}`"
        ));
    } else {
        message.push_str(&format!(
            ". A file is run by its path, `skate run src/scripts/{file}`, or named by adding `[scripts.{name}]` with its `entrypoint`"
        ));
    }
    message
}

fn shown_cwd() -> String {
    std::env::current_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|_| "the current folder".to_string())
}

/// The script didn't compile: its diagnostics, status 1, `check`.
fn compile_failed(error: LoadError, output: &Output) -> Stop {
    match error {
        LoadError::Diagnostics { diagnostics, files } => {
            report_check(&diagnostics, &files, output);
            Stop::Reported(exit::FAILURE)
        }
        error => Stop::Failed(format!("the script wasn't run: {error}")),
    }
}

/// Diagnostics that stopped the script before it ran: on standard error,
/// whatever the format, since standard output is the script's.
fn report_check(
    diagnostics: &[skate_diagnostics::Diagnostic],
    files: &skate_diagnostics::Files,
    output: &Output,
) {
    match output.format {
        Format::Human => {
            let (_, text) = skate_cli::rendered(diagnostics, files, output);
            eprint!("{text}");
        }
        Format::Json => {
            let document = skate_diagnostics::render_json(diagnostics, files);
            let mut document: serde_json::Value =
                serde_json::from_str(&document).unwrap_or_default();
            document["stage"] = serde_json::json!("check");
            eprintln!("{document}");
        }
    }
}

/// Computes the top-level values and calls `main`.
fn execute(
    found: Found,
    given: Vec<script::Given>,
    profile: &skate_config::Profile,
    output: &Output,
) -> Result<(), Stop> {
    let directory = if found.standalone {
        found.folder.clone()
    } else {
        profile
            .usable_working_directory(&found.folder)
            .map_err(Stop::Failed)?
    };
    skate_std::set_destinations(profile.destinations.clone(), false);
    skate_std::set_trusted_origins(&profile.trusted_origins, false);
    skate_std::set_files(
        skate_std::Files::of_profile(&found.config, profile, &directory),
        false,
    );
    skate_std::set_profile(&profile.name, false);
    skate_std::timers::set_maximum(profile.timers.maximum, false);
    skate_std::websocket::set_settings(profile.websockets, false);
    skate_std::event_stream::set_settings(profile.event_streams, false);
    skate_std::channel::set_limits(
        skate_std::channel::Limits::of(&profile.subscriptions),
        false,
    );
    // A script has no time limit: a migration stopped half-way is worse
    // than a slow one. The profile's memory limit holds.
    let limits = Limits {
        time: None,
        memory: Some(usize::try_from(profile.limits.memory).unwrap_or(usize::MAX)),
        ..Limits::default()
    };
    let log = Arc::new(Log::stderr(profile.log.minimum_level));
    let reference = Reference::new();
    let logging = || Logging::To {
        log: Arc::clone(&log),
        reference: Some(reference.clone()),
    };
    let file = found.script.file.clone();
    let script = found.script.clone();
    // The words, read into `main`'s types before anything runs: a VM over
    // the code is all the decoder needs.
    let natives = skate_std::natives();
    if let Err(error) = skate_program::validate(&found.compiled.code, &natives) {
        return Err(Stop::Failed(format!("{file} wasn't run: {error}")));
    }
    let read = {
        let resolved = natives.resolve(&found.compiled.code);
        let vm = skate_vm::Vm::loading(&found.compiled.code, &resolved, limits);
        script::decode(&vm, &script, &given)
    };
    let read = read.map_err(|refusal| refused(&found, refusal))?;
    let interrupt = watch_signals();
    let loaded = skate_program::load_compiled_logging(
        found.compiled,
        found.program,
        natives,
        limits,
        &profile.parameters,
        directory,
        logging(),
    );
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(LoadError::Trap(trap)) => {
            return Err(stopped(
                &log, &reference, &file, "load", &trap, profile, output,
            ));
        }
        Err(error) => return Err(Stop::Failed(format!("{file} wasn't run: {error}"))),
    };
    let mut one_worker = profile.clone();
    one_worker.server.workers = skate_config::Workers::Fixed(1);
    if let Err(refusal) = loaded.check_shared(&one_worker) {
        report_check(&[*refusal], &skate_diagnostics::Files::new(), output);
        return Err(Stop::Reported(exit::FAILURE));
    }
    skate_std::shared::set_budget(0, loaded.shared_budget(&one_worker, 1));
    let main = loaded
        .code
        .functions
        .iter()
        .position(|f| f.symbol == script.main)
        .ok_or_else(|| Stop::Failed(format!("{file} has no compiled `main` (a compiler bug)")))?;
    let result = {
        let mut run = loaded.run(limits);
        run.vm_mut().set_logging(logging());
        let ended = script::complete(&mut run, &loaded.code, &script, read)
            .and_then(|values| run.call(main as u32, values));
        // A failure is read out of the run before it ends.
        match ended {
            Ok(value) => Ok(run.vm_mut().failure(&value)),
            Err(trap) => Err(trap),
        }
        // The run ends here: its connections go back, a transaction
        // left open is rolled back.
    };
    let _ = interrupt;
    if !matches!(&result, Err(trap) if trap.kind == TrapKind::OutputClosed) {
        let _ = skate_std::io::flush_stdout();
    }
    let dropped = skate_std::timers::drop_here();
    if let Some(summary) = dropped.summary() {
        log.write(&Entry::new(Level::Warning, &summary).reference(&reference));
    }
    match result {
        Ok(None) => Ok(()),
        Ok(Some(failure)) => {
            let message = format!(
                "{file} failed: {}",
                failure.message.as_deref().unwrap_or(&failure.rendered)
            );
            let mut detail: Vec<String> = failure
                .trace
                .iter()
                .enumerate()
                .map(|(i, at)| {
                    let step = if i == 0 { "failed" } else { "passed on" };
                    format!("{step} at {at}")
                })
                .collect();
            detail.push("help: `main` returned this failure; to carry on past it, handle it where it happens, with `.catch((error) => …)`, or `??` and a value to use instead".to_string());
            match output.format {
                Format::Human => log.write(
                    &Entry::new(Level::Error, &message)
                        .reference(&reference)
                        .detail(&detail),
                ),
                Format::Json => {
                    let trap = Trap {
                        kind: TrapKind::HandlerFailure,
                        message: message.clone(),
                        stack: Vec::new(),
                        failure: Some(Box::new(failure)),
                    };
                    json_failure("run", &trap);
                }
            }
            Err(Stop::Reported(exit::FAILURE))
        }
        Err(trap) if trap.kind == TrapKind::OutputClosed => {
            end_by_signal(signal_hook::consts::SIGPIPE);
            Err(Stop::Reported(exit::FAILURE))
        }
        Err(trap) if trap.kind == TrapKind::Interrupted => {
            let signal = SIGNALLED.load(Ordering::SeqCst);
            let name = match signal {
                signal_hook::consts::SIGINT => "SIGINT",
                signal_hook::consts::SIGTERM => "SIGTERM",
                _ => "a signal",
            };
            log.write(
                &Entry::new(Level::Warning, &format!("{file} interrupted by {name}"))
                    .reference(&reference),
            );
            end_by_signal(signal);
            Err(Stop::Reported(exit::FAILURE))
        }
        Err(trap) => Err(stopped(
            &log, &reference, &file, "run", &trap, profile, output,
        )),
    }
}

/// A trap that stopped the script, as an `error` entry: computing its
/// top-level values (`load`), or running `main` (`run`).
fn stopped(
    log: &Log,
    reference: &Reference,
    file: &str,
    stage: &str,
    trap: &Trap,
    profile: &skate_config::Profile,
    output: &Output,
) -> Stop {
    if output.format == Format::Json {
        json_failure(stage, trap);
        return Stop::Reported(exit::FAILURE);
    }
    let text = trap.to_string();
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let mut detail: Vec<String> = lines.map(|line| line.trim_start().to_string()).collect();
    let message = if stage == "load" {
        format!("{file} wasn't run: {first}")
    } else {
        format!("{file} stopped: {first}")
    };
    match trap.kind {
        TrapKind::MemoryLimit => detail.push(format!(
            "help: the run's values went past `memory` under `[profiles.{}.limits]` in `skate.toml`, {}: have the script work in batches, or raise it there",
            profile.name,
            skate_config::show_size(profile.limits.memory)
        )),
        TrapKind::Panic | TrapKind::IndexOutOfRange | TrapKind::IntegerOverflow
        | TrapKind::DivisionByZero => detail.push(
            "This is a panic: a bug in the program, not a failure it reported.".to_string(),
        ),
        _ => {}
    }
    log.write(
        &Entry::new(Level::Error, &message)
            .reference(reference)
            .detail(&detail),
    );
    Stop::Reported(exit::FAILURE)
}

/// `--format json`'s report of a run that stopped: on standard error,
/// since standard output is the script's.
fn json_failure(stage: &str, trap: &Trap) {
    let document = serde_json::json!({
        "stage": stage,
        "diagnostics": [],
        "failure": skate_program::json::trap(trap),
    });
    eprintln!("{document}");
}

/// Watches for SIGINT and SIGTERM: the first stops the run at its next
/// step, as a time limit would, and the second ends the process at once.
fn watch_signals() -> Option<std::thread::JoinHandle<()>> {
    use signal_hook::consts::{SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM]).ok()?;
    std::thread::Builder::new()
        .name("skate-signals".into())
        .spawn(move || {
            for signal in signals.forever() {
                if SIGNALLED
                    .compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    skate_vm::interrupt();
                } else {
                    end_by_signal(signal);
                }
            }
        })
        .ok()
}

/// Ends the process as `signal` would have, so the shell and a
/// supervisor see it (130 for SIGINT, 143 for SIGTERM).
fn end_by_signal(signal: i32) {
    let _ = signal_hook::low_level::emulate_default_handler(signal);
}
