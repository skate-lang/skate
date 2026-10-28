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

/// A description of a tree's meaning: node kinds and significant token
/// texts, with the formatter's allowed rewrites normalised away (quote
/// style, quotes on plain object keys, commas, `{ return x; }` lambda
/// bodies, `return failure(x)`).
fn meaning(text: &str) -> String {
    use skate_syntax::SyntaxKind::*;
    fn walk(node: &skate_syntax::SyntaxNode, out: &mut String) {
        match node.kind() {
            BLOCK_EXPR if node.parent().is_some_and(|p| p.kind() == LAMBDA_EXPR) => {
                if let Some(value) = crate::format::lone_return_value(node) {
                    return walk(&value, out);
                }
            }
            RETURN_EXPR => {
                if let Some(argument) = crate::format::failure_argument(node) {
                    out.push_str("(FAIL_EXPR fail ");
                    walk(&argument, out);
                    out.push(')');
                    return;
                }
            }
            _ => {}
        }
        out.push('(');
        out.push_str(&format!("{:?}", node.kind()));
        let key_position = node.kind() == OBJECT_FIELD;
        for (i, element) in node
            .children_with_tokens()
            .filter(|e| !e.kind().is_trivia() && e.kind() != COMMA)
            .enumerate()
        {
            out.push(' ');
            match element {
                rowan::NodeOrToken::Node(child) => {
                    let is_key_literal = key_position && i == 0 && child.kind() == LITERAL;
                    if is_key_literal {
                        let raw = child.text().to_string();
                        out.push_str(&format!("(KEY {})", raw.trim_matches(['\'', '"'])));
                    } else {
                        walk(&child, out);
                    }
                }
                rowan::NodeOrToken::Token(token) if token.kind() == STRING => {
                    out.push_str(&crate::format::single_quoted(&format!(
                        "\"{}\"",
                        &token.text()[1..token.text().len() - 1]
                    )));
                }
                rowan::NodeOrToken::Token(token) if node.kind() == NAME_REF && key_position => {
                    out.push_str(token.text());
                }
                rowan::NodeOrToken::Token(token) => out.push_str(token.text()),
            }
        }
        out.push(')');
    }
    let mut out = String::new();
    walk(&skate_syntax::parse(text).syntax_node(), &mut out);
    out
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
