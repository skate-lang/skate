//! Shared command-line conventions for every skate program: common flags,
//! output settings and exit codes.
//!
//! Every `skate-<command>` program flattens [`CommonArgs`] into its own
//! arguments and builds an [`Output`] from them, so `--quiet`, `--format`
//! and the terminal/`CI`/`NO_COLOR` behaviour work the same everywhere.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::process::ExitCode;

/// Exit codes shared by all skate programs.
pub mod exit {
    /// The command ran and found nothing wrong.
    pub const SUCCESS: u8 = 0;
    /// The command ran and found problems (errors, unformatted files, …),
    /// or could not do its job.
    pub const FAILURE: u8 = 1;
    /// The command was called wrongly (unknown command, bad arguments).
    /// Matches the exit code clap uses for argument errors.
    pub const USAGE: u8 = 2;
}

/// Flags every skate program accepts.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct CommonArgs {
    /// Print nothing on success and only the problems on failure
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Output format: `human` for people, `json` for tools
    #[arg(long, value_enum, default_value_t = Format::Human, global = true)]
    pub format: Format,

    // `-h` and `--help` print the same, whole help: one job, one answer.
    // A command that flattens these flags turns off clap's own help flag
    // (`disable_help_flag = true`), which prints a summary for `-h`.
    /// Print help
    #[arg(short = 'h', long, action = clap::ArgAction::HelpLong)]
    pub help: Option<bool>,
}

/// How a program writes its results.
#[derive(clap::ValueEnum, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Human,
    Json,
}

/// Output settings resolved from the flags and the environment.
///
/// Only `quiet` and `format` change *what* is reported, and only because
/// the user asked for it. The other fields adjust presentation and never
/// change what a command does or reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    pub quiet: bool,
    pub format: Format,
    /// Use colour in human-readable output.
    pub color: bool,
    /// Show progress indicators.
    pub progress: bool,
    /// Allowed to wait for input from the user.
    pub interactive: bool,
}

impl Output {
    /// Resolves the settings for this process, looking at whether stderr
    /// is a terminal and at the `CI`, `NO_COLOR` and `TERM` variables.
    pub fn detect(args: &CommonArgs) -> Self {
        Self::resolve(args, std::io::stderr().is_terminal(), |name| {
            std::env::var_os(name)
        })
    }

