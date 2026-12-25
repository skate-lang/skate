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
//! compile, a top-level constant failed, `main` returned a failure, or the
//! run panicked or met its memory limit; 2 when the command line was
//! wrong and nothing ran; and by the signal for SIGINT and SIGTERM. A
//! reader of standard output that has gone ends it quietly, by SIGPIPE.
//! A `ScriptExit` from `main` ends it with the status the script chose,
//! and only its words (`chosen`).

mod chosen;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_log::{Entry, Level, Log, Reference};
use skate_program::script::{self, Line};
use skate_program::{Bundle, Compiled, CompiledScript, LoadError};
use skate_semantics::Project;
use skate_vm::{Limits, Logging, Trap, TrapKind};

/// Run a script: a file's `main`, once
///
/// SCRIPT is a path to a `.sk8` file that exports `main` (anything with
/// a `/` or ending in `.sk8`), the name of a script under `[scripts]`
/// in the nearest `skate.toml`, or a built `.sk8r` followed by such a
/// name. Everything after SCRIPT goes to the script. Its arguments are
/// `main`'s parameters, and `<script> --help` describes them.
#[derive(Parser)]
#[command(
    name = "skate run",
    bin_name = "skate run",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The profile the script runs under: its parameters, grants,
    /// working directory, and limits
    #[arg(long, value_name = "NAME", default_value = "production")]
    profile: String,

    /// Run in the background, returning once the script is ready to run:
    /// compiled, its arguments read, and its top-level constants computed
    #[arg(short = 'd', long = "daemonize")]
    daemonize: bool,

    /// With `-d`: the file the script's log and output go to, when its
    /// `[scripts.<name>.daemon]` names none
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,

    /// With `-d`: a file holding the script's process id while it runs,
    /// locked, when its `[scripts.<name>.daemon]` names none
    #[arg(long = "pid-file", value_name = "FILE")]
    pid_file: Option<PathBuf>,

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
    /// No project claims it: no grants and no working directory, and
    /// what a refusal to open a file says of where it is.
    unclaimed: Option<skate_std::Unclaimed>,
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
    let declared = script
        .name
        .as_deref()
        .and_then(|name| found.config.script(name))
        .cloned();
    let profile = match &declared {
        Some(declared) => profile.for_script(declared),
        None => profile.clone(),
    };
    let background = background(args, declared.as_ref(), &found.invoked)?;
    execute(found, given, &profile, output, background)
}

/// Where a file of a script in the background was named: on the command
/// line, from the shell's directory, or in its `[scripts.<name>.daemon]`
/// table, from the profile's working directory.
enum Named {
    Shell(PathBuf),
    Table(String),
}

impl Named {
    fn resolve(&self, directory: &Path) -> PathBuf {
        match self {
            Named::Shell(path) => path.clone(),
            Named::Table(text) => directory.join(text),
        }
    }
}

/// What `-d` asks for: where the log goes, and the pid file if any.
struct Background {
    log: Named,
    pid_file: Option<Named>,
}

