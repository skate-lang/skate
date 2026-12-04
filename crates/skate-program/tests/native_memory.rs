//! What a native's result costs the process, not only the run's count
//! (decisions: *Hardening the paths client data takes*). The memory
//! limit counts Skate values, so a native that builds its result in
//! Rust first, or sizes it from its input, could take many times the
//! limit before the run was stopped: `padStart(500_000_000)` once took
//! about 520MB under a 128MB limit, and `split` on 8MB of commas about
//! 540MB. Each native now asks for room before it allocates, or checks
//! the limit as it builds, so the process's peak stays near the limit.
//!
//! Every allocation in this test process is counted ([`PeakAlloc`]),
//! so a peak is exact, not sampled. Nextest runs each test in its own
//! process, so one test's peak isn't another's.

use peak_alloc::PeakAlloc;
use skate_semantics::Project;
use skate_vm::{Limits, TrapKind, Value};

#[global_allocator]
static PEAK: PeakAlloc = PeakAlloc;

/// The run's memory limit, as the audit measured with.
const LIMIT: usize = 128 << 20;

const PROGRAM: &str = "import @skate.json [Json];
import @skate.toml [Toml];
import @skate.regex [regex];
import @skate.sql [sql, Database];
import @skate.http [Route];

export constant padStart = (length: integer): string => 'x'.padStart(length);

export constant padEnd = (length: integer): string => 'x'.padEnd(length, 'ab');

export constant split = (text: string): integer => text.split(',').length;

export constant splitCharacters = (text: string): integer => text.split('').length;

export constant replace = (text: string): integer => text.replace(',', '0123456789abcdef').length;

export constant join = (text: string): integer => text.slice(0, 300).split('').join(text).length;

export constant toCodePoints = (text: string): integer => text.toCodePoints().length;

export constant splitByRegex = (text: string): integer => regex`,`.split(text).length;

export constant replaceByRegex = (text: string): integer =>
    regex`,`.replace(text, '0123456789abcdef').length;

// A pattern built from an interpolation, a different one each time round.
export constant buildPatterns = (count: integer): integer => {
    mutable made = 0;
    mutable matched = 0;
    while (made < count) {
        constant n = `{made}`;
        if (regex`a{n}b`.matches(`a{n}b`)) {
            matched += 1;
        }
        made += 1;
    }
    return matched;
};

export constant buildRoutes = (count: integer): integer => {
    mutable made = 0;
    mutable matched = 0;
    while (made < count) {
        constant route = Route.create(`/a{made}/:id`, type { id: integer });
        if (route.fill({ id: made }) == `/a{made}/{made}`) {
            matched += 1;
        }
        made += 1;
    }
    return matched;
};

export constant decodeJson =(text: string): integer => {
    constant items = Json.decode(integer[], text) ?? panic('JSON');
    return items.length;
};

export constant decodeToml = (text: string): integer => {
    constant table = Toml.decode(type { a: integer[] }, text) ?? panic('TOML');
    return table.a.length;
};

export constant fetchRows = (rows: integer): integer => {
    constant db = Database.configure('sqlite::memory:') ?? panic('settings');
    constant all = db.fetchAll(
        type { t: string },
        sql`WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows})
            SELECT printf('%.1000c', 'x') AS t FROM n`,
    ) ?? panic('rows');
    return all.length;
};

// One row whose JSON column is `count` ones: `[1,1,…,1]`.
export constant fetchJson = (count: integer): integer => {
    constant db = Database.configure('sqlite::memory:') ?? panic('settings');
    constant row = db.fetchOne(
        type { j: Json },
        sql`SELECT '[' || replace(printf('%.*c', {count - 1}, 'x'), 'x', '1,') || '1]' AS j`,
    ) ?? panic('row');
    return (row.j.readAs(integer[]) ?? panic('an array')).length;
};
";

