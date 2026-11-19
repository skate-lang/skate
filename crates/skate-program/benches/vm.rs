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
};

fn main() {
    divan::main();
}

fn load(name: &str, moves: bool) -> Loaded {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("benches/programs")
        .join(name)
        .join("skate.toml");
    let project = Project::from_config(&config).expect("a project");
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
