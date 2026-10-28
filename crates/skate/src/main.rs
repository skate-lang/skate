//! The skate command: dispatches `skate <command>` to the
//! `skate-<command>` program.
//!
//! The dispatcher knows nothing about individual commands. It looks for a
//! program named `skate-<command>` in its own directory first, then on
//! `PATH`, and runs it with the remaining arguments. Official programs are
//! installed next to `skate`; third-party commands are found on `PATH`.

use std::env;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use skate_cli::exit;

mod lookup;

use lookup::{Origin, Programs};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let programs = Programs::new(own_dir(), env::var_os("PATH"));

    let Some(first) = args.next() else {
        eprint!("{}", help_text(&programs));
        return ExitCode::from(exit::USAGE);
    };
    let rest: Vec<OsString> = args.collect();

    match first.to_str() {
        Some("help" | "--help" | "-h") => match rest.first() {
            None => {
                print!("{}", help_text(&programs));
                ExitCode::from(exit::SUCCESS)
            }
            Some(command) => dispatch(&programs, command, &[OsString::from("--help")]),
        },
        Some("--version" | "-V") => {
            println!("skate {}", env!("CARGO_PKG_VERSION"));
            ExitCode::from(exit::SUCCESS)
        }
        Some(option) if option.starts_with('-') => {
            eprintln!("error: unknown option `{option}`");
            eprintln!(
                "  Options for a command go after the command name, e.g. `skate check --quiet src`."
            );
            eprintln!("Run `skate help` to list the available commands.");
            ExitCode::from(exit::USAGE)
        }
        _ => dispatch(&programs, &first, &rest),
    }
}

/// The directory holding the running `skate` program (after resolving
/// symlinks), where the official programs are installed.
fn own_dir() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    exe.parent().map(Path::to_path_buf)
}

fn dispatch(programs: &Programs, command: &OsStr, args: &[OsString]) -> ExitCode {
    let name = command.to_string_lossy();
    let Some(program) = programs.find(&name) else {
        report_unknown(programs, &name);
        return ExitCode::from(exit::USAGE);
    };
    run(&program, args)
}

fn report_unknown(programs: &Programs, name: &str) {
    eprintln!("error: `{name}` is not a skate command");
    let place = match programs.own_dir() {
        Some(dir) => format!("next to `skate` ({}) or on PATH", dir.display()),
        None => "on PATH".to_string(),
    };
    eprintln!("  No program named `skate-{name}` was found {place}.");
    let suggestions = lookup::similar(name, programs.list().iter().map(|c| c.name.as_str()));
    match suggestions.as_slice() {
        [] => {}
        [one] => eprintln!("  Did you mean `{one}`?"),
        many => eprintln!(
            "  Did you mean one of: {}?",
            many.iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
    eprintln!("Run `skate help` to list the available commands.");
}

#[cfg(unix)]
fn run(program: &Path, args: &[OsString]) -> ExitCode {
    use std::os::unix::process::CommandExt;
    // Replaces this process, so signals and the exit status belong to the
    // program itself. Only returns if the program couldn't be started.
    let error = Command::new(program).args(args).exec();
    eprintln!("error: couldn't run `{}`: {error}", program.display());
    ExitCode::from(exit::FAILURE)
}

#[cfg(not(unix))]
fn run(program: &Path, args: &[OsString]) -> ExitCode {
    match Command::new(program).args(args).status() {
        Ok(status) => {
            let code = status.code().unwrap_or(i32::from(exit::FAILURE));
            ExitCode::from(u8::try_from(code).unwrap_or(exit::FAILURE))
        }
        Err(error) => {
            eprintln!("error: couldn't run `{}`: {error}", program.display());
            ExitCode::from(exit::FAILURE)
        }
    }
}

fn help_text(programs: &Programs) -> String {
    let commands = programs.list();
    let mut text = String::from(
        "Tools for the Skate programming language\n\nUsage: skate <command> [arguments]\n",
    );
    let official: Vec<_> = commands
        .iter()
        .filter(|c| c.origin == Origin::Official)
        .collect();
    let external: Vec<_> = commands
        .iter()
        .filter(|c| c.origin != Origin::Official)
        .collect();

    text.push_str("\nCommands:\n");
    if official.is_empty() {
        text.push_str("  (none found next to `skate`)\n");
    }
    for command in official {
        text.push_str(&format!("  {}\n", command.name));
    }
    if !external.is_empty() {
        text.push_str("\nExternal commands (found on PATH):\n");
        for command in external {
            text.push_str(&format!(
                "  {:<12} {}\n",
                command.name,
                command.path.display()
            ));
        }
    }
    text.push_str("\nRun `skate help <command>` for help on one command.\n");
    text
}