    /// Resolves the settings from explicit inputs (used by `detect` and by
    /// tests).
    pub fn resolve(
        args: &CommonArgs,
        is_terminal: bool,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Self {
        let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
        let in_ci = set("CI");
        let dumb_terminal = env("TERM").is_some_and(|term| term == "dumb");
        let attended = is_terminal && !in_ci;

        Output {
            quiet: args.quiet,
            format: args.format,
            color: attended && !set("NO_COLOR") && !dumb_terminal,
            progress: attended && !args.quiet,
            interactive: attended,
        }
    }
}

/// Writes diagnostics the way the output settings ask: JSON on stdout for
/// `--format=json` (always, even when empty, so tools get a document), or
/// human-readable text on stderr, with colour when appropriate.
pub fn report(
    diagnostics: &[skate_diagnostics::Diagnostic],
    files: &skate_diagnostics::Files,
    output: &Output,
) {
    let (stdout, stderr) = rendered(diagnostics, files, output);
    print!("{stdout}");
    eprint!("{stderr}");
}

/// What [`report`] writes, as text: standard output's, then standard
/// error's. For a program that writes it somewhere else first: `skate
/// serve -d` sends a refusal from the server it started back to the
/// terminal it was started in.
pub fn rendered(
    diagnostics: &[skate_diagnostics::Diagnostic],
    files: &skate_diagnostics::Files,
    output: &Output,
) -> (String, String) {
    match output.format {
        Format::Json => (
            format!("{}\n", skate_diagnostics::render_json(diagnostics, files)),
            String::new(),
        ),
        Format::Human => {
            let mut text = skate_diagnostics::render_human(diagnostics, files, output.color);
            if !output.quiet
                && let Some(hint) = explain_hint(diagnostics)
            {
                text.push_str(&format!("{hint}\n"));
            }
            (String::new(), text)
        }
    }
}

/// Where to read more about what was just reported. A message keeps its
/// reason short so the fix stands out; the error index has the full reason.
/// A package's code is the package's to explain, so for those it names
/// the package whose documentation does.
fn explain_hint(diagnostics: &[skate_diagnostics::Diagnostic]) -> Option<String> {
    let codes: std::collections::BTreeSet<&str> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .filter(|code| skate_diagnostics::error_index::explain(code).is_some())
        .collect();
    let packages: std::collections::BTreeSet<&str> = diagnostics
        .iter()
        .filter_map(|diagnostic| {
            skate_diagnostics::error_index::split_library_code(&diagnostic.code)
        })
        .map(|(owner, _)| owner)
        .filter(|owner| *owner != "app")
        .collect();
    let mut hints = Vec::new();
    if let Some(first) = codes.first() {
        hints.push(if codes.len() == 1 {
            format!("For more detail on why, run `skate explain {first}`.")
        } else {
            let listed: Vec<&str> = codes.iter().copied().collect();
            format!(
                "For more detail on why, run `skate explain {first}`, or the same for {}.",
                listed[1..].join(", ")
            )
        });
    }
    for package in packages {
        hints.push(format!(
            "`{package}`'s documentation explains its codes, beside the functions that raise them."
        ));
    }
    (!hints.is_empty()).then(|| hints.join("\n"))
}

/// The `.sk8` files named by command-line paths. The paths belong to one
/// project, whose source folder is `source`, or to none:
///
/// - a `skate.toml`, or a folder holding one, means that project's own
///   files, those under `source`, as it does to `skate serve` and `skate
///   test`;
/// - any other file is taken as given, whatever its extension;
/// - any other directory is searched recursively for `.sk8` files.
///
/// A search skips hidden directories, `target`, and a folder holding a
/// `skate.toml` of its own, which is another project. Each path's files
/// are sorted, so output is stable.
pub fn sk8_files(
    paths: &[std::path::PathBuf],
    source: Option<&std::path::Path>,
) -> Result<Vec<std::path::PathBuf>, String> {
    use std::path::{Path, PathBuf};

    fn collect(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
        let entries = std::fs::read_dir(dir)
            .map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                if !name.starts_with('.') && name != "target" && !path.join("skate.toml").is_file()
                {
                    collect(&path, found)?;
                }
            } else if path.extension().is_some_and(|extension| extension == "sk8") {
                found.push(path);
            }
        }
        Ok(())
    }

    let mut all = Vec::new();
    for path in paths {
        let metadata = std::fs::metadata(path)
            .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
        // A `skate.toml` names its project, as its folder does. It isn't
        // one of the project's sources, so without this rule `skate check
        // skate.toml` would check nothing and report success.
        let names_project = if metadata.is_file() {
            path.file_name().is_some_and(|name| name == "skate.toml")
        } else {
            path.join("skate.toml").is_file()
        };
        if metadata.is_file() && !names_project {
            all.push(path.clone());
            continue;
        }
        let dir = match source {
            Some(source) if names_project => source,
            // `skate.toml` alone has the empty path as its parent, which
            // names no directory: it's the current one.
            _ if metadata.is_file() => path
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
            _ => path,
        };
        let mut found = Vec::new();
        collect(dir, &mut found)?;
        found.sort();
        all.extend(found);
    }
    Ok(all)
}

/// Whether a command-line argument naming a project is written as a
/// path. As `skate run` does, `skate serve`, `skate build` and `skate
/// test` decide what an argument is by its form, never by what's on
/// disk: a path has a `/`, starts with `.`, or ends in `.toml`, `.sk8r`
/// or `.sk8`. Anything else is a bare word (`guestbook`), kept for
/// naming an app, so that a project declaring several apps can't change
/// what a command line already means.
pub fn is_written_as_path(given: &std::path::Path) -> bool {
    let text = given.to_string_lossy();
    text.chars().any(std::path::is_separator)
        || text.starts_with('.')
        || given
            .extension()
            .is_some_and(|extension| ["toml", "sk8r", "sk8"].iter().any(|e| extension == *e))
}

