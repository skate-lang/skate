//! Expressions: a Pratt parser over the decided precedence table, plus
//! the primary forms (literals, names, lambdas, objects, arrays, `match`,
//! templates, control flow).
//!
//! Binding powers, tighter last:
//!
//! | operators                   | left | right |                         |
//! |-----------------------------|------|-------|-------------------------|
//! | ternary `(c) ? a : b`       | 2    | 3     | condition in parentheses |
//! | `\|\|`                      | 4    | 5     |                         |
//! | `&&`                        | 6    | 7     |                         |
//! | `==` `!=`                   | 8    | 9     |                         |
//! | `<` `<=` `>` `>=` `is`      | 10   | 11    | not chainable           |
//! | `??`                        | 13   | 12    | right-associative; not mixed with `&&` `\|\|` or comparisons |
//! | `+` `-`                     | 14   | 15    |                         |
//! | `*` `/` `%`                 | 16   | 17    |                         |
//! | prefix `-` `try`            |      | 18    |                         |
//! | postfix `()` `.` `[]` `?.`  | 19   |       |                         |

use std::ops::Range;

use super::*;
use crate::error::Fix;
use crate::parser::grammar::items::block_statements;
use crate::parser::grammar::patterns::pattern;
use crate::parser::grammar::types::{param_list, ty};
use crate::parser::{CompletedMarker, Marker};

/// Tokens that can start an expression.
const EXPR_FIRST: &[SyntaxKind] = &[
    INT_NUMBER,
    FRACTION_NUMBER,
    STRING,
    TRUE_KW,
    FALSE_KW,
    NULL_KW,
    IDENT,
    TYPE_VAR,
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
    NEW_KW,
];

const PREFIX_BP: u8 = 18;

pub(super) fn at_expr_start(p: &Parser<'_>) -> bool {
    p.at_any(EXPR_FIRST)
}

/// Whether the token after the current one starts an expression without
/// making the current one a call (`echo 'hi'`, not `print('hi')`).
pub(super) fn at_expr_start_after(p: &Parser<'_>) -> bool {
    EXPR_FIRST.contains(&p.nth(1)) && p.nth(1) != L_PAREN
}

/// The result of parsing an expression: its node and, if its top level is
/// an unparenthesised binary operator, that operator (for the rules about
/// mixing operators).
#[derive(Clone, Copy)]
pub(super) struct Parsed {
    pub(super) marker: CompletedMarker,
    top_op: Option<SyntaxKind>,
    /// Where that operator ends, so its right operand can be found.
    top_op_end: usize,
}

/// Parses an expression; returns `false` (consuming nothing) if the
/// current token can't start one.
pub(super) fn expr(p: &mut Parser<'_>) -> bool {
    expr_bp(p, 0).is_some()
}

fn infix_bp(kind: SyntaxKind) -> Option<(u8, u8)> {
    Some(match kind {
        // Right-associative, as `??` is: a ternary in the third part is
        // read as that part (`a ? b : (c ? d : e)`), so a refused nesting
        // is checked as it reads, and no type error follows E0115.
        QUESTION => (2, 2),
        PIPE2 => (4, 5),
        AMP2 => (6, 7),
        EQ2 | NEQ => (8, 9),
        LT | LTEQ | GT | GTEQ | IS_KW => (10, 11),
        QUESTION2 => (13, 12),
        PLUS | MINUS => (14, 15),
        STAR | SLASH | PERCENT => (16, 17),
        _ => return None,
    })
}

fn is_relational(kind: SyntaxKind) -> bool {
    matches!(kind, LT | LTEQ | GT | GTEQ | IS_KW)
}

fn is_logical(kind: SyntaxKind) -> bool {
    matches!(kind, AMP2 | PIPE2)
}

pub(super) fn expr_bp(p: &mut Parser<'_>, min_bp: u8) -> Option<Parsed> {
    let start = p.current_range().start;
    let lhs = prefix_or_primary(p)?;
    Some(operator_loop(p, lhs, start, min_bp))
}

/// Applies infix operators (and the ternary) to `lhs` while they bind at
/// least as tightly as `min_bp`. `start` is where `lhs` begins.
fn operator_loop(p: &mut Parser<'_>, mut lhs: Parsed, start: usize, min_bp: u8) -> Parsed {
    loop {
        let op = p.current();
        if matches!(op, PLUS | MINUS) && p.nth(1) == op && touching(p, 0, 1) {
            increment_habit(p, op);
            continue;
        }
        if op == QUESTION && !ternary_follows(p) && ends_expression(p.nth(1)) {
            postfix_question_habit(p, start);
            continue;
        }
        if op == AS_KW {
            cast_habit(p, lhs.marker);
            continue;
        }
        // An operator from another language (`and`, `<>`, `?:`, …) stands
        // in for the Skate operator it would be.
        let foreign = foreign_operator(p);
        let op = foreign.map_or(op, |foreign| foreign.skate);
        let Some((left_bp, right_bp)) = infix_bp(op) else {
            break;
        };
        if left_bp < min_bp {
            break;
        }
        if let Some(foreign) = foreign {
            foreign_operator_habit(p, foreign);
        }
        if op == QUESTION {
            lhs = ternary(p, lhs, start, right_bp);
            continue;
        }
        let op_range = p.current_range();
        check_operator_mix(p, lhs.top_op, Some(lhs.top_op_end), op, &op_range);
        let m = lhs.marker.precede(p);
        let triple = matches!(op, EQ2 | NEQ) && p.nth(1) == EQ && touching(p, 0, 1);
        if let Some(foreign) = foreign {
            let junk = p.start();
            for _ in 0..foreign.tokens {
                p.bump_any();
            }
            junk.complete(p, ERROR);
        } else {
            p.bump(op);
        }
        if triple {
            triple_equals_habit(p, op);
        }
        if op == IS_KW {
            is_rhs(p);
            lhs = Parsed {
                marker: m.complete(p, IS_EXPR),
                top_op: Some(op),
                top_op_end: op_range.end,
            };
            continue;
        }
        match expr_bp(p, right_bp) {
            Some(rhs) => check_operator_mix(p, rhs.top_op, None, op, &op_range),
            None => p.error_expected(&format!(
                "an expression after `{}`",
                op.fixed_text().unwrap_or("")
            )),
        }
        lhs = Parsed {
            marker: m.complete(p, BIN_EXPR),
            top_op: Some(op),
            top_op_end: op_range.end,
        };
    }
    lhs
}

/// `(condition)` after `if` or `while`, where an `is` test may bind a name.
pub(super) fn condition(p: &mut Parser<'_>) {
    condition_with(p, true);
}

/// `(condition)` after a postfix `if`. A binding there would be used
/// before it appears (`return user.email if (x is user: User);`), so it
/// isn't allowed.
pub(super) fn postfix_condition(p: &mut Parser<'_>) {
    condition_with(p, false);
}

fn condition_with(p: &mut Parser<'_>, bindings: bool) {
    // `if` or `while`, for the messages.
    let keyword = p.previous_text();
    let m = p.start();
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = bindings;
    p.ternary_depth = 0;
    if p.at(L_PAREN) {
        let close = open_paren(p);
        if !expr(p) {
            p.error_expected("a condition");
        }
        close_paren(p, close);
    } else {
        let start = p.current_range().start;
        if expr(p) {
            let end = p.after_previous().end;
            let mut error = SyntaxError::new(
                "E0123",
                "a condition must be in parentheses",
                start..end,
                "needs parentheses",
            )
            .note(if bindings {
                format!("Write `{keyword} (condition) {{ … }}`.")
            } else {
                "Write `return x if (condition);`.".to_string()
            });
            error.fixes.push(Fix {
                message: "add parentheses".to_string(),
                edits: vec![(start..start, "(".to_string()), (end..end, ")".to_string())],
                mechanical: true,
            });
            p.error(error);
        } else {
            p.error_expected("a condition in parentheses");
        }
    }
    (p.bindings_allowed, p.ternary_depth) = saved;
    m.complete(p, CONDITION);
}

/// A `match` at the start of a statement. It's the statement form (block
/// arms, no `;`) unless its `}` is followed by `.` or `?.`, which makes it
/// an expression that carries on (`match (env) { … }.info('x');`).
/// Returns whether it turned out to be an expression (and so needs `;`).
pub(super) fn match_at_statement_start(p: &mut Parser<'_>) -> bool {
    let start = p.current_range().start;
    let m = p.start();
    let arms = match_body(p);
    let marker = m.complete(p, MATCH_EXPR);
    if p.at_any(&[DOT, QUESTION_DOT]) {
        let lhs = postfix(p, marker, start);
        operator_loop(
            p,
            Parsed {
                marker: lhs,
                top_op: None,
                top_op_end: 0,
            },
            start,
            0,
        );
        return true;
    }
    for arm in arms.iter().filter(|arm| !arm.block) {
        let mut error = SyntaxError::new(
            "E0129",
            "the arms of a `match` statement are blocks",
            arm.body.clone(),
            "expected `{ … }`",
        )
        .note("When a `match` is a statement, each arm is a block. To produce a value, use the `match` as an expression: `constant label = match (x) { … };`.");
        error.fixes.push(Fix {
            message: "wrap the arm in a block".to_string(),
            edits: vec![
                (arm.body.start..arm.body.start, "{ ".to_string()),
                (arm.body.end..arm.body.end, "; }".to_string()),
            ],
            mechanical: true,
        });
        p.error(error);
    }
    false
}

