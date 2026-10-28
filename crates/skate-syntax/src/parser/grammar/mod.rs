//! Grammar rules, one function per kind of node.
//!
//! Conventions: a rule named after a node parses that node and is only
//! called when the current token can start it; `opt_` rules may parse
//! nothing. Every loop consumes a token or stops.

mod expressions;
mod items;
mod patterns;
mod types;

use crate::SyntaxKind::{self, *};
use crate::error::SyntaxError;
use crate::parser::Parser;

pub(crate) use items::source_file;

/// Tokens where a statement can safely start again after an error.
const STMT_RECOVERY: &[SyntaxKind] = &[
    IMPORT_KW,
    EXPORT_KW,
    CONSTANT_KW,
    MUTABLE_KW,
    TYPE_KW,
    IF_KW,
    FOR_KW,
    WHILE_KW,
    MATCH_KW,
    RETURN_KW,
    FAIL_KW,
    BREAK_KW,
    CONTINUE_KW,
    SEMICOLON,
    R_CURLY,
];

/// Parses a name that declares something: a plain name, a hook name or a
/// type variable. Reserved words are accepted with an error.
fn name(p: &mut Parser<'_>) -> bool {
    if p.at_any(&[IDENT, HOOK_NAME, TYPE_VAR]) {
        let m = p.start();
        p.bump_any();
        m.complete(p, NAME);
        return true;
    }
    if p.current().is_reserved() {
        reserved_word_as_name(p, NAME);
        return true;
    }
    false
}

/// Parses a name that may also be a keyword: field names, record keys and
/// import path segments (`element.class`, `{ match: true }`).
fn name_or_keyword(p: &mut Parser<'_>, kind: SyntaxKind) -> bool {
    if p.at_any(&[IDENT, HOOK_NAME, TYPE_VAR])
        || p.current().is_keyword()
        || p.current().is_reserved()
    {
        let m = p.start();
        p.bump_any();
        m.complete(p, kind);
        return true;
    }
    false
}

fn reserved_word_as_name(p: &mut Parser<'_>, kind: SyntaxKind) {
    let word = p.nth_text(0).to_string();
    let advice = match word.as_str() {
        "class" => "Skate has no classes: declare data with `type` and behaviour with functions.",
        "new" => "Construct values with the type name: `User(…)`, not `new User(…)`.",
        "public" | "private" | "protected" | "final" => {
            "Visibility is controlled with `export`; anything not exported is private to its file."
        }
        "async" | "await" => "Skate has no async functions; I/O goes through handles.",
        "typeof" => "`typeof` is reserved for a future type utility.",
        "where" => "`where` is reserved for constrained types.",
        "elseif" | "elif" => "Write `else if`.",
        _ => "Reserved words can't be used as names.",
    };
    p.error(
        SyntaxError::new(
            "E0105",
            format!("`{word}` is a reserved word and can't be used as a name"),
            p.current_range(),
            "reserved word",
        )
        .note(advice)
        .note("Reserved words may still be used after `.` and as object keys."),
    );
    let m = p.start();
    p.bump_any();
    m.complete(p, kind);
}

/// After an error inside a statement, skips to its end: up to (not
/// including) the `;`, the next statement keyword or an unmatched `}`,
/// stepping over bracketed groups whole. The skipped tokens become one
/// `ERROR` node.
fn skip_to_statement_end(p: &mut Parser<'_>) {
    if p.at_any(STMT_RECOVERY) || p.at_eof() {
        return;
    }
    let m = p.start();
    while !p.at_any(STMT_RECOVERY) && !p.at_eof() {
        bump_group(p);
    }
    m.complete(p, ERROR);
}

/// Consumes one token, or a whole bracketed group if it opens one.
fn bump_group(p: &mut Parser<'_>) {
    let close = if matches!(p.current(), L_PAREN | L_BRACK | L_CURLY) {
        p.matching_offset(0)
    } else {
        None
    };
    p.bump_any();
    if let Some(close) = close {
        for _ in 0..close {
            p.bump_any();
        }
    }
}

/// Expects the `;` that ends a statement. Reports a missing one at the end
/// of the previous token with a mechanical fix, unless the statement
/// already had an error (one mistake, one message).
fn semicolon(p: &mut Parser<'_>, errors_before: usize) {
    if p.eat(SEMICOLON) {
        return;
    }
    if p.error_count() > errors_before {
        return;
    }
    let at = p.after_previous();
    p.error(
        SyntaxError::new(
            "E0101",
            "missing `;` at the end of the statement",
            at.clone(),
            "expected `;` here",
        )
        .note("Every statement in Skate ends with `;`, including declarations whose value ends in `}`.")
        .fix("add `;`", at, ";", true),
    );
}

/// A comma-separated list between `open` and `close`. `element` returns
/// whether it parsed something. A trailing comma is fine; a missing comma
/// is reported only when another element follows.
fn delimited(
    p: &mut Parser<'_>,
    open: SyntaxKind,
    close: SyntaxKind,
    what: &str,
    mut element: impl FnMut(&mut Parser<'_>) -> bool,
) {
    p.bump(open);
    while !p.at(close) && !p.at_eof() {
        let before = p.position();
        // An element that claims success without consuming anything would
        // loop forever; treat it as no element.
        if !element(p) || p.position() == before {
            if p.at_any(STMT_RECOVERY) || p.at_any(&[R_PAREN, R_BRACK, R_CURLY]) {
                break;
            }
            p.err_and_bump(&format!("expected {what}"));
            continue;
        }
        if p.at(close) {
            break;
        }
        if !p.eat(COMMA) {
            if p.at_any(STMT_RECOVERY) || p.at_any(&[R_PAREN, R_BRACK, R_CURLY]) {
                break;
            }
            let at = p.after_previous();
            p.error(
                SyntaxError::new(
                    "E0100",
                    format!("expected `,` between {what}s"),
                    at.clone(),
                    "expected `,`",
                )
                .fix("add `,`", at, ",", true),
            );
        }
    }
    let close_text = close.fixed_text().unwrap_or("");
    p.expect(close, &format!("`{close_text}`"));
}
