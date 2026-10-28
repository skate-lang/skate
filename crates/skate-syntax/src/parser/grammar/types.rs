//! Types, type annotations and parameter lists.

use super::*;
use crate::parser::CompletedMarker;
use crate::parser::grammar::expressions::expr;
use crate::parser::grammar::items::opt_rename;
use crate::parser::grammar::patterns::declaration_pattern;

/// `: Type`, if present.
pub(super) fn opt_type_annotation(p: &mut Parser<'_>) {
    if !p.at(COLON) {
        return;
    }
    let m = p.start();
    p.bump(COLON);
    if !ty(p) {
        p.error_expected("a type after `:`");
    }
    m.complete(p, TYPE_ANNOTATION);
}

/// A type, including unions: `User | null`.
pub(super) fn ty(p: &mut Parser<'_>) -> bool {
    let Some(first) = postfix_type(p) else {
        return false;
    };
    if p.at(PIPE) {
        let m = first.precede(p);
        while p.eat(PIPE) {
            if postfix_type(p).is_none() {
                p.error_expected("a type after `|`");
                break;
            }
        }
        m.complete(p, UNION_TYPE);
    }
    true
}

/// A type with any number of `[]` suffixes.
fn postfix_type(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let mut ty = primary_type(p)?;
    while p.at(L_BRACK) && p.nth(1) == R_BRACK {
        let m = ty.precede(p);
        p.bump(L_BRACK);
        p.bump(R_BRACK);
        ty = m.complete(p, ARRAY_TYPE);
    }
    Some(ty)
}

fn primary_type(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let m = p.start();
    let kind = match p.current() {
        IDENT => {
            let name = p.start();
            p.bump(IDENT);
            name.complete(p, NAME_REF);
            if p.at(LT) {
                generic_args(p);
            }
            PATH_TYPE
        }
        TYPE_VAR => {
            p.bump(TYPE_VAR);
            opt_extends(p);
            TYPE_VAR_TYPE
        }
        TYPE_KW => {
            p.bump(TYPE_KW);
            opt_extends(p);
            META_TYPE
        }
        L_CURLY => {
            record_type_body(p);
            RECORD_TYPE
        }
        L_PAREN if is_function_type(p) => {
            param_list(p);
            p.expect(FAT_ARROW, "`=>`");
            if !ty(p) {
                p.error_expected("a return type after `=>`");
            }
            FUNCTION_TYPE
        }
        L_PAREN => {
            p.bump(L_PAREN);
            if !ty(p) {
                p.error_expected("a type");
            }
            p.expect(R_PAREN, "`)`");
            PAREN_TYPE
        }
        INT_NUMBER | FRACTION_NUMBER | STRING | TRUE_KW | FALSE_KW | NULL_KW => {
            let literal = p.start();
            p.bump_any();
            literal.complete(p, LITERAL);
            LITERAL_TYPE
        }
        _ => {
            m.abandon(p);
            return None;
        }
    };
    Some(m.complete(p, kind))
}

fn opt_extends(p: &mut Parser<'_>) {
    if p.eat(EXTENDS_KW) && !ty(p) {
        p.error_expected("a type after `extends`");
    }
}

fn generic_args(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, LT, GT, "type", ty);
    m.complete(p, GENERIC_ARG_LIST);
}

/// `(…) =>` starts a function type; anything else in parentheses is a
/// parenthesised type.
fn is_function_type(p: &Parser<'_>) -> bool {
    p.matching_offset(0)
        .is_some_and(|close| p.nth(close + 1) == FAT_ARROW)
}

fn record_type_body(p: &mut Parser<'_>) {
    delimited(p, L_CURLY, R_CURLY, "record field", |p| {
        let field = p.start();
        p.eat(CONSTANT_KW);
        if !name_or_keyword(p, NAME) {
            field.abandon(p);
            return false;
        }
        opt_type_annotation(p);
        field.complete(p, RECORD_TYPE_FIELD);
        true
    });
}

/// `(id: integer, role as userRole: Role = 'member', $Row: type)`
pub(super) fn param_list(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, L_PAREN, R_PAREN, "parameter", |p| {
        let param = p.start();
        if !declaration_pattern(p) {
            param.abandon(p);
            return false;
        }
        opt_rename(p);
        opt_type_annotation(p);
        if p.at(EQ) {
            let default = p.start();
            p.bump(EQ);
            if !expr(p) {
                p.error_expected("a default value after `=`");
            }
            default.complete(p, DEFAULT);
        }
        param.complete(p, PARAM);
        true
    });
    m.complete(p, PARAM_LIST);
}