/// Whether tokens `a` and `b` ahead are adjacent (no space between).
fn touching(p: &Parser<'_>, a: usize, b: usize) -> bool {
    p.nth_range(a).end == p.nth_range(b).start
}

/// Reports `??` mixed with `&&`/`||` or a comparison, and chained
/// comparisons, without parentheses. `op_range` is where `op` is, and
/// `operand_op_end` where the left operand's own operator ends.
fn check_operator_mix(
    p: &mut Parser<'_>,
    operand_op: Option<SyntaxKind>,
    operand_op_end: Option<usize>,
    op: SyntaxKind,
    op_range: &Range<usize>,
) {
    let Some(inner) = operand_op else {
        return;
    };
    let other = match (op, inner) {
        (QUESTION2, other) | (other, QUESTION2) => other,
        _ => {
            if is_relational(op) && is_relational(inner) {
                let mut error = SyntaxError::new(
                    "E0113",
                    "comparisons can't be chained",
                    op_range.clone(),
                    "second comparison",
                )
                .note("`a < b < c` would compare a boolean with `c`.");
                // `a < b < c` becomes `a < b && b < c`.
                let middle = operand_op_end
                    .map(|end| p.text_at(end..op_range.start).trim())
                    .filter(|middle| !middle.is_empty() && !middle.contains('\n'));
                error = match middle {
                    Some(middle) => error.fix(
                        "compare each pair, joined with `&&`",
                        op_range.start..op_range.start,
                        format!("&& {middle} "),
                        false,
                    ),
                    None => error.help("compare each pair, joined with `&&`: `a < b && b < c`"),
                };
                p.error(error);
            }
            return;
        }
    };
    let text = other.fixed_text().unwrap_or("");
    let note = if other == IS_KW {
        "`a ?? b is User` could mean `(a ?? b) is User` or `a ?? (b is User)`; Skate makes you say which.".to_string()
    } else if is_logical(other) {
        format!(
            "`a ?? b {text} c` could mean `(a ?? b) {text} c` or `a ?? (b {text} c)`; Skate makes you say which."
        )
    } else if is_relational(other) || matches!(other, EQ2 | NEQ) {
        format!(
            "`x ?? 0 {text} 5` means `(x ?? 0) {text} 5` in Skate, but `x ?? (0 {text} 5)` in PHP and JavaScript; Skate makes you say which."
        )
    } else {
        return;
    };
    p.error(
        SyntaxError::new(
            "E0111",
            format!("`??` can't be mixed with `{text}` without parentheses"),
            op_range.clone(),
            "add parentheses to show which goes first",
        )
        .note(note),
    );
}

fn prefix_or_primary(p: &mut Parser<'_>) -> Option<Parsed> {
    let parsed = match p.current() {
        TRY_KW if p.nth(1) == L_CURLY => try_catch_habit(p),
        MINUS | TRY_KW => {
            let m = p.start();
            p.bump_any();
            if expr_bp(p, PREFIX_BP).is_none() {
                p.error_expected("an expression");
            }
            m.complete(p, PREFIX_EXPR)
        }
        BANG => not_habit(p),
        // `await load()`, `async () => …`: dropped, with an explanation.
        kind if kind.is_reserved()
            && matches!(p.nth_text(0), "await" | "async")
            && EXPR_FIRST.contains(&p.nth(1)) =>
        {
            async_habit(p);
            return prefix_or_primary(p);
        }
        IDENT if p.nth_text(0) == "not" && at_expr_start_after(p) => not_habit(p),
        NEW_KW => new_habit(p),
        RETURN_KW | FAIL_KW => {
            let kind = if p.at(RETURN_KW) {
                RETURN_EXPR
            } else {
                FAIL_EXPR
            };
            let m = p.start();
            p.bump_any();
            // The operand takes everything to its right:
            // `x ?? return y + 1` returns `y + 1`.
            if at_expr_start(p) {
                expr_bp(p, 0);
            }
            m.complete(p, kind)
        }
        BREAK_KW | CONTINUE_KW => {
            let kind = if p.at(BREAK_KW) {
                BREAK_EXPR
            } else {
                CONTINUE_EXPR
            };
            let m = p.start();
            p.bump_any();
            m.complete(p, kind)
        }
        _ => {
            let start = p.current_range().start;
            let primary = primary(p)?;
            postfix(p, primary, start)
        }
    };
    Some(Parsed {
        marker: parsed,
        top_op: None,
        top_op_end: 0,
    })
}

fn primary(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let m = p.start();
    let kind = match p.current() {
        INT_NUMBER | FRACTION_NUMBER | STRING | TRUE_KW | FALSE_KW | NULL_KW => {
            p.bump_any();
            LITERAL
        }
        // `x => x + 1`: a parameter without parentheses.
        IDENT if p.nth(1) == FAT_ARROW => return Some(bare_parameter_habit(p, m)),
        // `function (x) { … }`: an anonymous JavaScript function.
        IDENT if p.nth_text(0) == "function" && p.nth(1) == L_PAREN => {
            m.abandon(p);
            return Some(function_expression_habit(p));
        }
        IDENT => {
            let regex = p.nth_text(0) == "regex";
            p.bump(IDENT);
            let name = m.complete(p, NAME_REF);
            // A name followed by a template labels it (`` sql`…` ``, also
            // with a space): nothing else can follow a name that way.
            if p.at(TEMPLATE_START) {
                let template = name.precede(p);
                if regex {
                    regex_template_body(p);
                } else {
                    template_body(p);
                }
                return Some(template.complete(p, TEMPLATE_LITERAL));
            }
            return Some(name);
        }
        // `constant f = @add;`: hooks aren't values.
        HOOK_NAME => {
            p.error(
                SyntaxError::new(
                    "E0156",
                    "hooks can't be used as values",
                    p.current_range(),
                    "hook",
                )
                .note(hook_note(p.nth_text(0)))
                .note("The language calls hooks for you; they're never called or passed by name."),
            );
            p.bump(HOOK_NAME);
            ERROR
        }
        // Type variables only stand for values as arguments (handled
        // there); anywhere else this is PHP's `$name`.
        TYPE_VAR => {
            dollar_name_habit(p);
            p.bump(TYPE_VAR);
            ERROR
        }
        L_PAREN if is_lambda(p) => {
            m.abandon(p);
            return Some(lambda_expr(p, false));
        }
        L_PAREN => {
            let open = p.current_range().start;
            p.bump(L_PAREN);
            let saved = p.bindings_allowed;
            p.bindings_allowed = false;
            let saved_depth = std::mem::replace(&mut p.ternary_depth, 0);
            let inner_start = p.current_range().start;
            match expr_bp(p, 0) {
                None => p.error_expected("an expression"),
                // Parentheses don't make a nested ternary allowed: the
                // ternary they hold is found through them.
                Some(inner) if is_ternary(p, inner, inner_start) => {
                    p.paren_ternaries.insert(open);
                }
                Some(_) => {}
            }
            p.bindings_allowed = saved;
            p.ternary_depth = saved_depth;
            p.expect(R_PAREN, "`)`");
            PAREN_EXPR
        }
        // Python's `{1, 2, 3}` and `{1: 'a'}`: a value where a record
        // has a field name.
        L_CURLY if value_keyed_braces(p).is_some() => {
            value_keyed_braces_habit(p);
            ERROR
        }
        L_CURLY => {
            object_body(p);
            OBJECT_EXPR
        }
        L_BRACK => {
            delimited(p, L_BRACK, R_BRACK, "element", element);
            ARRAY_EXPR
        }
        MATCH_KW => {
            // A block arm here is allowed when it ends by leaving, which
            // the checker decides.
            match_body(p);
            MATCH_EXPR
        }
        TEMPLATE_START => {
            template_body(p);
            TEMPLATE_LITERAL
        }
        _ => {
            m.abandon(p);
            return None;
        }
    };
    Some(m.complete(p, kind))
}