/// The files of a run in the background, from the flags and the
/// script's table, one source for each: or a refusal.
fn background(
    args: &Args,
    declared: Option<&skate_config::Script>,
    invoked: &str,
) -> Result<Option<Background>, Stop> {
    let flags: [(&str, Option<&PathBuf>); 2] = [
        ("--log", args.log.as_ref()),
        ("--pid-file", args.pid_file.as_ref()),
    ];
    if !args.daemonize {
        if let Some((flag, _)) = flags.iter().find(|(_, given)| given.is_some()) {
            return Err(Stop::Usage(format!(
                "`{flag}` is for a script in the background. Add `-d`, `skate run -d {flag} <file> {invoked}`, or leave out `{flag}` to keep the output in this terminal"
            )));
        }
        return Ok(None);
    }
    let table = declared.map(|script| &script.daemon);
    let heading = declared.map(|script| format!("[scripts.{}.daemon]", script.name));
    let here = std::env::current_dir().map_err(|e| Stop::Failed(e.to_string()))?;
    let pick = |flag: &str, given: Option<&PathBuf>, key: &str, written: Option<&String>| match (
        given, written,
    ) {
        (Some(_), Some(written)) => Err(Stop::Usage(format!(
            "`{flag}` names a file that `{}` already names, `{key} = '{written}'`, and only one of them may name it. Leave out `{flag}`, or remove the line from `skate.toml` to name the file at each launch",
            heading.clone().unwrap_or_default()
        ))),
        (Some(path), None) => Ok(Some(Named::Shell(here.join(path)))),
        (None, Some(written)) => Ok(Some(Named::Table(written.clone()))),
        (None, None) => Ok(None),
    };
    let log = pick(
        "--log",
        args.log.as_ref(),
        "logFile",
        table.and_then(|t| t.log_file.as_ref()),
    )?;
    let pid_file = pick(
        "--pid-file",
        args.pid_file.as_ref(),
        "pidFile",
        table.and_then(|t| t.pid_file.as_ref()),
    )?;
    let Some(log) = log else {
        let stem = declared.map_or("script", |script| script.name.as_str());
        let mut message = format!(
            "name the file `skate run -d` writes to: `skate run -d --log {stem}.log {invoked}`. In the background the script has no terminal, so what it prints, its log, and how it ended all go to that file"
        );
        if let Some(heading) = &heading {
            message.push_str(&format!(
                ", or name it once in `skate.toml`: `logFile = '{stem}.log'` under `{heading}`"
            ));
        }
        return Err(Stop::Usage(message));
    };
    Ok(Some(Background { log, pid_file }))
}

