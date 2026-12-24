//! The `skate test` program: runs a project's tests.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use serde_json::{Value as Json, json};
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_program::LoadError;
use skate_program::testing::{FileReport, run_tests};
use skate_semantics::Project;
use skate_vm::Limits;

/// Run a project's tests
///
/// Runs every `*.test.sk8` file under the project's source root, top to
/// bottom: each `test(…)` is a test, which fails if it panics (a failed
/// assertion is a panic). Exits with 1 when any test fails.
#[derive(Parser)]
#[command(
    name = "skate test",
    bin_name = "skate test",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The project's `skate.toml` (or its directory), written as a path
    /// (`./guestbook`, not `guestbook`)
    #[arg(default_value = "skate.toml")]
    project: PathBuf,

    /// The profile whose parameters the program reads. It's never
    /// `production` unless you name it, so a test can't reach live
    /// services because this was left out
    #[arg(long, value_name = "NAME", default_value = "development")]
    profile: String,

    #[command(flatten)]
    common: CommonArgs,
}

/// What each test may take: generous, so only a runaway test stops.
const LIMITS: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(Duration::from_secs(30)),
    memory: Some(1024 * 1024 * 1024),
    checked: true,
};

// describes: "tools/test"
// Every call a test makes is checked; the checks themselves are tested
// in `skate-vm`'s `checked_calls`. Turning it off doesn't compile.
const _: () = assert!(LIMITS.checked, "`skate test` runs every call checked");

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    if let Some(message) = skate_cli::refuse_bare_word("skate test", &args.project) {
        eprintln!("error: {message}");
        return ExitCode::from(exit::USAGE);
    }
    if args.project.extension().is_some_and(|e| e == "sk8r") {
        eprintln!(
            "error: `skate test` runs a project's tests from its source, and {} holds none: give the `skate.toml` it was built from, or that file's folder (`skate test ./guestbook`)",
            args.project.display()
        );
        return ExitCode::from(exit::USAGE);
    }
    let config = if args.project.is_dir() {
        args.project.join("skate.toml")
    } else {
        args.project.clone()
    };
    let read = match skate_config::read(&config) {
        Ok(read) if !read.diagnostics.is_empty() => {
            skate_cli::report(&read.diagnostics, &read.files, &output);
            return ExitCode::from(exit::FAILURE);
        }
        Ok(read) => read,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    let Some(profile) = read.config.profile(&args.profile) else {
        let names = read
            .config
            .profile_names()
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!(
            "error: {} has no profile `{}`; its profiles are {names}. Declare one as `[profiles.{}.server]` and any other settings it needs, or use one of those",
            config.display(),
            args.profile,
            args.profile
        );
        return ExitCode::from(exit::FAILURE);
    };
    skate_std::set_destinations(profile.destinations.clone(), false);
    skate_std::set_trusted_origins(&profile.trusted_origins, false);
    skate_std::set_resource_origins(&profile.resource_origins, false);
    let project = match Project::from_config(&config) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    // Relative paths start where the profile says, as under `skate
    // serve`, so a test opens the database the profile names.
    let directory = match profile.usable_working_directory(&project.root) {
        Ok(directory) => directory,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    skate_std::set_files(
        skate_std::Files::of_profile(&read.config, profile, &directory),
        false,
    );
    // The list still decides what `Command.configure` accepts, but no
    // program is looked for, since none will ever start.
    skate_std::set_commands(
        skate_std::Commands::unresolved(&read.config, profile),
        false,
    );
    skate_std::set_profile(&profile.name, false);
    skate_std::timers::set_maximum(profile.timers.maximum, false);
    // A test starts with its own generous limits, but what `setLimits`
    // asks for is held to the profile's, as a request's would be.
    skate_std::allow_limits(skate_std::AllowedLimits::of(&profile.limits), false);
    skate_std::websocket::set_settings(profile.websockets, false);
    skate_std::event_stream::set_settings(profile.event_streams, false);
    skate_std::channel::set_limits(
        skate_std::channel::Limits::of(&profile.subscriptions),
        false,
    );
    let loaded = match skate_program::load_in(
        &project,
        skate_std::natives(),
        LIMITS,
        &profile.parameters,
        skate_program::Tests::Include,
        directory,
    ) {
        Ok(loaded) => loaded,
        Err(
            LoadError::Diagnostics { diagnostics, files }
            | LoadError::Refused { diagnostics, files },
        ) => {
            skate_cli::report(&diagnostics, &files, &output);
            return ExitCode::from(exit::FAILURE);
        }
        Err(error) => {
            eprintln!("error: the project couldn't be loaded: {error}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    // A `Shared` value's `set` is checked against the profile's
    // `[limits] shared` as one worker's copy: every test's runs are
    // version 0's, never served.
    skate_std::shared::set_budget(0, loaded.shared_budget(profile, 1));
    let reports = run_tests(&loaded, LIMITS);
    let failed = reports
        .iter()
        .any(|report| report.failed() > 0 || report.stopped.is_some());
    match output.format {
        Format::Json => println!("{}", json_report(&reports)),
        Format::Human => print!("{}", human_report(&reports, &output)),
    }
    ExitCode::from(if failed { exit::FAILURE } else { exit::SUCCESS })
}

fn human_report(reports: &[FileReport], output: &Output) -> String {
    let paint = |code: &str, text: &str| {
        if output.color {
            format!("\u{1b}[{code}m{text}\u{1b}[0m")
        } else {
            text.to_string()
        }
    };
    let mut out = String::new();
    let (mut passed, mut failed) = (0, 0);
    for report in reports {
        let file_failed = report.failed() > 0 || report.stopped.is_some();
        if output.quiet && !file_failed {
            passed += report.tests.len();
            continue;
        }
        out.push_str(&format!("{}\n", report.file));
        for test in &report.tests {
            let name = test.name.join(" › ");
            match &test.failure {
                None => {
                    passed += 1;
                    if !output.quiet {
                        out.push_str(&format!("  {} {name}\n", paint("32", "✓")));
                    }
                }
                Some(trap) => {
                    failed += 1;
                    out.push_str(&format!("  {} {name}\n", paint("31", "✗")));
                    out.push_str(&indented(&trap.to_string(), 6));
                    // What it logged, which a passing test's report leaves
                    // out: the lead-up to the failure.
                    if !test.log.is_empty() {
                        out.push_str("      logged:\n");
                        for entry in &test.log {
                            let mut message = String::new();
                            skate_log::escape(&entry.message, &mut message);
                            out.push_str(&format!(
                                "        {:<7} {message} ({}:{})\n",
                                entry.level.name(),
                                entry.at.file,
                                entry.at.line
                            ));
                        }
                    }
                    // Its working directory, kept as it was left, for a
                    // look at the files it made.
                    if let Some(folder) = &test.folder {
                        out.push_str(&format!("      its files: {}\n", folder.display()));
                    }
                }
            }
        }
        if let Some(trap) = &report.stopped {
            out.push_str(&format!(
                "  {} the file stopped outside any test\n",
                paint("31", "✗")
            ));
            out.push_str(&indented(&trap.to_string(), 6));
        }
    }
    let files = reports.len();
    if files == 0 {
        out.push_str("no test files (`*.test.sk8`) in the project\n");
        return out;
    }
    let tests = passed + failed;
    let stopped = reports.iter().filter(|r| r.stopped.is_some()).count();
    let stopped = match stopped {
        0 => String::new(),
        1 => format!(", {}", paint("31", "1 file stopped")),
        n => format!(", {}", paint("31", &format!("{n} files stopped"))),
    };
    out.push_str(&format!(
        "\n{tests} test{} in {files} file{}: {passed} passed, {}{stopped}\n",
        if tests == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" },
        if failed > 0 {
            paint("31", &format!("{failed} failed"))
        } else {
            format!("{failed} failed")
        }
    ));
    out
}

fn indented(text: &str, by: usize) -> String {
    text.lines()
        .map(|line| format!("{:by$}{line}\n", ""))
        .collect()
}

fn json_report(reports: &[FileReport]) -> Json {
    let files: Vec<Json> = reports
        .iter()
        .map(|report| {
            json!({
                "file": report.file,
                "tests": report.tests.iter().map(|test| json!({
                    "name": test.name,
                    "passed": test.failure.is_none(),
                    "failure": test.failure.as_ref().map(skate_program::json::trap),
                    "log": test.log.iter().map(|entry| json!({
                        "level": entry.level.name(),
                        "message": entry.message,
                        "file": entry.at.file,
                        "line": entry.at.line,
                    })).collect::<Vec<_>>(),
                    "folder": test.folder.as_ref().map(|folder| folder.display().to_string()),
                })).collect::<Vec<_>>(),
                "stopped": report.stopped.as_ref().map(skate_program::json::trap),
            })
        })
        .collect();
    let failed: usize = reports.iter().map(FileReport::failed).sum();
    let total: usize = reports.iter().map(|r| r.tests.len()).sum();
    json!({ "files": files, "passed": total - failed, "failed": failed })
}
