//! L0025: an item's position in a `for` over an array, kept by hand in
//! a `mutable` counter, which `enumerate()` gives instead.
//!
//! The rule is narrow on purpose. A counter beside a loop is as often a
//! total (how many lines were read, how many offers were printed) as a
//! position, and `mutable` is the right way to keep a total. A counter
//! is read as the item's position only when all of these hold:
//!
//! - it is declared `mutable name = <integer literal>;` (with or without
//!   `: integer`), in the statement just before the `for`;
//! - the `for` goes over an array;
//! - one statement of the loop's body, its first or its last, is
//!   `name += 1;`, with no postfix `if`, so it runs once every iteration
//!   that reaches it;
//! - nothing else assigns it;
//! - the body reads it, so it's used as the position;
//! - nothing outside the loop uses it, so it isn't a count read after.
//!
//! When the step is the body's last statement and a `continue` of this
//! loop comes before it, the counter falls behind the position after
//! the first skipped item. The warning then gives both meanings that the
//! counter could have (every item's position, or a number for the items
//! kept). It offers no rewrite, since only the reader knows which one is
//! meant.

use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};
use skate_semantics::types::TypeKind;
use skate_semantics::{Analysis, Resolution};
use skate_syntax::SyntaxKind::*;
use skate_syntax::{SyntaxNode, trimmed_range};

use crate::span;

pub(crate) fn counters(analysis: &Analysis, file: FileId, root: &SyntaxNode) -> Vec<Diagnostic> {
    let text = root.text().to_string();
    root.descendants()
        .filter(|n| n.kind() == FOR_STMT)
        .filter_map(|stmt| counter(analysis, file, &text, &stmt))
        .collect()
}

/// A counter found beside one loop.
struct Counter {
    name: String,
    /// The declaration, as a statement.
    declaration: SyntaxNode,
    /// The declared name.
    declared: Range<usize>,
    /// What it starts at.
    start: u64,
    /// The `name += 1;` statement.
    step: SyntaxNode,
    /// Whether the step is the body's first statement (else its last).
    first: bool,
    /// The reads in the body, each a `NAME_REF`.
    reads: Vec<SyntaxNode>,
}

fn counter(analysis: &Analysis, file: FileId, text: &str, stmt: &SyntaxNode) -> Option<Diagnostic> {
    let found = find_counter(analysis, file, stmt)?;
    let body = stmt.children().find(|c| c.kind() == BLOCK_EXPR)?;
    let iterable = stmt
        .children()
        .filter(|c| !matches!(c.kind(), IDENT_PAT | RECORD_PAT | ARRAY_PAT | BLOCK_EXPR))
        .last()?;
    let items = iterable.text().to_string().trim().to_string();
    let name = &found.name;
    let step_range = trimmed_range(&found.step);
    // A `continue` before a step at the end skips the step.
    let skipped = (!found.first)
        .then(|| {
            own_continues(&body)
                .into_iter()
                .find(|c| trimmed_range(c).end <= step_range.start)
        })
        .flatten();
    let diagnostic = Diagnostic::warning(
        "L0025",
        if skipped.is_some() {
            format!("`{name}` falls behind each item's position after a `continue`: use `{items}.enumerate()`")
        } else {
            format!("`{name}` is kept by hand as each item's position: use `{items}.enumerate()`")
        },
    )
    .primary(span(file, found.declared.clone()), "counted by hand")
    .secondary(span(file, step_range.clone()), "stepped once in each iteration");
    let offset = found.start + u64::from(found.first);
    let position = if offset == 0 {
        "index".to_string()
    } else {
        format!("index + {offset}")
    };
    let pattern = stmt.children().find(|c| c.kind() == IDENT_PAT);
    let item = pattern
        .as_ref()
        .map(|p| p.text().to_string().trim().to_string());
    let binding = match item.as_deref() {
        Some(item) if item != "item" => format!("{{ index, item as {item} }}"),
        _ => "{ index, item }".to_string(),
    };
    let header = |items: &str| format!("for (constant {binding} in {items}.enumerate())");
    if let Some(skipped) = skipped {
        // Numbering only the items kept is `filter` first, written with
        // the `continue`'s own test when it can be.
        let kept = item
            .as_deref()
            .and_then(|item| kept_filter(analysis, file, stmt, &body, &skipped, item))
            .map(|filter| format!("{items}.filter({filter})"));
        let numbered = match &kept {
            Some(kept) => format!("filter them first: `{}`", header(kept)),
            None => format!("filter them first, with `{items}.filter(…).enumerate()`"),
        };
        return Some(
            diagnostic
                .secondary(span(file, trimmed_range(&skipped)), format!("leaves the iteration before `{name} += 1`"))
                .note(format!("An iteration that ends at the `continue` never reaches `{name} += 1`, so each item after a skipped one gets the position of the one before it. `enumerate()` gives every item its index, counted from 0, whatever the body does."))
                .help(format!(
                    "for each item's position, loop over `{}` and read `{position}` for `{name}`; to number only the items that aren't skipped, {numbered}",
                    header(&items)
                )),
        );
    }
    let diagnostic = diagnostic.note(format!(
        "`enumerate()` gives each item with its index, counted from 0, so the position always matches the item, and the loop needs no `mutable` outside it. {}",
        if offset == 0 {
            format!("`{name}` is the index.")
        } else {
            format!("`{name}` is `index + {offset}` where it's read.")
        }
    ));
    let help = format!("loop over `{items}.enumerate()` and read `{position}` for `{name}`");
    Some(
        match rewrite(file, text, stmt, &iterable, &found, &position) {
            Some(edits) => diagnostic.suggest(help, edits, Applicability::NeedsReview),
            None => diagnostic.help(format!("{help}: `{}`", header(&items))),
        },
    )
}

