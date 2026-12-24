//! The response to a request that went wrong, and what the log says
//! about it.
//!
//! Every request has a reference, on each of its log entries and in a
//! 500's response, so a report from a user leads to the whole request in
//! the log. In production the client gets a plain 500 with the
//! reference. Under the `development` profile it gets the details: an
//! HTML page for a browser, JSON for anything else.
//!
//! A server watching its files answers every request, while its latest
//! build fails, with why ([`broken`]), chosen the same way.

use serde_json::json;
use skate_diagnostics::Files;
use skate_html::escape_text;
use skate_program::Loaded;
use skate_runtime::{Request, Response};
use skate_std::AllowedLimits;
use skate_vm::{Location, Trap, TrapKind};

use crate::reload::Broken;

/// What went wrong with a request.
pub(crate) enum Problem {
    /// `onRequest` stopped: a panic, a failure passed to `panic`, a limit,
    /// or a failure it returned without handling.
    Stopped(Trap),
}

/// A trap as log lines: what stopped the program, and then each line of
/// its trace (the stack, the failure and its error return trace) without
/// the indentation `Display` gives them, since the log indents a
/// continuation itself.
pub(crate) fn lines(trap: &Trap) -> (String, Vec<String>) {
    let text = trap.to_string();
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().to_string();
    let detail = lines.map(|line| line.trim_start().to_string()).collect();
    (first, detail)
}

/// What a report adds to a check that refused once the program was
/// running: where the check belongs.
pub(crate) const REFUSED_LATE: &str = "This check ran after the program started. If you keep it in a top-level constant, it runs once as the program loads, and the server doesn't start until it passes.";

/// A trap that stopped a request, an event's or a timer's run, as log
/// lines: as [`lines`] gives them, except that a check that refused the
/// program (`refuse`) is said with the source, as the checker's errors
/// are, and followed by where the check belongs.
pub(crate) fn report_lines(
    trap: &Trap,
    loaded: &Loaded,
    profile: &str,
    limits: AllowedLimits,
) -> (String, Vec<String>) {
    if trap.diagnostics.is_empty() {
        let (first, mut detail) = lines(trap);
        // A line of its own for each line of the help, as the log writes
        // no line breaks inside one.
        if let Some(help) = limit_help(trap, profile, limits) {
            detail.extend(help.lines().map(str::to_string));
        }
        return (first, detail);
    }
    let bare = Trap {
        diagnostics: Vec::new(),
        ..trap.clone()
    };
    let (first, mut detail) = lines(&bare);
    let rendered = match loaded.diagnose(trap) {
        Some((diagnostics, files)) => skate_diagnostics::render_human(&diagnostics, files, false),
        None => trap
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    };
    detail.extend(rendered.trim_end().lines().map(str::to_string));
    detail.push(REFUSED_LATE.to_string());
    (first, detail)
}

/// For a run stopped by its time or memory limit, how to raise that
/// limit for the code that needs more: call `setLimits` at its start,
/// within the profile's `maximum`, or first write a higher `maximum`.
pub(crate) fn limit_help(trap: &Trap, profile: &str, limits: AllowedLimits) -> Option<String> {
    use skate_config::{show_duration, show_size};
    let heading = format!("[profiles.{profile}.limits]");
    match trap.kind {
        TrapKind::Timeout => {
            let time = limits.time;
            if time.is_fixed() {
                let more = time.default.saturating_mul(2);
                Some(format!(
                    "help: if this is meant to take longer, start its handler with `setLimits(time = {})` from `@skate.process`, and allow it in `skate.toml`, keeping {} for everything else:\n    {heading}\n    time = {{ default = '{}', maximum = '{}' }}",
                    duration_code(more),
                    show_duration(time.default),
                    show_duration(time.default),
                    show_duration(more),
                ))
            } else {
                Some(format!(
                    "help: if this is meant to take longer, start its handler with `setLimits(time = {})` from `@skate.process`: `{heading}` lets a request ask for up to {} (`maximum`). To let it ask for more, raise `maximum` there",
                    duration_code(time.maximum),
                    show_duration(time.maximum),
                ))
            }
        }
        TrapKind::MemoryLimit => {
            let memory = limits.memory;
            if memory.is_fixed() {
                let more = memory.default.saturating_mul(2);
                Some(format!(
                    "help: if this is meant to take more memory, start its handler with `setLimits(memory = {})` from `@skate.process`, and allow it in `skate.toml`, keeping {} for everything else:\n    {heading}\n    memory = {{ default = '{}', maximum = '{}' }}",
                    bytes_code(more),
                    show_size(memory.default),
                    show_size(memory.default),
                    show_size(more),
                ))
            } else {
                Some(format!(
                    "help: if this is meant to take more memory, start its handler with `setLimits(memory = {})` from `@skate.process`: `{heading}` lets a request ask for up to {} (`maximum`). To let it ask for more, raise `maximum` there",
                    bytes_code(memory.maximum),
                    show_size(memory.maximum),
                ))
            }
        }
        _ => None,
    }
}

