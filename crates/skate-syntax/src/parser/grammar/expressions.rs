//! Expressions.
//!
//! For now this parses only what declarations need: literals, names,
//! lambdas, template literals, parenthesised expressions and the
//! control-flow forms used in lambda bodies. Operators, calls and the rest
//! arrive with the full expression parser.

use super::*;
use crate::parser::grammar::items::block_statements;
use crate::parser::grammar::types::{param_list, ty};

/// Tokens that can start an expression.
const EXPR_FIRST: &[SyntaxKind] = &[
    INT_NUMBER,
    FRACTION_NUMBER,
    STRING,
    TRUE_KW,
    FALSE_KW,
    NULL_KW,
    IDENT,
    L_PAREN,
    L_BRACK,
    L_CURLY,
    MINUS,
    BANG,
    TRY_KW,
    MATCH_KW,
    TEMPLATE_START,
    RETURN_KW,
    FAIL_KW,
    BREAK_KW,
    CONTINUE_KW,
];

pub(super) fn at_expr_start(p: &Parser<'_>) -> bool {
    p.at_any(EXPR_FIRST)
}

/// Parses an expression; returns `false` (consuming nothing) if the
/// current token can't start one.
pub(super) fn expr(p: &mut Parser<'_>) -> bool {
    match p.current() {
        INT_NUMBER | FRACTION_NUMBER | STRING | TRUE_KW | FALSE_KW | NULL_KW => {
            let m = p.start();
            p.bump_any();
            m.complete(p, LITERAL);
        }
        IDENT => {
            let m = p.start();
            p.bump(IDENT);
            m.complete(p, NAME_REF);
        }
        L_PAREN if is_lambda(p) => lambda_expr(p),
        L_PAREN => {
            let m = p.start();
            p.bump(L_PAREN);
            if !expr(p) {
                p.error_expected("an expression");
            }
            p.expect(R_PAREN, "`)`");
            m.complete(p, PAREN_EXPR);
        }
        TEMPLATE_START => template_literal(p),
        RETURN_KW | FAIL_KW => {
            let kind = if p.at(RETURN_KW) {
                RETURN_EXPR
            } else {
                FAIL_EXPR
            };
            let m = p.start();
            p.bump_any();
            if at_expr_start(p) {
                expr(p);
            }
            m.complete(p, kind);
        }
        BREAK_KW | CONTINUE_KW => {
            let kind = if p.at(BREAK_KW) {
                BREAK_EXPR
            } else {
                CONTINUE_EXPR
            };
            let m = p.start();
            p.bump_any();
            m.complete(p, kind);
        }
        _ => return false,
    }
    true
}

/// `(` starts a lambda when its matching `)` is followed by `=>` (or by
/// `:` and a return type).
fn is_lambda(p: &Parser<'_>) -> bool {
    p.matching_offset(0)
        .is_some_and(|close| matches!(p.nth(close + 1), FAT_ARROW | COLON))
}

/// `(params): ReturnType => body`
fn lambda_expr(p: &mut Parser<'_>) {
    let m = p.start();
    param_list(p);
    if p.at(COLON) {
        let ret = p.start();
        p.bump(COLON);
        if !ty(p) {
            p.error_expected("a return type after `:`");
        }
        ret.complete(p, RET_TYPE);
    }
    if p.expect(FAT_ARROW, "`=>`") {
        if p.at(L_CURLY) {
            block_expr(p);
        } else if !expr(p) {
            p.error_expected("the function body after `=>`");
        }
    }
    m.complete(p, LAMBDA_EXPR);
}

/// `{ statements }`
pub(super) fn block_expr(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(L_CURLY);
    block_statements(p);
    p.expect(R_CURLY, "`}`");
    m.complete(p, BLOCK_EXPR);
}

fn template_literal(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(TEMPLATE_START);
    loop {
        match p.current() {
            TEMPLATE_TEXT => {
                let part = p.start();
                p.bump(TEMPLATE_TEXT);
                part.complete(p, TEMPLATE_FRAGMENT);
            }
            PLACEHOLDER => {
                let part = p.start();
                p.bump(PLACEHOLDER);
                part.complete(p, TEMPLATE_PLACEHOLDER);
            }
            HOLE_START => template_hole(p),
            TEMPLATE_END => {
                p.bump(TEMPLATE_END);
                break;
            }
            // The lexer already reported the unclosed template.
            _ => break,
        }
    }
    m.complete(p, TEMPLATE_LITERAL);
}

fn template_hole(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(HOLE_START);
    let had_expr = expr(p);
    if !had_expr && !p.at(ERROR) {
        p.error_expected("an expression in the hole");
    }
    if !p.at(HOLE_END) {
        // Skip the rest of the hole. Tokens the lexer flagged were already
        // reported; otherwise report once.
        if had_expr && !p.at(ERROR) && !p.at_any(&[TEMPLATE_END, EOF]) {
            p.error_expected("`}` to close the hole");
        }
        let junk = p.start();
        while !p.at_any(&[HOLE_END, TEMPLATE_END, EOF]) {
            p.bump_any();
        }
        junk.complete(p, ERROR);
    }
    p.eat(HOLE_END);
    m.complete(p, TEMPLATE_HOLE);
}
