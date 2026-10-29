//! Runs each program in `corpus/vm`: in `ok/`, `main`'s result is
//! snapshotted; in `err/`, the error that stops the load or the run; in
//! `limits/`, the same under small limits.

use std::time::Duration;

use skate_semantics::Project;
use skate_vm::{Limits, NativeTable};

fn run(config: &std::path::Path) -> Result<String, String> {
    run_with(config, Limits::default())
}

fn run_with(config: &std::path::Path, limits: Limits) -> Result<String, String> {
    let project = Project::from_config(config).unwrap();
    let loaded = skate_program::load_with(&project, NativeTable::new(), limits)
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