/// What a bare `skate run` says, with the scripts the project here
/// declares.
fn no_script() -> String {
    let declared = std::env::current_dir()
        .ok()
        .and_then(|dir| Project::find_nearest_config(&dir).ok().flatten())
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
        // The project whose `source` holds the file, which may be one
        // further up than the nearest `skate.toml`; a file no project
        // claims runs on its own.
        let config = Project::find_config(&path).map_err(Stop::Failed)?;
        (path, config, None)
    } else {
        let here = std::env::current_dir().map_err(|e| Stop::Failed(e.to_string()))?;
        let Some(config) = Project::find_nearest_config(&here).map_err(Stop::Failed)? else {
            return Err(Stop::Usage(format!(
                "there's no script `{named}`: a script's name is declared under `[scripts]` in `skate.toml`, and neither this folder nor any folder above it has a `skate.toml`. To run a file, give its path: `skate run ./{named}.sk8`"
            )));
        };
        (PathBuf::new(), Some(config), Some(named.to_string()))
    };
    if path.to_string_lossy().ends_with(".test.sk8") {
        return Err(Stop::Usage(format!(
            "{named} is a test file, which `skate test` runs. A script is an ordinary `.sk8` file that exports `main`"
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
        unclaimed: None,
    })
}

/// A script no project claims: a program of one file, under
/// the built-in profiles, with no grants.
fn standalone(path: &Path, named: &str, output: &Output) -> Result<Found, Stop> {
    let (compiled, program) = match skate_program::compile_file(path) {
        Ok(compiled) => compiled,
        Err(error) => return Err(compile_failed(error, output)),
    };
    let script = compiled.scripts[0].clone();
    let config = skate_config::read_text(&format!(
        "[project]\nskate = '{}'\n",
        skate_config::read_current_minor()
    ))
    .config;
    Ok(Found {
        compiled,
        program: Some(program),
        script,
        invoked: named.to_string(),
        config,
        folder: path.parent().map(PathBuf::from).unwrap_or_default(),
        unclaimed: Some(unclaimed(path, named)),
    })
}

/// Where a file no project claims is, for a refusal to say how to give
/// it one: the nearest `skate.toml` above it, whose `source` doesn't
/// hold it, and that source folder, as paths from the shell's folder.
fn unclaimed(path: &Path, named: &str) -> skate_std::Unclaimed {
    let nearest = Project::find_nearest_config(path)
        .ok()
        .flatten()
        .and_then(|config| {
            let source = skate_config::read(&config).ok()?.config.project.source;
            let folder = config.parent()?;
            let source = folder.join(source);
            let source = source.canonicalize().unwrap_or(source);
            let cwd = std::env::current_dir().ok()?.canonicalize().ok()?;
            let config = match relative(&cwd, &config) {
                shown if shown.contains('/') => shown,
                shown => format!("./{shown}"),
            };
            let source = match relative(&cwd, &source) {
                shown if shown == "." => "./".to_string(),
                shown => format!("{shown}/"),
            };
            Some((config, source))
        });
    skate_std::Unclaimed {
        file: named.to_string(),
        nearest,
    }
}

/// `to` as a path from `from`, both absolute: `.`, `src`, `../tools`;
/// `to` itself when they share nothing but the root.
fn relative(from: &Path, to: &Path) -> String {
    use std::path::Component;
    let from: Vec<Component> = from.components().collect();
    let to_parts: Vec<Component> = to.components().collect();
    let common = from
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count();
    if common <= 1 && from.len() > 1 {
        return to.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_string(); from.len() - common];
    parts.extend(
        to_parts[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// A script built into a `.sk8r`, by its name.
fn built(file: &str, name: &str, output: &Output) -> Result<Found, Stop> {
    let path = PathBuf::from(file);
    let bytes = std::fs::read(&path)
        .map_err(|error| Stop::Usage(format!("couldn't read {file}: {error}")))?;
    let bundle = Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .map_err(|error| Stop::Failed(format!("{file}: {error}")))?;
    let read = skate_config::read_text(&bundle.contents.config.text);
    if !read.diagnostics.is_empty() {
        report_check(&read.diagnostics, &read.files, output);
        return Err(Stop::Reported(exit::FAILURE));
    }
    if name.contains('/') || name.ends_with(".sk8") {
        return Err(Stop::Usage(format!(
            "give a script in {file} by its name, not by its path: {}",
            names_in(&bundle)
        )));
    }
    if !bundle.contents.scripts.iter().any(|(own, _)| own == name) {
        return Err(Stop::Usage(format!(
            "{file} has no script `{name}`: {}",
            names_in(&bundle)
        )));
    }
    let (compiled, program) = bundle
        .compile()
        .map_err(|error| compile_failed(error, output))?;
    let Some(script) = compiled
        .scripts
        .iter()
        .find(|s| s.name.as_deref() == Some(name))
        .cloned()
    else {
        return Err(Stop::Failed(format!("{file} has no script `{name}`")));
    };
    Ok(Found {
        compiled,
        program: Some(program),
        script,
        invoked: format!("{file} {name}"),
        config: read.config,
        folder: path
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(".")),
        unclaimed: None,
    })
}

/// The scripts a `.sk8r` holds, for a refusal.
fn names_in(bundle: &Bundle) -> String {
    let names: Vec<String> = bundle
        .contents
        .scripts
        .iter()
        .map(|(name, _)| format!("`{name}`"))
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
            ". To run a file, give its path, `skate run src/scripts/{file}`, or add `[scripts.{name}]` with the file as its `entrypoint`"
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

/// Computes the top-level constants and calls `main`.
fn execute(
    found: Found,
    given: Vec<script::Given>,
    profile: &skate_config::Profile,
    output: &Output,
    background: Option<Background>,
) -> Result<(), Stop> {
    let directory = if found.unclaimed.is_some() {
        found.folder.clone()
    } else {
        profile
            .usable_working_directory(&found.folder)
            .map_err(Stop::Failed)?
    };
    skate_std::set_destinations(profile.destinations.clone(), false);
    skate_std::set_trusted_origins(&profile.trusted_origins, false);
    skate_std::set_resource_origins(&profile.resource_origins, false);
    let mut files = skate_std::Files::of_profile(&found.config, profile, &directory);
    if let Some(unclaimed) = found.unclaimed.clone() {
        files.set_unclaimed(unclaimed);
    }
    skate_std::set_files(files, false);
    // Each program it may run is found now, and never looked up again.
    let (commands, found_programs) = skate_std::Commands::resolve(&found.config, profile)
        .map_err(|reason| Stop::Failed(format!("{} wasn't run: {reason}", found.script.file)))?;
    skate_std::set_commands(commands, false);
    skate_std::set_profile(&profile.name, false);
    skate_std::timers::set_maximum(profile.timers.maximum, false);
    // What `setLimits` asks for is held to the profile's maximum, as a
    // request's is, so code shared with the server behaves the same.
    skate_std::allow_limits(skate_std::AllowedLimits::of(&profile.limits), false);
    skate_std::websocket::set_settings(profile.websockets, false);
    skate_std::event_stream::set_settings(profile.event_streams, false);
    skate_std::channel::set_limits(
        skate_std::channel::Limits::of(&profile.subscriptions),
        false,
    );
    // A script has no time limit: a migration stopped half-way is worse
    // than a slow one. The profile's memory limit holds, starting at its
    // default.
    let limits = Limits {
        time: None,
        memory: Some(usize::try_from(profile.limits.memory.default).unwrap_or(usize::MAX)),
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
    // In the background, from here: the parent waits until the script
    // is ready, and says so, or why it couldn't start.
    let mut starting = None;
    let mut log_file = None;
    let mut held: Option<skate_daemon::PidLock> = None;
    if let Some(background) = &background {
        let path = background.log.resolve(&directory);
        let opened = skate_daemon::open_log(&path).map_err(|error| {
            Stop::Failed(format!(
                "couldn't open the log file {}: {error}",
                path.display()
            ))
        })?;
        let lock = match &background.pid_file {
            Some(pid_file) => {
                let pid_path = pid_file.resolve(&directory);
                match skate_daemon::PidLock::lock(&pid_path) {
                    Ok(lock) => Some(lock),
                    Err(skate_daemon::LockError::Held(pid)) => {
                        let who = pid.map_or_else(
                            || "another process".to_string(),
                            |pid| format!("process {pid}"),
                        );
                        return Err(Stop::Failed(format!(
                            "{who} is already running with the pid file {}: wait for it to end, or stop it with `kill {}`",
                            pid_path.display(),
                            pid.map_or_else(|| "<pid>".to_string(), |pid| pid.to_string())
                        )));
                    }
                    Err(skate_daemon::LockError::Io(error)) => {
                        return Err(Stop::Failed(format!(
                            "couldn't lock the pid file {}: {error}",
                            pid_path.display()
                        )));
                    }
                }
            }
            None => None,
        };
        match skate_daemon::fork().map_err(Stop::Failed)? {
            skate_daemon::Side::Parent(waiting) => {
                if let Some(lock) = lock {
                    lock.disown();
                }
                return waited(waiting.wait(), &found.invoked, &path);
            }
            skate_daemon::Side::Child(child) => {
                if let Err(message) = child.detach(opened, &directory) {
                    child.refused("", &format!("error: {message}\n"));
                    return Err(Stop::Reported(exit::FAILURE));
                }
                if let Some(mut lock) = lock {
                    let _ = lock.write_pid_alone();
                    // Held until the run ends, then removed.
                    held = Some(lock);
                }
                starting = Some(child);
                log_file = Some(path);
            }
        }
    }
    // At `debug`: a script's standard error is its user's, and a server
    // logs the same lines at `info`.
    for line in &found_programs {
        log.write(&Entry::new(Level::Debug, line).reference(&reference));
    }
    let started = std::time::Instant::now();
    let interrupt = watch_signals(log_file.clone());
    if background.is_some() {
        log.write(
            &Entry::new(
                Level::Info,
                &format!(
                    "{file} started in the background (process {}, {})",
                    std::process::id(),
                    profile.name
                ),
            )
            .reference(&reference),
        );
    }
    let announcements = found.compiled.code.announcements.clone();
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
        Err(LoadError::Refused { diagnostics, files }) => {
            report_check(&diagnostics, &files, output);
            if let Some(child) = starting.take() {
                let (_, text) = skate_cli::rendered(&diagnostics, &files, output);
                child.refused("", &text);
            }
            return Err(Stop::Reported(exit::FAILURE));
        }
        Err(LoadError::Trap(trap)) => {
            return Err(stopped(
                &log,
                &reference,
                &file,
                "load",
                &trap,
                profile,
                output,
                &mut starting,
            ));
        }
        Err(error) => return Err(Stop::Failed(format!("{file} wasn't run: {error}"))),
    };
    // Warns of each language with missing messages, where a page shows
    // the default language's text.
    for lines in &announcements {
        if let Some((headline, detail)) = lines.split_first() {
            log.write(
                &Entry::new(Level::Warning, headline)
                    .detail(detail)
                    .reference(&reference),
            );
        }
    }
    let mut one_worker = profile.clone();
    one_worker.server.workers = skate_config::Workers::Fixed(1);
    if let Err(refusal) = loaded.check_shared(&one_worker) {
        let files = skate_diagnostics::Files::new();
        report_check(&[(*refusal).clone()], &files, output);
        if let Some(child) = starting.take() {
            let (_, text) = skate_cli::rendered(&[*refusal], &files, output);
            child.refused("", &text);
        }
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
        let ended = script::complete(&mut run, &loaded.code, &script, read).and_then(|values| {
            // Ready: compiled, its arguments read, its top-level constants
            // and defaults computed, and `main` about to be called.
            if let Some(child) = starting.take() {
                child.ready("");
            }
            run.call(main as u32, values)
        });
        // A failure is read out of the run before it ends.
        match ended {
            Ok(value) => Ok((
                chosen::Chosen::of(run.vm_mut(), &value),
                run.vm_mut().failure(&value),
            )),
            Err(trap) => Err(trap),
        }
        // The run ends here: its connections go back, a transaction
        // left open is rolled back.
    };
    let _ = interrupt;
    // The pid file goes when the run has ended, before its last line.
    drop(held);
    if !matches!(&result, Err(trap) if trap.kind == TrapKind::OutputClosed) {
        let _ = skate_std::io::flush_stdout();
    }
    let dropped = skate_std::timers::drop_here();
    if let Some(summary) = dropped.summary() {
        log.write(&Entry::new(Level::Warning, &summary).reference(&reference));
    }
    let ended = |how: &str| {
        if background.is_some() {
            log.write(
                &Entry::new(
                    Level::Info,
                    &format!("{file} ended: {how} after {}", elapsed(started)),
                )
                .reference(&reference),
            );
        }
    };
    match result {
        Ok((_, None)) => {
            ended("ok");
            Ok(())
        }
        // The script chose this ending: its status, and its words as
        // they are, with no report.
        Ok((Some(chosen), Some(_))) if let Some(status) = chosen.allowed() => {
            if !chosen.reason.is_empty() {
                eprintln!("{}", chosen.reason);
            }
            ended(&format!("status {status}"));
            Err(Stop::Reported(status))
        }
        Ok((chosen, Some(failure))) => {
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
            detail.push(match chosen {
                Some(chosen) => chosen.refusal(),
                None => "help: `main` returned this failure. To continue instead, handle the failure where it happens, with `.catch((error) => …)`, or `??` and a value to use instead".to_string(),
            });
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
                        diagnostics: Vec::new(),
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
            &log,
            &reference,
            &file,
            "run",
            &trap,
            profile,
            output,
            &mut starting,
        )),
    }
}

/// How long a run took, as its last line in the background says it:
/// `0.4s`, `14m 02s`, `2h 05m 09s`.
fn elapsed(started: std::time::Instant) -> String {
    let taken = started.elapsed();
    let seconds = taken.as_secs();
    if seconds < 60 {
        return format!("{:.1}s", taken.as_secs_f64());
    }
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours == 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{hours}h {minutes:02}m {seconds:02}s")
    }
}

/// The process that started a script in the background: it says the
/// script is running, or why it couldn't start, and exits with that.
fn waited(outcome: skate_daemon::Outcome, invoked: &str, log: &Path) -> Result<(), Stop> {
    match outcome {
        skate_daemon::Outcome::Ready { pid, .. } => {
            eprintln!(
                "started {invoked} in the background: process {pid}, logging to {}",
                log.display()
            );
            Ok(())
        }
        skate_daemon::Outcome::Refused { stdout, stderr } => {
            print!("{stdout}");
            eprint!("{stderr}");
            Err(Stop::Reported(exit::FAILURE))
        }
        skate_daemon::Outcome::Gone => Err(Stop::Failed(format!(
            "the script stopped before it was ready, and didn't say why. Its log may say more: {}",
            log.display()
        ))),
    }
}

/// A trap that stopped the script, as an `error` entry: computing its
/// top-level constants (`load`), or running `main` (`run`). In the
/// background, before it was ready, the terminal it was started from is
/// told too.
#[allow(clippy::too_many_arguments)]
fn stopped(
    log: &Log,
    reference: &Reference,
    file: &str,
    stage: &str,
    trap: &Trap,
    profile: &skate_config::Profile,
    output: &Output,
    starting: &mut Option<skate_daemon::Starting>,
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
        TrapKind::MemoryLimit => {
            let memory = profile.limits.memory;
            let fixes = if memory.is_fixed() {
                "have the script work in batches, or raise it there".to_string()
            } else {
                format!(
                    "have the script work in batches, raise it there, or start the script with `setLimits(memory = {})`, which its `maximum` ({}) allows",
                    memory.maximum,
                    skate_config::show_size(memory.maximum)
                )
            };
            detail.push(format!(
                "help: the run's values went past `memory` under `[profiles.{}.limits]` in `skate.toml`, {}: {fixes}",
                profile.name,
                skate_config::show_size(memory.default)
            ));
        }
        TrapKind::Panic
        | TrapKind::IndexOutOfRange
        | TrapKind::IntegerOverflow
        | TrapKind::DivisionByZero => detail
            .push("This is a panic: a bug in the program, not a failure it reported.".to_string()),
        _ => {}
    }
    log.write(
        &Entry::new(Level::Error, &message)
            .reference(reference)
            .detail(&detail),
    );
    if let Some(child) = starting.take() {
        let mut text = format!("error: {message}\n");
        for line in &detail {
            text.push_str(&format!("  {line}\n"));
        }
        child.refused("", &text);
    }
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
/// In the background, SIGUSR1 opens `log_file` again, after log rotation
/// has moved it away.
fn watch_signals(log_file: Option<PathBuf>) -> Option<std::thread::JoinHandle<()>> {
    use signal_hook::consts::{SIGINT, SIGTERM, SIGUSR1};
    let mut watched = vec![SIGINT, SIGTERM];
    if log_file.is_some() {
        watched.push(SIGUSR1);
    }
    let mut signals = signal_hook::iterator::Signals::new(watched).ok()?;
    std::thread::Builder::new()
        .name("skate-signals".into())
        .spawn(move || {
            for signal in signals.forever() {
                if signal == SIGUSR1 {
                    if let Some(path) = &log_file {
                        let _ = skate_daemon::reopen_log(path);
                    }
                    continue;
                }
                if SIGNALLED
                    .compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    skate_vm::interrupt();
                    // A program it's waiting for is in a group of its own,
                    // which the terminal's signal didn't reach. Stopped on
                    // a thread of its own, so a second signal during the
                    // grace is still heard.
                    let _ = std::thread::Builder::new()
                        .name("skate-stop-commands".into())
                        .spawn(skate_std::command::stop_all);
                } else {
                    skate_std::command::kill_all();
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
