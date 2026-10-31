use super::*;

fn fmt(text: &str) -> String {
    format(text).unwrap_or_else(|errors| panic!("syntax errors: {errors:#?}"))
}

#[test]
fn strings_use_single_quotes() {
    assert_eq!(
        fmt(r#"constant a = "it's"; constant b = "say \"hi\"";"#),
        "constant a = 'it\\'s';\nconstant b = 'say \"hi\"';\n"
    );
}

#[test]
fn a_blank_line_after_comments_is_kept() {
    let text = "// About this file.\n\nimport @skate.html [Html];\n";
    assert_eq!(fmt(text), text);
}

#[test]
fn files_with_errors_are_refused() {
    assert!(format("constant a = ;").is_err());
}

#[test]
fn every_corpus_file_is_stable_and_keeps_its_comments() {
    insta::glob!("../../../corpus/ok", "*.sk8", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        let once = fmt(&text);
        let twice = fmt(&once);
        assert_eq!(once, twice, "formatting must be idempotent");
        let comments = |s: &str| {
            skate_syntax::parse(s)
                .syntax_node()
                .descendants_with_tokens()
                .filter(|e| e.kind() == skate_syntax::SyntaxKind::COMMENT)
                .count()
        };
        assert_eq!(comments(&text), comments(&once), "comments must survive");
        insta::assert_snapshot!(once);
    });
}

#[test]
fn formatting_never_changes_meaning() {
    insta::glob!("../../../corpus/ok", "*.sk8", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        let formatted = fmt(&text);
        assert_eq!(
            meaning(&text),
            meaning(&formatted),
            "formatting changed the meaning of {}",
            path.display()
        );
    });
}

/// A list of one was reported as exploding onto its own lines. It
/// doesn't now, and nothing pinned that, so this does -- for every kind
/// of list, because the printer treats them alike and a regression in
/// one would be a regression in all.
#[test]
fn a_list_of_one_stays_on_its_line() {
    for text in [
        "constant a = (value: integer): integer => value;\n",
        "constant b = compute(value);\n",
        "constant c = [value];\n",
        "constant d = { id: value };\n",
        "constant e = items.map((item: Item): string => item.name);\n",
        "constant f = (callback: (item: Item) => string): string => callback(first);\n",
        "constant g = emptyList($Item);\n",
        "constant h = (one: integer = 1): integer => one;\n",
        "type K = { only: integer };\n",
    ] {
        assert_eq!(fmt(text), text, "a list of one was reformatted");
    }
}

/// The other half of that rule: a list too long for the line breaks one
/// item to a line and gains a trailing comma, so adding an item is a
/// one-line diff.
#[test]
fn a_list_too_long_for_the_line_breaks_with_a_trailing_comma() {
    assert_eq!(
        fmt(
            "constant two = (first: integer, secondParameterWithAVeryLongName: string, third: SomeLongTypeNameHere): integer => first;\n"
        ),
        "constant two = (\n    first: integer,\n    secondParameterWithAVeryLongName: string,\n    third: SomeLongTypeNameHere,\n): integer => first;\n"
    );
}

#[test]
fn rewrites() {
    assert_eq!(
        fmt("constant f = (x) => {\n    return x;\n};\n"),
        "constant f = (x) => x;\n"
    );
    assert_eq!(
        fmt("constant f = (x) => { return { id: x }; };"),
        "constant f = (x) => ({ id: x });\n"
    );
    assert_eq!(
        fmt("constant f = () => {\n    return failure(NotFound({ id }));\n};\n"),
        "constant f = () => {\n    fail NotFound({ id });\n};\n"
    );
    assert_eq!(
        fmt("constant o = { 'id': 1, 'content-type': 'x', \"class\": \"card\" };"),
        "constant o = { id: 1, 'content-type': 'x', class: 'card' };\n"
    );
    assert_eq!(fmt("constant a = [1, 2, 3,];"), "constant a = [1, 2, 3];\n");
    assert_eq!(
        fmt("constant q = sql   `SELECT {id}`;"),
        "constant q = sql`SELECT {id}`;\n"
    );
}
