//! Lint warnings the type checker finds, one builder per code. They go to
//! `Analysis::lints`, which `skate lint` and the editors report; `skate
//! check` reports errors only.

use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};

use crate::collect::span;

/// L0004: `?? fail`, `?? continue` or `?? break` on a `Result` that can
/// fail in more than one way, treating every failure alike.
pub(crate) fn every_failure_alike(
    file: FileId,
    at: Range<usize>,
    what: &str,
    errors: &[String],
) -> Diagnostic {
    let listed: Vec<String> = errors.iter().map(|e| format!("`{e}`")).collect();
    let listed = match listed.as_slice() {
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
        [] => String::new(),
    };
    let (does, instead) = match what {
        "fail" => (
            "replaces them all with the same error",
            "pass them on as they are with `try`, or tell them apart with `.catch((error) => match (error) { … })`",
        ),
        _ => (
            "handles them all the same way",
            "tell them apart with `.catch((error) => match (error) { … })`, so a failure you didn't expect isn't skipped silently",
        ),
    };
    Diagnostic::warning(
        "L0004",
        format!("this can fail with {listed}, and `?? {what}` {does}"),
    )
    .primary(span(file, at), format!("every failure goes to `{what}`"))
    .note("When a call can fail in several ways, they usually deserve different handling: a missing row isn't a broken database. `?? …` can't tell them apart.")
    .help(instead)
}

/// L0005: a `match` arm that no value can reach. `removed` is what
/// removing it takes: the arm, its comma, and its line when it's alone
/// on it.
pub(crate) fn unreachable_arm(
    file: FileId,
    arm: Range<usize>,
    removed: Range<usize>,
    pattern: &str,
    after_else: bool,
) -> Diagnostic {
    let why = if after_else {
        "`else` before it already matches everything"
    } else {
        "the arms before it already match every value it could"
    };
    Diagnostic::warning("L0005", format!("the arm `{pattern} =>` can never match"))
        .primary(span(file, arm), "never reached")
        .note(format!("Arms are tried in order, and {why}. An arm that never runs is usually a mistake in the order or in the pattern."))
        .suggest(
            "remove the arm, or move it before the arm that covers it",
            [Edit::delete(span(file, removed))],
            Applicability::NeedsReview,
        )
}

/// L0007: `x[k]` where the elements themselves can be `null`.
pub(crate) fn nullable_index(
    file: FileId,
    at: Range<usize>,
    element: &str,
    base: &str,
    key: &str,
) -> Diagnostic {
    Diagnostic::warning(
        "L0007",
        "`[ ]` gives `null` both for a missing entry and for an entry that is `null`",
    )
    .primary(span(file, at), format!("the entries are `{element}`"))
    .note("`x[k]` is the lenient read: `null` when there's nothing at `k`. When the entries can be `null` themselves, the two cases look the same.")
    .help(format!("use `{base}.lookup({key})`, which fails with an error when there's no entry and gives the entry, `null` or not, when there is"))
}
