//! `corpus/features/handle_equality` in a process of its own. Each kind
//! of handle numbers its own, from 1, so here the case's first
//! `Database`, `Redis` and `HttpClient` are all handle 1, as they are
//! when a server starts. In `features.rs` the case shares a process with
//! every other case, whose handles came first, so its ids needn't meet
//! and its `expect:` couldn't tell `==` by id alone from `==` by kind
//! and id. Nothing else in this file may configure a handle.

use skate_conformance::{Expect, list_cases};
use skate_semantics::Project;

#[test]
fn handles_of_three_kinds_with_one_id_are_three_values() {
    let case = list_cases()
        .into_iter()
        .find(|case| case.name == "handle_equality")
        .expect("corpus/features/handle_equality");
    let Expect::Value(expected) = case.expect.clone() else {
        panic!("handle_equality runs to a value");
    };
    let folder = case.directory.clone();
    let (ids, result) = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let limits = skate_vm::Limits::default().enable_checks();
            let project = Project::load_case(&folder).expect("a project");
            let parameters = skate_program::development_parameters(&project).expect("parameters");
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
                limits,
                &parameters,
                skate_program::Tests::LeaveOut,
            )
            .expect("loaded");
            let mut ids: Vec<(String, u64)> = loaded
                .globals
                .resources()
                .into_iter()
                // The standard library's own constants hold a `Regex` or two.
                .filter(|resource| resource.kind != "Regex")
                .map(|resource| (resource.kind, resource.id))
                .collect();
            ids.sort();
            let main = loaded.entry_function("main").expect("a `main`");
            let mut run = loaded.run(limits);
            let value = run.call(main, Vec::new()).expect("the run");
            (ids, run.render(&value))
        })
        .expect("a thread")
        .join()
        .expect("the run finished");
    // What makes the case a witness: three kinds, one id.
    assert_eq!(
        ids,
        [
            ("Database".to_string(), 1),
            ("HttpClient".to_string(), 1),
            ("Redis".to_string(), 1)
        ]
    );
    assert_eq!(result, expected);
}