/// A span as Skate code writes it, in the largest unit that holds it
/// whole: `Duration.fromMinutes(2)`.
fn duration_code(span: std::time::Duration) -> String {
    let ms = span.as_millis();
    for (per, name) in [
        (3_600_000, "Hours"),
        (60_000, "Minutes"),
        (1_000, "Seconds"),
    ] {
        if ms > 0 && ms.is_multiple_of(per) {
            return format!("Duration.from{name}({})", ms / per);
        }
    }
    format!("Duration.fromMilliseconds({ms})")
}

/// Bytes as Skate code writes a large number: `268_435_456`.
fn bytes_code(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('_');
        }
        out.push(digit);
    }
    out
}

/// The response for a problem with a request that hasn't been answered.
pub(crate) fn response(
    request: &Request,
    problem: &Problem,
    dev: bool,
    loaded: &Loaded,
) -> Response {
    let reference = request.reference.as_str();
    if !dev {
        return Response::text(500, format!("Internal Server Error (ref {reference})\n"));
    }
    if wants_html(request) {
        return Response::own(
            500,
            "text/html; charset=utf-8",
            page(request, problem, reference, loaded).into_bytes(),
        );
    }
    let Problem::Stopped(trap) = problem;
    let mut details = skate_program::json::trap(trap);
    // A check that refused: its diagnostics as `skate check --format
    // json` writes them, and where the check belongs.
    if let Some((diagnostics, files)) = loaded.diagnose(trap) {
        let document: serde_json::Value =
            serde_json::from_str(&skate_diagnostics::render_json(&diagnostics, files))
                .unwrap_or_else(|_| json!({}));
        details["diagnostics"] = document["diagnostics"].clone();
        details["help"] = json!(REFUSED_LATE);
    }
    let body = json!({
        "error": "Internal Server Error",
        "reference": reference,
        "request": format!("{} {}", request.method, request.target),
        "problem": details,
    });
    Response::own(500, "application/json", format!("{body}\n").into_bytes())
}

/// Whether the client is a browser, which asks for HTML.
fn wants_html(request: &Request) -> bool {
    request
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("accept") && value.contains("text/html"))
}

/// The response to every request while a watching server's latest build
/// fails: its diagnostics as `skate check` shows them, in a page for a
/// browser, and for anything else as `skate check --format json` writes
/// them, with what failed beside them. A change to a setting read only
/// as the server starts says to restart, naming each.
pub(crate) fn broken(request: &Request, broken: &Broken) -> Response {
    let (title, next) = if broken.restart {
        (
            "Restart the server",
            "Restart the server to use the new settings, or change them back to go on without restarting.",
        )
    } else {
        (
            "The latest build failed",
            "Save a fix and load this page again: every request gets this page until a build succeeds.",
        )
    };
    let empty = Files::new();
    let (diagnostics, files) = match &broken.diagnostics {
        Some((diagnostics, files)) => (diagnostics.as_slice(), files),
        None => (&[][..], &empty),
    };
    if !wants_html(request) {
        let mut body: serde_json::Value =
            serde_json::from_str(&skate_diagnostics::render_json(diagnostics, files))
                .unwrap_or_else(|_| json!({}));
        body["error"] = json!(title);
        body["problem"] = json!(broken.message);
        body["request"] = json!(format!("{} {}", request.method, request.target));
        if broken.restart {
            body["restart"] = json!(broken.detail);
        } else if broken.diagnostics.is_none() {
            body["detail"] = json!(broken.detail);
        }
        return Response::own(500, "application/json", format!("{body}\n").into_bytes());
    }
    let mut body = format!(
        "<h1>{}</h1>\n<p class=\"message\">{}</p>\n<p class=\"request\">{} {}</p>\n",
        text(title),
        text(&sentence(&broken.message)),
        text(&request.method),
        text(&request.target),
    );
    if broken.restart {
        body.push_str("<ul>\n");
        for setting in &broken.detail {
            body.push_str(&format!("<li><code>{}</code></li>\n", text(setting)));
        }
        body.push_str("</ul>\n");
    } else if !diagnostics.is_empty() {
        let rendered = skate_diagnostics::render_human(diagnostics, files, false);
        body.push_str(&format!("<pre><code>{}</code></pre>\n", text(&rendered)));
    } else if !broken.detail.is_empty() {
        body.push_str(&format!(
            "<pre><code>{}</code></pre>\n",
            text(&broken.detail.join("\n"))
        ));
    }
    let page = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\" />\n<title>500 · {}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n{body}<p class=\"note\">{} Shown because the server runs the <code>development</code> profile, which watches the project's files.</p>\n</body>\n</html>\n",
        text(title),
        text(next),
    );
    Response::own(500, "text/html; charset=utf-8", page.into_bytes())
}

