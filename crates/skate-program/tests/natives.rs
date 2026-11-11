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

/// `@skate.session` is plain Skate over primitives any program can call
/// (cookies, `Lock`, `Json`, the database), so a session scheme of a
/// program's own needs nothing the standard library keeps to itself.
/// A `native` in it would break that promise.
#[test]
fn the_session_library_declares_no_natives() {
    let program = skate_semantics::Program::new();
    let info = program
        .infos
        .iter()
        .find(|info| info.module == "@skate.session")
        .expect("the session library is a std file");
    let text = &program.files.get(info.id).text;
    let parse = skate_syntax::parse(text);
    let natives = parse
        .syntax_node()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.text() == "native" && token.kind() != skate_syntax::SyntaxKind::COMMENT
        })
        .count();
    assert_eq!(natives, 0, "`@skate.session` must stay plain Skate");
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
        .filter(|name| natives.get(name).is_none())
        .collect();
    assert!(missing.is_empty(), "natives without a body: {missing:#?}");
}
