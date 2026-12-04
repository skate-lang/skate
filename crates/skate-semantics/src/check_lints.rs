//! Lint warnings the type checker finds, one builder per code. They go to
//! `Analysis::lints`, which `skate check` and the editors report; `skate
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

/// L0022: a test for a record type written inline that no value of the
/// tested type can pass. `whole` says the record type is the whole
/// pattern, so the test is always false; otherwise it's one alternative
/// of it. `reason` is the nearest miss, and `suggestion` the record type
/// with that alternative's own field types, when there is one.
pub(crate) fn never_fits(
    file: FileId,
    at: Range<usize>,
    record: &str,
    found: &str,
    reason: &str,
    suggestion: Option<&str>,
    whole: bool,
) -> Diagnostic {
    let headline = if whole {
        format!("this test is always false: a `{found}` never has the fields of `{record}`")
    } else {
        format!("`{record}` never matches: a `{found}` never has its fields")
    };
    let help = match suggestion {
        Some(fixed) => format!("test for the field types it has, `{fixed}`, or remove the test"),
        None => "test for fields the alternatives have, or remove the test".to_string(),
    };
    Diagnostic::warning("L0022", headline)
        .primary(span(file, at), "never matches")
        .note(format!("A record type written inline matches a value that has each of its fields, holding a value of the field's type; {reason}."))
        .help(help)
}