/// The test that keeps the items a `continue if (…)` of the body's own
/// skips, as a function of the loop's item: `(line) => line != 'bb'`.
/// `None` when the `continue` isn't one of the body's statements, or
/// its test reads a name the body declares.
fn kept_filter(
    analysis: &Analysis,
    file: FileId,
    stmt: &SyntaxNode,
    body: &SyntaxNode,
    skipped: &SyntaxNode,
    item: &str,
) -> Option<String> {
    let statement = skipped.parent().filter(|p| p.kind() == EXPR_STMT)?;
    if statement.parent().as_ref() != Some(body) {
        return None;
    }
    let condition = statement
        .children()
        .find(|c| c.kind() == POSTFIX_IF)?
        .children()
        .find(|c| c.kind() == CONDITION)?;
    let test = condition.children().next()?;
    let loop_range = trimmed_range(stmt);
    let body_range = trimmed_range(body);
    // Every name it reads is the item or declared outside the loop.
    let reads_the_body = test
        .descendants()
        .filter(|n| n.kind() == NAME_REF)
        .any(|n| {
            let at = trimmed_range(&n);
            analysis.resolutions().any(|(f, r, resolution)| {
                f == file
                    && *r == at
                    && matches!(resolution, Resolution::Local { file: decl_file, range }
                        if *decl_file == file
                            && body_range.start <= range.start
                            && range.end <= loop_range.end)
            })
        });
    if reads_the_body {
        return None;
    }
    let written = test.text().to_string().trim().to_string();
    let operator = (test.kind() == BIN_EXPR)
        .then(|| {
            test.children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| matches!(t.kind(), EQ2 | NEQ))
        })
        .flatten();
    let kept = match operator {
        Some(token) => {
            let at = usize::from(token.text_range().start()) - trimmed_range(&test).start;
            let flipped = if token.kind() == EQ2 { "!=" } else { "==" };
            format!("{}{flipped}{}", &written[..at], &written[at + 2..])
        }
        None => format!("({written}) == false"),
    };
    Some(format!("({item}) => {kept}"))
}

