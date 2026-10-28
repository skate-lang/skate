//! The file, statements and declarations.

use super::*;
use crate::parser::grammar::expressions::expr;
use crate::parser::grammar::patterns::pattern;
use crate::parser::grammar::types::{opt_type_annotation, ty};

pub(crate) fn source_file(p: &mut Parser<'_>) {
    let m = p.start();
    while !p.at_eof() {
        statement(p);
    }
    m.complete(p, SOURCE_FILE);
}

/// One statement or declaration.
pub(super) fn statement(p: &mut Parser<'_>) {
    match p.current() {
        IMPORT_KW => import_decl(p),
        TYPE_KW => type_decl(p, None),
        CONSTANT_KW | MUTABLE_KW => binding_decl(p, None),
        EXPORT_KW => export(p),
        SEMICOLON => {
            let range = p.current_range();
            p.error(
                SyntaxError::new(
                    "E0106",
                    "unexpected `;`",
                    range.clone(),
                    "nothing to end here",
                )
                .fix("remove it", range, "", true),
            );
            let m = p.start();
            p.bump(SEMICOLON);
            m.complete(p, ERROR);
        }
        R_CURLY => p.err_and_bump("unmatched `}`"),
        IDENT if habit_declaration(p) => {}
        _ if expressions::at_expr_start(p) => expr_stmt(p),
        _ => p.err_and_bump("expected a declaration or statement"),
    }
}

fn export(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(EXPORT_KW);
    match p.current() {
        TYPE_KW => type_decl(p, Some(m)),
        CONSTANT_KW | MUTABLE_KW => binding_decl(p, Some(m)),
        _ => {
            p.error(
                SyntaxError::new(
                    "E0107",
                    format!(
                        "`export` must be followed by a declaration, found {}",
                        p.describe_current()
                    ),
                    p.current_range(),
                    "expected `constant`, `mutable` or `type`",
                )
                .note("Only `constant`, `mutable` and `type` declarations can be exported."),
            );
            m.complete(p, ERROR);
        }
    }
}

/// `const x = …`, `let x = …`, `var x = …`, `function f(…)`: habits from
/// other languages, parsed as the Skate declaration with an explanation.
fn habit_declaration(p: &mut Parser<'_>) -> bool {
    let word = p.nth_text(0);
    let followed_by_name = matches!(p.nth(1), IDENT | L_CURLY | L_BRACK);
    let (replacement, mechanical, note) = match word {
        "const" if followed_by_name => (
            "constant",
            true,
            "Skate spells out `constant` for values that never change.",
        ),
        "let" | "var" if followed_by_name => (
            "mutable",
            false,
            "Skate uses `mutable` for bindings that can be reassigned and `constant` for those that can't. Pick `constant` if the value never changes.",
        ),
        "function" if p.nth(1) == IDENT => (
            "constant",
            false,
            "Skate has no `function` keyword: functions are constants holding a lambda, `constant name = (params): ReturnType => { … };`.",
        ),
        _ => return false,
    };
    let range = p.current_range();
    let mut error = SyntaxError::new(
        "E0104",
        format!("`{word}` isn't a Skate keyword"),
        range.clone(),
        format!("use `{replacement}`"),
    )
    .note(note);
    if word == "function" {
        // Rewriting a JavaScript function needs a person: explain, then skip
        // it whole (up to the end of its body).
        p.error(error);
        let m = p.start();
        while !p.at_eof() && !p.at(L_CURLY) && !p.at_any(STMT_RECOVERY) {
            p.bump_any();
        }
        if p.at(L_CURLY) {
            super::bump_group(p);
        }
        m.complete(p, ERROR);
        return true;
    }
    error = error.fix(
        format!("write `{replacement}`"),
        range,
        replacement,
        mechanical,
    );
    p.error(error);
    // The habit word stands where `constant`/`mutable` would.
    let m = p.start();
    p.bump(IDENT);
    binding_decl_after_keyword(p, m);
    true
}