fn load() -> (tempfile::TempDir, skate_program::Loaded) {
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
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        Limits::default(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    (dir, loaded)
}

/// Calls `function` with `argument` under [`LIMIT`], on a thread with
/// a worker's stack: what it returned, rendered, or the trap's kind,
/// and the most the process held during the call beyond what it held
/// before (the argument is made before, as a request's body is).
fn measure(function: &str, argument: Argument) -> (Result<String, TrapKind>, usize) {
    let function = function.to_string();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let (_dir, loaded) = load();
            let entry = loaded
                .entry_function(&function)
                .unwrap_or_else(|| panic!("`{function}` is exported"));
            let limits = Limits {
                memory: Some(LIMIT),
                ..Limits::default()
            };
            let mut run = loaded.run(limits);
            let argument = match argument {
                Argument::Int(n) => Value::Int(n),
                Argument::Text(text) => Value::str(text),
            };
            PEAK.reset_peak_usage();
            let before = PEAK.current_usage();
            let outcome = run
                .call(entry, vec![argument])
                .map(|value| run.render(&value))
                .map_err(|trap| trap.kind);
            let peak = PEAK.peak_usage().saturating_sub(before);
            eprintln!("`{function}` peaked at {}KB", peak >> 10);
            (outcome, peak)
        })
        .unwrap()
        .join()
        .unwrap()
}

/// What a function is called with, made on the run's thread.
enum Argument {
    Int(i64),
    Text(String),
}

/// `text` repeated to `bytes` long.
fn repeat(text: &str, bytes: usize) -> Argument {
    Argument::Text(text.repeat(bytes / text.len()))
}

/// What a native may hold beyond the limit: its own scratch space and
/// the step between two checks. Holding the result once more, or the
/// amplification each case once had, is far past it.
const SLACK: usize = 32 << 20;

fn assert_stopped_near_the_limit(function: &str, argument: Argument) {
    let (outcome, peak) = measure(function, argument);
    assert_eq!(outcome, Err(TrapKind::MemoryLimit), "`{function}`");
    assert!(
        peak < LIMIT + SLACK,
        "`{function}` peaked at {}MB under a {}MB limit",
        peak >> 20,
        LIMIT >> 20
    );
}

/// Asked for more than the limit, `padStart` refuses before making it:
/// the process holds next to nothing.
#[test]
fn pad_start_refuses_before_allocating() {
    let (outcome, peak) = measure("padStart", Argument::Int(500_000_000));
    assert_eq!(outcome, Err(TrapKind::MemoryLimit));
    assert!(peak < 1 << 20, "peaked at {}KB", peak >> 10);
}

/// 100GB would be one allocation the system refuses, which aborts the
/// process: the request is refused instead.
#[test]
fn pad_start_far_past_memory_is_a_trap_not_an_abort() {
    let (outcome, peak) = measure("padStart", Argument::Int(100_000_000_000));
    assert_eq!(outcome, Err(TrapKind::MemoryLimit));
    assert!(peak < 1 << 20, "peaked at {}KB", peak >> 10);
}

/// The nearest wrong answer to a refusal is padding that fits: a
/// length the limit holds is still made.
#[test]
fn pad_end_within_the_limit_is_made() {
    let (outcome, _) = measure("padEnd", Argument::Int(1_000_000));
    assert_eq!(outcome.map(|text| text.len()), Ok(1_000_002));
    let (outcome, peak) = measure("padEnd", Argument::Int(500_000_000));
    assert_eq!(outcome, Err(TrapKind::MemoryLimit));
    assert!(peak < 1 << 20, "peaked at {}KB", peak >> 10);
}

#[test]
fn split_on_many_separators_stops_near_the_limit() {
    assert_stopped_near_the_limit("split", repeat(",", 8 << 20));
}

/// Counting the parts first refuses only what doesn't fit: 100,000
/// commas make 100,001 parts.
#[test]
fn split_within_the_limit_is_made() {
    let (outcome, _) = measure("split", repeat(",", 100_000));
    assert_eq!(outcome, Ok("100001".to_string()));
    let (outcome, _) = measure("splitByRegex", repeat(",", 100_000));
    assert_eq!(outcome, Ok("100001".to_string()));
}

#[test]
fn split_into_characters_stops_near_the_limit() {
    assert_stopped_near_the_limit("splitCharacters", repeat("x", 8 << 20));
}

#[test]
fn replace_that_grows_the_text_stops_near_the_limit() {
    assert_stopped_near_the_limit("replace", repeat(",", 16 << 20));
}

/// 100,000 commas, each made 16 characters.
#[test]
fn replace_within_the_limit_is_made() {
    let (outcome, _) = measure("replace", repeat(",", 100_000));
    assert_eq!(outcome, Ok("1600000".to_string()));
    let (outcome, _) = measure("replaceByRegex", repeat(",", 100_000));
    assert_eq!(outcome, Ok("1600000".to_string()));
}

