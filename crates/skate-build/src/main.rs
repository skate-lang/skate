//! The `skate build` program: compiles a project to a bytecode file
//! (`.sk8r`), the file `skate serve` runs without the source, or writes
//! what a stage of the compiler produces, as text, for reading.
//!
//! Every form is written to a file, beside `skate.toml` and named after
//! the project's directory unless `-o` names another; `-o -` writes to
//! standard output, to pipe or page a text form. Building goes forward
//! through the pipeline (source, the intermediate representation, bytecode), or
//! sideways between bytecode's two forms (a `.sk8r` to its listing),
//! never back: what a later stage drops can't be recovered from it.

use std::collections::HashSet;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_program::{Compiled, LoadError};
use skate_semantics::Project;

/// Build a project: a bytecode file to serve, or its listing or
/// intermediate representation to read
///
/// By default, compiles the project the current directory belongs to,
/// and writes `<project>.sk8r` beside its `skate.toml`. `skate serve
/// <project>.sk8r` runs that file without the source, under the
/// `skate.toml` built into it. `--emit` chooses what to write instead:
/// `listing`, the bytecode as text, one instruction per line; or
/// `intermediate`, the typed program that the checker gives to the
/// compiler. Given a `.sk8r`, writes its listing.
#[derive(Parser)]
#[command(
    name = "skate build",
    bin_name = "skate build",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The project (its directory or `skate.toml`), or a `.sk8r` to list,
    /// written as a path (`./guestbook`, not `guestbook`)
    #[arg(default_value = ".")]
    input: PathBuf,

    /// What to write: `bytecode` (a `.sk8r`), `listing` (`.sk8listing`),
    /// or `intermediate` (`.sk8intermediate`)
    #[arg(long, value_name = "WHAT", default_value = "bytecode")]
    emit: String,

    /// Where to write it, instead of `<project>.<extension>` beside
    /// `skate.toml`; `-` is standard output
    #[arg(short, long, value_name = "PATH")]
    output: Option<PathBuf>,

    /// Write only this function, and the functions written inside it, to
    /// a listing or the intermediate representation. Give its file and name, as
    /// the listing does (`index.respond`)
    #[arg(long, value_name = "NAME")]
    only: Option<String>,

    #[command(flatten)]
    common: CommonArgs,
}

/// What `--emit` asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Emit {
    Bytecode,
    Listing,
    Intermediate,
}

impl Emit {
    fn extension(self) -> &'static str {
        match self {
            Emit::Bytecode => "sk8r",
            Emit::Listing => "sk8listing",
            Emit::Intermediate => "sk8intermediate",
        }
    }
}

/// Why the run stopped: refused as asked (a usage error), or a build
/// that failed.
enum Stop {
    Usage(String),
    Failed(String),
    /// The project has errors, already reported.
    Reported,
}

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
        Err(Stop::Reported) => ExitCode::from(exit::FAILURE),
    }
}

fn run(args: &Args, output: &Output) -> Result<(), Stop> {
    let emit = emit(&args.emit)?;
    if let Some(name) = &args.only
        && emit == Emit::Bytecode
    {
        return Err(Stop::Usage(format!(
            "`--only` writes one function of a listing or of the intermediate representation, and a `.sk8r` must hold the whole program to run. To read one function, run `skate build --emit listing --only {name}`"
        )));
    }
    let input = &args.input;
    if let Some(message) = skate_cli::refuse_bare_word("skate build", input) {
        return Err(Stop::Usage(message));
    }
    let extension = input.extension().and_then(|e| e.to_str());
    let (text_or_bytes, default) = match extension {
        Some("sk8r") => from_bytecode(input, emit, args.only.as_deref())?,
        Some("sk8") => {
            return Err(Stop::Usage(format!(
                "`skate build` builds a project, not one file: run `skate build` in the directory with the project's `skate.toml` (`{}` is built as part of it)",
                input.display()
            )));
        }
        Some("sk8listing" | "sk8intermediate") => {
            return Err(Stop::Usage(format!(
                "`skate build` reads a project or a `.sk8r`; building from a `.{}` comes later. Build the project it came from instead",
                extension.unwrap_or_default()
            )));
        }
        _ => from_source(input, emit, args.only.as_deref(), output)?,
    };
    let path = args.output.clone().unwrap_or(default);
    write(&path, emit, &text_or_bytes, output)
}

