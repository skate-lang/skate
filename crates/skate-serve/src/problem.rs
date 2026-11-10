//! What a request that went wrong gets, and what the log says about it.
//!
//! Every request has a reference, on each of its log entries and in a
//! 500's response, so a report from a user leads to the whole request in
//! the log. In production the
//! client gets a plain 500 with the reference; under the `development`
//! profile, the details:
//! an HTML page for a browser, JSON for anything else.

use serde_json::json;
use skate_html::escape_text;
use skate_program::Loaded;
use skate_runtime::{Request, Response};
use skate_vm::{Location, Trap};

/// What went wrong with a request.
pub(crate) enum Problem {
    /// `main` stopped: a panic, a failure passed to `panic`, a limit,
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
    let wants_html = request
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("accept") && value.contains("text/html"));
    if wants_html {
        return Response {
            status: 500,
            headers: vec![(
                "content-type".to_string(),
                "text/html; charset=utf-8".to_string(),
            )],
            body: page(request, problem, reference, loaded).into_bytes(),
        };
    }
    let Problem::Stopped(trap) = problem;
    let details = skate_program::json::trap(trap);
    let body = json!({
        "error": "Internal Server Error",
        "reference": reference,
        "request": format!("{} {}", request.method, request.target),
        "problem": details,
    });
    Response {
        status: 500,
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: format!("{body}\n").into_bytes(),
    }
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
        if let Some(top) = trap.stack.first() {
            body.push_str(&excerpt(top, loaded));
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
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>500 · {}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n{body}<p class=\"note\">Shown because the server runs the <code>development</code> profile. In production the client sees only the reference.</p>\n</body>\n</html>\n",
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