#[test]
fn join_that_grows_the_text_stops_near_the_limit() {
    assert_stopped_near_the_limit("join", repeat("x", 1 << 20));
}

#[test]
fn to_code_points_stops_near_the_limit() {
    assert_stopped_near_the_limit("toCodePoints", repeat("x", 16 << 20));
}

#[test]
fn regex_split_stops_near_the_limit() {
    assert_stopped_near_the_limit("splitByRegex", repeat(",", 8 << 20));
}

#[test]
fn regex_replace_stops_near_the_limit() {
    assert_stopped_near_the_limit("replaceByRegex", repeat(",", 16 << 20));
}

/// `count` numbers, as JSON or as TOML's `a = [...]`.
fn write_numbers(count: usize, toml: bool) -> Argument {
    let mut text = String::from(if toml { "a = [" } else { "[" });
    text.push_str(&"1,".repeat(count - 1));
    text.push_str(if toml { "1]\n" } else { "1]" });
    Argument::Text(text)
}

/// 8MB of `1,`: about 4 million numbers, each a node of the tree the
/// text is parsed into.
#[test]
fn json_decode_stops_near_the_limit() {
    assert_stopped_near_the_limit("decodeJson", write_numbers(4 << 20, false));
}

#[test]
fn json_decode_within_the_limit_is_read() {
    let (outcome, _) = measure("decodeJson", write_numbers(100_000, false));
    assert_eq!(outcome, Ok("100000".to_string()));
}

/// The same numbers as TOML: the `toml` crate's own tree is outside
/// the count, so the decode asks for room for it before parsing.
#[test]
fn toml_decode_stops_near_the_limit() {
    assert_stopped_near_the_limit("decodeToml", write_numbers(4 << 20, true));
}

#[test]
fn toml_decode_within_the_limit_is_read() {
    let (outcome, _) = measure("decodeToml", write_numbers(100_000, true));
    assert_eq!(outcome, Ok("100000".to_string()));
}

/// A thread keeps the patterns it compiles for reuse, outside any run's
/// count: 20,000 distinct ones, built from an interpolation, once held about
/// 690MB, kept after the run. Only the most recently used stay, so the
/// process holds a few megabytes however many there are; and each one
/// still matches.
#[test]
fn many_distinct_patterns_keep_memory_bounded() {
    let (outcome, peak) = measure("buildPatterns", Argument::Int(20_000));
    assert_eq!(outcome, Ok("20000".to_string()));
    assert!(peak < 32 << 20, "peaked at {}MB", peak >> 20);
}

/// The same for routes built at run time.
#[test]
fn many_distinct_routes_keep_memory_bounded() {
    let (outcome, peak) = measure("buildRoutes", Argument::Int(20_000));
    assert_eq!(outcome, Ok("20000".to_string()));
    assert!(peak < 32 << 20, "peaked at {}MB", peak >> 20);
}

/// 200,000 rows of 1,000 bytes: about 200MB of text, read a row at a
/// time and stopped as the rows fill the limit.
#[test]
fn sqlite_rows_stop_near_the_limit() {
    assert_stopped_near_the_limit("fetchRows", Argument::Int(200_000));
}

/// A JSON column of 8MB, about 4 million numbers: its text fits the
/// limit, its tree is many times it, and it's parsed checking the limit
/// as it grows, as a request's body is, so it stops near the limit
/// rather than once parsed whole.
#[test]
fn a_json_column_stops_near_the_limit() {
    assert_stopped_near_the_limit("fetchJson", Argument::Int(4 << 20));
}

/// A JSON column that fits is read whole: 100,000 numbers.
#[test]
fn a_json_column_within_the_limit_is_read() {
    let (outcome, _) = measure("fetchJson", Argument::Int(100_000));
    assert_eq!(outcome, Ok("100000".to_string()));
}

/// Rows that fit are all read: 1,000 rows of 1,000 bytes.
#[test]
fn sqlite_rows_within_the_limit_are_read() {
    let (outcome, _) = measure("fetchRows", Argument::Int(1_000));
    assert_eq!(outcome, Ok("1000".to_string()));
}
