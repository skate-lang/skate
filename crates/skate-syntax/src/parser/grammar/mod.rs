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
    DEFER_KW,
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
    check_hook_name(p);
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
    // A keyword where a name is being declared (`constant type = 1;`,
    // `(match: string)`): report it and carry on as if it were a name.
    if p.current().is_keyword() && matches!(p.nth(1), EQ | COLON | COMMA | R_PAREN | IN_KW | AS_KW)
    {
        let word = p.nth_text(0);
        p.error(
            SyntaxError::new(
                "E0105",
                format!("`{word}` is a keyword and can't be used as a name"),
                p.current_range(),
                "keyword",
            )
            .note("Keywords may still be used after `.` and as object keys: `routes.match`, `{ type: 'card' }`."),
        );
        let m = p.start();
        p.bump_any();
        m.complete(p, NAME);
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

/// The hooks the language calls: every other `@name` is a mistake.
const HOOKS: &[&str] = &[
    "@add",
    "@subtract",
    "@multiply",
    "@divide",
    "@remainder",
    "@negate",
    "@compare",
    "@toString",
    "@iterate",
    "@get",
    "@set",
];

/// Reports a hook name that isn't one of the language's hooks (`@from`,
/// `@tostring`), where a hook is declared, required or imported.
pub(super) fn check_hook_name(p: &mut Parser<'_>) {
    if !p.at(HOOK_NAME) {
        return;
    }
    let hook = p.nth_text(0).to_string();
    if HOOKS.contains(&hook.as_str()) {
        return;
    }
    let range = p.current_range();
    let error = if hook == "@from" {
        SyntaxError::new(
            "E0164",
            "Skate has no `@from` hook",
            range,
            "not a hook",
        )
        .note("`TypeName(value)` only builds a value that already has the type's shape. A conversion from anything else is a function with its own name.")
        .note("Declare it with the target type: `export constant Fahrenheit.fromCelsius = (temperature: Celsius): Fahrenheit => …;`, called as `Fahrenheit.fromCelsius(reading)`.")
    } else {
        let mut error = SyntaxError::new(
            "E0164",
            format!("`{hook}` isn't a hook"),
            range.clone(),
            "unknown hook",
        )
        .note("Hooks are the functions the language calls for you: `@add`, `@subtract`, `@multiply`, `@divide`, `@remainder`, `@negate`, and `@compare` for operators, and `@toString`, `@iterate`, `@get`, and `@set`.");
        if matches!(hook.as_str(), "@equals" | "@eq" | "@equal") {
            error =
                error.note("`==` compares values field by field and can't be changed by a hook.");
        }
        if let Some(meant) = intended_hook(&hook) {
            error = error.fix(format!("use `{meant}`"), range, meant, false);
        }
        error
    };
    p.error(error);
}

/// The hook a misspelt or abbreviated hook name probably means.
fn intended_hook(hook: &str) -> Option<&'static str> {
    let lower = hook.to_lowercase();
    if let Some(found) = HOOKS.iter().find(|h| h.to_lowercase() == lower) {
        return Some(found);
    }
    Some(match lower.as_str() {
        "@plus" | "@sum" => "@add",
        "@sub" | "@minus" => "@subtract",
        "@mul" | "@mult" | "@times" => "@multiply",
        "@div" => "@divide",
        "@mod" | "@modulo" | "@rem" => "@remainder",
        "@neg" => "@negate",
        "@cmp" | "@compareto" => "@compare",
        "@str" | "@string" | "@tostr" => "@toString",
        "@iter" | "@iterator" => "@iterate",
        _ => return None,
    })
}

/// What to say about a reserved word, wherever it turns up.
pub(crate) fn reserved_advice(word: &str) -> &'static str {
    match word {
        "class" => "Skate has no classes: declare data with `type` and behaviour with functions.",
        "new" => "Construct values with the type name: `User(…)`, not `new User(…)`.",
        "public" | "private" | "protected" | "final" => {
            "Visibility is controlled with `export`; anything not exported is private to its file."
        }
        "async" | "await" => {
            "Skate has no async functions: a call that does I/O, like `db.fetchAll(…)`, returns when it's done."
        }
        "typeof" => "`typeof` is reserved for a future type utility.",
        "where" => {
            "`where` is reserved for a planned feature: subset types, like `type Percent = integer where (value >= 0)`."
        }
        "elseif" | "elif" => "Write `else if`.",
        _ => "Reserved words can't be used as names.",
    }
}