/// L0024: `\n`, `\t` or `\r` in a text template, where it is a
/// backslash and a letter. `at` spans the two characters; `letter` is
/// the second.
pub(crate) fn template_backslash(file: FileId, at: Range<usize>, letter: char) -> Diagnostic {
    let meant = match letter {
        'n' => "a line break",
        't' => "a tab",
        _ => "a carriage return",
    };
    let start = at.start;
    // Both are shown, never applied: either one changes the text the
    // template makes, and only the reader knows which was meant.
    Diagnostic::warning(
        "L0024",
        format!("`\\{letter}` in a text template is a backslash and `{letter}`, not {meant}"),
    )
    .primary(span(file, at.clone()), format!("a backslash, then `{letter}`"))
    .suggest(
        format!("for {meant}, write it in an interpolation: `{{'\\{letter}'}}`"),
        [Edit::replace(span(file, at), format!("{{'\\{letter}'}}"))],
        Applicability::NeedsReview,
    )
    .suggest(
        format!("for the backslash, double it: `\\\\{letter}`, which says so and silences this"),
        [Edit::insert(span(file, start..start), "\\")],
        Applicability::NeedsReview,
    )
    .note(format!("A template's only escapes are `` \\` ``, `\\{{` and `\\\\`: any other backslash is kept, because a labelled template's language reads its own, such as `\\d` in a `regex` template. A string's `'\\{letter}'` is {meant}."))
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

/// L0009: `bytes.fromHex` on a literal that holds a character which is
/// neither a hex digit nor whitespace, so the call always fails.
/// `inner` spans the text between the quotes. `None` when the literal
/// is hex (whether or not the digits pair up, which is the reader's
/// business and reported at run time).
///
/// The runtime `InvalidHex` message says the same thing for text that
/// didn't come from a literal: `std::errors::invalid_hex`.
pub(crate) fn hex_separators(file: FileId, inner: Range<usize>, text: &str) -> Option<Diagnostic> {
    let (offset, found) = text
        .char_indices()
        .find(|(_, c)| !c.is_ascii_hexdigit() && !c.is_ascii_whitespace())?;
    let start = inner.start + offset;
    let at = span(file, start..start + found.len_utf8());
    // Every digit of an address is also a hex digit, so a reader that
    // allowed any separator would read `10.0.0.1` as three bytes. An
    // address is what `IpAddress.parse` reads, which is `std::net`'s
    // rules (`network::read` in skate-std); dotted decimal groups that
    // aren't one (`10.0.0`) can still only have been meant as one.
    // Colon-separated pairs that aren't a whole IPv6 address
    // (`de:ad:be:ef`) are bytes with the wrong separator.
    let address = text.parse::<std::net::IpAddr>().is_ok();
    let parts: Vec<&str> = text.split('.').collect();
    let dotted = parts.len() > 1
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let diagnostic = Diagnostic::warning(
        "L0009",
        format!("`bytes.fromHex('{text}')` always fails: `{found}` isn't a hex digit"),
    )
    .primary(at, "not a hex digit")
    .note("`fromHex` reads pairs of hex digits, with ASCII whitespace allowed between bytes and nothing else. Every digit of an address is also a hex digit, so a reader that took any separator would turn `10.0.0.1` into three bytes without complaining.");
    Some(if address {
        diagnostic.help(format!(
            "if this is an IP address, read it as one: `IpAddress.parse('{text}')`, after `import @skate.network [IpAddress];`, and its `bytes` are the 4 or 16 bytes it's sent as"
        ))
    } else if dotted {
        diagnostic.help(
            "if this is meant as an IP address, `IpAddress.parse` from `@skate.network` reads one: dotted numbers aren't hex",
        )
    } else {
        // Shown, never applied: a call that always fails becoming one
        // that succeeds is a change in behaviour, not a tidy-up.
        let spaced = spaced(text);
        diagnostic.suggest(
            format!("write the separators as spaces: `'{spaced}'`"),
            [Edit::replace(span(file, inner), spaced)],
            Applicability::NeedsReview,
        )
    })
}

/// The literal with each run of separators written as one space.
fn spaced(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_hexdigit() {
            out.push(character);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

/// L0011: a handler passes the request it was handed to `client.send`.
/// `at` spans the argument; `client` and `request` are as written.
pub(crate) fn forwarded_request(
    file: FileId,
    at: Range<usize>,
    client: &str,
    request: &str,
) -> Diagnostic {
    Diagnostic::warning(
        "L0011",
        format!("`{client}.send` is given the request this handler received"),
    )
    .primary(span(file, at), "the visitor's request")
    .note("Its headers and body came from the visitor: an `authorization` header, or anything else they sent, would go on to the other service.")
    .help(format!(
        "build the request for the other service with `Request.create`, giving it only what that service needs: `{client}.send(Request.create({request}.method, {request}.url.path))`"
    ))
}

/// L0012: a `[Name]` link in a doc comment that names nothing. `at`
/// spans the name between the brackets; `hidden` says it names another
/// file's item that file doesn't export; `closest` is a name that's near
/// it, when one is.
pub(crate) fn unresolved_doc_link(
    file: FileId,
    at: Range<usize>,
    text: &str,
    hidden: bool,
    closest: Option<&str>,
) -> Diagnostic {
    if hidden {
        return Diagnostic::warning(
            "L0012",
            format!("this doc comment links to `{text}`, which its file doesn't export"),
        )
        .primary(span(file, at), "not exported")
        .note("A doc comment can link to what this file's code could use: another file's item only when that file exports it.")
        .help(format!(
            "export it from its file, or write it as code (`` `{text}` ``) instead of a link"
        ));
    }
    if closest == Some(&format!("{text}.sk8")) {
        return Diagnostic::warning(
            "L0012",
            format!("this doc comment links to the file `{text}` without its `.sk8`"),
        )
        .primary(span(file, at.clone()), "a file, written as an item")
        .note("A link to a whole file is its import path then `.sk8`, so it's never mistaken for an item of the same name.")
        .suggest(
            format!("link to `{text}.sk8`"),
            [Edit::insert(span(file, at.end..at.end), ".sk8")],
            Applicability::Mechanical,
        );
    }
    let diagnostic = Diagnostic::warning(
        "L0012",
        format!("this doc comment links to `{text}`, which isn't a name this file can see"),
    )
    .primary(span(file, at.clone()), "names nothing")
    .note("`[Name]` in a doc comment links to what `Name` means in this file's code: a name it declares or imports, a member such as `Money.cents`, a full path such as `@skate.http.Request`, or a whole file such as `@skate.http.sk8`.");
    match closest {
        Some(closest) => diagnostic.suggest(
            format!("link to `{closest}`"),
            [Edit::replace(span(file, at), closest)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!(
            "write the name as this file's code would, or `\\[{text}\\]` if the brackets are only text"
        )),
    }
}

/// L0021: `==` or `!=` with an anonymous record type on a side.
/// `compared` is the comparison of one field the type lists, written
/// with the program's own names.
pub(crate) fn record_equality(
    file: FileId,
    side: Range<usize>,
    op: &str,
    ty: &str,
    compared: Option<&str>,
) -> Diagnostic {
    let help = match compared {
        Some(compared) => format!(
            "compare the fields you mean, such as `{compared}`, or convert both sides to a named type first"
        ),
        None => {
            "compare the fields you mean, or convert both sides to a named type first".to_string()
        }
    };
    Diagnostic::warning(
        "L0021",
        format!("`{op}` compares every field these values hold, not only the ones `{ty}` lists"),
    )
    .primary(span(file, side), format!("this is `{ty}`, which a value with more fields fits"))
    .note(format!("`{op}` compares the type a value was made as and every field it holds, and a value held as a record type written in braces may hold fields that type doesn't list."))
    .help(help)
}
