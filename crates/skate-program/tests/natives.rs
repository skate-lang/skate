//! Every `=> native` declaration in the standard library has a Rust
//! body.

#[test]
fn every_std_native_is_implemented() {
    let program = skate_semantics::Program::new();
    let analysis = skate_semantics::analyze(&program);
    let code = skate_compile::compile(&program, &analysis, &skate_compile::Options::default());
    let natives = skate_std::natives();
    let missing: Vec<&String> = code
        .natives
        .iter()
        // Web mode's and the test runner's natives come with them.
        .filter(|name| !name.starts_with("@skate.http.") && !name.starts_with("@skate.test."))
        .filter(|name| natives.get(name).is_none())
        .collect();
    assert!(missing.is_empty(), "natives without a body: {missing:#?}");
}
