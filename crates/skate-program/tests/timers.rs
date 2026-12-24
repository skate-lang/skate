//! `Timers` and `Shared` (decisions: *WebSockets and pub/sub*, 27 and
//! 28), where a run stops: a timer past `timers.maximum`, a context
//! holding something of the run's, a `Shared` value past `[limits]
//! shared`. What runs is `corpus/features/timers` and
//! `corpus/features/shared`; a real server's timers and reloads are
//! `skate-serve`'s `timers.rs`.

use skate_semantics::Project;
use skate_vm::Limits;

/// A project whose `skate.toml` adds `config` and whose `src/index.sk8`
/// is `index`.
fn project(config: &str, index: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n{config}",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// `main`'s result, or what stopped it, under the development profile as
/// `skate test` runs, on a thread of its own: a test's timers and clock
/// are its thread's.
fn run(config: &str, index: &str) -> Result<String, String> {
    let (config, index) = (config.to_string(), index.to_string());
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let (_dir, project) = project(&config, &index);
            let loaded = skate_program::load(&project).map_err(|e| e.to_string())?;
            let main = loaded.entry_function("main").expect("a `main`");
            let mut run = loaded.run(Limits::default().enable_checks());
            let value = run
                .call(main, Vec::new())
                .map_err(|trap| trap.to_string())?;
            Ok(run.render(&value))
        })
        .unwrap()
        .join()
        .unwrap()
}

const SETS: &str = "import @skate.process [Timers];
import @skate.timestamp [Duration, Timestamp];

constant timers = Timers.create();

type Nothing = { unused: boolean };

constant nothing = (context: Nothing): Result<void, Error> => ok();

constant later = (): Timestamp => Timestamp.now() + Duration.fromHours(1);

constant set = (key: string): void => timers.set(key, later(), Nothing({ unused: false }), nothing);

export constant main = (): string => {
    set('a');
    set('b');
    // Replacing a timer adds none, and cancelling one makes room.
    set('a');
    timers.cancel('b');
    set('c');
    set('d');
    return 'all set';
};
";

/// With `timers.maximum = 2`, two may wait: setting a key again replaces
/// its timer and a cancelled one leaves room, so the fourth key set is
/// the one over, and the panic names the setting where it's written
/// (decisions: *WebSockets and pub/sub*, 27).
#[test]
fn one_timer_over_the_maximum_panics_naming_the_setting() {
    let stopped = run("[profiles.development.timers]\nmaximum = 2\n", SETS).unwrap_err();
    assert_eq!(
        stopped,
        "the timer `d` can't be set: as many timers as `timers.maximum` allows (2) are already waiting. Set fewer, such as one timer that goes through a table rather than one per row, or raise it under `[profiles.development.timers]` in `skate.toml`\n    at set (src/index.sk8:12:46)\n    at main (src/index.sk8:21:5)"
    );
    // One more room, and the same timers all wait.
    assert_eq!(
        run("[profiles.development.timers]\nmaximum = 3\n", SETS),
        Ok("'all set'".to_string())
    );
}

const HOLDING: &str = "import @skate.lock [Lock];
import @skate.process [Timers];
import @skate.timestamp [Duration, Timestamp];

constant timers = Timers.create();

type Job = { id: integer, guards: Lock[] };

constant work = (job: Job): Result<void, Error> => ok();

export constant main = (): string => {
    constant lock = Lock.acquire('jobs/1', Duration.fromSeconds(1)) ?? panic('free');
    timers.set('job', Timestamp.now(), Job({ id: 1, guards: [lock] }), work);
    return 'set';
};
";

/// A `Lock` the run holds is given back as the run ends, before any
/// timer it set can run, so a context holding one is a panic naming
/// where in the context it is, with what to do instead.
#[test]
fn a_context_holding_a_held_lock_panics_naming_the_field() {
    assert_eq!(
        run("", HOLDING).unwrap_err(),
        "the timer `job` can't be given `context.guards[0]`, a `Lock` this run holds: take the lock in the timer's function instead, since this run gives it back as it ends, before the timer runs\n    at main (src/index.sk8:13:12)"
    );
}

const SHARES: &str = "import @skate.process [Shared];

constant first = Shared.create('');
constant second = Shared.create('');

constant big = (): string => ''.padEnd(600000, 'x');

export constant main = (): string => {
    first.set(big());
    // Its own value replaced: the old one isn't counted beside the new.
    first.set(big());
    second.set(big());
    return 'set';
};
";

/// Every `Shared` value counts under `[limits] shared` beside the
/// constants, as each worker's copy: two of 600KB pass a limit of 1MB one
/// at a time but not together, and setting one again counts it once. The
/// panic names the setting and the profile it's written under.
#[test]
fn a_shared_value_over_the_shared_limit_panics_naming_the_setting() {
    let stopped = run("[profiles.development.limits]\nshared = '1MB'\n", SHARES).unwrap_err();
    // The total holds the standard library's constants too, whose size
    // isn't this test's to pin; the line is: the second `Shared`'s set,
    // not the first's again.
    let (said, total) = stopped
        .split_once(" across 1 worker")
        .and_then(|(start, rest)| {
            let total = start
                .strip_prefix("this `set` would make what the program keeps between runs take ")?;
            Some((rest, total))
        })
        .unwrap_or_else(|| panic!("{stopped}"));
    assert!(total.ends_with("MB"), "{stopped}");
    assert_eq!(
        said,
        ", more than `[limits] shared` allows (1MB): the new value takes 586KB in each worker's copy. Keep less in it, or raise `shared` under `[profiles.development.limits]` in `skate.toml`\n    at main (src/index.sk8:12:12)"
    );
    assert_eq!(
        run("[profiles.development.limits]\nshared = '2MB'\n", SHARES),
        Ok("'set'".to_string())
    );
}

/// A server's check of `[limits] shared` before it serves counts what a
/// `Shared` value holds as part of the constant that holds it.
#[test]
fn a_shared_value_counts_with_the_constant_holding_it() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let (_dir, project) = project(
                "",
                "import @skate.process [Shared];

constant flags = Shared.create(''.padEnd(300000, 'x'));
constant small = Shared.create('x');

export constant main = (): string => flags.get();
",
            );
            let loaded = skate_program::load(&project).unwrap();
            let memory = loaded.shared_memory(4);
            let flags = memory
                .constants
                .iter()
                .find(|c| c.name == "flags")
                .expect("`flags` counted");
            assert!((300_000..301_000).contains(&flags.copy), "{memory:?}");
            let small = memory.constants.iter().find(|c| c.name == "small").unwrap();
            assert!(small.copy < 1_000, "{memory:?}");
            assert!(memory.per_worker >= 300_000, "{memory:?}");
        })
        .unwrap()
        .join()
        .unwrap();
}