/// Why `given`, the project argument of `command` (`skate serve`,
/// `skate serve stop`, `skate build`, `skate test`), is refused, when
/// it isn't [written as a path](is_written_as_path): the message, with
/// the command line to type instead.
pub fn refuse_bare_word(command: &str, given: &std::path::Path) -> Option<String> {
    (!is_written_as_path(given)).then(|| {
        let text = given.to_string_lossy();
        format!(
            "`{text}` isn't a path. Skate keeps a name like this for an app, which a project can't declare yet. To use the folder, write `{command} ./{text}`"
        )
    })
}

/// What a stub program prints until its command is implemented.
pub fn not_implemented(command: &str) -> ExitCode {
    eprintln!("skate {command}: not implemented yet");
    ExitCode::from(exit::FAILURE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(args: &CommonArgs, is_terminal: bool, vars: &[(&str, &str)]) -> Output {
        Output::resolve(args, is_terminal, |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        })
    }

    /// Skate's own codes are sent to `skate explain`; a package's to its
    /// documentation, once per package; the app's own get neither.
    #[test]
    fn the_hint_sends_a_package_s_code_to_its_documentation() {
        let diagnostics = [
            skate_diagnostics::Diagnostic::error("E0692", "conflict"),
            skate_diagnostics::Diagnostic::error("@acme.table/duplicateRoute", "twice"),
            skate_diagnostics::Diagnostic::error("@acme.table/emptyTable", "empty"),
            skate_diagnostics::Diagnostic::error("app/unknownRole", "no role"),
        ];
        assert_eq!(
            explain_hint(&diagnostics).unwrap(),
            "For more detail on why, run `skate explain E0692`.\n`@acme.table`'s documentation explains its codes, beside the functions that raise them."
        );
        assert_eq!(explain_hint(&diagnostics[3..]), None);
    }

    #[test]
    fn terminal_gets_colour_progress_and_prompts() {
        let output = resolve(&CommonArgs::default(), true, &[]);
        assert!(output.color && output.progress && output.interactive);
        assert!(!output.quiet);
    }

    #[test]
    fn not_a_terminal_gets_plain_output() {
        let output = resolve(&CommonArgs::default(), false, &[]);
        assert!(!output.color && !output.progress && !output.interactive);
    }

    #[test]
    fn ci_turns_off_presentation_but_not_verbosity() {
        let output = resolve(&CommonArgs::default(), true, &[("CI", "true")]);
        assert!(!output.color && !output.progress && !output.interactive);
        assert!(!output.quiet, "CI must never imply --quiet");
    }

    #[test]
    fn empty_ci_counts_as_unset() {
        let output = resolve(&CommonArgs::default(), true, &[("CI", "")]);
        assert!(output.color && output.interactive);
    }

    #[test]
    fn no_color_only_turns_off_colour() {
        let output = resolve(&CommonArgs::default(), true, &[("NO_COLOR", "1")]);
        assert!(!output.color);
        assert!(output.progress && output.interactive);
    }

    #[test]
    fn dumb_terminal_gets_no_colour() {
        let output = resolve(&CommonArgs::default(), true, &[("TERM", "dumb")]);
        assert!(!output.color);
    }

    #[test]
    fn a_bare_word_is_refused_with_the_path_to_write() {
        let refused = |given: &str| refuse_bare_word("skate serve", std::path::Path::new(given));
        assert_eq!(
            refused("guestbook").as_deref(),
            Some(
                "`guestbook` isn't a path. Skate keeps a name like this for an app, which a project can't declare yet. To use the folder, write `skate serve ./guestbook`"
            )
        );
        // A word that reads like a file but isn't one of the three.
        assert!(refused("guestbook.txt").is_some());
        for path in [
            "./guestbook",
            "apps/guestbook",
            "guestbook/",
            "/srv/guestbook",
            ".",
            "..",
            ".hidden",
            "skate.toml",
            "wiki.toml",
            "guestbook.sk8r",
            "index.sk8",
        ] {
            assert_eq!(refused(path), None, "{path} is written as a path");
        }
    }

    #[test]
    fn quiet_hides_progress() {
        let args = CommonArgs {
            quiet: true,
            ..CommonArgs::default()
        };
        let output = resolve(&args, true, &[]);
        assert!(output.quiet && !output.progress);
        assert!(output.color, "--quiet doesn't change presentation");
    }
}