/// Calls, field access, indexing and null-safe access, applied to `lhs`.
/// Calls, member reads and indexing after `lhs`, which starts at `start`.
fn postfix(p: &mut Parser<'_>, mut lhs: CompletedMarker, start: usize) -> CompletedMarker {
    loop {
        lhs = match p.current() {
            // `a.@add(b)`: hooks aren't called by name.
            DOT if p.nth(1) == HOOK_NAME => {
                hook_call_habit(p, start);
                let m = lhs.precede(p);
                p.bump(DOT);
                p.bump(HOOK_NAME);
                m.complete(p, FIELD_EXPR)
            }
            L_PAREN => {
                let m = lhs.precede(p);
                arg_list(p);
                m.complete(p, CALL_EXPR)
            }
            LT if looks_like_type_arguments(p) => type_arguments_habit(p, lhs),
            DOT | QUESTION_DOT if p.current() == QUESTION_DOT && p.nth(1) == L_BRACK => {
                index_expr(p, lhs, true)
            }
            // PHP's `user->name` and `User::create()`.
            MINUS if p.nth(1) == GT && touching(p, 0, 1) => member_operator_habit(p, lhs),
            COLON if p.nth(1) == COLON && touching(p, 0, 1) => member_operator_habit(p, lhs),
            // PHP's `s .= 'b'`: the `=` is left for the assignment.
            DOT if p.nth(1) == EQ && touching(p, 0, 1) => {
                append_habit(p);
                return lhs;
            }
            // `0..count`: a range, which Skate doesn't have. (`0..3` is
            // the lexer's, which reads `.3` as a number.)
            DOT if p.nth(1) == DOT && touching(p, 0, 1) => return range_habit(p, lhs),
            // PHP's `'a' . 'b'` and `greeting . name`: a value after the
            // `.`, or spaces on both sides (a member read never has them;
            // a chain broken across lines has the `.` touching the name).
            // (`point.5`, all touching, is a mistyped field read instead.)
            DOT if (matches!(p.nth(1), STRING | TEMPLATE_START | L_PAREN | L_BRACK)
                || (matches!(p.nth(1), INT_NUMBER | FRACTION_NUMBER)
                    && !(p.after_previous().end == p.current_range().start
                        && touching(p, 0, 1))))
                || (p.after_previous().end < p.current_range().start && !touching(p, 0, 1)) =>
            {
                concat_habit(p, lhs)
            }
            DOT | QUESTION_DOT => {
                let m = lhs.precede(p);
                p.bump_any();
                // `0..3`: the lexer reported the range, whose second
                // `.` it read as the start of a number.
                if p.at(FRACTION_NUMBER) && p.nth_text(0).starts_with('.') {
                    let junk = p.start();
                    p.bump_any();
                    junk.complete(p, ERROR);
                } else if !name_or_keyword(p, NAME_REF) {
                    p.error_expected("a field or function name");
                }
                m.complete(p, FIELD_EXPR)
            }
            L_BRACK => index_expr(p, lhs, false),
            _ => return lhs,
        };
    }
}

fn index_expr(p: &mut Parser<'_>, lhs: CompletedMarker, null_safe: bool) -> CompletedMarker {
    // `items` in `items[]`, when the indexed thing is a plain name.
    let name = (lhs.kind(p) == NAME_REF && !null_safe).then(|| p.previous_text());
    let m = lhs.precede(p);
    if null_safe {
        p.bump(QUESTION_DOT);
    }
    p.bump(L_BRACK);
    if p.at(R_BRACK) {
        empty_index(p, name);
    } else if !expr(p) {
        p.error_expected("an index or key");
    }
    p.expect(R_BRACK, "`]`");
    m.complete(p, INDEX_EXPR)
}

/// `items[]`: explains it by what it most likely meant. `name` is the
/// indexed name, if it's a plain name.
fn empty_index(p: &mut Parser<'_>, name: Option<&str>) {
    let label = name.unwrap_or("items");
    let (note, help) = if p.nth(1) == EQ {
        (
            format!("`{label}[] = value` is PHP's way to append."),
            format!("append with `{label}.push(value);`, on a `mutable` binding"),
        )
    } else if name.is_some_and(|name| name.starts_with(|c: char| c.is_ascii_uppercase())) {
        (
            format!(
                "`{label}[]` is a type. A type can stand in for a value only as an argument to a function that takes one."
            ),
            format!(
                "pass the type to a function that takes one, such as `db.fetchAll({label}, query)`"
            ),
        )
    } else {
        (
            String::from("Indexing reads one item, so it needs the index or key to read."),
            format!("put the index or key between the brackets: `{label}[0]`, `{label}['key']`"),
        )
    };
    p.error(
        SyntaxError::new(
            "E0151",
            "expected an index or key inside `[ ]`",
            p.current_range(),
            "nothing to index with",
        )
        .note(note)
        .help(help),
    );
}

/// Whether `kind` can follow a complete expression without an operator
/// between: after `f()?`, it tells Rust's postfix `?` from a ternary
/// missing its `:` (`(a) ? b;`).
fn ends_expression(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SEMICOLON
            | R_PAREN
            | R_BRACK
            | R_CURLY
            | COMMA
            | DOT
            | QUESTION_DOT
            | INTERPOLATION_END
            | EOF
    )
}

/// `(params): ReturnType => body`
/// `(…) =>`, `(…): T =>`, or `(…) {` (a lambda missing its `=>`: a group
/// followed by a block is never anything else).
fn is_lambda(p: &Parser<'_>) -> bool {
    let Some(close) = p.matching_offset(0) else {
        return false;
    };
    match p.nth(close + 1) {
        FAT_ARROW | L_CURLY => true,
        // `(…): T =>`, unless the `:` is a ternary's: `(c) ? (a) : b`.
        COLON => return_type_follows(p, close + 2),
        _ => false,
    }
}

/// Whether the tokens from `n` on are a return type followed by `=>` (or
/// by a block, outside a ternary's then-branch, where `: {` could start
/// an object literal).
fn return_type_follows(p: &Parser<'_>, mut n: usize) -> bool {
    // Type arguments, `Result<User, Error>`, aren't in the bracket table.
    let mut angles = 0usize;
    loop {
        match p.nth(n) {
            LT => angles += 1,
            GT if angles > 0 => angles -= 1,
            COMMA if angles > 0 => {}
            FAT_ARROW => return true,
            L_CURLY => {
                let Some(close) = p.matching_offset(n) else {
                    return false;
                };
                // A record return type, `(x): { id: integer } => …`.
                if p.nth(close + 1) == FAT_ARROW {
                    return true;
                }
                return p.ternary_depth == 0;
            }
            L_PAREN | L_BRACK => match p.matching_offset(n) {
                Some(close) => n = close,
                None => return false,
            },
            EOF | SEMICOLON | COMMA | COLON | QUESTION | R_PAREN | R_BRACK | R_CURLY
            | INTERPOLATION_END => {
                return false;
            }
            _ => {}
        }
        n += 1;
    }
}

/// `(params): ReturnType => body`. `arrow_explained` when a habit already
/// reported the missing `=>` (`function (x) { … }`).
fn lambda_expr(p: &mut Parser<'_>, arrow_explained: bool) -> CompletedMarker {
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
    if p.at(L_CURLY) {
        if !arrow_explained {
            let at = p.after_previous().end;
            p.error(
                SyntaxError::new(
                    "E0141",
                    "a lambda needs `=>` before its body",
                    p.current_range(),
                    "`=>` goes before this",
                )
                .note("Write `(x) => { … }`.")
                .fix("add `=>`", at..at, " =>", true),
            );
        }
        lambda_body(p);
    } else if p.expect(FAT_ARROW, "`=>`") {
        lambda_body(p);
    }
    m.complete(p, LAMBDA_EXPR)
}

/// What follows a lambda's `=>`: a block or an expression.
fn lambda_body(p: &mut Parser<'_>) {
    // A lambda body starts a fresh context.
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = false;
    p.ternary_depth = 0;
    if p.at(L_CURLY) && looks_like_object(p) {
        object_body_habit(p);
    } else if p.at(L_CURLY) {
        block_expr(p);
    } else if !expr(p) {
        p.error_expected("the function body after `=>`");
    }
    (p.bindings_allowed, p.ternary_depth) = saved;
}

/// Whether the `{` here opens what can only be an object literal:
/// `{ id: 1 }`, `{ 'id': 1 }`, `{ id, name }`, `{ id }`. A block never
/// starts with a name followed by `:` or `,`.
fn looks_like_object(p: &Parser<'_>) -> bool {
    match p.nth(1) {
        IDENT => matches!(p.nth(2), COLON | COMMA | R_CURLY),
        STRING => p.nth(2) == COLON,
        _ => false,
    }
}

/// What follows the `{` here, when its first element is a value rather
/// than a field name: `COMMA`/`R_CURLY` for a set (`{1, 2}`, `{'a'}`),
/// `COLON` for a map keyed by numbers or booleans (`{1: 'a'}`). A quoted
/// key with `:` is an ordinary record field.
fn value_keyed_braces(p: &Parser<'_>) -> Option<SyntaxKind> {
    let value = matches!(
        p.nth(1),
        INT_NUMBER | FRACTION_NUMBER | STRING | TRUE_KW | FALSE_KW
    );
    match p.nth(2) {
        COMMA | R_CURLY if value => Some(p.nth(2)),
        COLON if value && p.nth(1) != STRING => Some(COLON),
        _ => None,
    }
}