fn reserved_word_as_name(p: &mut Parser<'_>, kind: SyntaxKind) {
    let word = p.nth_text(0).to_string();
    let advice = reserved_advice(&word);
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
    // An unclosed string or template swallowed the `;`; its own error
    // says so, and adding a `;` would only be swallowed too.
    // Likewise when the statement ends inside a template: a finished one
    // ends with its backtick.
    if p.lexer_error_reaches(at.start) || p.previous_kind() == TEMPLATE_TEXT {
        return;
    }
    // Something on the same line that can't continue the statement isn't
    // a forgotten `;` (`echo 'hi'`, `'it's fine'`): adding one would
    // split the line, so say what's there instead.
    let same_line = !p.text_at(at.end..p.current_range().start).contains('\n');
    if same_line && !p.at_any(&[R_CURLY, EOF]) && !p.at_any(STATEMENT_KEYWORDS) {
        let mut error = SyntaxError::new(
            "E0101",
            format!(
                "expected `;` or an operator before {}",
                p.describe_current()
            ),
            p.current_range(),
            "can't follow what comes before it",
        );
        error = if p.current().is_reserved() {
            error.note(reserved_advice(p.nth_text(0)))
        } else {
            error.note("Two things on one line need an operator between them, or a `;` if they're separate statements.")
        };
        p.error(error);
        return;
    }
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

/// Keywords that start a statement: after one of them on the same line,
/// a missing `;` is still the likely mistake.
const STATEMENT_KEYWORDS: &[SyntaxKind] = &[
    CONSTANT_KW,
    MUTABLE_KW,
    TYPE_KW,
    IMPORT_KW,
    EXPORT_KW,
    RETURN_KW,
    FAIL_KW,
    IF_KW,
    FOR_KW,
    WHILE_KW,
    DEFER_KW,
    BREAK_KW,
    CONTINUE_KW,
];

/// Consumes the `(` of a parenthesised header (a condition, a `for`
/// loop), returning the position of its partner for [`close_paren`].
fn open_paren(p: &mut Parser<'_>) -> Option<usize> {
    let close = p.matching_offset(0).map(|offset| p.position() + offset);
    p.bump(L_PAREN);
    close
}

/// Expects the `)` that closes a parenthesised header. After an error
/// inside, everything up to the `(`'s partner is skipped, so the error
/// doesn't spread to the block that follows.
fn close_paren(p: &mut Parser<'_>, close: Option<usize>) {
    if p.eat(R_PAREN) {
        return;
    }
    p.expect(R_PAREN, "`)`");
    let Some(close) = close else {
        return;
    };
    if p.position() > close {
        return;
    }
    let junk = p.start();
    while p.position() < close && !p.at_eof() {
        p.bump_any();
    }
    junk.complete(p, ERROR);
    p.eat(R_PAREN);
}

/// Reports PHP's `$name` at the current `TYPE_VAR` token: in Skate, `$`
/// marks a type variable. Dropping the `$` is safe for lowercase names;
/// `$Item` may be a misplaced type variable, so it needs a decision.
fn dollar_name_habit(p: &mut Parser<'_>) {
    let range = p.current_range();
    let name = &p.nth_text(0)[1..];
    let lowercase = name.starts_with(|c: char| c.is_ascii_lowercase());
    p.error(
        SyntaxError::new(
            "E0139",
            format!("Skate names don't start with `$`: write `{name}`"),
            range.clone(),
            "remove the `$`",
        )
        .note("`$` marks a type variable, like `$Item` in `(items: $Item[]): $Item`; values and functions have plain names.")
        .fix("remove the `$`", range.start..range.start + 1, "", lowercase),
    );
}

/// `{ id: integer; name: string }`, `{ 1 => a; else => b; }`: `;` used
/// as the separator of a record type or `match` arms (TypeScript's
/// interfaces, Rust's arms). Reports and consumes it when another element
/// or the closer follows; returns whether it did.
fn semicolon_separates(p: &mut Parser<'_>, what: &str, close: SyntaxKind) -> bool {
    let separated = match what {
        "record field" => "record fields",
        "arm" => "`match` arms",
        _ => return false,
    };
    let next = p.nth(1);
    if next != close && !ELEMENT_START.contains(&next) && next != ELSE_KW {
        return false;
    }
    let range = p.current_range();
    p.error(
        SyntaxError::new(
            "E0140",
            format!("{separated} are separated by `,`, not `;`"),
            range.clone(),
            "use `,`",
        )
        .fix("use `,`", range, ",", true),
    );
    let m = p.start();
    p.bump(SEMICOLON);
    m.complete(p, ERROR);
    true
}

/// Tokens that can start an element of a comma-separated list: before
/// one of them, a missing comma is the likely mistake.
const ELEMENT_START: &[SyntaxKind] = &[
    IDENT,
    TYPE_VAR,
    HOOK_NAME,
    STRING,
    INT_NUMBER,
    FRACTION_NUMBER,
    TRUE_KW,
    FALSE_KW,
    NULL_KW,
    TEMPLATE_START,
    L_PAREN,
    L_BRACK,
    L_CURLY,
    DOT3,
    MINUS,
    TRY_KW,
    MATCH_KW,
];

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
    let mut keys_reported = false;
    while !at_close(p, close) && !p.at_eof() {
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
        if at_close(p, close) {
            break;
        }
        if !p.eat(COMMA) {
            if p.at(SEMICOLON) && semicolon_separates(p, what, close) {
                continue;
            }
            if p.at_any(STMT_RECOVERY) || p.at_any(&[R_PAREN, R_BRACK, R_CURLY, EOF]) {
                break;
            }
            // The lexer already reported this token.
            if p.at(ERROR) {
                p.bump_any();
                continue;
            }
            // PHP's `['a' => 1]` / `array('a' => 1)`: a key and a value.
            if p.at(FAT_ARROW) && matches!(close, R_BRACK | R_PAREN) {
                // Once per list: the other pairs are the same mistake.
                if !keys_reported {
                    keys_reported = true;
                    p.error(
                    SyntaxError::new(
                        "E0158",
                        "Skate arrays have no keys",
                        p.current_range(),
                        "key `=>` value",
                    )
                    .note("An array is a list of values in order, with no keys.")
                    .help("for a fixed set of named fields use a record, `{ name: 'Ada', age: 36 }`; for keys known only at run time, convert a record to a `Map`: `Map({ ada: 36, grace: 45 })`"),
                    );
                }
                let junk = p.start();
                while !p.at_any(&[COMMA, close, EOF]) && !p.at_any(STMT_RECOVERY) {
                    bump_group(p);
                }
                junk.complete(p, ERROR);
                p.eat(COMMA);
                continue;
            }
            // A token touching the element continues it (`step()` in an
            // object literal that was meant as a block): not a new one.
            let touching = p.after_previous().end == p.current_range().start;
            if touching || !p.at_any(ELEMENT_START) {
                // Not the start of another element, so not a missing
                // comma (`items.map(x => x)`, `{ id = 1 }`).
                let close_text = close.fixed_text().unwrap_or("");
                let mut error = SyntaxError::new(
                    "E0100",
                    format!(
                        "expected `,` or `{close_text}`, found {}",
                        p.describe_current()
                    ),
                    p.current_range(),
                    "unexpected here",
                )
                .note(format!(
                    "Items in a list are separated by `,`, and the list ends with `{close_text}`."
                ));
                if p.at(EQ) && close_text == "}" {
                    error =
                        error.help("a record's fields are written with `:`, not `=`: `{ id: 1 }`");
                }
                p.error(error);
                // Skip the rest of this element, so one mistake is one
                // error.
                let junk = p.start();
                while !p.at_any(&[COMMA, close, EOF]) && !p.at_any(STMT_RECOVERY) {
                    bump_group(p);
                }
                junk.complete(p, ERROR);
                p.eat(COMMA);
                continue;
            }
            let at = p.after_previous();
            p.error(
                SyntaxError::new(
                    "E0150",
                    format!("expected `,` between {what}s"),
                    at.clone(),
                    "expected `,`",
                )
                .fix("add `,`", at, ",", true),
            );
        }
    }
    let close_text = close.fixed_text().unwrap_or("");
    at_close(p, close);
    p.expect(close, &format!("`{close_text}`"));
}

/// Whether the list ends here. A list of types ends at `>`, which the
/// lexer joins to an `=` after it: `Map<string, string>=` closes the list
/// and then assigns, so the `>=` is split into the two.
fn at_close(p: &mut Parser<'_>, close: SyntaxKind) -> bool {
    if close == GT && p.at(GTEQ) {
        p.split_current(GT, EQ);
    }
    p.at(close)
}
