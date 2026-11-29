//! `FileWriter.open`'s modes when many runs race for one file, each run
//! on a thread of its own as a server's requests are:
//!
//! - `'create'`: exactly one run makes the file, every other is told it
//!   already exists, and the file holds the winner's bytes;
//! - `'replace'`: readers racing the writers see a whole version every
//!   time, never a part, and the file ends as exactly one writer's;
//! - `'append'`: every line is in the file once, and whole;
//! - a `'replace'` whose run panics leaves the old file, and no
//!   temporary file beside it.
//!
//! Each was seen to fail against the nearest wrong writer: `'replace'`
//! emptying the target and writing into it (a reader catches a part,
//! and a panic leaves a part), `'create'` without `O_EXCL` (every run
//! wins), and `'append'` handing a write over in two pieces (lines cut).
//! A writer holding back 8 KiB doesn't cut lines shorter than that, so
//! the case shows `'append'` holds nothing back instead.
//!
//! The suite runs a few rounds. As a stress loop, run more:
//! `SKATE_FILE_RACE_ROUNDS=200 cargo test -p skate-program --test
//! file_races -- --nocapture`, which prints the counts. What a case can
//! show by its result is `corpus/features/files`.

use std::path::{Path, PathBuf};
use std::sync::Barrier;

use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::{Limits, Value};

const SOURCE: &str = r#"import @skate.io [FileError, FileReader, FileWriter];

// Makes `shared/created.txt` holding `content`: `'won'`, or what
// opening it said.
export constant create = (content: string): string => {
    constant file = match (FileWriter.open('shared/created.txt', 'create')) {
        opened: FileWriter => opened,
        error: FileError => {
            return error.message;
        },
    };
    defer file.close();
    file.write(bytes(content)) ?? panic('written');
    return 'won';
};

// Puts `content` in `shared/replaced.txt` in place of what it held.
export constant replace = (content: string): void => {
    constant file = FileWriter.open('shared/replaced.txt', 'replace') ?? panic('opened');
    defer file.close();
    file.write(bytes(content)) ?? panic('written');
};

// Starts replacing `shared/replaced.txt`, writes all of `content`, and
// panics before closing it.
export constant replaceAndPanic = (content: string): void => {
    constant file = FileWriter.open('shared/replaced.txt', 'replace') ?? panic('opened');
    file.write(bytes(content)) ?? panic('written');
    file.flush() ?? panic('flushed');
    panic('stopped halfway');
};

// What `shared/replaced.txt` holds.
export constant read = (): string => {
    constant file = FileReader.open('shared/replaced.txt') ?? panic('opened');
    defer file.close();
    return string(file.readAll() ?? panic('read')) ?? panic('UTF-8');
};

// Adds each of `lines` to `shared/appended.txt`, a `writeLine` each.
export constant append = (lines: string[]): void => {
    constant file = FileWriter.open('shared/appended.txt', 'append') ?? panic('opened');
    defer file.close();
    for (constant line in lines) {
        file.writeLine(line) ?? panic('written');
    }
};
"#;

const LIMITS: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(std::time::Duration::from_secs(60)),
    memory: None,
    checked: true,
};

/// How many runs race in each round.
const RUNS: usize = 16;

fn rounds() -> usize {
    std::env::var("SKATE_FILE_RACE_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3)
}

/// A project granting `shared/` for writing, with that folder made.
fn project() -> (tempfile::TempDir, PathBuf) {
    let project = tempfile::tempdir().expect("a directory");
    std::fs::write(
        project.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[files]\nwrite = ['shared/']\n",
            skate_config::read_current_minor()
        ),
    )
    .expect("skate.toml");
    std::fs::create_dir(project.path().join("src")).expect("src");
    std::fs::create_dir(project.path().join("shared")).expect("shared");
    std::fs::write(project.path().join("src/index.sk8"), SOURCE).expect("index.sk8");
    let shared = project.path().join("shared");
    (project, shared)
}