/// `{1, 2, 3}` (a set) or `{1: 'a'}` (a map with value keys): Skate
/// builds both from arrays. Reported and skipped whole.
fn value_keyed_braces_habit(p: &mut Parser<'_>) {
    let open = p.current_range();
    let close = p.matching_offset(0);
    let error = if value_keyed_braces(p) == Some(COLON) {
        SyntaxError::new(
            "E0161",
            "record fields are named: a map with other keys is built from pairs",
            open.clone(),
            "keys that aren't names",
        )
        .note("Start from an empty map and add the entries: `mutable names: Map<integer, string> = Map(); names.set(1, 'one');`. For text keys, `Map({ one: 1 })` converts a record.")
    } else {
        let mut error = SyntaxError::new(
            "E0160",
            "Skate has no set literal: build a set from an array",
            open.clone(),
            "set literal",
        )
        .note("Write `Set([1, 2, 3])`. Braces always hold a record's named fields.");
        if let Some(close) = close {
            let close = p.nth_range(close);
            error.fixes.push(Fix {
                message: "use `Set([…])`".to_string(),
                edits: vec![
                    (open.clone(), "Set([".to_string()),
                    (close, "])".to_string()),
                ],
                mechanical: true,
            });
        }
        error
    };
    p.error(error);
    super::bump_group(p);
}

/// `(x) => { id: x }`: `=> {` starts a block, so an object literal needs
/// parentheses. Parsed as the object.
fn object_body_habit(p: &mut Parser<'_>) {
    let open = p.current_range();
    let mut error = SyntaxError::new(
        "E0141",
        "`=> {` starts a block, not an object literal",
        open.clone(),
        "a block starts here",
    )
    .note("To return an object literal, put it in parentheses: `(x) => ({ id: x })`.");
    if let Some(close) = p.matching_offset(0) {
        let end = p.nth_range(close).end;
        error.fixes.push(Fix {
            message: "add parentheses".to_string(),
            edits: vec![
                (open.start..open.start, "(".to_string()),
                (end..end, ")".to_string()),
            ],
            mechanical: true,
        });
    }
    p.error(error);
    let m = p.start();
    object_body(p);
    m.complete(p, OBJECT_EXPR);
}

/// `x => x + 1`: Skate always puts parameters in parentheses. `m` is the
/// primary's marker, at the parameter.
fn bare_parameter_habit(p: &mut Parser<'_>, m: Marker) -> CompletedMarker {
    let range = p.current_range();
    let mut error = SyntaxError::new(
        "E0141",
        "a lambda's parameters go in parentheses",
        range.clone(),
        "parameter without parentheses",
    )
    .note("A Skate lambda always has parentheses, `(x) => …`, even with one parameter.");
    error.fixes.push(Fix {
        message: "add parentheses".to_string(),
        edits: vec![
            (range.start..range.start, "(".to_string()),
            (range.end..range.end, ")".to_string()),
        ],
        mechanical: true,
    });
    p.error(error);
    let list = p.start();
    let param = p.start();
    let pattern = p.start();
    let name = p.start();
    p.bump(IDENT);
    name.complete(p, NAME);
    pattern.complete(p, IDENT_PAT);
    param.complete(p, PARAM);
    list.complete(p, PARAM_LIST);
    p.bump(FAT_ARROW);
    lambda_body(p);
    m.complete(p, LAMBDA_EXPR)
}

/// `function (x) { … }`: an anonymous JavaScript function, parsed as the
/// lambda it would be.
fn function_expression_habit(p: &mut Parser<'_>) -> CompletedMarker {
    let keyword = p.current_range();
    let mut error = SyntaxError::new(
        "E0141",
        "Skate has no `function` keyword: write a lambda",
        keyword.clone(),
        "not Skate",
    )
    .note("Write `(x) => { … }`.");
    if let Some(close) = p.matching_offset(1)
        && p.nth(close + 1) == L_CURLY
    {
        let at = p.nth_range(close).end;
        error.fixes.push(Fix {
            message: "write a lambda".to_string(),
            edits: vec![
                (keyword.start..p.nth_range(1).start, String::new()),
                (at..at, " =>".to_string()),
            ],
            mechanical: false,
        });
    }
    p.error(error);
    let junk = p.start();
    p.bump(IDENT);
    junk.complete(p, ERROR);
    lambda_expr(p, true)
}

/// `{ statements }`
pub(super) fn block_expr(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    let open = p.current_range();
    p.bump(L_CURLY);
    // A mistake before this block says nothing about its first statement.
    p.previous_statement_failed = false;
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = false;
    p.ternary_depth = 0;
    block_statements(p);
    (p.bindings_allowed, p.ternary_depth) = saved;
    if !p.eat(R_CURLY) {
        p.error(
            SyntaxError::new("E0103", "this `{` is never closed", open, "opened here")
                .note("Add the matching `}` where the block should end."),
        );
    }
    m.complete(p, BLOCK_EXPR)
}

/// After `is`: a binding (`admin: Admin`) where allowed, otherwise a type.
fn is_rhs(p: &mut Parser<'_>) {
    let binding_shape = p.at(IDENT) && p.nth(1) == COLON;
    if binding_shape && p.ternary_depth == 0 {
        if !p.bindings_allowed {
            p.error(
                SyntaxError::new(
                    "E0114",
                    "an `is` test can only bind a name inside a condition",
                    p.current_range(),
                    "this name has nothing to be used in",
                )
                .note("A binding (`x is name: Type`) creates a constant for the block it governs, so it's allowed only in the condition of `if` or `while`. A postfix `if` can't bind (its statement comes before the condition), and neither can a ternary. You rarely need a binding there. Leave out the name: where the test passed, a constant or parameter already has that type, as in `return person.level if (person is Admin);`. For a value that isn't a name, use a `match` expression: `match (find(id)) { admin: Admin => …, else => … }`."),
            );
        }
        let m = p.start();
        name(p);
        p.bump(COLON);
        if !ty(p) {
            p.error_expected("a type after `:`");
        }
        m.complete(p, BINDING_PAT);
        return;
    }
    if !ty(p) {
        p.error_expected("a type after `is`");
    }
}

/// Whether the `?` at the current position starts a ternary: a `:`
/// follows before the end of the expression.
fn ternary_follows(p: &Parser<'_>) -> bool {
    let mut n = 1;
    loop {
        match p.nth(n) {
            EOF | SEMICOLON | R_PAREN | R_BRACK | R_CURLY | INTERPOLATION_END | COMMA => {
                return false;
            }
            // Skip a whole group; an unclosed one ends the expression.
            L_PAREN | L_BRACK | L_CURLY | INTERPOLATION_START => match p.matching_offset(n) {
                Some(close) => n = close,
                None => return false,
            },
            COLON => return true,
            _ => {}
        }
        n += 1;
    }
}

/// `(condition) ? then : else`
/// `(condition) ? a : b`. `start` is where the condition begins.
fn ternary(p: &mut Parser<'_>, condition: Parsed, start: usize, right_bp: u8) -> Parsed {
    let question = p.current_range();
    if is_ternary(p, condition, start) {
        let first = p.last_ternary.clone();
        nested_ternary_check(p, condition, start, first, question.clone());
    } else if condition.marker.kind(p) != PAREN_EXPR {
        let end = p.after_previous().end;
        let mut error = SyntaxError::new(
            "E0112",
            "a ternary's condition must be in parentheses",
            question.clone(),
            "condition before this `?` needs parentheses",
        )
        .note("Write `(condition) ? a : b`.");
        error.fixes.push(Fix {
            message: "add parentheses".to_string(),
            edits: vec![(start..start, "(".to_string()), (end..end, ")".to_string())],
            mechanical: true,
        });
        p.error(error);
    }
    let m = condition.marker.precede(p);
    p.bump(QUESTION);
    p.ternary_depth += 1;
    let saved = p.bindings_allowed;
    p.bindings_allowed = false;
    let then_start = p.current_range().start;
    let then_branch = expr_bp(p, right_bp);
    p.ternary_depth -= 1;
    if let Some(then_branch) = then_branch {
        let second = p.last_ternary.clone();
        nested_ternary_check(p, then_branch, then_start, question.clone(), second);
    }
    if then_branch.is_none() {
        p.error_expected("an expression after `?`");
    }
    if p.expect(COLON, "`:` and the other branch") {
        let else_start = p.current_range().start;
        match expr_bp(p, right_bp) {
            None => p.error_expected("an expression after `:`"),
            Some(else_branch) => {
                let second = p.last_ternary.clone();
                nested_ternary_check(p, else_branch, else_start, question.clone(), second);
            }
        }
    }
    p.last_ternary = question;
    p.bindings_allowed = saved;
    Parsed {
        marker: m.complete(p, TERNARY_EXPR),
        top_op: None,
        top_op_end: 0,
    }
}

/// Whether `part`, starting at `start`, is a ternary, or parentheses
/// around one.
fn is_ternary(p: &Parser<'_>, part: Parsed, start: usize) -> bool {
    match part.marker.kind(p) {
        TERNARY_EXPR => true,
        PAREN_EXPR => p.paren_ternaries.contains(&start),
        _ => false,
    }
}

