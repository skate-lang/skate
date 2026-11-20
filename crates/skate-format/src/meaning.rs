//! What the formatter is allowed to rewrite, as a comparable value.
//!
//! The formatter may change a file's text but never its meaning, and
//! "meaning" needs a definition that excludes the rewrites it is allowed
//! to make. That definition belongs here rather than in a test, because
//! two corpora hold the formatter to it: this crate's own cases over
//! `corpus/ok`, and the feature corpus, whose harness is in another
//! crate.

use std::fmt::Write as _;

/// A description of a tree's meaning: node kinds and significant token
/// texts, with the formatter's allowed rewrites normalised away (quote
/// style, quotes on plain object keys, commas, `{ return x; }` lambda
/// bodies, `return failure(x)`).
pub fn meaning(text: &str) -> String {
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
        write!(out, "{:?}", node.kind()).unwrap();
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
                        write!(out, "(KEY {})", raw.trim_matches(['\'', '"'])).unwrap();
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
                // A name means its composed spelling, which is how
                // the formatter writes it.
                rowan::NodeOrToken::Token(token) if crate::format::is_name_token(token.kind()) => {
                    out.push_str(&skate_syntax::names::normalized(token.text()));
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