fn load(root: &Path) -> (Project, Loaded) {
    let project = Project::from_config(&root.join("skate.toml")).expect("a project");
    allow(&project);
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        LIMITS,
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("the program loads: {error}"));
    (project, loaded)
}

/// `[files]`, for the thread this is called on.
fn allow(project: &Project) {
    skate_std::set_files(
        skate_program::development_files(project).expect("files"),
        true,
    );
}

/// Runs `f` on a thread with a stack as big as a server's.
fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .expect("a thread")
        .join()
        .expect("the races finished");
}

/// `RUNS` threads, started together, each calling `f` with its number
/// in a run of its own, under the grants; what each returned.
fn race<T: Send>(
    project: &Project,
    loaded: &Loaded,
    f: impl Fn(usize, &mut skate_program::Run<'_>) -> T + Sync,
) -> Vec<T> {
    let barrier = Barrier::new(RUNS);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..RUNS)
            .map(|n| {
                let (barrier, f) = (&barrier, &f);
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        allow(project);
                        let mut run = loaded.run(LIMITS);
                        barrier.wait();
                        f(n, &mut run)
                    })
                    .expect("a thread")
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().expect("a racing run"))
            .collect()
    })
}

/// Text of `len` bytes that says whose it is all the way through: the
/// letter for `n`, repeated. Long enough that a writer holding back
/// 8 KiB writes it in many pieces, so a reader could catch it partway.
fn content(n: usize, len: usize) -> String {
    let letter = char::from(b'a' + u8::try_from(n % 26).expect("small"));
    std::iter::repeat_n(letter, len).collect()
}

