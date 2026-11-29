//! Handles configured inside a run rather than at the top level: what
//! the process keeps for them (a SQLite file's path, a `Redis`'s or an
//! `HttpClient`'s settings) goes when the run ends, so a server that
//! configures a handle in every request doesn't grow, while a pooled
//! connection still serves the next request and the top level's
//! handles keep theirs. What's pooled for a Redis or Postgres server
//! needs one running, so those cases are in `skate-test`'s `redis.rs`
//! and `postgres.rs`; a retired version's top-level handles are
//! `skate-serve`'s `reload.rs`.

use skate_semantics::Project;
use skate_vm::{Limits, Value};

const SOURCE: &str = r#"import @skate.http [HttpClient];
import @skate.redis [Redis];
import @skate.sql [sql, Database];

constant keptDatabase = Database.configure('sqlite:kept.sqlite') ?? panic('kept database');
constant keptCache = Redis.configure('redis://kept.internal/3') ?? panic('kept cache');
constant keptClient = HttpClient.configure('https://kept.example.com') ?? panic('kept client');

type Made = { database: Database, cache: Redis, client: HttpClient, answer: integer };

// What a handler configuring its own handles does: each request gets
// new ones, with the same settings as the last request's.
export constant request = (): Made => {
    constant database = Database.configure('sqlite:data.sqlite') ?? panic('database');
    constant cache = Redis.configure('redis://cache.internal/2') ?? panic('cache');
    constant client = HttpClient.configure('https://api.example.com') ?? panic('client');
    constant answer = database.fetchOne(integer, sql`SELECT 7`) ?? panic('query');
    return { database: database, cache: cache, client: client, answer: answer };
};

export constant topLevel = (): integer =>
    keptDatabase.fetchOne(integer, sql`SELECT 8`) ?? panic('kept query');

type Kept = { database: Database, cache: Redis, client: HttpClient };

export constant kept = (): Kept =>
    ({ database: keptDatabase, cache: keptCache, client: keptClient });
"#;

const CONFIG: &str = "
[network]
destinations = ['redis://cache.internal', 'redis://kept.internal', 'https://api.example.com', 'https://kept.example.com']

[files]
write = ['data.sqlite', 'kept.sqlite']
";

const LIMITS: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(std::time::Duration::from_secs(30)),
    memory: None,
    checked: true,
};

/// The settings of the handles in a record, by their kind.
fn settings(value: &Value) -> Vec<(String, String)> {
    let Value::Record(record) = value else {
        panic!("a record: {value:?}");
    };
    let mut found: Vec<(String, String)> = record
        .fields
        .iter()
        .filter_map(|field| match field {
            Value::Resource(resource) => Some((resource.kind.clone(), resource.settings.clone())),
            _ => None,
        })
        .collect();
    found.sort();
    found
}

/// The integer field of a record.
fn answer(value: &Value) -> i64 {
    let Value::Record(record) = value else {
        panic!("a record: {value:?}");
    };
    record
        .fields
        .iter()
        .find_map(|field| match field {
            Value::Int(n) => Some(*n),
            _ => None,
        })
        .expect("an answer")
}

/// A hundred requests that each configure a database, a Redis server
/// and a client leave nothing behind for them but one pooled
/// connection to the database's file, which each request after the
/// first takes from the pool. While a run is going, its handles are
/// kept: the count drops when it ends, and not before. The top level's
/// handles are kept throughout, and still work.
#[test]
fn handles_a_run_configures_are_forgotten_when_it_ends() {
    let project = tempfile::tempdir().expect("a directory");
    std::fs::write(
        project.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n{CONFIG}",
            skate_config::read_current_minor()
        ),
    )
    .expect("skate.toml");
    std::fs::create_dir(project.path().join("src")).expect("src");
    std::fs::write(project.path().join("src/index.sk8"), SOURCE).expect("index.sk8");
    let config = project.path().join("skate.toml");
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let project = Project::from_config(&config).expect("a project");
            skate_std::set_destinations(
                skate_program::development_destinations(&project).expect("destinations"),
                true,
            );
            skate_std::set_files(
                skate_program::development_files(&project).expect("files"),
                true,
            );
            let loaded = skate_program::load_with(
                &project,
                skate_std::natives(),
                LIMITS,
                &Default::default(),
                skate_program::Tests::LeaveOut,
            )
            .unwrap_or_else(|error| panic!("the program loads: {error}"));
            let request = loaded.entry_function("request").expect("request");
            let top_level = loaded.entry_function("topLevel").expect("topLevel");
            let kept = loaded.entry_function("kept").expect("kept");

            let made = {
                let mut run = loaded.run(LIMITS);
                let made = run.call(request, Vec::new()).expect("a request");
                assert_eq!(answer(&made), 7);
                let made = settings(&made);
                for (kind, settings) in &made {
                    assert_eq!(
                        skate_std::kept(settings).handles,
                        1,
                        "the run's {kind} is kept while it runs"
                    );
                }
                made
            };
            assert_eq!(made.len(), 3);
            for _ in 1..100 {
                let made = loaded
                    .run(LIMITS)
                    .call(request, Vec::new())
                    .expect("a request");
                assert_eq!(answer(&made), 7);
            }
            for (kind, settings) in &made {
                let idle = usize::from(kind == "Database");
                assert_eq!(
                    skate_std::kept(settings),
                    skate_std::Kept { handles: 0, idle },
                    "{kind} {settings} after a hundred requests"
                );
            }

            let mut run = loaded.run(LIMITS);
            let top = settings(&run.call(kept, Vec::new()).expect("kept"));
            assert_eq!(
                run.call(top_level, Vec::new()).expect("topLevel").as_int(),
                8
            );
            drop(run);
            assert_eq!(top.len(), 3);
            for (kind, settings) in &top {
                let idle = usize::from(kind == "Database");
                assert_eq!(
                    skate_std::kept(settings),
                    skate_std::Kept { handles: 1, idle },
                    "the top level's {kind} {settings}"
                );
            }
        })
        .expect("a thread")
        .join()
        .expect("the test passed");
}
