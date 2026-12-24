//! Types, type annotations and parameter lists.

use super::*;
use crate::parser::grammar::expressions::{expr, type_or_value};
use crate::parser::grammar::items::opt_rename;
use crate::parser::grammar::patterns::declaration_pattern;
use crate::parser::{CompletedMarker, Marker};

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

/// A parameter's `: Type`, where `self` may be `mutable`: a function
/// that changes the value it's called on (`self: mutable $Item[]`).
fn param_type_annotation(p: &mut Parser<'_>, is_self: bool) {
    if !(p.at(COLON) && p.nth(1) == MUTABLE_KW) {
        opt_type_annotation(p);
        return;
    }
    let m = p.start();
    p.bump(COLON);
    if !is_self {
        let range = p.current_range().start..p.nth_range(1).start;
        p.error(
            SyntaxError::new(
                "E0163",
                "only `self` can be `mutable`",
                p.current_range(),
                "a parameter other than `self`",
            )
            .note("A `self` function marked `mutable` changes the value it's called on: `items.push(x)` changes `items`. Other parameters are copies, so changing one would change nothing the caller can see.")
            .note("To give the caller a changed value, return it: `constant withName = (user: User, name: string): User => ({ ...user, name: name });`.")
            .fix("remove `mutable`", range, "", false),
        );
    }
    p.bump(MUTABLE_KW);
    if !ty(p) {
        p.error_expected("a type after `mutable`");
    }
    m.complete(p, TYPE_ANNOTATION);
}

/// A type, including unions: `User | null`.
pub(super) fn ty(p: &mut Parser<'_>) -> bool {
    let Some(first) = postfix_type(p) else {
        return false;
    };
    // TypeScript's `string?`, touching the type.
    if p.at(QUESTION) && p.after_previous().end == p.current_range().start {
        let range = p.current_range();
        p.error(
            SyntaxError::new(
                "E0144",
                "optional types are written `T | null`, not `T?`",
                range.clone(),
                "use `| null`",
            )
            .fix("use `| null`", range, " | null", true),
        );
        let m = p.start();
        p.bump(QUESTION);
        m.complete(p, ERROR);
    }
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
            // `opaque(s64)`: a name applied to types. Which names mean
            // anything here is the checker's business, so the parser
            // takes any of them and never learns the word -- which is
            // also what lets `opaque` stay an ordinary imported name.
            if p.at(L_PAREN) {
                type_args(p);
                APPLIED_TYPE
            } else {
                if p.at(LT) {
                    generic_args(p);
                }
                PATH_TYPE
            }
        }
        TYPE_VAR => {
            p.bump(TYPE_VAR);
            opt_extends(p);
            TYPE_VAR_TYPE
        }
        // `type { … }` where braces are a type already: in an annotation,
        // a declaration, or inside another type.
        TYPE_KW if p.nth(1) == L_CURLY => {
            let range = p.current_range().start..p.nth_range(1).start;
            p.error(
                SyntaxError::new(
                    "E0165",
                    "braces here are a type already, so they need no `type`",
                    p.current_range(),
                    "remove `type`",
                )
                .note("`type { … }` is for a function's arguments, where braces alone would make a record value. Anywhere a type is written, `{ … }` is a record type.")
                .fix("remove `type`", range, "", true),
            );
            let error = p.start();
            p.bump(TYPE_KW);
            error.complete(p, ERROR);
            record_type_body(p);
            RECORD_TYPE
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

fn type_args(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, L_PAREN, R_PAREN, "type", ty);
    m.complete(p, TYPE_ARG_LIST);
}

/// `(…) =>` starts a function type; anything else in parentheses is a
/// parenthesised type.
fn is_function_type(p: &Parser<'_>) -> bool {
    p.matching_offset(0)
        .is_some_and(|close| p.nth(close + 1) == FAT_ARROW)
}

/// `getter label: string = …` (or `getter label = …`, which is missing
/// its type): `getter` is a keyword only here, so a field can still be
/// called `getter`.
fn at_getter(p: &Parser<'_>) -> bool {
    p.at(IDENT)
        && p.nth_text(0) == "getter"
        && (p.nth(1) == IDENT || p.nth(1).is_keyword())
        && matches!(p.nth(2), COLON | EQ)
}

/// `getter label: string = (self) => …`, or a required getter with no
/// function: `getter message: string`. `m` was started before any
/// `private`.
fn getter_entry(p: &mut Parser<'_>, m: Marker) {
    p.bump(IDENT); // `getter`
    let name = p.nth_text(0).to_string();
    name_or_keyword(p, NAME);
    if p.at(EQ) {
        p.error(
            SyntaxError::new(
                "E0167",
                format!("the getter `{name}` needs its type"),
                p.current_range(),
                "add `: <type>` before `=`",
            )
            .note("A getter's type is always written, so a reader of the type's body knows what every member is without reading the getter's code.")
            .help(format!("write the type it gives: `getter {name}: string = …`")),
        );
    } else {
        opt_type_annotation(p);
    }
    if p.eat(EQ) && !expr(p) {
        p.error_expected("a function after `=`");
    }
    m.complete(p, RECORD_TYPE_GETTER);
}

