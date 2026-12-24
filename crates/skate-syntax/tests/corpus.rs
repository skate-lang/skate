//! Parses every file in the shared `corpus/` at the repository root: files in `ok/` must parse without
//! errors, files in `err/` have their trees and diagnostics snapshotted
//! (each intended mistake should produce exactly one diagnostic).

use skate_diagnostics::{Files, render_human};
use skate_syntax::parse;

#[test]
fn ok_files_parse_cleanly() {
    insta::glob!("../../../corpus/ok", "*.sk8", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        let parse = parse(&text);
        let mut files = Files::new();
        let file = files.add(path.file_name().unwrap().to_string_lossy(), text.as_str());
        assert!(
            parse.errors().is_empty(),
            "{} should parse cleanly:\n{}",
            path.display(),
            render_human(&parse.to_diagnostics(file), &files, false)
        );
        // Without the byte ranges: see `debug_tree_without_ranges`. The
        // error half below keeps them, because there a span is the thing
        // under test.
        insta::assert_snapshot!(parse.debug_tree_without_ranges());
    });
}

#[test]
fn err_files_report_their_mistakes() {
    insta::glob!("../../../corpus/err", "*.sk8", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        eprintln!("parsing {}", path.display());
        let parse = parse(&text);
        let mut files = Files::new();
        let name = format!("{}", path.file_name().unwrap().to_string_lossy());
        let file = files.add(name, text.as_str());
        let diagnostics = render_human(&parse.to_diagnostics(file), &files, false);
        insta::assert_snapshot!(format!(
            "{diagnostics}\n----- tree -----\n{}",
            parse.debug_tree()
        ));
    });
}

/// Parses thousands of generated jumbles of Skate fragments: the parser
/// must never get stuck or panic, and the tree must reproduce the input
/// (checked inside `parse` in debug builds).
#[test]
fn never_gets_stuck_on_garbage() {
    const PIECES: &[&str] = &[
        "constant ",
        "mutable ",
        "type ",
        "import ",
        "export ",
        "x",
        "User",
        "$T",
        "@add",
        " = ",
        ": ",
        ";",
        ",",
        "(",
        ")",
        "{",
        "}",
        "[",
        "]",
        "<",
        ">",
        ">=",
        "|",
        "=>",
        ".",
        "...",
        "as ",
        "extends ",
        "'s'",
        "1",
        "`t{",
        "}`",
        "`",
        "{$p}",
        "return ",
        "class ",
        "const ",
        "function ",
        "\n",
        "// c\n",
        "null",
        "?",
        "!",
        "??",
        " is ",
        "match ",
        "?.",
        "?.[",
        "new ",
        "===",
        "else",
        "=> ",
        "try ",
        "-",
        "+",
        "*",
        "&&",
        "||",
        "==",
        "x.y",
        "f(",
        "a = ",
        "{x: 1}",
        "[]",
        "else =>",
        "'a' |",
    ];
    let mut state: u64 = 0xc0ffee;
    for _ in 0..20_000 {
        let mut text = String::new();
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        for _ in 0..(state >> 59) + 1 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            text.push_str(PIECES[(state >> 33) as usize % PIECES.len()]);
        }
        let result = std::panic::catch_unwind(|| parse(&text));
        match result {
            Ok(parsed) => assert_eq!(parsed.syntax_node().to_string(), text),
            Err(_) => panic!("parsing panicked on {text:?}"),
        }
    }
}

/// Valid code that the formatter would rewrite (so it can't live in the
/// formatted corpus) still parses without errors.
#[test]
fn valid_unformatted_forms_parse() {
    for text in [
        "import lib.users [User, sendWelcome,];",
        "constant a = [1, 2, 3,];",
        "constant o = { 'id': 1, \"class\": \"card\", };",
        "constant f = (x) => { return x; };",
        "constant g = (x) => { return failure(NotFound({ id: x })); };",
        "constant   spaced   =   1 ;",
        "type T = { a: integer, b: string, };",
        "constant h = f(a, b,);",
        "constant m = match (x) { 'a' => 1, else => 2 };",
        "constant tags: Map<string,string>=Map();",
        "type Lookup<$Value>= Map<string, $Value>;",
    ] {
        let parsed = parse(text);
        assert!(parsed.errors().is_empty(), "{text}: {:#?}", parsed.errors());
    }
}