/// Reads `--emit`, correcting the names people reach for.
fn emit(what: &str) -> Result<Emit, Stop> {
    match what {
        "bytecode" => Ok(Emit::Bytecode),
        "listing" => Ok(Emit::Listing),
        "intermediate" => Ok(Emit::Intermediate),
        "ir" => Err(Stop::Usage(
            "the intermediate representation is `--emit intermediate`: run `skate build --emit intermediate`".to_string(),
        )),
        "assembly" | "asm" | "disassembly" | "text" => Err(Stop::Usage(format!(
            "the bytecode as text is `--emit listing`, not `{what}`: run `skate build --emit listing`"
        ))),
        "native" => Err(Stop::Usage(
            "native binaries come later: for now `skate build` makes bytecode, which `skate serve` runs".to_string(),
        )),
        _ => Err(Stop::Usage(format!(
            "`--emit` takes `bytecode`, `listing`, or `intermediate`, not `{what}`"
        ))),
    }
}

/// Builds from a project's source: forward to any form.
fn from_source(
    input: &Path,
    emit: Emit,
    only: Option<&str>,
    output: &Output,
) -> Result<(Vec<u8>, PathBuf), Stop> {
    let config = if input.is_dir() {
        input.join("skate.toml")
    } else {
        input.to_path_buf()
    };
    if !config.is_file() {
        return Err(Stop::Failed(format!(
            "there's no `skate.toml` at {}: run `skate build` in a project's directory, or name it (`skate build path/to/project`)",
            input.display()
        )));
    }
    // A built program has its `skate.toml` built into it, and runs under
    // it, so a broken setting stops the build rather than the server. (A
    // project for another Skate is refused below, in a line that says which
    // to install.)
    let read = skate_config::read(&config).map_err(Stop::Failed)?;
    if !read.diagnostics.is_empty() && read.refusal().is_none() {
        skate_cli::report(&read.diagnostics, &read.files, output);
        if output.format == Format::Human && !output.quiet {
            let shown = config.strip_prefix(".").unwrap_or(&config);
            eprintln!("not built: {} has errors", shown.display());
        }
        return Err(Stop::Reported);
    }
    // A library is used from its source, so a `.sk8r` of one has no
    // use: there's no `app` in it to serve.
    if emit == Emit::Bytecode
        && let Some(package) = &read.config.package
    {
        return Err(Stop::Failed(format!(
            "this project is a library, `{0}`, so there's nothing to build: other projects use its source, after `skate package add {0} <git url>`. Check it with `skate check`, and run its tests with `skate test`",
            package.name
        )));
    }
    let project = Project::from_config(&config).map_err(Stop::Failed)?;
    let default = beside_project(&project.root, emit)?;
    let failed = |error: LoadError| match error {
        LoadError::Diagnostics { diagnostics, files } => {
            skate_cli::report(&diagnostics, &files, output);
            if output.format == Format::Human && !output.quiet {
                eprintln!("not built: the project has errors");
            }
            Stop::Reported
        }
        error => Stop::Failed(format!("not built: {error}")),
    };
    let built = match emit {
        Emit::Intermediate => {
            let (_, analysis) =
                skate_program::analyze(&project, skate_program::Tests::LeaveOut).map_err(failed)?;
            let module = &analysis.module;
            if let Some(name) = only {
                let symbols = (0..module.functions.len() as u32)
                    .map(|i| module.symbol(skate_semantics::ir::FunctionId(i)));
                found(name, symbols)?;
            }
            let reached = skate_semantics::reach::reachable(module);
            let reached: HashSet<&str> = module
                .symbols
                .iter()
                .zip(reached)
                .filter_map(|(symbol, reached)| reached.then_some(symbol.as_str()))
                .collect();
            skate_semantics::ir::pretty_where(module, &analysis.types, &|_, symbol| match only {
                Some(name) => is_named(symbol, name),
                None => reached.contains(symbol),
            })
            .into_bytes()
        }
        Emit::Bytecode | Emit::Listing => {
            let compiled = skate_program::compile(&project).map_err(failed)?;
            if emit == Emit::Bytecode {
                // A `.sk8r` is for `skate serve`, which serves its `app`:
                // one without would be refused where it's deployed.
                if let Err(nothing) = &compiled.app {
                    let files = skate_diagnostics::Files::default();
                    skate_cli::report(&[nothing.diagnostic()], &files, output);
                    if output.format == Format::Human && !output.quiet {
                        eprintln!("not built: there's nothing to serve");
                    }
                    return Err(Stop::Reported);
                }
                compiled
                    .to_bytes(read.config.project.build_size)
                    .map_err(|error| Stop::Failed(error.to_string()))?
            } else {
                listing(&compiled, only)?.into_bytes()
            }
        }
    };
    Ok((built, default))
}