/// The counter beside `stmt`, if the rule finds one.
fn find_counter(analysis: &Analysis, file: FileId, stmt: &SyntaxNode) -> Option<Counter> {
    // The statement just before the loop.
    let declaration = stmt.prev_sibling()?;
    if declaration.kind() != BINDING_DECL
        || !declaration
            .children_with_tokens()
            .any(|e| e.kind() == MUTABLE_KW)
    {
        return None;
    }
    let pattern = declaration.children().find(|c| c.kind() == IDENT_PAT)?;
    let declared_name = pattern.children().find(|c| c.kind() == NAME)?;
    if let Some(annotation) = declaration.children().find(|c| c.kind() == TYPE_ANNOTATION) {
        let written: String = annotation.text().to_string().split_whitespace().collect();
        if written != ":integer" {
            return None;
        }
    }
    let value = declaration.children().find(|c| c.kind() == LITERAL)?;
    let start = integer_literal(&value)?;
    // Over an array.
    let iterable = stmt
        .children()
        .filter(|c| !matches!(c.kind(), IDENT_PAT | RECORD_PAT | ARRAY_PAT | BLOCK_EXPR))
        .last()?;
    let ty = analysis.type_of(file, &trimmed_range(&iterable))?;
    if !matches!(analysis.types.kind(ty), TypeKind::Array(_)) {
        return None;
    }
    let declared = trimmed_range(&declared_name);
    let uses: Vec<Range<usize>> = analysis
        .resolutions()
        .filter_map(|(f, r, resolution)| match resolution {
            Resolution::Local {
                file: decl_file,
                range,
            } if f == file && *decl_file == file && *range == declared && *r != declared => {
                Some(r.clone())
            }
            _ => None,
        })
        .collect();
    // Used nowhere but in the loop.
    let whole = trimmed_range(stmt);
    if uses
        .iter()
        .any(|u| u.start < whole.start || whole.end < u.end)
    {
        return None;
    }
    let body = stmt.children().find(|c| c.kind() == BLOCK_EXPR)?;
    let statements: Vec<SyntaxNode> = body.children().collect();
    let is_step = |s: &SyntaxNode| step_of(s).is_some_and(|target| uses.contains(&target));
    let (step, first) = match statements.as_slice() {
        [only] if is_step(only) => return None,
        [first, ..] if is_step(first) => (first.clone(), true),
        [.., last] if is_step(last) => (last.clone(), false),
        _ => return None,
    };
    let step_range = trimmed_range(&step);
    // Nothing else assigns it.
    let assigned_elsewhere = stmt
        .descendants()
        .filter(|n| n.kind() == ASSIGN_STMT && *n != step)
        .filter_map(|assign| assign.children().next().and_then(|t| assigned_root(&t)))
        .any(|root| uses.contains(&trimmed_range(&root)));
    if assigned_elsewhere {
        return None;
    }
    // Read in the body, outside the step.
    let body_range = trimmed_range(&body);
    let reads: Vec<SyntaxNode> = body
        .descendants()
        .filter(|n| n.kind() == NAME_REF)
        .filter(|n| {
            let r = trimmed_range(n);
            uses.contains(&r)
                && body_range.start <= r.start
                && !(step_range.start <= r.start && r.end <= step_range.end)
        })
        .collect();
    if reads.is_empty() {
        return None;
    }
    Some(Counter {
        name: skate_syntax::names::normalized(declared_name.text().to_string().trim()).into_owned(),
        declaration,
        declared,
        start,
        step,
        first,
        reads,
    })
}

/// The name a statement steps by one, `name += 1;` with no postfix
/// `if`: the range of the name.
fn step_of(statement: &SyntaxNode) -> Option<Range<usize>> {
    if statement.kind() != ASSIGN_STMT
        || statement.children().any(|c| c.kind() == POSTFIX_IF)
        || !statement.children_with_tokens().any(|e| e.kind() == PLUSEQ)
    {
        return None;
    }
    let mut children = statement.children();
    let target = children.next().filter(|t| t.kind() == NAME_REF)?;
    let value = children.next().filter(|v| v.kind() == LITERAL)?;
    (integer_literal(&value) == Some(1)).then(|| trimmed_range(&target))
}

/// A literal's value when it's a plain whole number.
fn integer_literal(literal: &SyntaxNode) -> Option<u64> {
    let token = literal
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == INT_NUMBER)?;
    token.text().replace('_', "").parse().ok()
}

