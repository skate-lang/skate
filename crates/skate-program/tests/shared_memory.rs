//! `[limits] shared`: what a server's workers keep between requests, the
//! top-level constants, is worked out from the frozen constants once at
//! load, before serving. Each worker keeps its own copy of a constant,
//! so copies count once per worker; the `bytes` they hold are one buffer
//! for every worker, so they count once. (`tools/request-lifecycle`,
//! "Workers". The server refusing to start, and its startup line, are
//! `skate-serve`'s `tests/cli.rs`; the setting itself, `skate-config`'s
//! tests.)

use skate_config::Workers;
use skate_program::Loaded;
use skate_program::shared::SharedMemory;
use skate_semantics::Project;
use skate_vm::{Limits, heap};

/// The text constant's length: about a MiB in each worker's copy.
const TEXT: usize = 1_000_000;

/// The embedded file's length: 4 MiB, kept once.
const FILE: usize = 4 << 20;

const PROGRAM: &str = "import @skate.embed [embedFile];

constant table = ''.padEnd(1_000_000);

constant logo = embedFile('assets/logo.bin');

// Reads every constant.
export constant touch = (): integer => table.length + logo.contents.length;
";

fn load() -> (tempfile::TempDir, Loaded) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), PROGRAM).unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/logo.bin"), vec![9u8; FILE]).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    (dir, loaded)
}

/// Copies count once per worker and the file's bytes once: the text's
/// copy is its length and a little, and the shared bytes are the file
/// and the 32 bytes of its SHA-256, which the embedded file carries.
#[test]
fn copies_count_per_worker_and_bytes_once() {
    let (_dir, loaded) = load();
    let one = loaded.shared_memory(1);
    let four = loaded.shared_memory(4);
    assert!(
        (TEXT as u64..TEXT as u64 + 4096).contains(&one.per_worker),
        "{one:?}"
    );
    assert_eq!(one.bytes, FILE as u64 + 32);
    assert_eq!(four.per_worker, one.per_worker);
    assert_eq!(four.bytes, one.bytes);
    assert_eq!(four.total(), 4 * one.per_worker + one.bytes);
    // The largest first: four copies of the text are 4 MB beside the
    // file's 4 MiB, so the file leads; with one worker it does too.
    let names: Vec<&str> = four.constants.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["logo", "table"]);
    assert_eq!(four.constants[0].file, "src/index.sk8");
}

/// A worker's copies are what the memory count keeps for them: a thread
/// that has read every constant keeps exactly the per-worker figure.
#[test]
fn the_figure_is_what_a_worker_keeps() {
    let (_dir, loaded) = load();
    let expected = loaded.shared_memory(1).per_worker as usize;
    let kept = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let touch = loaded.entry_function("touch").unwrap();
                let mut run = loaded.run(Limits::default().enable_checks());
                run.call(touch, Vec::new()).unwrap();
                drop(run);
                heap::kept()
            })
            .join()
            .unwrap()
    });
    assert_eq!(kept, expected);
}

/// A limit between the right total and the nearest wrong ones. With 4
/// workers the constants take about 8 MB: 4 copies of the 1 MB text and
/// the 4 MiB file once. Counting the file per worker would make it 20
/// MB, and not multiplying the copies by the workers 5 MB.
#[test]
fn the_limit_tells_copies_per_worker_from_bytes_once() {
    let (_dir, loaded) = load();
    let shared = loaded.shared_memory(4);
    // Passes only if the file counts once, not per worker.
    assert_eq!(
        shared.refusal(9 << 20, "production", Workers::Fixed(4)),
        None
    );
    // Refused only if the copies count per worker.
    assert!(
        shared
            .refusal(7 << 20, "production", Workers::Fixed(4))
            .is_some()
    );
    // Just under and just over.
    let total = shared.total();
    assert_eq!(shared.refusal(total, "production", Workers::Fixed(4)), None);
    assert!(
        shared
            .refusal(total - 1, "production", Workers::Fixed(4))
            .is_some()
    );
}

/// The server's check reads the profile: its `[limits] shared`, and its
/// most workers, not its fewest.
#[test]
fn the_check_uses_the_profile_s_limit_and_most_workers() {
    let (_dir, loaded) = load();
    let check = |settings: &str| {
        let text = format!(
            "[project]\nskate = '{}'\n\n{settings}",
            skate_config::read_current_minor()
        );
        let read = skate_config::read_text(&text);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        let profile = read.config.profile("production").unwrap().clone();
        loaded.check_shared(&profile).map_err(|d| d.code)
    };
    let range = "[profiles.production.server]\nworkers = { minimum = 1, maximum = 4 }\n\n";
    let shared = check(&format!(
        "{range}[profiles.production.limits]\nshared = '9MB'\n"
    ))
    .unwrap();
    assert_eq!(shared.workers, 4);
    assert_eq!(
        check(&format!(
            "{range}[profiles.production.limits]\nshared = '7MB'\n"
        )),
        Err("E0720".to_string())
    );
    // One worker's copy and the file fit the default 256MB.
    assert!(check("").is_ok());
}

#[test]
fn the_refusal_names_the_largest_and_leads_with_fixes() {
    let (_dir, loaded) = load();
    let shared = loaded.shared_memory(8);
    let diagnostic = shared
        .refusal(
            6 << 20,
            "production",
            Workers::Range {
                minimum: 1,
                maximum: 8,
            },
        )
        .unwrap();
    let files = skate_diagnostics::Files::new();
    insta::assert_snapshot!(skate_diagnostics::render_human(
        &[diagnostic],
        &files,
        false
    ));
}

/// Fewer workers is offered only when some would fit: here the file
/// alone is over the limit.
#[test]
fn fewer_workers_is_offered_only_when_some_would_fit() {
    let (_dir, loaded) = load();
    let helps = |limit: u64| -> Vec<String> {
        let diagnostic = loaded
            .shared_memory(8)
            .refusal(limit, "qa", Workers::Fixed(8))
            .unwrap();
        diagnostic.help.into_iter().map(|h| h.message).collect()
    };
    let some = helps(6 << 20);
    assert!(
        some.iter()
            .any(|h| h.contains("[profiles.qa.server]\n    workers = 2")),
        "{some:?}"
    );
    let none = helps(4 << 20);
    assert!(!none.iter().any(|h| h.contains("workers")), "{none:?}");
    assert!(
        none[0].contains("[profiles.qa.limits]\n    shared = '12MB'"),
        "{none:?}"
    );
}

#[test]
fn the_startup_line() {
    let shared = SharedMemory {
        per_worker: (31 << 20) / 10,
        workers: 8,
        bytes: (12 << 20) / 10,
        constants: Vec::new(),
    };
    assert_eq!(
        shared.summary(256 << 20),
        "shared memory: 3.1MB per worker × 8 workers + 1.2MB of bytes kept once = 26MB of 256MB"
    );
}