/// Reports `part` (a condition or branch, starting at `start`) if it's a
/// ternary. `first` and `second` are the two ternaries' `?`s, in source
/// order.
fn nested_ternary_check(
    p: &mut Parser<'_>,
    part: Parsed,
    start: usize,
    first: Range<usize>,
    second: Range<usize>,
) {
    if is_ternary(p, part, start) {
        // The inner ternary may have said its condition needs parentheses
        // (E0112) at this `?`; that fix would leave it nested, so this
        // error takes its place.
        p.replace_error(
            SyntaxError::new(
                "E0115",
                "ternaries can't be nested",
                second,
                "second ternary starts here",
            )
            .secondary(first, "first ternary")
            .note("Nested ternaries are hard to read. Use a `match` expression, or an `if` with a `mutable`."),
        );
    }
}

fn arg_list(p: &mut Parser<'_>) {
    let m = p.start();
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = false;
    p.ternary_depth = 0;
    delimited(p, L_PAREN, R_PAREN, "argument", argument);
    (p.bindings_allowed, p.ternary_depth) = saved;
    m.complete(p, ARG_LIST);
}

fn argument(p: &mut Parser<'_>) -> bool {
    if p.at(IDENT) && p.nth(1) == EQ {
        let m = p.start();
        let name = p.start();
        p.bump(IDENT);
        name.complete(p, NAME_REF);
        p.bump(EQ);
        if !expr(p) {
            p.error_expected("a value after `=`");
        }
        m.complete(p, NAMED_ARG);
        return true;
    }
    if p.at(DOT3) {
        let start = p.current_range().start;
        spread(p);
        p.error(
            SyntaxError::new(
                "E0116",
                "arguments can't be spread",
                start..start + 3,
                "spread in an argument list",
            )
            .note("Each argument goes to one parameter, so the arguments are written out.")
            .help("pass the values one by one, or pass the array or record itself"),
        );
        return true;
    }
    type_or_value(p)
}

/// An argument written by position, which may be a type (`User[]`,
/// `type { id: integer }`) or a value; also a `$Row: type` parameter's
/// default, written as the argument it stands for would be.
pub(super) fn type_or_value(p: &mut Parser<'_>) -> bool {
    // A type variable passed on its own: `emptyList($Item)`.
    let lone_type_var = p.at(TYPE_VAR) && matches!(p.nth(1), COMMA | R_PAREN);
    let marked = usize::from(p.at(TYPE_KW));
    if let Some(close) = generic_type_argument(p, marked) {
        return generic_type_arg_expr(p, marked, close);
    }
    if p.at(TYPE_KW) || lone_type_var || is_type_argument(p) {
        return type_arg_expr(p).is_some();
    }
    expr(p)
}

/// Where the `>` closing a generic type at `start` is, when the argument
/// is one: `Map<string, integer>`, `Page<User>[]`. As a value, `<` and
/// `>` would be comparisons, and `a < b, c > d` is two of them; a `>`
/// with nothing after it but `,`, `)`, `[]` or `|` can only close a
/// type.
fn generic_type_argument(p: &Parser<'_>, start: usize) -> Option<usize> {
    if p.nth(start) != IDENT || p.nth(start + 1) != LT {
        return None;
    }
    let mut depth = 0;
    let mut n = start + 1;
    loop {
        match p.nth(n) {
            LT => depth += 1,
            GT => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            L_PAREN | L_BRACK | L_CURLY => n = p.matching_offset(n)?,
            IDENT | TYPE_VAR | COMMA | PIPE | DOT | QUESTION | NULL_KW | STRING | INT_NUMBER => {}
            _ => return None,
        }
        n += 1;
    }
    let mut after = n + 1;
    while p.nth(after) == L_BRACK && p.nth(after + 1) == R_BRACK {
        after += 2;
    }
    matches!(p.nth(after), COMMA | R_PAREN | PIPE).then_some(n)
}