/// `setter sku = …`: `setter` is a keyword only here, so a field can
/// still be called `setter`.
fn at_setter(p: &Parser<'_>) -> bool {
    p.at(IDENT)
        && p.nth_text(0) == "setter"
        && (p.nth(1) == IDENT || p.nth(1).is_keyword())
        && matches!(p.nth(2), EQ | COLON | COMMA | R_CURLY)
}

/// `setter sku = (sku) => sku.trim()`, or `setter price = (self:
/// mutable Product, value) => { … }`. A setter takes its type from the
/// member above it, so a `:` after its name is refused; one with no
/// function would be a required setter, which isn't built yet.
fn setter_entry(p: &mut Parser<'_>, m: Marker) {
    p.bump(IDENT); // `setter`
    let name = p.nth_text(0).to_string();
    name_or_keyword(p, NAME);
    if p.at(COLON) {
        let start = p.current_range().start;
        let colon = p.start();
        p.bump(COLON);
        ty(p);
        colon.complete(p, ERROR);
        let end = p.after_previous().end;
        p.error(
            SyntaxError::new(
                "E0170",
                format!("the setter `{name}` takes its type from `{name}` itself"),
                start..end,
                "remove the type",
            )
            .note("A setter belongs to the field or getter written just above it, and the type is written there.")
            .fix("remove the type", start..end, "", true),
        );
    }
    if p.eat(EQ) {
        if !expr(p) {
            p.error_expected("a function after `=`");
        }
    } else {
        p.error(
            SyntaxError::new(
                "E0168",
                format!("the setter `{name}` has no function"),
                p.current_range(),
                "a setter needs `= <function>`",
            )
            .note("A setter with no function would ask each subtype to provide one. Requiring a setter is planned. For now, a type can require a getter, and a `set…` function changes the value.")
            .help(format!("give it a function: `setter {name} = ({name}) => {name}`")),
        );
    }
    m.complete(p, RECORD_TYPE_SETTER);
}

/// `private` before a member's name: hidden outside its type's file.
fn privacy(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(PRIVATE_KW);
    m.complete(p, PRIVACY);
}