/// The names in `folder` besides `keep`: a temporary file left behind.
fn others(folder: &Path, keep: &[&str]) -> Vec<String> {
    std::fs::read_dir(folder)
        .expect("the folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| !keep.contains(&name.as_str()))
        .collect()
}

#[test]
fn of_racing_creates_exactly_one_wins() {
    on_big_stack(|| {
        let (dir, shared) = project();
        let (project, loaded) = load(dir.path());
        let create = loaded.entry_function("create").expect("create");
        let refused = "couldn't open `shared/created.txt`: it already exists: choose another name, or open it with `'replace'` to write over it";
        for round in 0..rounds() {
            let _ = std::fs::remove_file(shared.join("created.txt"));
            let said = race(&project, &loaded, |n, run| {
                let value = run
                    .call(create, vec![Value::str(content(n, 64 * 1024))])
                    .expect("create runs");
                value.as_str().to_string()
            });
            let winners: Vec<usize> = (0..RUNS).filter(|&n| said[n] == "won").collect();
            assert_eq!(winners.len(), 1, "round {round}: one winner, {said:?}");
            for (n, said) in said.iter().enumerate() {
                if n != winners[0] {
                    assert_eq!(said, refused, "round {round}, run {n}");
                }
            }
            assert_eq!(
                std::fs::read_to_string(shared.join("created.txt")).expect("made"),
                content(winners[0], 64 * 1024),
                "round {round}: the winner's bytes"
            );
            assert_eq!(others(&shared, &["created.txt"]), Vec::<String>::new());
        }
        println!(
            "create: {} rounds of {RUNS} runs, 1 winner and {} refused each",
            rounds(),
            RUNS - 1
        );
    });
}

#[test]
fn racing_replaces_are_seen_whole() {
    on_big_stack(|| {
        let (dir, shared) = project();
        let (project, loaded) = load(dir.path());
        let replace = loaded.entry_function("replace").expect("replace");
        let read = loaded.entry_function("read").expect("read");
        const LEN: usize = 256 * 1024;
        let writers = RUNS / 2;
        let mut reads = 0;
        for round in 0..rounds() {
            // The version every reader may see before any writer is done.
            std::fs::write(shared.join("replaced.txt"), content(25, LEN)).expect("the first");
            let done = std::sync::atomic::AtomicUsize::new(0);
            // Half the runs write a version each; the other half read
            // until every writer is done, and check each read is whole.
            let seen = race(&project, &loaded, |n, run| {
                if n < writers {
                    run.call(replace, vec![Value::str(content(n, LEN))])
                        .expect("replace runs");
                    done.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return 0;
                }
                let mut seen = 0;
                loop {
                    let finished = done.load(std::sync::atomic::Ordering::SeqCst) == writers;
                    let text = run.call(read, Vec::new()).expect("read runs");
                    let text = text.as_str();
                    let first = text.chars().next().expect("never empty");
                    assert!(
                        text.len() == LEN && text.chars().all(|c| c == first),
                        "round {round}: a read saw part of a version: {} bytes, starting {:?}",
                        text.len(),
                        &text[..text.len().min(16)]
                    );
                    seen += 1;
                    if finished {
                        return seen;
                    }
                }
            });
            reads += seen.iter().sum::<usize>();
            let last = std::fs::read_to_string(shared.join("replaced.txt")).expect("there");
            assert!(
                (0..writers).any(|n| last == content(n, LEN)),
                "round {round}: the file is one writer's"
            );
            assert_eq!(others(&shared, &["replaced.txt"]), Vec::<String>::new());
        }
        println!(
            "replace: {} rounds of {writers} writers and {} readers, {reads} reads, every one whole",
            rounds(),
            RUNS - writers
        );
    });
}

#[test]
fn racing_appends_keep_every_line_whole() {
    on_big_stack(|| {
        let (dir, shared) = project();
        let (project, loaded) = load(dir.path());
        let append = loaded.entry_function("append").expect("append");
        const LINES: usize = 40;
        for round in 0..rounds() {
            let _ = std::fs::remove_file(shared.join("appended.txt"));
            // Each line names its run and number, then pads to 1,000
            // bytes, so a writer holding back 8 KiB would cut lines.
            let line = |n: usize, i: usize| format!("{n:02}-{i:03}-{}", content(n, 993));
            race(&project, &loaded, |n, run| {
                let lines = (0..LINES).map(|i| Value::str(line(n, i))).collect();
                run.call(append, vec![Value::array(lines)])
                    .expect("append runs");
            });
            let all = std::fs::read_to_string(shared.join("appended.txt")).expect("there");
            let mut found: Vec<&str> = all.lines().collect();
            assert!(all.ends_with('\n'), "round {round}: the last line ends");
            assert_eq!(found.len(), RUNS * LINES, "round {round}: every line, once");
            found.sort_unstable();
            let mut expected: Vec<String> = (0..RUNS)
                .flat_map(|n| (0..LINES).map(move |i| (n, i)))
                .map(|(n, i)| line(n, i))
                .collect();
            expected.sort_unstable();
            assert!(
                found.iter().zip(&expected).all(|(a, b)| a == b),
                "round {round}: every line whole"
            );
        }
        println!(
            "append: {} rounds of {RUNS} runs, {} lines each, every line once and whole",
            rounds(),
            RUNS * LINES
        );
    });
}

#[test]
fn a_replace_that_panics_leaves_the_old_file() {
    on_big_stack(|| {
        let (dir, shared) = project();
        let (project, loaded) = load(dir.path());
        let replace = loaded
            .entry_function("replaceAndPanic")
            .expect("replaceAndPanic");
        for round in 0..rounds() {
            std::fs::write(shared.join("replaced.txt"), "the old file").expect("the old");
            let traps = race(&project, &loaded, |n, run| {
                run.call(replace, vec![Value::str(content(n, 64 * 1024))])
                    .expect_err("it panics")
                    .message
            });
            assert!(traps.iter().all(|t| t == "stopped halfway"), "{traps:?}");
            assert_eq!(
                std::fs::read_to_string(shared.join("replaced.txt")).expect("there"),
                "the old file",
                "round {round}"
            );
            assert_eq!(
                others(&shared, &["replaced.txt"]),
                Vec::<String>::new(),
                "round {round}: no temporary file"
            );
        }
        println!(
            "replace and panic: {} rounds of {RUNS} runs, the old file kept and nothing left beside it",
            rounds()
        );
    });
}