/// A generic type passed as an argument, which is an error: it's parsed
/// as the type it is, so the checker sees one mistake, not four.
fn generic_type_arg_expr(p: &mut Parser<'_>, marked: usize, close: usize) -> bool {
    let start = p.nth_range(marked).start;
    let end = p.nth_range(close).end;
    let written = p.text_at(start..end).to_string();
    let name: String = (marked + 2..close)
        .filter(|&n| p.nth(n) == IDENT)
        .chain([marked])
        .map(|n| {
            let text = p.nth_text(n);
            let mut chars = text.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect();
    let m = p.start();
    if marked == 1 {
        p.bump(TYPE_KW);
    }
    ty(p);
    // The argument as it should be written: the name in place of the
    // generic type, and no `type`, which only braces need.
    let whole = p.text_at(start..p.after_previous().start);
    let replaced = whole.replacen(&written, &name, 1);
    p.error(
        SyntaxError::new(
            "E0166",
            format!("`{written}` can't be written as an argument"),
            start..end,
            "a generic type",
        )
        .note("In an argument `<` and `>` compare values, so a type with type arguments is passed by a name of its own.")
        .help(format!(
            "name it before this function, `type {name} = {written};`, and pass `{replaced}`"
        )),
    );
    m.complete(p, TYPE_ARG_EXPR);
    true
}

/// Whether the argument starting here is a type rather than a value:
/// `User[]`, `string | null`, `'a' | 'b'`. Braces holding one, such as
/// `{ tags: string[] }`, are a record type written without its `type`,
/// which the checker asks for.
fn is_type_argument(p: &Parser<'_>) -> bool {
    // A lambda with its result's type written, `(x): string[] => [x]`:
    // a function type has no `:` after its parameters, so this is a value
    // whatever markers the annotation holds.
    if p.at(L_PAREN)
        && p.matching_offset(0)
            .is_some_and(|close| p.nth(close + 1) == COLON)
    {
        return false;
    }
    let mut n = 0;
    loop {
        let kind = p.nth(n);
        // `[]` after something that ends a type (`User[]`, `T[][]`,
        // `Map<…>[]`, `(A | B)[]`) and not after an operator, where it's an
        // empty array: `items ?? []`.
        if n > 0
            && kind == L_BRACK
            && p.nth(n + 1) == R_BRACK
            && matches!(
                p.nth(n - 1),
                IDENT | TYPE_VAR | R_BRACK | GT | R_PAREN | R_CURLY
            )
        {
            return true;
        }
        match kind {
            EOF | R_PAREN | COMMA => return false,
            // Skip a whole group; an unclosed one ends the argument.
            L_PAREN | L_BRACK | L_CURLY => match p.matching_offset(n) {
                Some(close) if n == 0 && kind == L_CURLY && record_type_inside(p, 0, close) => {
                    return true;
                }
                Some(close) => n = close,
                None => return false,
            },
            PIPE => return true,
            _ => {}
        }
        n += 1;
    }
}

/// Whether the braces at `open`, closing at `close`, hold a field
/// whose value can only be a type: `{ tags: string[] }`,
/// `{ name: string | null }`, nested braces likewise. A field with no
/// such mark, `{ id: integer }`, reads as a value until the checker
/// learns that `integer` names a type.
fn record_type_inside(p: &Parser<'_>, open: usize, close: usize) -> bool {
    let mut n = open + 1;
    while n < close {
        let kind = p.nth(n);
        match kind {
            PIPE => return true,
            // `[]` after what ends a type, as in an argument.
            L_BRACK
                if p.nth(n + 1) == R_BRACK
                    && matches!(
                        p.nth(n - 1),
                        IDENT | TYPE_VAR | R_BRACK | GT | R_PAREN | R_CURLY
                    ) =>
            {
                return true;
            }
            L_CURLY => match p.matching_offset(n) {
                Some(inner) if p.nth(n - 1) == COLON && record_type_inside(p, n, inner) => {
                    return true;
                }
                Some(inner) => n = inner,
                None => return false,
            },
            // A lambda, `(x): string[] => …`, is a value whatever its
            // annotation holds.
            L_PAREN => match p.matching_offset(n) {
                Some(inner) if p.nth(inner + 1) == COLON => return false,
                Some(inner) => n = inner,
                None => return false,
            },
            L_BRACK => match p.matching_offset(n) {
                Some(inner) => n = inner,
                None => return false,
            },
            _ => {}
        }
        n += 1;
    }
    false
}

fn type_arg_expr(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let m = p.start();
    // `type { id: integer }`: the keyword makes braces a record type,
    // which alone would be a record value. Any other type reads as one
    // already.
    if p.at(TYPE_KW) {
        if p.nth(1) != L_CURLY && !matches!(p.nth(1), COMMA | R_PAREN | EXTENDS_KW) {
            let range = p.current_range().start..p.nth_range(1).start;
            p.error(
                SyntaxError::new(
                    "E0165",
                    "only braces need `type` in front",
                    p.current_range(),
                    "remove `type`",
                )
                .note("`type { … }` passes a record type, where braces alone would make a record value. A type's name, `User[]`, and `string | null` are read as types already.")
                .fix("remove `type`", range, "", true),
            );
            let error = p.start();
            p.bump(TYPE_KW);
            error.complete(p, ERROR);
        } else if p.nth(1) == L_CURLY {
            p.bump(TYPE_KW);
        }
    }
    if !ty(p) {
        m.abandon(p);
        return None;
    }
    Some(m.complete(p, TYPE_ARG_EXPR))
}

fn spread(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(DOT3);
    if !expr(p) {
        p.error_expected("an expression after `...`");
    }
    m.complete(p, SPREAD_EXPR);
}

fn element(p: &mut Parser<'_>) -> bool {
    if p.at(DOT3) {
        spread(p);
        return true;
    }
    expr(p)
}

fn object_body(p: &mut Parser<'_>) {
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = false;
    p.ternary_depth = 0;
    delimited(p, L_CURLY, R_CURLY, "field", |p| {
        let field = p.start();
        if p.at(DOT3) {
            spread(p);
        } else if p.at(STRING) {
            let key = p.start();
            p.bump(STRING);
            key.complete(p, LITERAL);
            p.expect(COLON, "`:` and a value");
            if !expr(p) {
                p.error_expected("a value");
            }
        } else if name_or_keyword(p, NAME_REF) {
            if p.eat(COLON) && !expr(p) {
                p.error_expected("a value after `:`");
            }
        } else {
            field.abandon(p);
            return false;
        }
        field.complete(p, OBJECT_FIELD);
        true
    });
    (p.bindings_allowed, p.ternary_depth) = saved;
}

/// Where an arm's result is, and whether it's a block.
struct ArmBody {
    block: bool,
    body: std::ops::Range<usize>,
}

/// `match (value) { pattern => result, … }`. Arms may be blocks or
/// expressions here; which is allowed depends on where the `match` stands
/// (checked by the caller from the returned arm bodies).
fn match_body(p: &mut Parser<'_>) -> Vec<ArmBody> {
    p.bump(MATCH_KW);
    if p.at(L_PAREN) {
        p.bump(L_PAREN);
        if !expr(p) {
            p.error_expected("the value to match on");
        }
        p.expect(R_PAREN, "`)`");
    } else {
        let start = p.current_range().start;
        let mut error = SyntaxError::new(
            "E0152",
            "the value after `match` must be in parentheses",
            p.current_range(),
            "expected `(`",
        )
        .note("Write `match (value) { … }`.");
        if expr(p) {
            let end = p.after_previous().end;
            error.fixes.push(Fix {
                message: "add parentheses".to_string(),
                edits: vec![(start..start, "(".to_string()), (end..end, ")".to_string())],
                mechanical: true,
            });
        }
        p.error(error);
    }
    let mut arms = Vec::new();
    if !p.at(L_CURLY) {
        p.error_expected("`{` and the arms");
        return arms;
    }
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = false;
    p.ternary_depth = 0;
    delimited(p, L_CURLY, R_CURLY, "arm", |p| match_arm(p, &mut arms));
    (p.bindings_allowed, p.ternary_depth) = saved;
    arms
}

fn match_arm(p: &mut Parser<'_>, arms: &mut Vec<ArmBody>) -> bool {
    let m = p.start();
    if !arm_pattern(p) {
        m.abandon(p);
        return false;
    }
    if p.expect(FAT_ARROW, "`=>`") {
        let start = p.current_range().start;
        let block = p.at(L_CURLY);
        let parsed = if block {
            block_expr(p);
            true
        } else {
            expr(p)
        };
        if parsed {
            arms.push(ArmBody {
                block,
                body: start..p.after_previous().end,
            });
        } else {
            p.error_expected("the arm's result after `=>`");
        }
    }
    m.complete(p, MATCH_ARM);
    true
}

/// `'paid'`, `-1`, `null`, `else`, `admin: Admin`, `Admin`, `[]`,
/// `[first, ...rest]`.
fn arm_pattern(p: &mut Parser<'_>) -> bool {
    let m = p.start();
    let kind = match p.current() {
        ELSE_KW => {
            p.bump(ELSE_KW);
            ELSE_PAT
        }
        // `'paid' | 'refunded' =>`: alternatives are a union of literal
        // types.
        INT_NUMBER | FRACTION_NUMBER | STRING | TRUE_KW | FALSE_KW | NULL_KW
            if p.nth(1) == PIPE =>
        {
            ty(p);
            TYPE_PAT
        }
        INT_NUMBER | FRACTION_NUMBER | STRING | TRUE_KW | FALSE_KW | NULL_KW => {
            let literal = p.start();
            p.bump_any();
            literal.complete(p, LITERAL);
            LITERAL_PAT
        }
        MINUS if matches!(p.nth(1), INT_NUMBER | FRACTION_NUMBER) => {
            let literal = p.start();
            p.bump(MINUS);
            p.bump_any();
            literal.complete(p, LITERAL);
            LITERAL_PAT
        }
        IDENT if p.nth(1) == COLON => {
            name(p);
            p.bump(COLON);
            if !ty(p) {
                p.error_expected("a type after `:`");
            }
            BINDING_PAT
        }
        L_BRACK => {
            m.abandon(p);
            return pattern(p);
        }
        IDENT if p.nth_text(0) == "_" || p.nth_text(0) == "default" => {
            let range = p.current_range();
            p.error(
                SyntaxError::new(
                    "E0153",
                    format!("the catch-all arm is `else`, not `{}`", p.nth_text(0)),
                    range.clone(),
                    "use `else`",
                )
                .fix("write `else`", range, "else", true),
            );
            p.bump(IDENT);
            ELSE_PAT
        }
        _ if ty(p) => TYPE_PAT,
        _ => {
            m.abandon(p);
            return false;
        }
    };
    m.complete(p, kind);
    true
}

fn template_body(p: &mut Parser<'_>) {
    template_body_with(p, false);
}

/// A `` regex`…` `` template: as any other, except that an interpolation
/// holding only a count (`{4}`, `{2,4}`, `{2,}`) is a counted repeat
/// written the way other languages write it, and gets its own error and
/// fix.
fn regex_template_body(p: &mut Parser<'_>) {
    template_body_with(p, true);
}

fn template_body_with(p: &mut Parser<'_>, regex: bool) {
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
            INTERPOLATION_START if regex && counted_repeat(p) => regex_count(p),
            INTERPOLATION_START => parse_template_interpolation(p),
            TEMPLATE_END => {
                p.bump(TEMPLATE_END);
                break;
            }
            // The lexer already reported the unclosed template.
            _ => break,
        }
    }
}

/// Whether the interpolation at the cursor holds only a count: `{4}`,
/// `{2,4}`, `{2,}`.
fn counted_repeat(p: &Parser<'_>) -> bool {
    if p.nth(1) != INT_NUMBER {
        return false;
    }
    match p.nth(2) {
        INTERPOLATION_END => true,
        COMMA => match p.nth(3) {
            INTERPOLATION_END => true,
            INT_NUMBER => p.nth(4) == INTERPOLATION_END,
            _ => false,
        },
        _ => false,
    }
}

/// `{2,4}` in a `regex` template: E0169, fixed by escaping the `{`.
fn regex_count(p: &mut Parser<'_>) {
    let m = p.start();
    let start = p.current_range().start;
    while !p.at(INTERPOLATION_END) {
        p.bump_any();
    }
    let end = p.current_range().end;
    p.bump(INTERPOLATION_END);
    let count = p.text_at(start..end);
    p.error(
        SyntaxError::new(
            "E0169",
            format!("a counted repeat in a pattern is written `\\{count}`"),
            start..end,
            "`{` starts an interpolation in a template",
        )
        .note("A template's `{` holds Skate code, so a pattern escapes the `{` of a counted repeat: `\\d\\{4}` is four digits.")
        .fix(format!("write `\\{count}`"), start..start, "\\", true),
    );
    m.complete(p, ERROR);
}

fn parse_template_interpolation(p: &mut Parser<'_>) {
    let m = p.start();
    // An unclosed interpolation was already reported by the lexer.
    let closed = p.matching_offset(0).is_some();
    let interpolation_start = p.current_range().start;
    p.bump(INTERPOLATION_START);
    let saved = (p.bindings_allowed, p.ternary_depth);
    p.bindings_allowed = false;
    p.ternary_depth = 0;
    let had_expr = expr(p);
    (p.bindings_allowed, p.ternary_depth) = saved;
    if !had_expr && !p.at(ERROR) {
        p.error_expected("an expression in the interpolation");
    }
    if !p.at(INTERPOLATION_END) {
        // Skip the rest of the interpolation. Tokens the lexer flagged were
        // already reported; otherwise report once.
        // A `:` or `;` after the expression is CSS, JSON or JavaScript
        // meant as text (`{ margin: 0 }`), never Skate, so the error
        // leads with how to write a literal `{`.
        if closed && had_expr && p.at_any(&[COLON, SEMICOLON]) {
            let found = p.current_range();
            let error = SyntaxError::new(
                "E0154",
                "a literal `{` in a template is written `\\{`",
                interpolation_start..interpolation_start + 1,
                "this `{` starts an interpolation",
            )
            .secondary(found, "this isn't Skate code")
            .note("In a template, `{` always starts an interpolation holding one Skate expression, and what's here reads as CSS, JSON, or JavaScript instead. A literal `}` needs no escape.")
            .fix("write `\\{`", interpolation_start..interpolation_start, "\\", false);
            p.error(error);
        } else if closed && had_expr && !p.at(ERROR) && !p.at_any(&[TEMPLATE_END, EOF]) {
            let error = SyntaxError::new(
                "E0154",
                format!("expected `}}` to close the interpolation, found {}", p.describe_current()),
                p.current_range(),
                "expected `}`",
            )
            .note("A `{` in a template starts an interpolation holding Skate code. For a literal `{` (CSS, JSON, or Alpine and HTMX attributes), write `\\{`.")
            .fix("make the `{` literal", interpolation_start..interpolation_start, "\\", false);
            p.error(error);
        }
        let junk = p.start();
        while !p.at_any(&[INTERPOLATION_END, TEMPLATE_END, EOF]) {
            p.bump_any();
        }
        junk.complete(p, ERROR);
    }
    p.eat(INTERPOLATION_END);
    m.complete(p, TEMPLATE_INTERPOLATION);
}

