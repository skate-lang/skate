//! The file, statements and declarations.

use super::*;
use crate::error::Fix;
use crate::parser::grammar::expressions::{
    block_expr, condition, expr, match_at_statement_start, postfix_condition,
};
use crate::parser::grammar::patterns::declaration_pattern;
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
    let errors_before = p.error_count();
    statement_kind(p);
    p.previous_statement_failed = p.error_count() > errors_before;
}

fn statement_kind(p: &mut Parser<'_>) {
    match p.current() {
        IMPORT_KW if p.in_block => nested_import_or_export(p),
        EXPORT_KW if p.in_block => nested_import_or_export(p),
        IMPORT_KW => import_decl(p),
        TYPE_KW => type_decl(p, None),
        CONSTANT_KW | MUTABLE_KW => binding_decl(p, None),
        IDENT if at_property(p) => binding_decl(p, None),
        EXPORT_KW => export(p),
        IF_KW => if_stmt(p),
        FOR_KW => for_stmt(p),
        WHILE_KW => while_stmt(p),
        DEFER_KW => defer_stmt(p),
        MATCH_KW => match_stmt(p),
        ELSE_KW => {
            p.error(
                SyntaxError::new(
                    "E0146",
                    "`else` without an `if` before it",
                    p.current_range(),
                    "no `if` to belong to",
                )
                .note("`else` follows the closing `}` of an `if` block: `if (a) { … } else { … }`. Check for a stray `;` or `}` before it."),
            );
            let m = p.start();
            p.bump(ELSE_KW);
            if p.at(IF_KW) {
                p.bump(IF_KW);
                if p.at(L_PAREN) {
                    super::bump_group(p);
                }
            }
            if p.at(L_CURLY) {
                super::bump_group(p);
            }
            m.complete(p, ERROR);
        }
        // The `;` of a statement that failed before reaching it: the
        // statement's error already covers it.
        SEMICOLON if p.previous_statement_failed => {
            let m = p.start();
            p.bump(SEMICOLON);
            m.complete(p, ERROR);
        }
        SEMICOLON => {
            let range = p.current_range();
            p.error(
                SyntaxError::new(
                    "E0106",
                    "unexpected `;`",
                    range.clone(),
                    "nothing to end here",
                )
                .note("A `;` ends a statement, and there's no statement here for it to end.")
                .fix("remove it", range, "", true),
            );
            let m = p.start();
            p.bump(SEMICOLON);
            m.complete(p, ERROR);
        }
        R_CURLY => {
            p.error(
                SyntaxError::new(
                    "E0147",
                    "unmatched `}`",
                    p.current_range(),
                    "no `{` for this to close",
                )
                .note("Each `}` closes a `{` opened before it, and none is open here. Usually this is an extra `}`, or a block above was closed too soon.")
                .help("remove it, or check the `{ }` pairs above this line"),
            );
            let m = p.start();
            p.bump(R_CURLY);
            m.complete(p, ERROR);
        }
        IDENT if p.nth_text(0) == "from" && p.nth(1) == IDENT => python_import(p),
        IDENT if habit_declaration(p, &mut None) => {}
        IDENT if foreign_statement(p) => {}
        kind if kind.is_reserved() && foreign_statement(p) => {}
        IDENT if p.nth_text(0) == "throw" && p.nth(1) != EQ => throw_habit(p),
        IDENT if p.nth_text(0) == "switch" && p.nth(1) == L_PAREN => switch_habit(p),
        L_CURLY if is_stray_block(p) => stray_block(p),
        _ if expressions::at_expr_start(p) => expr_stmt(p),
        _ => p.err_and_bump("expected a declaration or statement"),
    }
}

fn export(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(EXPORT_KW);
    let mut export = Some(m);
    match p.current() {
        TYPE_KW => type_decl(p, export),
        CONSTANT_KW | MUTABLE_KW => binding_decl(p, export),
        IDENT if at_property(p) => binding_decl(p, export),
        // `export const x = …`: the habit is explained, and the
        // declaration stays exported.
        IDENT if habit_declaration(p, &mut export) => {}
        _ => {
            // `export default …` and `export { … }` are whole statements
            // from JavaScript: skip them once explained.
            let skip = (p.at(IDENT) && p.nth_text(0) == "default") || p.at(L_CURLY);
            let (message, note) = match p.current() {
                IDENT if p.nth_text(0) == "default" => (
                    "Skate has no default exports".to_string(),
                    "Export the declaration by name, and import it by name: `export constant greet = …;`, then `import lib.greetings [greet];`.",
                ),
                L_CURLY => (
                    "Skate exports declarations, not lists of names".to_string(),
                    "Put `export` in front of each declaration to export: `export constant greet = …;`.",
                ),
                _ => (
                    format!(
                        "`export` must be followed by a declaration, found {}",
                        p.describe_current()
                    ),
                    "Only `constant`, `mutable`, `property`, and `type` declarations can be exported.",
                ),
            };
            p.error(
                SyntaxError::new(
                    "E0107",
                    message,
                    p.current_range(),
                    "expected `constant`, `mutable`, `property`, or `type`",
                )
                .note(note),
            );
            if skip {
                super::bump_group(p);
                super::skip_to_statement_end(p);
                p.eat(SEMICOLON);
            }
            let m = export.take().expect("the export marker");
            m.complete(p, ERROR);
        }
    }
}