/// The root of an assignment's target (`count` in `count.total = 0`).
fn assigned_root(target: &SyntaxNode) -> Option<SyntaxNode> {
    let mut node = target.clone();
    loop {
        match node.kind() {
            NAME_REF => return Some(node),
            FIELD_EXPR | INDEX_EXPR | PAREN_EXPR => node = node.children().next()?,
            _ => return None,
        }
    }
}

/// The `continue`s in `body` that leave this loop's iteration: not those of
/// a loop inside it.
fn own_continues(body: &SyntaxNode) -> Vec<SyntaxNode> {
    body.descendants()
        .filter(|n| n.kind() == CONTINUE_EXPR)
        .filter(|n| {
            !n.ancestors()
                .take_while(|a| a != body)
                .any(|a| matches!(a.kind(), FOR_STMT | WHILE_STMT | LAMBDA_EXPR))
        })
        .collect()
}

/// The edits that loop over `enumerate()` instead, when they can be
/// made without a decision: the loop binds one name, and no `index` is
/// in the way.
fn rewrite(
    file: FileId,
    text: &str,
    stmt: &SyntaxNode,
    iterable: &SyntaxNode,
    found: &Counter,
    position: &str,
) -> Option<Vec<Edit>> {
    let pattern = stmt.children().find(|c| c.kind() == IDENT_PAT)?;
    let item = pattern.text().to_string().trim().to_string();
    // `index` is the field's name, so it can't already mean something
    // else in the declaration, unless it's the counter itself.
    let scope = stmt
        .ancestors()
        .take_while(|a| a.kind() != SOURCE_FILE)
        .last()?;
    let taken = scope
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .any(|t| t.kind() == IDENT && t.text() == "index");
    if taken && found.name != "index" {
        return None;
    }
    if found.name == "index" && position != "index" {
        return None;
    }
    let binding = if item == "item" {
        "{ index, item }".to_string()
    } else {
        format!("{{ index, item as {item} }}")
    };
    let mut edits = vec![
        Edit::delete(span(
            file,
            whole_lines(text, trimmed_range(&found.declaration)),
        )),
        Edit::replace(span(file, trimmed_range(&pattern)), binding),
    ];
    let iterable_range = trimmed_range(iterable);
    let iterable_text = iterable.text().to_string().trim().to_string();
    let simple = matches!(
        iterable.kind(),
        NAME_REF | CALL_EXPR | FIELD_EXPR | INDEX_EXPR | PAREN_EXPR | ARRAY_EXPR | LITERAL
    );
    edits.push(if simple {
        Edit::insert(
            span(file, iterable_range.end..iterable_range.end),
            ".enumerate()",
        )
    } else {
        Edit::replace(
            span(file, iterable_range),
            format!("({iterable_text}).enumerate()"),
        )
    });
    let mut changes: Vec<Edit> = found
        .reads
        .iter()
        .map(|read| {
            let at = trimmed_range(read);
            let parent = read.parent().map(|p| p.kind());
            let replacement = if parent == Some(OBJECT_FIELD)
                && read.parent().is_some_and(|p| p.children().count() == 1)
            {
                // `{ number }` names its field after the counter.
                format!("{}: {position}", found.name)
            } else if position == "index"
                || matches!(
                    parent,
                    Some(
                        ARG_LIST
                            | TEMPLATE_INTERPOLATION
                            | OBJECT_FIELD
                            | ARRAY_EXPR
                            | BINDING_DECL
                    )
                )
            {
                position.to_string()
            } else {
                format!("({position})")
            };
            Edit::replace(span(file, at), replacement)
        })
        .collect();
    edits.append(&mut changes);
    edits.push(Edit::delete(span(
        file,
        whole_lines(text, trimmed_range(&found.step)),
    )));
    edits.sort_by_key(|edit| edit.span.start);
    Some(edits)
}

/// `range` widened to the whole of its lines when it's alone on them,
/// so deleting it leaves no blank line.
fn whole_lines(text: &str, range: Range<usize>) -> Range<usize> {
    let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let before_blank = text[line_start..range.start].trim().is_empty();
    let after_newline = text[range.end..].starts_with('\n');
    if before_blank && after_newline {
        line_start..range.end + 1
    } else {
        range
    }
}