// ---------------------------------------------------------------------
// Habits from other languages: each parses as the likely intended form
// and explains the Skate way.
// ---------------------------------------------------------------------

/// `f()?` (Rust) where Skate uses prefix `try`. `start` is where the
/// expression the `?` applies to begins.
fn postfix_question_habit(p: &mut Parser<'_>, start: usize) {
    let range = p.current_range();
    let mut error = SyntaxError::new(
        "E0110",
        "Skate propagates failures with prefix `try`, not postfix `?`",
        range.clone(),
        "remove this `?`",
    )
    .note("Write `try loadUser(id)`: `try` goes before the expression whose failure should be passed to the caller.");
    error.fixes.push(Fix {
        message: "use `try`".to_string(),
        edits: vec![(start..start, "try ".to_string()), (range, String::new())],
        mechanical: true,
    });
    p.error(error);
    let m = p.start();
    p.bump(QUESTION);
    m.complete(p, ERROR);
}

/// An infix operator from another language, and the Skate operator it
/// is parsed as.
#[derive(Clone, Copy)]
struct ForeignOperator {
    /// How many tokens it takes (`<>` is two).
    tokens: usize,
    skate: SyntaxKind,
    /// Whether replacing it can't change the meaning.
    mechanical: bool,
    note: &'static str,
}

fn foreign_operator(p: &Parser<'_>) -> Option<ForeignOperator> {
    let joined = |kind| p.nth(1) == kind && touching(p, 0, 1);
    let (tokens, skate, mechanical, note) = match p.current() {
        IDENT => match p.nth_text(0) {
            "and" => (
                1,
                AMP2,
                true,
                "Skate's logical operators are `&&` and `||`.",
            ),
            "or" => (
                1,
                PIPE2,
                true,
                "Skate's logical operators are `&&` and `||`.",
            ),
            "instanceof" => (
                1,
                IS_KW,
                true,
                "Test a value's type with `is`: `if (shape is Circle) { … }`.",
            ),
            _ => return None,
        },
        LT if joined(GT) => (2, NEQ, true, "Skate writes \"not equal\" as `!=`."),
        // `a ?: b` (PHP's and Kotlin's "Elvis"): `??` only replaces
        // `null`, where `?:` also replaces other falsy values.
        QUESTION if joined(COLON) => (
            2,
            QUESTION2,
            false,
            "Use `??` for a fallback when a value is `null`: `name ?? 'anonymous'`. Skate has no falsy values, so there's nothing else to fall back from.",
        ),
        // `a | b` outside a type argument: Skate has no bitwise operators.
        PIPE => (
            1,
            PIPE2,
            false,
            "`|` joins the alternatives of a union type (`string | null`); logical \"or\" is `||`.",
        ),
        _ => return None,
    };
    Some(ForeignOperator {
        tokens,
        skate,
        mechanical,
        note,
    })
}

fn foreign_operator_habit(p: &mut Parser<'_>, foreign: ForeignOperator) {
    let range = p.current_range().start..p.nth_range(foreign.tokens - 1).end;
    let written = p.text_at(range.clone());
    let skate = foreign.skate.fixed_text().unwrap_or("");
    p.error(
        SyntaxError::new(
            "E0142",
            format!("Skate has no `{written}` operator: use `{skate}`"),
            range.clone(),
            format!("use `{skate}`"),
        )
        .note(foreign.note)
        .fix(format!("use `{skate}`"), range, skate, foreign.mechanical),
    );
}

/// `await` or `async` before an expression: Skate has no async functions.
fn async_habit(p: &mut Parser<'_>) {
    let range = p.current_range();
    let word = p.nth_text(0);
    let removed = range.start..p.nth_range(1).start;
    p.error(
        SyntaxError::new(
            "E0104",
            format!("Skate has no `{word}`"),
            range,
            format!("remove `{word}`"),
        )
        .note("A function runs to its end and returns its value directly, even when it does I/O. To run work in parallel, use `parallel`.")
        .fix(format!("remove `{word}`"), removed, "", true),
    );
    let m = p.start();
    p.bump_any();
    m.complete(p, ERROR);
}

/// What the language uses a hook for.
fn hook_note(hook: &str) -> String {
    match operator_of_hook(hook) {
        Some(operator) => format!("`{hook}` runs when you write `a {operator} b`."),
        None => match hook {
            "@negate" => "`@negate` runs when you write `-a`.".to_string(),
            "@compare" => {
                "`@compare` runs when you write `a < b` (or `<=`, `>`, `>=`).".to_string()
            }
            "@toString" => "`@toString` runs when the value is put in a text template.".to_string(),
            "@iterate" => "`@iterate` runs when the value is looped over with `for`.".to_string(),
            "@get" | "@set" => format!("`{hook}` runs when you write `value[key]`."),
            _ => format!("`{hook}` is called by the language, not by name."),
        },
    }
}

/// The binary operator an operator hook implements.
fn operator_of_hook(hook: &str) -> Option<&'static str> {
    Some(match hook {
        "@add" => "+",
        "@subtract" => "-",
        "@multiply" => "*",
        "@divide" => "/",
        "@remainder" => "%",
        _ => return None,
    })
}

/// `a.@add(b)`: a hook called by name. The value it's called on starts
/// at `start`; for a binary operator hook with one argument, the fix
/// writes the operator, in parentheses so the meaning can't change.
fn hook_call_habit(p: &mut Parser<'_>, start: usize) {
    let hook = p.nth_text(1);
    let range = p.current_range().start..p.nth_range(1).end;
    let mut error = SyntaxError::new(
        "E0156",
        format!("hooks aren't called by name: use what `{hook}` implements"),
        range,
        "hook called by name",
    )
    .note(hook_note(hook));
    let call = (p.nth(2) == L_PAREN)
        .then(|| p.matching_offset(2))
        .flatten();
    if let (Some(operator), Some(close)) = (operator_of_hook(hook), call) {
        let argument = p
            .text_at(p.nth_range(2).end..p.nth_range(close).start)
            .trim();
        let commas = (3..close).filter(|&n| p.nth(n) == COMMA).count();
        if !argument.is_empty() && commas == 0 {
            let value = p.text_at(start..p.current_range().start);
            error = error.fix(
                format!("use `{operator}`"),
                start..p.nth_range(close).end,
                format!("({value} {operator} {argument})"),
                true,
            );
        }
    }
    p.error(error);
}

/// `user->name`, `User::create()`: Skate uses `.` for both.
fn member_operator_habit(p: &mut Parser<'_>, lhs: CompletedMarker) -> CompletedMarker {
    let range = p.current_range().start..p.nth_range(1).end;
    let operator = p.text_at(range.clone());
    let note = if operator == "->" {
        "`user.name` reads a field and `user.greet()` calls a function: Skate has no separate operator for objects."
    } else {
        "Functions and constants that belong to a type are reached with `.` too: `User.create()`."
    };
    p.error(
        SyntaxError::new(
            "E0137",
            format!("Skate uses `.`, not `{operator}`"),
            range.clone(),
            "use `.`",
        )
        .note(note)
        .fix("use `.`", range, ".", true),
    );
    let m = lhs.precede(p);
    let junk = p.start();
    p.bump_any();
    p.bump_any();
    junk.complete(p, ERROR);
    if !name_or_keyword(p, NAME_REF) {
        p.error_expected("a field or function name");
    }
    m.complete(p, FIELD_EXPR)
}