/// `message` with a capital and a full stop, for a page.
fn sentence(message: &str) -> String {
    let mut chars = message.chars();
    let mut out: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// The development error page.
fn page(request: &Request, problem: &Problem, reference: &str, loaded: &Loaded) -> String {
    let mut body = String::new();
    let Problem::Stopped(trap) = problem;
    let (title, message) = (kind(trap), trap.message.clone());
    body.push_str(&format!(
        "<h1>{}</h1>\n<p class=\"message\">{}</p>\n",
        text(&title),
        text(&message)
    ));
    body.push_str(&format!(
        "<p class=\"request\">{} {} · ref {}</p>\n",
        text(&request.method),
        text(&request.target),
        text(reference)
    ));
    {
        // A check that refused: its diagnostics, as `skate check` shows
        // them, take the excerpt's place.
        match loaded.diagnose(trap) {
            Some((diagnostics, files)) => {
                let rendered = skate_diagnostics::render_human(&diagnostics, files, false);
                body.push_str(&format!(
                    "<pre><code>{}</code></pre>\n<p>{}</p>\n",
                    text(&rendered),
                    text(REFUSED_LATE)
                ));
            }
            None => {
                if let Some(top) = trap.stack.first() {
                    body.push_str(&excerpt(top, loaded));
                }
            }
        }
        body.push_str("<h2>Stack</h2>\n");
        body.push_str(&locations(&trap.stack));
        if let Some(failure) = &trap.failure {
            let said = failure.message.as_ref().unwrap_or(&failure.rendered);
            body.push_str(&format!(
                "<h2>Failure: {}</h2>\n<p class=\"message\">{}</p>\n<h3>Error return trace</h3>\n",
                text(&failure.error_type),
                text(said)
            ));
            body.push_str(&locations(&failure.trace));
        }
    }
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\" />\n<title>500 · {}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n{body}<p class=\"note\">Shown because the server runs the <code>development</code> profile. In production the client sees only the reference.</p>\n</body>\n</html>\n",
        text(&title)
    )
}

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:2rem auto;max-width:60rem;padding:0 1rem;color:#222}h1{color:#b00020;font-size:1.4rem}.message{font-size:1.1rem}.request,.note{color:#666}pre{background:#f6f6f6;padding:.75rem;overflow-x:auto}pre .here{background:#ffe0e0;display:block}ol{padding-left:1.5rem}code{font-family:ui-monospace,monospace}@media(prefers-color-scheme:dark){body{background:#181818;color:#ddd}pre{background:#242424}pre .here{background:#552222}}";

/// A trap's kind, in words.
fn kind(trap: &Trap) -> String {
    let name = format!("{:?}", trap.kind);
    let mut words = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            words.push(' ');
            words.push(c.to_ascii_lowercase());
        } else {
            words.push(c);
        }
    }
    words
}

fn locations(stack: &[Location]) -> String {
    let mut out = String::from("<ol>\n");
    for location in stack {
        out.push_str(&format!(
            "<li><code>{}</code> {}:{}:{}</li>\n",
            text(&location.function),
            text(&location.file),
            location.line,
            location.column
        ));
    }
    out.push_str("</ol>\n");
    out
}

/// Two lines either side of where the program stopped, that line marked.
/// Nothing for a program loaded from a compiled file, which has no source.
fn excerpt(location: &Location, loaded: &Loaded) -> String {
    let Some(program) = &loaded.program else {
        return String::new();
    };
    let source = program
        .infos
        .iter()
        .map(|info| program.files.get(info.id))
        .find(|file| file.name == location.file);
    let Some(source) = source else {
        return String::new();
    };
    let line = location.line as usize;
    if line == 0 {
        return String::new();
    }
    let mut out = String::from("<pre><code>");
    for (i, text_line) in source.text.lines().enumerate() {
        let number = i + 1;
        if number + 2 < line || number > line + 2 {
            continue;
        }
        let shown = format!("{number:>4} │ {}", text(text_line));
        if number == line {
            out.push_str(&format!("<span class=\"here\">{shown}</span>"));
        } else {
            out.push_str(&format!("{shown}\n"));
        }
    }
    out.push_str("</code></pre>\n");
    format!(
        "<p>{}:{}:{}</p>\n{out}",
        text(&location.file),
        location.line,
        location.column
    )
}

/// Text for the page: escaped by the same table as HTML templates.
fn text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    escape_text(value, &mut out);
    out
}
