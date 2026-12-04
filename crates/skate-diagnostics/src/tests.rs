use super::*;

/// A name shadowing an earlier one: two labels in one file, plus an
/// advice-only help and a suggestion that needs review.
fn shadowing(files: &mut Files) -> Diagnostic {
    let text = "export constant total = (items: Item[]): integer => {\n    mutable total = 0;\n    for (constant item in items) {\n        total += item.price;\n    }\n    return total;\n};\n";
    let file = files.add("src/cart.sk8", text);
    let outer = text.find("total").unwrap();
    let inner = text.find("mutable total").unwrap() + "mutable ".len();
    let inner = files.span(file, inner..inner + "total".len());
    Diagnostic::error("E0042", "`total` is already declared in this scope")
        .primary(inner, "declared again here")
        .secondary(
            files.span(file, outer..outer + "total".len()),
            "first declared here",
        )
        .note("Skate doesn't allow shadowing: each name means one thing within its scope.")
        .help("rename one of them")
        .suggest(
            "rename the inner variable",
            [Edit::replace(inner, "sum")],
            Applicability::NeedsReview,
        )
}

/// A missing semicolon: one label and a mechanical insertion.
fn missing_semicolon(files: &mut Files) -> Diagnostic {
    let text = "constant answer = 42\nconstant name = 'Skate';\n";
    let file = files.add("src/index.sk8", text);
    let end = files.span(file, 20..20);
    Diagnostic::error("E0001", "missing `;` after the declaration")
        .primary(end, "expected `;` here")
        .note("every statement in Skate ends with `;`")
        .suggest(
            "add a semicolon",
            [Edit::insert(end, ";")],
            Applicability::Mechanical,
        )
}

/// A label in another file, and a warning.
fn two_files(files: &mut Files) -> Diagnostic {
    let users = files.add(
        "src/users.sk8",
        "export constant findUser = (id: integer): User | null => null;\n",
    );
    let index = files.add("src/index.sk8", "import users [findUser];\n");
    Diagnostic::warning("L0003", "`findUser` is imported but never used")
        .primary(files.span(index, 14..22), "unused import")
        .secondary(files.span(users, 16..24), "exported here")
}

#[test]
fn human_multiple_labels_and_suggestion() {
    let mut files = Files::new();
    let diagnostic = shadowing(&mut files);
    insta::assert_snapshot!(render_human(&[diagnostic], &files, false));
}

#[test]
fn human_mechanical_suggestion() {
    let mut files = Files::new();
    let diagnostic = missing_semicolon(&mut files);
    insta::assert_snapshot!(render_human(&[diagnostic], &files, false));
}

#[test]
fn human_labels_in_two_files() {
    let mut files = Files::new();
    let diagnostic = two_files(&mut files);
    insta::assert_snapshot!(render_human(&[diagnostic], &files, false));
}

#[test]
fn human_without_labels_and_notice_level() {
    let files = Files::new();
    let diagnostic = Diagnostic::notice("N0001", "`${` here is plain text")
        .help("if you meant an interpolation, write `{price}` instead of `${price}`");
    insta::assert_snapshot!(render_human(&[diagnostic], &files, false));
}

#[test]
fn human_with_colour_uses_escape_codes() {
    let mut files = Files::new();
    let diagnostic = missing_semicolon(&mut files);
    assert!(render_human(&[diagnostic], &files, true).contains('\u{1b}'));
}

#[test]
fn json_output() {
    let mut files = Files::new();
    let diagnostics = [shadowing(&mut files), missing_semicolon(&mut files)];
    insta::assert_snapshot!(render_json(&diagnostics, &files));
}

#[test]
fn positions_count_characters_from_one() {
    let mut files = Files::new();
    let file = files.add("a.sk8", "ab\n\u{e9}t\u{e9}\n");
    let source = files.get(file);
    assert_eq!(source.position(0), Position { line: 1, column: 1 });
    assert_eq!(source.position(3), Position { line: 2, column: 1 });
    // `é` is two bytes: byte 5 is the `t`, the second character.
    assert_eq!(source.position(5), Position { line: 2, column: 2 });
    assert_eq!(source.position(100), Position { line: 3, column: 1 });
}

#[test]
fn offsets_find_a_position_again() {
    let mut files = Files::new();
    let file = files.add("a.sk8", "ab\n\u{e9}t\u{e9}\n");
    files.add("b.sk8", "");
    assert_eq!(files.find("a.sk8"), Some(file));
    assert_eq!(files.find("c.sk8"), None);
    let source = files.get(file);
    // Every character's position leads back to its first byte, the
    // second line's `t` past a two-byte `é` included.
    for offset in [0, 1, 2, 3, 5, 6, 8] {
        assert_eq!(source.offset(source.position(offset)), Some(offset));
    }
    assert_eq!(source.offset(Position { line: 2, column: 9 }), None);
    assert_eq!(source.offset(Position { line: 4, column: 1 }), None);
    assert_eq!(source.offset(Position { line: 0, column: 1 }), None);
}
