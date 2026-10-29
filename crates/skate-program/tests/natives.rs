//! The standard library's files: they check and are formatted, and
//! every `=> native` declaration in them has a Rust body.

#[test]
fn std_files_check_and_are_formatted() {
    let program = skate_semantics::Program::new();
    let analysis = skate_semantics::analyze(&program);
    let errors: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == skate_diagnostics::Level::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    for info in &program.infos {
        let file = program.files.get(info.id);
        let formatted = skate_format::format(&file.text).expect("parses");
        assert_eq!(formatted, file.text, "{} isn't formatted", file.name);
    }
}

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
