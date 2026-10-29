//! Runs each program in `corpus/vm`: in `ok/`, `main`'s result is
//! snapshotted; in `err/`, the error that stops the load or the run.

use skate_semantics::Project;
use skate_vm::Limits;

fn run(config: &std::path::Path) -> Result<String, String> {
    let project = Project::from_config(config).unwrap();
    let loaded = skate_program::load(&project).map_err(|error| error.to_string())?;
    let main = loaded
        .entry_function("main")
        .expect("a `main` in src/index.sk8");
    let mut session = loaded.session(Limits::default());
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