/// `const x = …`, `let x = …`, `var x = …`, `function f(…)`: habits from
/// other languages, parsed as the Skate declaration with an explanation.
/// `export` is the marker of a preceding `export`, taken when the habit
/// is recognised.
fn habit_declaration(p: &mut Parser<'_>, export: &mut Option<crate::parser::Marker>) -> bool {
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
        "function" | "def" | "fn" | "func" if p.nth(1) == IDENT => (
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
    if replacement == "constant" && !mechanical {
        // Rewriting a function needs a person: explain, then skip it whole
        // (up to the end of its body).
        // Where the name ends; the parameters' spacing is the formatter's.
        let name_end = p.nth_range(1).end;
        let m = export.take().unwrap_or_else(|| p.start());
        while !p.at_eof() && !p.at(L_CURLY) && !p.at_any(STMT_RECOVERY) {
            p.bump_any();
        }
        if p.at(L_CURLY) {
            // `function greet(name) { … }` becomes
            // `constant greet = (name) => { … };`.
            let body = p.current_range().start;
            super::bump_group(p);
            let end = p.after_previous().end;
            let mut edits = vec![
                (range.clone(), String::from("constant")),
                (name_end..name_end, String::from(" = ")),
                (body..body, String::from("=> ")),
            ];
            if !p.at(SEMICOLON) {
                edits.push((end..end, String::from(";")));
            }
            error.fixes.push(crate::error::Fix {
                message: String::from("write it as a constant holding a lambda"),
                edits,
                mechanical: false,
            });
        }
        p.error(error);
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
    let m = export.take().unwrap_or_else(|| p.start());
    p.bump(IDENT);
    binding_decl_after_keyword(p, m);
    true
}

/// Statements from other languages that have no Skate counterpart to
/// parse instead (`class`, `interface`, `enum`, `do`, `foreach`, `echo`,
/// visibility and `async` keywords, namespaces): explained, then skipped
/// or, for a keyword that only qualifies a declaration, removed.
fn foreign_statement(p: &mut Parser<'_>) -> bool {
    let word = p.nth_text(0);
    let next = p.nth(1);
    let declaration_follows = matches!(next, CONSTANT_KW | MUTABLE_KW | TYPE_KW);
    let range = p.current_range();
    let (message, help) = match word {
        "class" if next == IDENT => (
            "Skate has no classes",
            "declare the data with `type User = { … };` and the behaviour with functions taking it: `constant greet = (self: User): string => …;`",
        ),
        "interface" | "struct" if next == IDENT => (
            "Skate declares shapes with `type`",
            "write `type User = { id: integer, name: string };`: fields are separated by `,`, and the declaration ends with `;`",
        ),
        "enum" if next == IDENT => (
            "Skate has no `enum`: use a union of literals",
            "write `type Role = 'admin' | 'member';`",
        ),
        "do" if next == L_CURLY => (
            "Skate has no `do … while` loop",
            "write `while (condition) { … }`; if the body must run at least once, run it once before the loop",
        ),
        "foreach" if next == L_PAREN => (
            "Skate has no `foreach`",
            "loop with `for (constant item in items) { … }`",
        ),
        "namespace" | "package" | "module" if next == IDENT => (
            "Skate has no namespaces: a file is imported by its path",
            "remove it: a file's path from the source root is its name for imports, so `src/lib/users.sk8` is `lib.users`",
        ),
        "echo" | "print" if expressions::at_expr_start_after(p) => (
            "Skate has no `echo`",
            "return a `Response` from the handler (`response.setHtml(…)`, `response.setJson(…)`) instead of printing",
        ),
        "public" | "private" | "protected" | "final" => {
            let replacement = if word == "public" { "export " } else { "" };
            let mut error = SyntaxError::new(
                "E0104",
                format!("Skate has no `{word}`"),
                range.clone(),
                "visibility keyword",
            )
            .note("`export` makes a declaration importable from other files; everything else is private to its file.");
            if declaration_follows {
                let end = p.nth_range(1).start;
                let message = if word == "public" {
                    "use `export`"
                } else {
                    "remove it"
                };
                error = error.fix(message, range.start..end, replacement, true);
            }
            p.error(error);
            let m = p.start();
            p.bump_any();
            m.complete(p, ERROR);
            statement_kind(p);
            return true;
        }
        "async" if declaration_follows || matches!(next, L_PAREN | IDENT) => {
            let end = p.nth_range(1).start;
            p.error(
                SyntaxError::new(
                    "E0104",
                    "Skate has no `async` functions",
                    range.clone(),
                    "remove `async`",
                )
                .note("A function runs to its end and returns its value directly, even when it does I/O. To run work in parallel, use `parallel`.")
                .fix("remove `async`", range.start..end, "", true),
            );
            let m = p.start();
            p.bump_any();
            m.complete(p, ERROR);
            statement_kind(p);
            return true;
        }
        _ => return false,
    };
    p.error(SyntaxError::new("E0104", message, range, "not Skate").help(help));
    // Skip the construct: up to and including its `{ … }` body (and a
    // `do`'s trailing `while (…)`), or to the end of the statement.
    let m = p.start();
    while !p.at_eof() && !p.at_any(&[L_CURLY, SEMICOLON]) && !p.at_any(super::STMT_RECOVERY) {
        super::bump_group(p);
    }
    if p.at(L_CURLY) {
        super::bump_group(p);
        if word == "do" && p.at(WHILE_KW) {
            p.bump(WHILE_KW);
            if p.at(L_PAREN) {
                super::bump_group(p);
            }
        }
    }
    p.eat(SEMICOLON);
    m.complete(p, ERROR);
    true
}

/// JavaScript's import forms, after `import`: `{ A, B } from 'path'`,
/// `name from 'path'` and `* as name from 'path'`. Reports and skips
/// the statement; returns whether it was one of them.
fn foreign_import(p: &mut Parser<'_>) -> bool {
    let statement_start = p.after_previous().start - "import".len();
    let (names, from_at) = match p.current() {
        L_CURLY => {
            let Some(close) = p.matching_offset(0) else {
                return false;
            };
            let inside = p.current_range().end..p.nth_range(close).start;
            (Some(p.text_at(inside).trim().to_string()), close + 1)
        }
        IDENT if p.nth_text(1) == "from" => (Some(p.nth_text(0).to_string()), 1),
        STAR => (None, 3),
        _ => return false,
    };
    if !(p.nth(from_at) == IDENT && p.nth_text(from_at) == "from") {
        return false;
    }
    let (message, note) = match p.current() {
        L_CURLY => (
            "Skate imports are written `import path [names];`",
            "The path is dotted from the source root (`lib.users` is `src/lib/users.sk8`), and the names go in square brackets.",
        ),
        IDENT => (
            "Skate has no default imports: name what you import",
            "Every import lists the names it uses: `import lib.users [User, findUser];`.",
        ),
        _ => (
            "Skate has no wildcard or namespace imports: list the names you use",
            "Every import lists the names it uses: `import lib.users [User, findUser];`.",
        ),
    };
    let source = (p.nth(from_at + 1) == STRING).then(|| p.nth_text(from_at + 1));
    let end = p.nth_range(from_at + 1).end;
    let mut error =
        SyntaxError::new("E0143", message, statement_start..end, "not a Skate import").note(note);
    if let (Some(names), Some((path, safe))) = (names, source.and_then(import_path)) {
        let replacement = format!("import {path} [{names}]");
        error = error.fix(
            format!("write `{replacement};`"),
            statement_start..end,
            replacement,
            safe && p.at(L_CURLY),
        );
    }
    p.error(error);
    super::skip_to_statement_end(p);
    p.eat(SEMICOLON);
    true
}

/// A quoted JavaScript module path as a Skate import path, and whether
/// the conversion is certain (it was already a dotted path).
fn import_path(quoted: &str) -> Option<(String, bool)> {
    let path = quoted.get(1..quoted.len().checked_sub(1)?)?;
    let dotted = |s: &str| !s.is_empty() && s.split('.').all(crate::names::is_name);
    if dotted(path) {
        return Some((path.to_string(), true));
    }
    let relative = path.strip_prefix("./").unwrap_or(path);
    let relative = relative.strip_suffix(".sk8").unwrap_or(relative);
    let converted = relative.replace('/', ".");
    dotted(&converted).then_some((converted, false))
}

/// Python's `from lib.users import User, find`, on one line.
fn python_import(p: &mut Parser<'_>) {
    let start = p.current_range().start;
    let m = p.start();
    let mut path = String::new();
    let mut names = String::new();
    let mut in_names = false;
    let mut end = start;
    // The statement runs to the end of the line (or a `;`).
    loop {
        p.bump_any();
        end = p.after_previous().end.max(end);
        let next_line = p.text_at(end..p.current_range().start).contains('\n');
        if p.at_eof() || p.at(SEMICOLON) || next_line {
            break;
        }
        if !in_names && p.at(IMPORT_KW) {
            in_names = true;
        } else if in_names {
            names.push_str(p.text_at(p.after_previous().end..p.current_range().end));
        } else {
            path.push_str(p.nth_text(0));
        }
    }
    let names = names.trim();
    let mut error = SyntaxError::new(
        "E0143",
        "Skate imports are written `import path [names];`",
        start..end,
        "not a Skate import",
    )
    .note("The path is dotted from the source root (`lib.users` is `src/lib/users.sk8`), and the names go in square brackets.");
    if in_names
        && !names.is_empty()
        && import_path(&format!("'{path}'")).is_some_and(|(_, dotted)| dotted)
    {
        let replacement = format!("import {path} [{names}];");
        let range = start..if p.at(SEMICOLON) {
            p.current_range().end
        } else {
            end
        };
        error = error.fix(format!("write `{replacement}`"), range, replacement, true);
    }
    p.error(error);
    p.eat(SEMICOLON);
    m.complete(p, ERROR);
}

fn import_decl(p: &mut Parser<'_>) {
    let errors_before = p.error_count();
    let m = p.start();
    p.bump(IMPORT_KW);
    if foreign_import(p) {
        m.complete(p, ERROR);
        return;
    }
    if file_path_import(p) {
        import_names(p);
        semicolon(p, errors_before);
        m.complete(p, IMPORT_DECL);
        return;
    }

    let path = p.start();
    // `@acme.billing…`: a package, which needs a namespace and a name.
    let package = p.at(HOOK_NAME).then(|| p.current_range());
    let mut segments = 0;
    if super::name_or_keyword(p, NAME) {
        segments += 1;
    } else {
        p.error_expected("a file path, like `lib.users`");
    }
    while p.at(DOT) {
        p.bump(DOT);
        if p.at(HOOK_NAME) {
            p.error(
                SyntaxError::new(
                    "E0159",
                    "only the first part of an import path starts with `@`",
                    p.current_range(),
                    "`@` in the middle of a path",
                )
                .note("`@` marks the namespace a package belongs to, at the start: `@acme.billing.stripe`."),
            );
        }
        if !super::name_or_keyword(p, NAME) {
            p.error_expected("a name after `.`");
            break;
        }
        segments += 1;
    }
    if let Some(namespace) = package
        && segments == 1
    {
        p.error(
            SyntaxError::new(
                "E0159",
                "a package import names a namespace and a package",
                namespace,
                "only a namespace",
            )
            .note("Write the package after the namespace, as in `import @skate.http [Request];`."),
        );
    }
    path.complete(p, IMPORT_PATH);
    import_names(p);
    semicolon(p, errors_before);
    m.complete(p, IMPORT_DECL);
    if !p.in_block {
        p.last_import_end = Some(p.after_previous().end);
    }
}

/// An import path written as a file path or a string: `lib/users`,
/// `./lib/users`, `'lib.users'`. Reported and skipped up to the names;
/// returns whether it was one.
fn file_path_import(p: &mut Parser<'_>) -> bool {
    let mut n = 0;
    let mut file_like = matches!(p.current(), DOT | SLASH | STRING);
    while !matches!(p.nth(n), L_BRACK | L_CURLY | SEMICOLON | EOF) {
        if matches!(p.nth(n), SLASH | STRING) {
            file_like = true;
        }
        n += 1;
    }
    if !file_like || n == 0 {
        return false;
    }
    let range = p.current_range().start..p.nth_range(n - 1).end;
    let written = p.text_at(range.clone());
    let unquoted = written.trim_matches(|c| c == '\'' || c == '"');
    let relative = unquoted.strip_prefix("./").unwrap_or(unquoted);
    let relative = relative.strip_suffix(".sk8").unwrap_or(relative);
    let dotted = relative.replace('/', ".");
    let is_dotted = !dotted.is_empty() && dotted.split('.').all(crate::names::is_name);
    let mut error = SyntaxError::new(
        "E0143",
        "import paths are dotted names from the source root, not file paths",
        range.clone(),
        "file path",
    )
    .note("`lib.users` imports `src/lib/users.sk8`, wherever the importing file is.");
    if is_dotted {
        // A relative path may not start at the source root.
        let safe = !unquoted.starts_with("./");
        error = error.fix(format!("write `{dotted}`"), range, dotted, safe);
    }
    p.error(error);
    let junk = p.start();
    for _ in 0..n {
        p.bump_any();
    }
    junk.complete(p, ERROR);
    true
}

/// The `[names]` after an import's path.
fn import_names(p: &mut Parser<'_>) {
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
                    "E0148",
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
}

fn import_list(p: &mut Parser<'_>, open: SyntaxKind, close: SyntaxKind) {
    let m = p.start();
    delimited(p, open, close, "imported name", |p| {
        if p.at(STAR) {
            p.error(
                SyntaxError::new(
                    "E0143",
                    "Skate has no wildcard imports: list the names you use",
                    p.current_range(),
                    "wildcard",
                )
                .note("Every name a file uses is visible where it's imported: `import lib.users [User, findUser];`."),
            );
            let m = p.start();
            p.bump(STAR);
            m.complete(p, ERROR);
            return true;
        }
        if !p.at_any(&[IDENT, HOOK_NAME]) {
            return false;
        }
        check_hook_name(p);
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
            if p.at(IDENT) {
                // TypeScript's `type Page<T>`.
                let at = p.current_range().start;
                p.error(
                    SyntaxError::new(
                        "E0144",
                        format!("type variables start with `$`: write `${}`", p.nth_text(0)),
                        p.current_range(),
                        "missing `$`",
                    )
                    .note("A type variable is written `$Item` where it's declared and wherever it's used.")
                    .fix("add `$`", at..at, "$", false),
                );
                let param = p.start();
                p.bump(IDENT);
                param.complete(p, GENERIC_PARAM);
                return true;
            }
            if !p.at(TYPE_VAR) {
                return false;
            }
            let param = p.start();
            p.bump(TYPE_VAR);
            // `$Params = {}`: the type used when the type is written
            // without arguments.
            if p.at(EQ) {
                p.bump(EQ);
                if !ty(p) {
                    p.error_expected("a default type after `=`");
                }
            }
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
    if p.at(L_CURLY) {
        // `type User { … }` (TypeScript's interface shape): insert the `=`
        // and parse the body anyway.
        let at = p.after_previous().end;
        p.error(
            SyntaxError::new(
                "E0149",
                "expected `=` before the type",
                p.current_range(),
                "expected `=` before this",
            )
            .note("A type declaration is `type User = { … };`.")
            .fix("add `=`", at..at, " =", true),
        );
        ty(p);
    } else if p.expect(EQ, "`=`") && !ty(p) {
        p.error_expected("a type after `=`");
    }
    semicolon(p, errors_before);
    m.complete(p, TYPE_DECL);
}

/// `property name = …`: `property` is a keyword only here, so it stays
/// usable as a name (`listing.property`).
fn at_property(p: &Parser<'_>) -> bool {
    p.nth_text(0) == "property" && (p.nth(1) == IDENT || p.nth(1).is_keyword()) && p.nth(2) == EQ
}

fn binding_decl(p: &mut Parser<'_>, export: Option<crate::parser::Marker>) {
    let m = export.unwrap_or_else(|| p.start());
    p.bump_any(); // `constant`, `mutable` or `property`
    binding_decl_after_keyword(p, m);
}

fn binding_decl_after_keyword(p: &mut Parser<'_>, m: crate::parser::Marker) {
    let errors_before = p.error_count();
    // A `self` function may be named with a keyword (`constant match =
    // (self: Routes, …) => …`): it's only ever used after `.`.
    let self_function = p.current().is_keyword()
        && p.nth(1) == EQ
        && p.nth(2) == L_PAREN
        && p.nth_text(3) == "self";
    if self_function {
        let pattern = p.start();
        let name = p.start();
        p.bump_any();
        name.complete(p, NAME);
        pattern.complete(p, IDENT_PAT);
    } else if !declaration_pattern(p) {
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

/// An expression statement, an assignment, or a control-flow statement
/// with an optional postfix `if`: `send(x);`, `count += 1;`,
/// `return x if (done);`.
fn expr_stmt(p: &mut Parser<'_>) {
    let errors_before = p.error_count();
    let m = p.start();
    if !expr(p) {
        // Always consume something, so the statement loop moves on.
        m.abandon(p);
        p.err_and_bump("expected a declaration or statement");
        return;
    }
    if p.at_any(&[EQ, PLUSEQ, MINUSEQ, STAREQ, SLASHEQ, PERCENTEQ]) {
        p.bump_any();
        if !expr(p) {
            p.error_expected("a value to assign");
            super::skip_to_statement_end(p);
        }
        // The checker says what a postfix `if` can guard.
        opt_postfix_if(p);
        semicolon(p, errors_before);
        m.complete(p, ASSIGN_STMT);
        return;
    }
    opt_postfix_if(p);
    semicolon(p, errors_before);
    m.complete(p, EXPR_STMT);
}

/// `if (condition)` after a statement: `return x if (done);`.
fn opt_postfix_if(p: &mut Parser<'_>) {
    if !p.at(IF_KW) {
        return;
    }
    let m = p.start();
    p.bump(IF_KW);
    postfix_condition(p);
    m.complete(p, POSTFIX_IF);
    if p.at(ELSE_KW) {
        p.error(
            SyntaxError::new(
                "E0133",
                "a postfix `if` has no `else`",
                p.current_range(),
                "no `else` here",
            )
            .note("For a choice between two values use a ternary, `(condition) ? a : b`; for two actions use an `if` block with `else`."),
        );
        let junk = p.start();
        while !p.at_any(STMT_RECOVERY) && !p.at_eof() {
            super::bump_group(p);
        }
        junk.complete(p, ERROR);
    }
}

/// After a block statement (`if`, `for`, `while`, a `match` statement): a
/// `;` is a mistake, removed by a mechanical fix.
fn no_semicolon_after_block(p: &mut Parser<'_>) {
    if !p.at(SEMICOLON) {
        return;
    }
    let range = p.current_range();
    p.error(
        SyntaxError::new(
            "E0127",
            "a block statement doesn't end with `;`",
            range.clone(),
            "remove this `;`",
        )
        .note("`if`, `for`, `while`, and `match` statements end with their `}`. (A declaration whose value ends in `}` still needs its `;`.)")
        .fix("remove the `;`", range, "", true),
    );
    let m = p.start();
    p.bump(SEMICOLON);
    m.complete(p, ERROR);
}

/// A block body: `{ … }`, or (a habit) a single statement without braces,
/// parsed as a block with an error.
fn body(p: &mut Parser<'_>) {
    if p.at(L_CURLY) {
        block_expr(p);
        return;
    }
    if p.at_eof() {
        p.error_expected("`{` and a block");
        return;
    }
    let start = p.current_range().start;
    let m = p.start();
    statement(p);
    let end = p.after_previous().end;
    m.complete(p, BLOCK_EXPR);
    let mut error = SyntaxError::new(
        "E0124",
        "braces around a block are required",
        start..end,
        "needs `{ }`",
    )
    .note("Skate always uses braces, even for a single statement: `if (done) { return; }`.");
    error.fixes.push(Fix {
        message: "add braces".to_string(),
        edits: vec![
            (start..start, "{ ".to_string()),
            (end..end, " }".to_string()),
        ],
        mechanical: true,
    });
    p.error(error);
}

fn if_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(IF_KW);
    if_rest(p);
    m.complete(p, IF_STMT);
    no_semicolon_after_block(p);
}

/// Everything after `if`: condition, block, and any `else` branch.
fn if_rest(p: &mut Parser<'_>) {
    condition(p);
    body(p);
    match p.current() {
        ELSE_KW => {
            let branch = p.start();
            p.bump(ELSE_KW);
            if p.at(IF_KW) {
                let nested = p.start();
                p.bump(IF_KW);
                if_rest(p);
                nested.complete(p, IF_STMT);
            } else {
                body(p);
            }
            branch.complete(p, ELSE_BRANCH);
        }
        ELSEIF_KW | ELIF_KW => {
            let range = p.current_range();
            p.error(
                SyntaxError::new(
                    "E0131",
                    format!("Skate writes `else if`, not `{}`", p.nth_text(0)),
                    range.clone(),
                    "use `else if`",
                )
                .fix("write `else if`", range, "else if", true),
            );
            let branch = p.start();
            let nested = p.start();
            p.bump_any();
            if_rest(p);
            nested.complete(p, IF_STMT);
            branch.complete(p, ELSE_BRANCH);
        }
        _ => {}
    }
}

/// A loop variable without `constant` or `mutable`, possibly with
/// another language's keyword (`const`, `let`, `var`).
fn loop_keyword_habit(p: &mut Parser<'_>) {
    let range = p.current_range();
    let replacement = match p.nth_text(0) {
        "const" if p.at(IDENT) => Some("constant"),
        "let" | "var" if p.at(IDENT) => Some("mutable"),
        _ => None,
    };
    let mut error = SyntaxError::new(
        "E0125",
        "the loop variable needs `constant` or `mutable`",
        range.clone(),
        "add `constant` or `mutable`",
    )
    .note("Write `for (constant item in items)`, or `mutable` if the loop changes the variable.");
    match replacement {
        Some(keyword) => {
            let found = p.nth_text(0);
            error.label = format!("`{found}` isn't a Skate keyword");
            error = error.fix(format!("use `{keyword}`"), range, keyword, true);
            p.error(error);
            let m = p.start();
            p.bump(IDENT);
            m.complete(p, ERROR);
        }
        None => {
            let at = range.start;
            p.error(error.fix("add `constant`", at..at, "constant ", true));
        }
    }
}

fn for_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(FOR_KW);
    if p.at(IDENT) && p.nth(1) == IN_KW {
        // Python's `for item in items:`.
        p.error(
            SyntaxError::new(
                "E0132",
                "Skate's `for` loop is `for (constant item in items) { … }`",
                p.current_range(),
                "needs `(constant …)`",
            )
            .note("The loop header goes in parentheses with `constant` or `mutable`, and the body in braces."),
        );
        // Skip the header: the rest of its line, or up to a `{`.
        let junk = p.start();
        loop {
            super::bump_group(p);
            let next_line = p
                .text_at(p.after_previous().end..p.current_range().start)
                .contains('\n');
            if p.at_eof() || p.at(L_CURLY) || next_line {
                break;
            }
        }
        junk.complete(p, ERROR);
        if p.at(L_CURLY) {
            block_expr(p);
        }
        m.complete(p, FOR_STMT);
        return;
    }
    if !p.at(L_PAREN) {
        p.error_expected("`(` after `for`");
    } else if is_c_style_for(p) {
        p.error(
            SyntaxError::new(
                "E0132",
                "Skate has no C-style `for` loop",
                p.matching_offset(0).map_or(p.current_range(), |close| {
                    p.current_range().start..p.nth_range(close).end
                }),
                "`for (init; condition; step)` isn't Skate",
            )
            .note("Loop over a collection with `for (constant item in items) { … }`, or count with `while (condition) { … }`; an array's positions come from `items.enumerate()`."),
        );
        let junk = p.start();
        super::bump_group(p);
        junk.complete(p, ERROR);
    } else {
        let close = open_paren(p);
        if !p.eat(CONSTANT_KW) && !p.eat(MUTABLE_KW) {
            loop_keyword_habit(p);
        }
        // `for (constant i, line in lines)`: Go's index and item.
        let pair = (p.at(IDENT) && p.nth(1) == COMMA && p.nth(2) == IDENT && p.nth(3) == IN_KW)
            .then(|| {
                (
                    p.current_range().start..p.nth_range(2).end,
                    p.nth_text(0).to_string(),
                    p.nth_text(2).to_string(),
                )
            });
        if !declaration_pattern(p) {
            p.error_expected("a name for the loop variable");
        }
        if let Some((names, index, item)) = pair {
            let junk = p.start();
            p.bump(COMMA);
            junk.complete(p, ERROR);
            declaration_pattern(p);
            p.bump(IN_KW);
            let start = p.current_range().start;
            if expr(p) {
                let end = p.after_previous().end;
                index_and_item(p, names, (&index, &item), start..end);
            } else {
                p.error_expected("what to loop over");
            }
        } else if p.at(IDENT) && p.nth_text(0) == "of" {
            let range = p.current_range();
            p.error(
                SyntaxError::new(
                    "E0125",
                    "Skate loops use `in`, not `of`",
                    range.clone(),
                    "use `in`",
                )
                .note("`for (constant item in items)` goes through the items, like JavaScript's `for … of`.")
                .fix("use `in`", range, "in", true),
            );
            let m = p.start();
            p.bump(IDENT);
            m.complete(p, ERROR);
            if !expr(p) {
                p.error_expected("what to loop over");
            }
        } else if p.expect(IN_KW, "`in`") && !expr(p) {
            p.error_expected("what to loop over");
        }
        close_paren(p, close);
    }
    body(p);
    m.complete(p, FOR_STMT);
    no_semicolon_after_block(p);
}

/// E0173: `for (constant i, line in lines)`, an index and an item as Go
/// writes them. `names` spans the two names and `items` what the loop
/// goes through; the fix destructures `enumerate()`'s records, renaming
/// each field to the name written.
fn index_and_item(
    p: &mut Parser<'_>,
    names: std::ops::Range<usize>,
    (index, item): (&str, &str),
    items: std::ops::Range<usize>,
) {
    let field = |field: &str, name: &str| {
        if field == name {
            field.to_string()
        } else {
            format!("{field} as {name}")
        }
    };
    let record = format!("{{ {}, {} }}", field("index", index), field("item", item));
    let written = p.text_at(items.clone()).trim().to_string();
    let error = SyntaxError::new(
        "E0173",
        format!("a `for` loop takes its items one at a time: to get each item's index, loop over `{written}.enumerate()`"),
        names.clone(),
        "two names for one item",
    )
    .note("`enumerate()` gives each item with its index, counted from 0, as a `{ index, item }` record, which the loop destructures by name. The fix reads the first name as the index, which is Go's order: swap the names if you meant the other order.");
    let mut error = error;
    error.fixes.push(crate::error::Fix {
        message: format!("write `for (constant {record} in {written}.enumerate())`"),
        edits: vec![
            (names, record.clone()),
            (items.end..items.end, ".enumerate()".to_string()),
        ],
        mechanical: false,
    });
    p.error(error);
}

/// `for (init; condition; step)`: a `;` inside the parentheses.
fn is_c_style_for(p: &Parser<'_>) -> bool {
    let Some(close) = p.matching_offset(0) else {
        return false;
    };
    (1..close).any(|n| p.nth(n) == SEMICOLON)
}

/// `defer <statement>`: the statement, with its own `;` or block, runs
/// when the enclosing block ends. What it may be is the checker's to say.
fn defer_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(DEFER_KW);
    statement(p);
    m.complete(p, DEFER_STMT);
}

fn while_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(WHILE_KW);
    condition(p);
    body(p);
    m.complete(p, WHILE_STMT);
    no_semicolon_after_block(p);
}

fn match_stmt(p: &mut Parser<'_>) {
    let errors_before = p.error_count();
    let m = p.start();
    if match_at_statement_start(p) {
        opt_postfix_if(p);
        semicolon(p, errors_before);
        m.complete(p, EXPR_STMT);
        return;
    }
    m.complete(p, EXPR_STMT);
    no_semicolon_after_block(p);
}

/// `throw X;` / `throw new X();`: Skate's statement is `fail X;`.
fn throw_habit(p: &mut Parser<'_>) {
    let errors_before = p.error_count();
    let throw = p.current_range();
    let mut edits = vec![(throw.clone(), "fail".to_string())];
    if p.nth(1) == NEW_KW {
        let new_start = p.nth_range(1).start;
        let next_start = p.nth_range(2).start;
        edits.push((new_start..next_start, String::new()));
    }
    let mut error = SyntaxError::new(
        "E0134",
        "Skate fails with `fail`, not `throw`",
        throw,
        "use `fail`",
    )
    .note("Errors are values: `fail NotFound({ id });` returns a failed `Result` to the caller.");
    error.fixes.push(Fix {
        message: "write `fail`".to_string(),
        edits,
        mechanical: true,
    });
    p.error(error);
    let m = p.start();
    let fail = p.start();
    p.bump(IDENT);
    p.eat(NEW_KW);
    expr(p);
    fail.complete(p, FAIL_EXPR);
    semicolon(p, errors_before + 1);
    m.complete(p, EXPR_STMT);
}

/// `switch (x) { … }`: Skate uses `match`.
fn switch_habit(p: &mut Parser<'_>) {
    p.error(
        SyntaxError::new(
            "E0135",
            "Skate has no `switch`; use `match`",
            p.current_range(),
            "use `match`",
        )
        .note("Write `match (value) { 'a' => { … }, else => { … }, }`. Skate checks that the arms cover every value, and one arm never falls through to the next."),
    );
    let m = p.start();
    p.bump(IDENT);
    super::bump_group(p);
    if p.at(L_CURLY) {
        super::bump_group(p);
    }
    m.complete(p, ERROR);
}

/// A `{ … }` block of statements.
pub(super) fn block_statements(p: &mut Parser<'_>) {
    let saved = std::mem::replace(&mut p.in_block, true);
    while !p.at(R_CURLY) && !p.at_eof() {
        statement(p);
    }
    p.in_block = saved;
}

/// Whether the `{` here opens a group with a `;` at its top level: never
/// an object literal, so a block in the wrong place.
fn is_stray_block(p: &Parser<'_>) -> bool {
    let Some(close) = p.matching_offset(0) else {
        return false;
    };
    let mut n = 1;
    while n < close {
        match p.nth(n) {
            SEMICOLON => return true,
            L_PAREN | L_BRACK | L_CURLY | INTERPOLATION_START => match p.matching_offset(n) {
                Some(partner) => n = partner,
                None => return false,
            },
            _ => {}
        }
        n += 1;
    }
    false
}

/// A `{ … }` block at the start of a statement. Blocks only follow a
/// keyword or `=>`; parsed as a block so its statements are checked.
/// After a statement that already failed (`whle (x) {`), that error
/// explains it.
fn stray_block(p: &mut Parser<'_>) {
    if !p.previous_statement_failed {
        p.error(
            SyntaxError::new(
                "E0157",
                "a block can't stand on its own",
                p.current_range(),
                "block without `if`, `for`, `while`, or `=>`",
            )
            .note("Blocks only follow a keyword or `=>`. Names can't be shadowed, so a block wouldn't limit anything; if the code needs its own scope, move it into a function."),
        );
    }
    let m = p.start();
    block_expr(p);
    m.complete(p, EXPR_STMT);
}

/// `import` or `export` inside a block: both belong to the file. An
/// import can move to the top unchanged; `export` is dropped.
fn nested_import_or_export(p: &mut Parser<'_>) {
    let keyword = p.current_range();
    let is_import = p.at(IMPORT_KW);
    let start = keyword.start;
    let errors = p.error_count();
    let saved = std::mem::replace(&mut p.in_block, false);
    let last_import_end = p.last_import_end;
    if is_import {
        import_decl(p);
    } else {
        export(p);
    }
    p.in_block = saved;
    // This import isn't one of the file's: keep the place to move it to.
    p.last_import_end = last_import_end;
    let end = p.after_previous().end;
    let mut error = SyntaxError::new(
        "E0155",
        if is_import {
            "`import` goes at the top level of a file"
        } else {
            "`export` goes at the top level of a file"
        },
        keyword.clone(),
        "inside a block",
    );
    if is_import {
        error = error.note("Imports belong to the whole file, so they're listed at its top.");
        if p.error_count() == errors {
            let statement = p.text_at(start..end).to_string();
            // Remove the whole line when the import is alone on it.
            let source = p.text_at(0..p.text_len());
            let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
            let line_end = source[end..].find('\n').map_or(end, |i| end + i + 1);
            let removed = if source[line_start..start].trim().is_empty()
                && source[end..line_end].trim().is_empty()
            {
                line_start..line_end
            } else {
                start..end
            };
            // After the file's last import, or at the very top.
            let insert = match p.last_import_end {
                Some(at) => (at..at, format!("\n{statement}")),
                None => (0..0, format!("{statement}\n")),
            };
            error.fixes.push(Fix {
                message: "move it to the top of the file".to_string(),
                edits: vec![(removed, String::new()), insert],
                mechanical: true,
            });
        }
    } else {
        let after = keyword.end + p.text_at(keyword.end..end).len()
            - p.text_at(keyword.end..end).trim_start().len();
        error = error
            .note("Only top-level declarations can be imported by other files; a declaration in a block is local to it.")
            .fix("remove `export`", start..after, "", true);
    }
    p.error(error);
}
