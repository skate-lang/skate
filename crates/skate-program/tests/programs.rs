//! Runs each program in `corpus/vm`: in `ok/`, `main`'s result is
//! snapshotted; in `err/`, the error that stops the load or the run; in
//! `limits/`, the same under small limits.

use std::time::Duration;

use skate_semantics::Project;
use skate_vm::Limits;

fn run(config: &std::path::Path) -> Result<String, String> {
    run_with(config, Limits::default())
}

/// Runs on a thread with a worker's stack: each call back into Skate from
/// a native (`map`) nests the interpreter loop, whose frame is large in
/// debug builds.
fn run_with(config: &std::path::Path, limits: Limits) -> Result<String, String> {
    let config = config.to_path_buf();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || run_on_this_thread(&config, limits))
        .expect("a thread")
        .join()
        .expect("the run finished")
}

fn run_on_this_thread(config: &std::path::Path, limits: Limits) -> Result<String, String> {
    let project = Project::from_config(config).unwrap();
    let parameters = skate_program::development_parameters(&project)?;
    let loaded = skate_program::load_with(&project, skate_std::natives(), limits, &parameters)
        .map_err(|error| error.to_string())?;
    let main = loaded
        .entry_function("main")
        .expect("a `main` in src/index.sk8");
    let mut session = loaded.session(limits);
    let value = session
        .call(main, Vec::new())
        .map_err(|trap| trap.to_string())?;
    Ok(session.render(&value))
}

#[test]
fn programs_produce_their_results() {
    insta::glob!("../../../corpus/vm/ok", "*/skate.toml", |config| {
        match run(config) {
            Ok(result) => insta::assert_snapshot!(result),
            Err(error) => panic!("{error}"),
        }
    });
}

#[test]
fn errors_stop_loads_and_runs() {
    insta::glob!("../../../corpus/vm/err", "*/skate.toml", |config| {
        match run(config) {
            Ok(result) => panic!("expected an error, got {result}"),
            Err(error) => insta::assert_snapshot!(error),
        }
    });
}

#[test]
fn limits_stop_loads_and_runs() {
    let limits = Limits {
        time: Some(Duration::from_millis(50)),
        memory: Some(1024 * 1024),
        ..Limits::default()
    };
    insta::glob!("../../../corpus/vm/limits", "*/skate.toml", |config| {
        match run_with(config, limits) {
            Ok(result) => panic!("expected an error, got {result}"),
            Err(error) => insta::assert_snapshot!(error),
        }
    });
}

#[test]
fn a_bug_in_a_native_stops_only_its_session() {
    fn broken(
        _: &mut skate_vm::Vm<'_>,
        _: skate_vm::Args,
    ) -> Result<skate_vm::Value, skate_vm::Trap> {
        panic!("broken native");
    }
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/vm/ok/collections/skate.toml");
    let project = Project::from_config(&config).unwrap();
    let mut natives = skate_std::natives();
    natives.register("map_from_record", broken);
    let loaded =
        skate_program::load_with(&project, natives, Limits::default(), &Default::default())
            .unwrap();
    let main = loaded.entry_function("main").unwrap();
    let mut session = loaded.session(Limits::default());
    let trap = session.call(main, Vec::new()).unwrap_err();
    assert_eq!(trap.kind, skate_vm::TrapKind::Internal);
    assert_eq!(
        trap.message,
        "a bug in Skate stopped the run: broken native"
    );
    // The session's state can't be trusted any more: it stays stopped.
    assert_eq!(session.call(main, Vec::new()).unwrap_err(), trap);
}