/// `>=` straight after a type argument list is the list's `>` and then
/// `=`: the lexer joins them, and the parser splits them again, into two
/// tokens in two nodes. A comparison keeps its `>=`. The formatter's
/// round trip is in `skate-format`'s tests.
#[test]
fn a_type_argument_list_closes_before_an_equals_sign() {
    use skate_syntax::SyntaxKind::*;
    let tokens = |text: &str| {
        let parsed = parse(text);
        assert!(parsed.errors().is_empty(), "{text}: {:#?}", parsed.errors());
        parsed
            .syntax_node()
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia())
            .map(|t| (t.kind(), t.text().to_string(), t.parent().unwrap().kind()))
            .collect::<Vec<_>>()
    };
    let closing = |text: &str| {
        tokens(text)
            .into_iter()
            .filter(|(kind, ..)| matches!(kind, GT | EQ | GTEQ))
            .collect::<Vec<_>>()
    };
    let token = |kind, text: &str, parent| (kind, text.to_string(), parent);
    assert_eq!(
        closing("constant tags: Map<string,string>=Map();"),
        [
            token(GT, ">", GENERIC_ARG_LIST),
            token(EQ, "=", BINDING_DECL),
        ]
    );
    assert_eq!(
        closing("constant nested: Map<string, Map<string,string>>=Map();"),
        [
            token(GT, ">", GENERIC_ARG_LIST),
            token(GT, ">", GENERIC_ARG_LIST),
            token(EQ, "=", BINDING_DECL),
        ]
    );
    assert_eq!(
        closing("type Lookup<$Value>= Map<string, $Value>;"),
        [
            token(GT, ">", GENERIC_PARAM_LIST),
            token(EQ, "=", TYPE_DECL),
            token(GT, ">", GENERIC_ARG_LIST),
        ]
    );
    assert_eq!(
        closing("constant atLeast = count>=3;"),
        [token(EQ, "=", BINDING_DECL), token(GTEQ, ">=", BIN_EXPR),]
    );
}

/// `for (constant i, line in lines)`, Go's index and item, is one error
/// of its own, not "expected `in`, found `,`": its fix loops over
/// `enumerate()`, renaming each field to the name written and keeping
/// a field's own name.
#[test]
fn an_index_and_an_item_in_a_for_header_are_told_about_enumerate() {
    let fixed = |text: &str| {
        let parsed = parse(text);
        let [error] = parsed.errors() else {
            panic!("one error: {:#?}", parsed.errors());
        };
        assert_eq!(error.code, "E0173");
        let mut fixed = text.to_string();
        for (range, replacement) in error.fixes[0].edits.iter().rev() {
            fixed.replace_range(range.clone(), replacement);
        }
        (error.message.clone(), fixed)
    };
    assert_eq!(
        fixed("constant f = (lines: string[]): void => {\n    for (constant i, line in lines) {\n    }\n};\n"),
        (
            "a `for` loop takes its items one at a time: to get each item's index, loop over `lines.enumerate()`".to_string(),
            "constant f = (lines: string[]): void => {\n    for (constant { index as i, item as line } in lines.enumerate()) {\n    }\n};\n".to_string()
        )
    );
    assert_eq!(
        fixed("constant f = (lines: string[]): void => {\n    for (constant index, item in lines) {\n    }\n};\n").1,
        "constant f = (lines: string[]): void => {\n    for (constant { index, item } in lines.enumerate()) {\n    }\n};\n"
    );
}

/// A C-style `for` is told to count with `while`, and pointed at what a
/// `for` does go through, never at a range: Skate has none, so a reader
/// who tried one met E0010 next.
#[test]
fn a_c_style_for_is_told_about_while_not_ranges() {
    let parsed =
        parse("constant f = (): void => {\n    for (mutable i = 0; i < 3; i += 1) {\n    }\n};\n");
    let notes: Vec<&str> = parsed
        .errors()
        .iter()
        .filter(|e| e.code == "E0132")
        .flat_map(|e| e.notes.iter().map(String::as_str))
        .collect();
    assert_eq!(
        notes,
        [
            "Loop over a collection with `for (constant item in items) { … }`, or count with `while (condition) { … }`; an array's positions come from `items.enumerate()`."
        ]
    );
}
