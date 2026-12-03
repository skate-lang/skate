//! VM benchmarks: small Skate programs (in `benches/programs/`), each
//! loaded once and its `main` run per iteration. `make bench-vm` runs
//! them; results go in the private benchmark notes with the commit,
//! machine and date.

use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::Limits;

/// Limits as a server would set them, so their checks are measured.
const LIMITS: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(std::time::Duration::from_secs(60)),
    memory: Some(128 * 1024 * 1024),
    checked: false,
};

fn main() {
    divan::main();
}

fn load(name: &str, moves: bool) -> Loaded {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("benches/programs")
        .join(name);
    let project = Project::load_case(&config).expect("a project");
    let options = skate_compile::Options { moves };
    // Loading checks every native a program lists is there, whether or
    // not it's called; the benchmarks call none, so this costs nothing.
    skate_program::load_with_options(
        &project,
        skate_std::natives(),
        Limits::default(),
        &Default::default(),
        &options,
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("{error}"))
}

fn run(bencher: divan::Bencher, name: &str, moves: bool) {
    let loaded = load(name, moves);
    let main = loaded.entry_function("main").expect("a main");
    bencher.bench_local(|| {
        let mut run = loaded.run(LIMITS);
        run.call(main, Vec::new()).expect("runs")
    });
}

#[divan::bench]
fn loop_sum(bencher: divan::Bencher) {
    run(bencher, "loop_sum", true);
}

#[divan::bench]
fn fib_25(bencher: divan::Bencher) {
    run(bencher, "fib", true);
}

#[divan::bench]
fn field_sum(bencher: divan::Bencher) {
    run(bencher, "field_sum", true);
}

#[divan::bench(args = [true, false])]
fn array_writes(bencher: divan::Bencher, moves: bool) {
    run(bencher, "array_writes", moves);
}

#[divan::bench]
fn decimal_prices(bencher: divan::Bencher) {
    run(bencher, "decimal_prices", true);
}

#[divan::bench]
fn map_lookup(bencher: divan::Bencher) {
    run(bencher, "map_lookup", true);
}

/// One request through a route table, by the program's `entry`
/// (`hit10`, `miss1000`), checked first to answer `status`.
fn route(bencher: divan::Bencher, entry: &str, status: i64) {
    let loaded = load("routing", true);
    let function = loaded.entry_function(entry).expect("an entry");
    let answered = loaded.run(LIMITS).call(function, Vec::new());
    assert!(
        matches!(answered, Ok(skate_vm::Value::Int(found)) if found == status),
        "{entry} answered {answered:?}, not {status}"
    );
    bencher.bench_local(|| {
        let mut run = loaded.run(LIMITS);
        run.call(function, Vec::new()).expect("runs")
    });
}

/// A hit on the last route added, with a typed `:id`, in a table of
/// `routes` routes.
#[divan::bench(args = [10, 100, 1000])]
fn route_hit(bencher: divan::Bencher, routes: usize) {
    route(bencher, &format!("hit{routes}"), 200);
}

/// A path no route in the table has.
#[divan::bench(args = [10, 100, 1000])]
fn route_miss(bencher: divan::Bencher, routes: usize) {
    route(bencher, &format!("miss{routes}"), 404);
}

/// A request through the table of 1,000 routes and a few more, the
/// request and response built once, outside the timed call, so only
/// the routing is timed: `kind` is the program's entry (`hitTyped`,
/// `missAnswered`), answering `status`. `userTyped` is a router of an
/// app's own over `RouteIndex`, with the routes `routesTyped` has.
#[divan::bench(args = [
    ("hitStatic", 200),
    ("hitTyped", 200),
    ("hitThree", 200),
    ("hitRest", 200),
    ("hitConstrained", 200),
    ("hitLong", 200),
    ("fallThrough", 200),
    ("notAllowed", 405),
    ("missBare", 404),
    ("missAnswered", 404),
    ("postChecked", 200),
    ("stepsNone", 200),
    ("stepsOne", 200),
    ("stepsThree", 200),
    ("hitGrouped", 200),
    ("routesTyped", 200),
    ("userTyped", 200),
])]
fn dispatch(bencher: divan::Bencher, (entry, status): (&str, i64)) {
    route(bencher, entry, status);
}

/// A table's first dispatch on a new thread, which builds its index
/// there, at 50 and 500 routes: each iteration runs on a thread of its
/// own, so the thread's start is timed too.
#[divan::bench(args = [50, 500], sample_count = 20, sample_size = 1)]
fn first_dispatch(bencher: divan::Bencher, routes: usize) {
    let loaded = load("routing", true);
    let function = loaded
        .entry_function(&format!("first{routes}"))
        .expect("an entry");
    bencher.bench_local(|| {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    let answered = loaded.run(LIMITS).call(function, Vec::new());
                    assert!(matches!(answered, Ok(skate_vm::Value::Int(200))));
                })
                .expect("a thread")
                .join()
                .expect("the dispatch ran");
        });
    });
}

/// `finish` on a table of 500 or 1,000 routes of mixed kinds, and on
/// 1,000 routes serving embedded files (`files`).
#[divan::bench(args = ["finish500", "finish1000", "finishFiles"], sample_count = 10, sample_size = 1)]
fn finish(bencher: divan::Bencher, entry: &str) {
    let loaded = load("routing", true);
    let function = loaded.entry_function(entry).expect("an entry");
    bencher.bench_local(|| {
        let mut run = loaded.run(LIMITS);
        run.call(function, Vec::new()).expect("runs")
    });
}
