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
/// (cookies, `Lock`, `Json`, the database, `ConnectionGroups`, `Timers`,
/// a `Channel`), so a session scheme of a program's own needs nothing
/// the standard library keeps to itself. A `native` in it would break
/// that promise, and so would an import from `@skate.test`: a hook only
/// a test can call is one a program's own scheme couldn't use.
#[test]
fn the_session_library_declares_no_natives() {
    assert_plain_skate("@skate.session");
}

/// `@skate.broadcast` is plain Skate over `ConnectionGroups` and a
/// `Channel` (*WebSockets and pub/sub*, decision 31), so a program that
/// wants another policy (a channel per group, no envelope, another
/// answer to a missing message) builds it from the same parts, by the same
/// rules as `@skate.session`.
#[test]
fn the_broadcast_library_declares_no_natives() {
    assert_plain_skate("@skate.broadcast");
}

/// The std file `module` says `native` nowhere outside comments, and
/// imports nothing from `@skate.test`. Both libraries listen on a
/// channel, so an import of `@skate.channel` shows the imports were read.
fn assert_plain_skate(module: &str) {
    let program = skate_semantics::Program::new();
    let info = program
        .infos
        .iter()
        .find(|info| info.module == module)
        .unwrap_or_else(|| panic!("{module} is a std file"));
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
    assert_eq!(natives, 0, "`{module}` must stay plain Skate");
    let imports: Vec<String> = parse
        .syntax_node()
        .descendants()
        .filter(|node| node.kind() == skate_syntax::SyntaxKind::IMPORT_PATH)
        .map(|node| node.text().to_string())
        .collect();
    assert!(
        imports.iter().any(|path| path == "@skate.channel"),
        "the import paths were read: {imports:?}"
    );
    assert!(
        !imports.iter().any(|path| path == "@skate.test"),
        "`{module}` must not import `@skate.test`: {imports:?}"
    );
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
        .map(|native| &native.name)
        .filter(|name| natives.get(name).is_none())
        .collect();
    assert!(missing.is_empty(), "natives without a body: {missing:#?}");
}

/// Every native has had someone decide what it reaches: it either needs
/// a capability (`classify`) or is listed as needing none, never both,
/// and the list names no native that's gone. Package capabilities are
/// inferred from the natives a package reaches, so an unclassified one
/// would make a package that uses it look pure.
#[test]
fn every_std_native_is_classified() {
    use skate_semantics::capabilities::{NEEDS_NONE, classify};
    let program = skate_semantics::Program::new();
    let analysis = skate_semantics::analyze(&program);
    let code = skate_compile::compile(&program, &analysis, &skate_compile::Options::default());
    let unclassified: Vec<&String> = code
        .natives
        .iter()
        .map(|native| &native.name)
        .filter(|name| classify(name).is_empty() && !NEEDS_NONE.contains(&name.as_str()))
        .collect();
    assert!(
        unclassified.is_empty(),
        "natives nobody has classified: add each to `classify` or to `NEEDS_NONE` in \
         `skate-semantics/src/capabilities.rs`: {unclassified:#?}"
    );
    let both: Vec<&&str> = NEEDS_NONE
        .iter()
        .filter(|name| !classify(name).is_empty())
        .collect();
    assert!(both.is_empty(), "classified twice: {both:#?}");
    let gone: Vec<&&str> = NEEDS_NONE
        .iter()
        .filter(|name| !code.natives.iter().any(|n| n.name == **name))
        .collect();
    assert!(gone.is_empty(), "listed but not a native: {gone:#?}");
}