fn record_type_body(p: &mut Parser<'_>) {
    delimited(p, L_CURLY, R_CURLY, "record field", |p| {
        let field = p.start();
        let private = p.at(PRIVATE_KW) && (p.nth(1) == IDENT || p.nth(1).is_keyword());
        let private_at = p.current_range();
        if private {
            privacy(p);
        }
        if at_getter(p) {
            getter_entry(p, field);
            return true;
        }
        if at_setter(p) {
            if private {
                let name = p.nth_text(1).to_string();
                p.error(
                    SyntaxError::new(
                        "E0170",
                        format!("`private` goes on `{name}` itself, not on its setter"),
                        private_at,
                        "move `private` to the member's own line",
                    )
                    .note("`private` belongs to the member: it says who can read and set the member, whether or not a getter or a setter runs.")
                    .help(format!("write `private` on `{name}`'s own line")),
                );
            }
            setter_entry(p, field);
            return true;
        }
        // `constant id: integer`: a field can change exactly when the value
        // holding it can.
        if p.at(CONSTANT_KW) || p.at(MUTABLE_KW) {
            let keyword = p.nth_text(0).to_string();
            let range = p.current_range().start..p.nth_range(1).start;
            let requirement = p.nth(2) == COLON
                && p.nth(3) == L_PAREN
                && p.nth(4) == IDENT
                && p.nth_text(4) == "self";
            let note = if requirement {
                "A member whose function type takes `self` is already a requirement: each subtype's file provides it as a `self` function."
            } else {
                "Whether a field can change is decided by the binding that holds the value: the fields of a `mutable` value can change, those of a `constant` one can't."
            };
            p.error(
                SyntaxError::new(
                    "E0162",
                    format!("a field can't be `{keyword}`"),
                    p.current_range(),
                    format!("remove `{keyword}`"),
                )
                .note(note)
                .fix(format!("remove `{keyword}`"), range, "", true),
            );
            let m = p.start();
            p.bump_any();
            m.complete(p, ERROR);
        }
        // TypeScript's `readonly id: integer`.
        if p.at(IDENT) && p.nth_text(0) == "readonly" && matches!(p.nth(1), IDENT | QUESTION) {
            let range = p.current_range().start..p.nth_range(1).start;
            p.error(
                SyntaxError::new(
                    "E0144",
                    "Skate fields have no `readonly`",
                    p.current_range(),
                    "remove `readonly`",
                )
                .note("A value can't change through a binding that isn't `mutable`, so its fields need no `readonly`.")
                .fix("remove `readonly`", range, "", true),
            );
            let m = p.start();
            p.bump(IDENT);
            m.complete(p, ERROR);
        }
        super::check_hook_name(p);
        let name = p.nth_text(0).to_string();
        if !name_or_keyword(p, NAME) {
            if private {
                field.complete(p, RECORD_TYPE_FIELD);
                return true;
            }
            field.abandon(p);
            return false;
        }
        // TypeScript's `name?: string`.
        let optional = (p.at(QUESTION) && p.nth(1) == COLON).then(|| p.current_range());
        if optional.is_some() {
            let m = p.start();
            p.bump(QUESTION);
            m.complete(p, ERROR);
        }
        let typed = p.at(COLON);
        opt_type_annotation(p);
        let defaulted = p.at(EQ);
        if let Some(question) = optional {
            let end = p.after_previous().end;
            // With a default already written, `| null` is all it lacks.
            let added = if defaulted {
                " | null"
            } else {
                " | null = null"
            };
            let mut error = SyntaxError::new(
                "E0144",
                "a field that may be left out is written `name: T | null = null`, not `name?: T`",
                question.clone(),
                format!("use `{}`", added.trim_start()),
            )
            .note("`| null` lets the field hold `null`, and the default `= null` is what it has when it's left out.");
            error.fixes.push(crate::error::Fix {
                message: format!("use `{}`", added.trim_start()),
                edits: vec![(question, String::new()), (end..end, added.to_string())],
                mechanical: true,
            });
            p.error(error);
        }
        // `theme: string = 'light'`: the value the field has when it's
        // left out.
        if defaulted {
            // A hook (`@add`) has no type; its default is the checker's
            // to refuse.
            if !typed && !name.starts_with('@') {
                field_default_without_type(p, &name);
            }
            let default = p.start();
            p.bump(EQ);
            if !expr(p) {
                p.error_expected("a default value after `=`");
            }
            default.complete(p, DEFAULT);
        }
        field.complete(p, RECORD_TYPE_FIELD);
        true
    });
}

/// E0172: `theme = 'light'` in a type's body, a default with no type
/// before it. The parser is at the `=`.
fn field_default_without_type(p: &mut Parser<'_>, name: &str) {
    // A literal says which type it is; anything else is the writer's
    // to name.
    let ty = match p.nth(1) {
        STRING => Some("string"),
        INT_NUMBER => Some("integer"),
        FRACTION_NUMBER => Some("float"),
        TRUE_KW | FALSE_KW => Some("boolean"),
        _ => None,
    };
    let at = p.current_range();
    let mut error = SyntaxError::new(
        "E0172",
        format!("the field `{name}` needs its type"),
        at.clone(),
        "add `: <type>` before `=`",
    )
    .note("A field's type is always written, so the type's body says what every member is.");
    match ty {
        Some(ty) => {
            let value = p.nth_text(1).to_string();
            error = error.help(format!(
                "write the type, then the default: `{name}: {ty} = {value}`"
            ));
            let end = p.after_previous().end;
            error.fixes.push(crate::error::Fix {
                message: format!("write `: {ty}`"),
                edits: vec![(end..end, format!(": {ty}"))],
                mechanical: false,
            });
        }
        None => {
            error = error.help(format!(
                "write the type of `{name}` between its name and `=`"
            ));
        }
    }
    p.error(error);
}

/// `(id: integer, role as userRole: Role = 'member', $Row: type)`
pub(super) fn param_list(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, L_PAREN, R_PAREN, "parameter", |p| {
        let param = p.start();
        let is_self = p.at(IDENT) && p.nth_text(0) == "self";
        // `$Context: type = type {}`: a type parameter's default is a
        // type, written as the argument it stands for would be.
        let is_type = p.at(TYPE_VAR) && p.nth(1) == COLON && p.nth(2) == TYPE_KW;
        if !declaration_pattern(p) {
            param.abandon(p);
            return false;
        }
        opt_rename(p);
        param_type_annotation(p, is_self);
        if p.at(EQ) {
            let default = p.start();
            p.bump(EQ);
            let parsed = if is_type { type_or_value(p) } else { expr(p) };
            if !parsed {
                p.error_expected("a default value after `=`");
            }
            default.complete(p, DEFAULT);
        }
        param.complete(p, PARAM);
        true
    });
    m.complete(p, PARAM_LIST);
}
