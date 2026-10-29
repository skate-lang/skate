//! VM benchmarks: small Skate programs (in `benches/programs/`), each
//! loaded once and its `main` run per iteration. `make bench-vm` runs
//! them; results go in the private benchmark notes with the commit,
//! machine and date.

use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::Limits;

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
    skate_program::load_with_options(
        &project,
        skate_vm::NativeTable::new(),
        Limits::default(),
        &options,
    )
    .unwrap_or_else(|error| panic!("{error}"))
}

fn run(bencher: divan::Bencher, name: &str, moves: bool) {
    let loaded = load(name, moves);
    let main = loaded.entry_function("main").expect("a main");
    bencher.bench_local(|| {
        let mut session = loaded.session(Limits::default());
        session.call(main, Vec::new()).expect("runs")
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
