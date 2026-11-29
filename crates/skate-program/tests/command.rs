//! A `Command` cut short by the run's own deadline: a program with a
//! long `timeout` started by a run with a short time limit is stopped
//! when the run's time is up, with what it started, and nothing is left
//! running. What arrives at a program and what comes back are
//! `skate-run`'s `tests/commands.rs`, against real programs too.

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use skate_semantics::Project;
use skate_vm::Limits;

/// Writes its own process id and its child's to the folder it's given,
/// then waits far longer than any test.
const SPAWNER: &str = "#!/bin/sh\n/bin/sleep 300 &\necho $! > \"$1/grandchild\"\necho $$ > \"$1/child\"\n/bin/sleep 301\n";

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_program_is_stopped_by_the_runs_own_deadline_with_what_it_started() {
    let project = tempfile::tempdir().expect("a directory");
    let root = project.path().canonicalize().unwrap();
    let spawner = root.join("spawner");
    std::fs::write(&spawner, SPAWNER).unwrap();
    std::fs::set_permissions(&spawner, std::fs::Permissions::from_mode(0o755)).unwrap();
    let pids = root.join("pids");
    std::fs::create_dir(&pids).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[commands]\nrun = ['{}']\n",
            skate_config::read_current_minor(),
            spawner.display()
        ),
    )
    .unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/index.sk8"),
        format!(
            "import @skate.command [Command, CommandOutput, StopError];
import @skate.timestamp [Duration];

export constant main = (): string => {{
    constant spawner = Command.configure('{}', timeout = Duration.fromMinutes(10)) ?? panic('configured');
    return match (spawner.run(['{}'])) {{
        failed: StopError => `StopError {{failed.reason}}`,
        failed: Error => failed.message,
        CommandOutput => 'ran',
    }};
}};
",
            spawner.display(),
            pids.display()
        ),
    )
    .unwrap();
    let config = root.join("skate.toml");
    let limits = Limits {
        time: Some(Duration::from_secs(1)),
        ..Limits::default().enable_checks()
    };
    let started = Instant::now();
    let outcome = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let project = Project::from_config(&config).expect("a project");
            let commands = skate_program::development_commands(&project).expect("commands");
            skate_std::set_commands(commands, true);
            let loaded = skate_program::load_with(
                &project,
                skate_std::natives(),
                Limits::default().enable_checks(),
                &Default::default(),
                skate_program::Tests::LeaveOut,
            )
            .unwrap_or_else(|error| panic!("the program loads: {error}"));
            let main = loaded.entry_function("main").expect("a `main`");
            let mut run = loaded.run(limits);
            match run.call(main, Vec::new()) {
                Ok(value) => value.as_str().to_string(),
                Err(trap) => format!("trap: {trap}"),
            }
        })
        .expect("a thread")
        .join()
        .expect("the run ended");
    let took = started.elapsed();
    // Stopped at the run's deadline, a minute before its own timeout,
    // and read before the limit stops the run.
    assert_eq!(outcome, "StopError time");
    assert!(took < Duration::from_secs(8), "it took {took:?}");
    let child = std::fs::read_to_string(pids.join("child")).unwrap();
    let grandchild = std::fs::read_to_string(pids.join("grandchild")).unwrap();
    assert!(!alive(&child), "the program {child} is still running");
    assert!(
        !alive(&grandchild),
        "the program it started, {grandchild}, is still running"
    );
}