fn import_decl(p: &mut Parser<'_>) {
    let errors_before = p.error_count();
    let m = p.start();
    p.bump(IMPORT_KW);

    let path = p.start();
    if !super::name_or_keyword(p, NAME) {
        p.error_expected("a file path, like `lib.users`");
    }
    while p.at(DOT) {
        p.bump(DOT);
        if !super::name_or_keyword(p, NAME) {
            p.error_expected("a name after `.`");
            break;
        }
    }
    path.complete(p, IMPORT_PATH);

    match p.current() {
        L_BRACK => import_list(p, L_BRACK, R_BRACK),
        L_CURLY => {
            let open = p.current_range();
            let close = p
                .matching_offset(0)
                .map(|offset| p.nth_range(offset))
                .unwrap_or(open.clone());
            let mut error = SyntaxError::new(
                "E0102",
                "imported names go in square brackets",
                open.clone(),
                "use `[` here",
            )
            .note("Skate writes the names after the path in square brackets: `import lib.users [User, findUser];`.");
            error.fixes.push(crate::error::Fix {
                message: "use square brackets".to_string(),
                edits: vec![(open, "[".to_string()), (close, "]".to_string())],
                mechanical: true,
            });
            p.error(error);
            import_list(p, L_CURLY, R_CURLY);
        }
        _ => {
            p.error(
                SyntaxError::new(
                    "E0100",
                    format!(
                        "expected the imported names in `[ ]`, found {}",
                        p.describe_current()
                    ),
                    if p.at(SEMICOLON) || p.at_eof() {
                        p.after_previous()
                    } else {
                        p.current_range()
                    },
                    "expected `[`",
                )
                .note("Every import lists the names it uses, even just one: `import lib.users [User];`. There are no wildcard imports."),
            );
        }
    }
    semicolon(p, errors_before);
    m.complete(p, IMPORT_DECL);
}

fn import_list(p: &mut Parser<'_>, open: SyntaxKind, close: SyntaxKind) {
    let m = p.start();
    delimited(p, open, close, "imported name", |p| {
        if !p.at_any(&[IDENT, HOOK_NAME]) {
            return false;
        }
        let item = p.start();
        let name = p.start();
        p.bump_any();
        name.complete(p, NAME_REF);
        opt_rename(p);
        item.complete(p, IMPORT_ITEM);
        true
    });
    m.complete(p, IMPORT_LIST);
}

/// `as name`
pub(super) fn opt_rename(p: &mut Parser<'_>) {
    if !p.at(AS_KW) {
        return;
    }
    let m = p.start();
    p.bump(AS_KW);
    if !name(p) {
        p.error_expected("a new name after `as`");
    }
    m.complete(p, RENAME);
}

fn type_decl(p: &mut Parser<'_>, export: Option<crate::parser::Marker>) {
    let errors_before = p.error_count();
    let m = export.unwrap_or_else(|| p.start());
    p.bump(TYPE_KW);
    if !name(p) {
        p.error_expected("a type name");
    }
    if p.at(LT) {
        let params = p.start();
        delimited(p, LT, GT, "type variable", |p| {
            if !p.at(TYPE_VAR) {
                return false;
            }
            let param = p.start();
            p.bump(TYPE_VAR);
            param.complete(p, GENERIC_PARAM);
            true
        });
        params.complete(p, GENERIC_PARAM_LIST);
    }
    if p.at(EXTENDS_KW) {
        let clause = p.start();
        p.bump(EXTENDS_KW);
        loop {
            if !ty(p) {
                p.error_expected("a type to extend");
                break;
            }
            if !p.eat(COMMA) {
                break;
            }
        }
        clause.complete(p, EXTENDS_CLAUSE);
    }
    if p.expect(EQ, "`=`") {
        if !ty(p) {
            p.error_expected("a type after `=`");
        }
    } else if p.at(L_CURLY) {
        // `type User { … }`: parse the body anyway.
        ty(p);
    }
    semicolon(p, errors_before);
    m.complete(p, TYPE_DECL);
}

fn binding_decl(p: &mut Parser<'_>, export: Option<crate::parser::Marker>) {
    let m = export.unwrap_or_else(|| p.start());
    p.bump_any(); // `constant` or `mutable`
    binding_decl_after_keyword(p, m);
}

fn binding_decl_after_keyword(p: &mut Parser<'_>, m: crate::parser::Marker) {
    let errors_before = p.error_count();
    if p.at_any(&[IDENT, HOOK_NAME, TYPE_VAR, L_CURLY, L_BRACK]) || p.current().is_reserved() {
        pattern(p);
    } else {
        p.error_expected("a name for the declaration");
    }
    opt_type_annotation(p);
    if p.expect(EQ, "`=` and a value") && !expr(p) {
        p.error_expected("a value after `=`");
    }
    if p.error_count() > errors_before {
        super::skip_to_statement_end(p);
    }
    semicolon(p, errors_before);
    m.complete(p, BINDING_DECL);
}

fn expr_stmt(p: &mut Parser<'_>) {
    let errors_before = p.error_count();
    let m = p.start();
    let block_like = p.at(MATCH_KW);
    if !expr(p) {
        // Always consume something, so the statement loop moves on.
        m.abandon(p);
        p.err_and_bump("expected a declaration or statement");
        return;
    }
    if block_like && !p.at(SEMICOLON) {
        m.complete(p, EXPR_STMT);
        return;
    }
    semicolon(p, errors_before);
    m.complete(p, EXPR_STMT);
}

/// A `{ … }` block of statements.
pub(super) fn block_statements(p: &mut Parser<'_>) {
    while !p.at(R_CURLY) && !p.at_eof() {
        statement(p);
    }
}
