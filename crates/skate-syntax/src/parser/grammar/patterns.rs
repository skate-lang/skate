//! Patterns: what a declaration, parameter or `match` arm binds.

use super::*;
use crate::parser::grammar::items::opt_rename;

/// `user`, `@add`, `$Row`, `Circle.fromDiameter`, `{ id, email as address,
/// ...rest }`, `[first, second]`.
pub(super) fn pattern(p: &mut Parser<'_>) -> bool {
    match p.current() {
        L_CURLY => record_pat(p),
        L_BRACK => array_pat(p),
        DOT3 => rest_pat(p),
        IDENT if p.nth(1) == DOT => assoc_pat(p),
        _ => {
            let m = p.start();
            if !name(p) {
                m.abandon(p);
                return false;
            }
            m.complete(p, IDENT_PAT);
        }
    }
    true
}

/// What a declaration, parameter or loop variable binds. A rest pattern
/// (`...rest`) only goes inside `{ }` or `[ ]`; on its own it's parsed
/// and reported.
pub(super) fn declaration_pattern(p: &mut Parser<'_>) -> bool {
    // `$Row: type` declares a type parameter; any other `$name` is PHP's.
    if p.at(TYPE_VAR) && !(p.nth(1) == COLON && p.nth(2) == TYPE_KW) {
        dollar_name_habit(p);
    }
    if p.at(DOT3) {
        let range = p.current_range();
        p.error(
            SyntaxError::new(
                "E0136",
                "`...` only goes inside `{ }` or `[ ]` patterns",
                range.clone(),
                "rest pattern on its own",
            )
            .note("A rest pattern collects the remaining fields or elements: `constant { id, ...others } = user;`. Skate has no rest parameters; take an array instead: `(items: string[]) => …`.")
            .fix("remove the `...`", range, "", false),
        );
    }
    pattern(p)
}

fn assoc_pat(p: &mut Parser<'_>) {
    let m = p.start();
    let type_name = p.start();
    p.bump(IDENT);
    type_name.complete(p, NAME_REF);
    p.bump(DOT);
    if !name_or_keyword(p, NAME) {
        p.error_expected("a name after `.`");
    }
    m.complete(p, ASSOC_PAT);
}

fn record_pat(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, L_CURLY, R_CURLY, "field", |p| {
        let field = p.start();
        if p.at(DOT3) {
            rest_pat(p);
        } else if !name_or_keyword(p, NAME_REF) {
            field.abandon(p);
            return false;
        } else {
            opt_rename(p);
        }
        field.complete(p, RECORD_PAT_FIELD);
        true
    });
    m.complete(p, RECORD_PAT);
}

fn array_pat(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, L_BRACK, R_BRACK, "pattern", pattern);
    m.complete(p, ARRAY_PAT);
}

fn rest_pat(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(DOT3);
    if !name(p) {
        p.error_expected("a name after `...`");
    }
    m.complete(p, REST_PAT);
}