/// Builds from a `.sk8r`: sideways to its listing, and nothing else.
fn from_bytecode(input: &Path, emit: Emit, only: Option<&str>) -> Result<(Vec<u8>, PathBuf), Stop> {
    let name = input.display();
    match emit {
        Emit::Bytecode => {
            return Err(Stop::Usage(format!(
                "`{name}` is already bytecode: to read it, run `skate build {name} --emit listing`"
            )));
        }
        Emit::Intermediate => {
            return Err(Stop::Usage(format!(
                "the intermediate representation is made from source, and `{name}` is bytecode, which no longer has the types it needs: run `skate build --emit intermediate` in the project it was built from"
            )));
        }
        Emit::Listing => {}
    }
    let bytes = std::fs::read(input)
        .map_err(|error| Stop::Failed(format!("couldn't read {name}: {error}")))?;
    let compiled = Compiled::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .map_err(|error| Stop::Failed(format!("{name}: {error}")))?;
    let text = listing(&compiled, only)?;
    Ok((text.into_bytes(), input.with_extension(emit.extension())))
}

/// The bytecode as text, headed by what the program is: the functions it
/// can reach, or the one `--only` names, which may be any.
fn listing(compiled: &Compiled, only: Option<&str>) -> Result<String, Stop> {
    let code = &compiled.code;
    if let Some(name) = only {
        found(name, code.functions.iter().map(|f| f.symbol.as_str()))?;
        let body =
            skate_bytecode::disassemble_where(code, &|function| is_named(&function.symbol, name));
        return Ok(format!("; {}\n\n{body}", compiled.describe()));
    }
    let reached: HashSet<&str> = code
        .functions
        .iter()
        .zip(skate_bytecode::reachable(code))
        .filter_map(|(function, reached)| reached.then_some(function.symbol.as_str()))
        .collect();
    let body = skate_bytecode::disassemble_where(code, &|function| {
        reached.contains(function.symbol.as_str())
    });
    Ok(format!(
        "; {}\n; the {} functions it can reach, of {}; `--only <name>` shows any one\n\n{body}",
        compiled.describe(),
        reached.len(),
        code.functions.len()
    ))
}

/// Whether a function is the one `--only` names or written inside it: a
/// lambda (`index.main#1`) or an instance for some types
/// (`index.decode<User>`).
fn is_named(symbol: &str, name: &str) -> bool {
    symbol
        .strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['#', '<']))
}

/// Refuses an `--only` naming no function, suggesting the ones it may
/// have meant: those with that name in some file.
fn found<'a>(name: &str, symbols: impl Iterator<Item = &'a str>) -> Result<(), Stop> {
    let mut near = Vec::new();
    for symbol in symbols {
        if is_named(symbol, name) {
            return Ok(());
        }
        let short = symbol.split(['#', '<']).next().unwrap_or(symbol);
        if short.rsplit('.').next() == Some(name)
            && !short.starts_with('@')
            && !near.contains(&short)
        {
            near.push(short);
        }
    }
    let help = match near.as_slice() {
        [] => "functions are named by file and name, as the listing names them: `index.respond` is `respond` in `src/index.sk8`".to_string(),
        [one] => format!("did you mean `--only {one}`?"),
        many => format!(
            "did you mean one of {}?",
            many.iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    Err(Stop::Usage(format!(
        "there's no function `{name}` in the program: {help}"
    )))
}

/// `<project>.<extension>` in the project's directory.
fn beside_project(root: &Path, emit: Emit) -> Result<PathBuf, Stop> {
    let directory = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let absolute = directory
        .canonicalize()
        .map_err(|error| Stop::Failed(format!("couldn't read {}: {error}", root.display())))?;
    let name = absolute
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("program");
    let file = format!("{name}.{}", emit.extension());
    // `app.sk8r`, not `./app.sk8r`, in `wrote …` and the commands after it.
    Ok(if directory == Path::new(".") {
        PathBuf::from(file)
    } else {
        root.join(file)
    })
}

fn write(path: &Path, emit: Emit, built: &[u8], output: &Output) -> Result<(), Stop> {
    if path == Path::new("-") {
        let mut stdout = std::io::stdout();
        if emit == Emit::Bytecode && stdout.is_terminal() {
            return Err(Stop::Usage(
                "a `.sk8r` is binary and would garble the terminal: redirect it (`skate build -o - > app.sk8r`) or name a file (`-o app.sk8r`)".to_string(),
            ));
        }
        return stdout
            .write_all(built)
            .map_err(|error| Stop::Failed(format!("couldn't write to standard output: {error}")));
    }
    std::fs::write(path, built)
        .map_err(|error| Stop::Failed(format!("couldn't write {}: {error}", path.display())))?;
    if output.format == Format::Human && !output.quiet {
        let hint = match emit {
            Emit::Bytecode => format!(
                ": serve it with `skate serve {0}`; `skate check {0}` says what it may open and reach",
                path.display()
            ),
            _ => String::new(),
        };
        eprintln!("wrote {}{hint}", path.display());
    }
    Ok(())
}
