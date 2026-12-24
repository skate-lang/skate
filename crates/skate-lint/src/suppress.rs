//! Inline suppression: `// allow L0001: reason` on the line before a
//! warning, or at the end of its line. The reason is required; a comment
//! that suppresses nothing, names something that isn't a lint, or gives
//! no reason is itself reported (L0008, which can't be suppressed).
//! Notices need no suppression.

use skate_diagnostics::{Diagnostic, FileId, Level};
use skate_semantics::Program;
use skate_syntax::SyntaxKind::COMMENT;
use skate_syntax::SyntaxNode;

use crate::span;

/// An `// allow …` comment.
struct Allow {
    file: FileId,
    /// Where the comment is.
    range: std::ops::Range<usize>,
    /// The line (from 0) whose warnings it suppresses.
    line: usize,
    codes: Vec<String>,
    used: bool,
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count()
}

/// What's wrong with an `allow` comment's codes and reason, if anything.
fn problem(codes: &[String], reason: Option<&str>) -> Option<String> {
    if codes.is_empty() {
        return Some("an `allow` comment names the lint it allows: `// allow L0001: why`".into());
    }
    for code in codes {
        let lint = code.len() == 5
            && code.starts_with('L')
            && code[1..].chars().all(|c| c.is_ascii_digit());
        if lint && code == "L0008" {
            return Some("L0008 can't be allowed: fix the `allow` comment instead".into());
        }
        if !lint {
            let why = match code.chars().next() {
                Some('E') => format!(
                    "`{code}` is an error, which can't be allowed: the program isn't valid until it's fixed"
                ),
                Some('N') => format!(
                    "`{code}` is a notice, which needs no `allow`: a notice never makes a check fail"
                ),
                _ => format!("`{code}` isn't a lint code: lint codes look like `L0001`"),
            };
            return Some(why);
        }
    }
    match reason {
        Some(reason) if !reason.trim().is_empty() => None,
        _ => Some(format!(
            "`// allow {}` needs a reason after a `:`, so the next reader knows why",
            codes.join(", ")
        )),
    }
}

/// Removes the warnings an `allow` comment covers, and reports the
/// comments that are wrong or cover nothing.
pub(crate) fn apply(
    program: &Program,
    files: &[(FileId, SyntaxNode)],
    found: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    let mut allows = Vec::new();
    let mut problems = Vec::new();
    for (file, root) in files {
        let text = &program.files.get(*file).text;
        for token in root
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == COMMENT)
        {
            let Some(body) = token.text().strip_prefix("//") else {
                continue;
            };
            let Some(rest) = body.trim_start().strip_prefix("allow ") else {
                continue;
            };
            let (codes, reason) = match rest.split_once(':') {
                Some((codes, reason)) => (codes, Some(reason)),
                None => (rest, None),
            };
            let codes: Vec<String> = codes
                .split(',')
                .map(|c| c.trim().to_uppercase())
                .filter(|c| !c.is_empty())
                .collect();
            let range: std::ops::Range<usize> = token.text_range().into();
            if let Some(why) = problem(&codes, reason) {
                problems.push(
                    Diagnostic::warning("L0008", why.clone())
                        .primary(span(*file, range), "this `allow`")
                        .note("A lint is allowed with a comment naming its code and saying why: `// allow L0002: kept for the next release`, on the line before the warning or at the end of its line."),
                );
                continue;
            }
            // Alone on its line, it covers the next line; after code,
            // its own.
            let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
            let alone = text[line_start..range.start].trim().is_empty();
            let line = line_of(text, range.start) + usize::from(alone);
            allows.push(Allow {
                file: *file,
                range,
                line,
                codes,
                used: false,
            });
        }
    }
    let mut kept = Vec::new();
    for diagnostic in found {
        let at = diagnostic.primary_span();
        let covering = at
            .filter(|_| diagnostic.level == Level::Warning)
            .and_then(|at| {
                let line = line_of(&program.files.get(at.file).text, at.start);
                allows.iter_mut().find(|allow| {
                    allow.file == at.file
                        && allow.line == line
                        && allow.codes.contains(&diagnostic.code)
                })
            });
        match covering {
            Some(allow) => allow.used = true,
            None => kept.push(diagnostic),
        }
    }
    for allow in allows.iter().filter(|a| !a.used) {
        kept.push(
            Diagnostic::warning(
                "L0008",
                format!("`// allow {}` allows nothing here", allow.codes.join(", ")),
            )
            .primary(span(allow.file, allow.range.clone()), "nothing to allow")
            .note("The warning it was written for is gone, or is on another line: an `allow` covers the line after it, or its own line when it follows code.")
            .help("remove the comment, or move it next to the warning"),
        );
    }
    kept.extend(problems);
    kept
}