/// `0..count`: E0010, as the lexer reports `0..3`. The `..` and a name
/// or number after it are kept in an `ERROR` node with the value before.
fn range_habit(p: &mut Parser<'_>, lhs: CompletedMarker) -> CompletedMarker {
    let start = p.nth_range(0).start;
    let high = matches!(p.nth(2), IDENT | INT_NUMBER) && touching(p, 1, 2);
    let end = if high {
        p.nth_range(2).end
    } else {
        p.nth_range(1).end
    };
    let bound = if high {
        p.nth_text(2).to_string()
    } else {
        "count".to_string()
    };
    p.error(
        SyntaxError::new(
            "E0010",
            "Skate has no ranges yet, so `..` isn't a run of numbers",
            start..end,
            "a range",
        )
        .note(crate::lexer::RANGE_NOTE)
        .help(crate::lexer::range_help("0", &bound)),
    );
    let m = lhs.precede(p);
    p.bump_any();
    p.bump_any();
    if high {
        p.bump_any();
    }
    m.complete(p, ERROR)
}

/// `s .= 'b'`: Skate appends with `+=`.
fn append_habit(p: &mut Parser<'_>) {
    let range = p.current_range().start..p.nth_range(1).end;
    p.error(
        SyntaxError::new(
            "E0138",
            "Skate joins strings with `+`, so append with `+=`, not `.=`",
            range.clone(),
            "use `+=`",
        )
        .fix("use `+=`", range, "+=", true),
    );
    let m = p.start();
    p.bump(DOT);
    m.complete(p, ERROR);
}

/// `'a' . 'b'`: Skate joins strings with `+` (or a template).
fn concat_habit(p: &mut Parser<'_>, lhs: CompletedMarker) -> CompletedMarker {
    let range = p.current_range();
    // Safe to rewrite only when both sides are certainly strings.
    let both_strings =
        lhs.kind(p) == LITERAL && p.previous_text().starts_with(['\'', '"']) && p.nth(1) == STRING;
    p.error(
        SyntaxError::new(
            "E0138",
            "Skate joins strings with `+`, not `.`",
            range.clone(),
            "use `+`",
        )
        .note("`.` reads a field. To join strings write `first + second`, or put the values in a template: `` `{first}{second}` ``.")
        .fix("use `+`", range, "+", both_strings),
    );
    let m = lhs.precede(p);
    let junk = p.start();
    p.bump(DOT);
    junk.complete(p, ERROR);
    let (_, right_bp) = infix_bp(PLUS).expect("`+` is an operator");
    if expr_bp(p, right_bp).is_none() {
        p.error_expected("an expression after `.`");
    }
    m.complete(p, BIN_EXPR)
}

/// `count++` / `count--`: Skate uses `+= 1` / `-= 1`.
fn increment_habit(p: &mut Parser<'_>, op: SyntaxKind) {
    let range = p.current_range().start..p.nth_range(1).end;
    let replacement = if op == PLUS { " += 1" } else { " -= 1" };
    p.error(
        SyntaxError::new(
            "E0126",
            format!("Skate has no `{}` operator", p.text_at(range.clone())),
            range.clone(),
            format!("use `{}`", replacement.trim()),
        )
        .note("Increment with compound assignment: `count += 1;`.")
        .fix(
            format!("write `{}`", replacement.trim()),
            range,
            replacement,
            true,
        ),
    );
    let m = p.start();
    p.bump(op);
    p.bump(op);
    m.complete(p, ERROR);
}

/// `try { … } catch (e) { … }`: Skate's errors are values.
fn try_catch_habit(p: &mut Parser<'_>) -> CompletedMarker {
    let range = p.current_range();
    p.error(
        SyntaxError::new(
            "E0130",
            "Skate has no `try { } catch` blocks",
            range,
            "errors are values here",
        )
        .note("Functions return a `Result`. Pass a failure on with prefix `try` (`try loadUser(id)`), or handle it with `.catch((error) => …)`, `??`, or a `match` on the result."),
    );
    let m = p.start();
    p.bump(TRY_KW);
    super::bump_group(p);
    if p.at(IDENT) && p.nth_text(0) == "catch" {
        p.bump(IDENT);
        if p.at(L_PAREN) {
            super::bump_group(p);
        }
        if p.at(L_CURLY) {
            super::bump_group(p);
        }
    }
    m.complete(p, ERROR)
}

/// `x as T` (TypeScript cast).
fn cast_habit(p: &mut Parser<'_>, lhs: CompletedMarker) {
    let range = p.current_range();
    p.error(
        SyntaxError::new(
            "E0119",
            "Skate has no casts",
            range,
            "cast",
        )
        .note("`as` only renames imported names, destructured fields, and parameters.")
        .help("to check a value's type and use it as that type, bind it in a condition: `if (x is admin: Admin) { … }`"),
    );
    let m = lhs.precede(p);
    p.bump(AS_KW);
    ty(p);
    m.complete(p, ERROR);
}

/// `===` / `!==` (JavaScript): called after the `==`/`!=`, with the extra
/// `=` as the current token, which it consumes.
fn triple_equals_habit(p: &mut Parser<'_>, op: SyntaxKind) {
    let extra = p.current_range();
    let range = extra.start - 2..extra.end;
    let skate = if op == EQ2 { "==" } else { "!=" };
    p.error(
        SyntaxError::new(
            "E0121",
            "Skate's equality operators are `==` and `!=`",
            range.clone(),
            format!("use `{skate}`"),
        )
        .note("`==` always compares values structurally; there's no separate strict equality.")
        .fix(format!("write `{skate}`"), range, skate, true),
    );
    let m = p.start();
    p.bump(EQ);
    m.complete(p, ERROR);
}

/// `!x`: Skate has no unary `!`.
fn not_habit(p: &mut Parser<'_>) -> CompletedMarker {
    let range = p.current_range();
    let word = p.nth_text(0);
    // `not a` (Python): the space after `not` goes too.
    let removed = range.start..p.nth_range(1).start;
    let m = p.start();
    p.bump_any();
    let operand = expr_bp(p, PREFIX_BP);
    let mut error = SyntaxError::new(
        "E0117",
        format!("Skate has no `{word}` operator"),
        range,
        "invert with `== false`",
    )
    .note("Write the comparison out: `if (user.active == false) { … }`.");
    if operand.is_some() {
        let end = p.after_previous().end;
        error.fixes.push(Fix {
            message: "compare with `false`".to_string(),
            edits: vec![
                (removed, String::new()),
                (end..end, " == false".to_string()),
            ],
            mechanical: true,
        });
    }
    p.error(error);
    m.complete(p, PREFIX_EXPR)
}

/// `new User(…)`: construction is just `User(…)`.
fn new_habit(p: &mut Parser<'_>) -> CompletedMarker {
    let start = p.current_range().start;
    let end = p.nth_range(1).start;
    p.error(
        SyntaxError::new(
            "E0120",
            "Skate has no `new`",
            start..start + 3,
            "remove `new`",
        )
        .note("Construct a value by calling its type: `User({ … })`.")
        .fix("remove `new`", start..end, "", true),
    );
    let m = p.start();
    p.bump(NEW_KW);
    if expr_bp(p, PREFIX_BP).is_none() {
        p.error_expected("an expression");
    }
    m.complete(p, ERROR)
}

/// Whether the `<` here opens a TypeScript-style type-argument list on a
/// call: `<` types `>` followed by `(`.
fn looks_like_type_arguments(p: &Parser<'_>) -> bool {
    if p.current() != LT {
        return false;
    }
    let mut n = 1;
    loop {
        match p.nth(n) {
            IDENT | TYPE_VAR | NULL_KW | PIPE | COMMA | L_BRACK | R_BRACK | DOT => n += 1,
            GT => return p.nth(n + 1) == L_PAREN,
            _ => return false,
        }
    }
}

/// `db.one<User>(q)`: type arguments are passed as ordinary arguments.
fn type_arguments_habit(p: &mut Parser<'_>, callee: CompletedMarker) -> CompletedMarker {
    let open = p.current_range();
    let m = callee.precede(p);
    let args = p.start();
    let mut types = Vec::new();
    p.bump(LT);
    while !p.at(GT) && !p.at_eof() {
        let start = p.current_range().start;
        if !ty(p) {
            p.bump_any();
            continue;
        }
        types.push(start..p.after_previous().end);
        if !p.eat(COMMA) {
            break;
        }
    }
    let close = p.current_range();
    p.expect(GT, "`>`");
    args.complete(p, GENERIC_ARG_LIST);

    // The fix moves the types to the front of the argument list.
    let types_text: Vec<&str> = types.iter().map(|r| p.text_at(r.clone())).collect();
    let after_paren = p.current_range().end;
    let empty_args = p.nth(1) == R_PAREN;
    let insertion = if empty_args {
        types_text.join(", ")
    } else {
        format!("{}, ", types_text.join(", "))
    };
    let mut error = SyntaxError::new(
        "E0122",
        "type arguments are passed as ordinary arguments",
        open.start..close.end,
        "no `<…>` on calls",
    )
    .note("Skate passes types like values: `db.fetchOne(User, query)`, `emptyList(string)`.");
    error.fixes.push(Fix {
        message: "pass the type as the first argument".to_string(),
        edits: vec![
            (open.start..close.end, String::new()),
            (after_paren..after_paren, insertion),
        ],
        mechanical: true,
    });
    p.error(error);
    m.complete(p, ERROR)
}
