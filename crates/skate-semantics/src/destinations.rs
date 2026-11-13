//! Every `HttpClient.configure('…')` whose destination is written as a
//! literal, read against `skate.toml`'s `[network] destinations`: a client
//! the list doesn't allow is refused when the program loads, so it's
//! found on the laptop rather than when production boots.
//!
//! `skate check` runs it. A destination must be allowed under every
//! profile, since any of them may run the program (E0716). One the
//! client would refuse anyway (a path, a scheme that isn't HTTP) is the
//! runtime's to say, in its `ConfigurationError`.

use crate::Analysis;
use skate_config::Config;
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};

/// Each literal destination against each profile's list. `file` is
/// `skate.toml`'s id among the diagnostics' files and `text` its text,
/// where the fix adds the line.
pub fn check(analysis: &Analysis, config: &Config, file: FileId, text: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for client in &analysis.client_destinations {
        let Ok((scheme, host, port)) = skate_config::destination(&client.text) else {
            continue;
        };
        let refusing: Vec<&str> = config
            .profiles
            .iter()
            .filter(|profile| {
                !profile.destinations.iter().any(|d| {
                    // `https://*` takes any public host by name, and the
                    // client checks the address once it's resolved.
                    d.allows(&scheme, &host, port)
                })
            })
            .map(|profile| profile.name.as_str())
            .collect();
        if refusing.is_empty() {
            continue;
        }
        let shown = destination_text(&scheme, &host, port);
        let profiles = match refusing.as_slice() {
            [one] => format!("the `{one}` profile"),
            many if many.len() == config.profiles.len() => "any profile".to_string(),
            many => format!(
                "the {} profiles",
                many.iter()
                    .map(|p| format!("`{p}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let at = Span {
            file: client.file,
            start: client.range.start,
            end: client.range.end,
        };
        let diagnostic = Diagnostic::error(
            "E0716",
            format!("`{shown}` isn't in `skate.toml`'s `[network] destinations` for {profiles}"),
        )
        .primary(at, "the program may not send here")
        .note("`skate.toml` lists every service the program may reach, so a request can't go anywhere its code doesn't name. A client for a destination that isn't listed is refused when the program loads.");
        found.push(match addition(text, "network", "destinations", &shown) {
            Some((range, written)) => diagnostic.suggest(
                format!("add `'{shown}'` to `[network] destinations`"),
                [Edit::replace(
                    Span {
                        file,
                        start: range.start,
                        end: range.end,
                    },
                    written,
                )],
                Applicability::NeedsReview,
            ),
            None => diagnostic.help(format!(
                "add `'{shown}'` to `[network] destinations` in `skate.toml`, or to `[profiles.<name>.network] destinations` for one profile"
            )),
        });
    }
    found
}

fn destination_text(scheme: &str, host: &str, port: u16) -> String {
    let default = if scheme == "https" { 443 } else { 80 };
    if port == default {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

/// Where the top-level `[section] key` list gains `entry`, and what's
/// written there: after its last entry, or the key (or the section) where
/// there's none. `None` when the file writes the section in a way this
/// doesn't follow (a list over several lines, say), for the help to say
/// in words.
pub(crate) fn addition(
    text: &str,
    section: &str,
    key: &str,
    destination: &str,
) -> Option<(std::ops::Range<usize>, String)> {
    let mut offset = 0;
    let mut in_http = false;
    let mut has_http = false;
    // Where the section's heading line ends, for a key it doesn't have.
    let mut heading_end = None;
    let heading = format!("[{section}]");
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_http = trimmed == heading;
            has_http |= in_http;
            if in_http {
                heading_end = Some(offset + line.len());
            }
        } else if in_http
            && let Some(value) = trimmed
                .strip_prefix(key)
                .and_then(|rest| rest.trim_start().strip_prefix('='))
        {
            let value = value.trim();
            if !(value.starts_with('[') && value.ends_with(']')) {
                return None;
            }
            let close = offset + line.rfind(']')?;
            let empty = value[1..value.len() - 1].trim().is_empty();
            let written = if empty {
                format!("'{destination}'")
            } else {
                format!(", '{destination}'")
            };
            return Some((close..close, written));
        }
        offset += line.len();
    }
    if has_http {
        let at = heading_end?;
        let newline = if text[..at].ends_with('\n') { "" } else { "\n" };
        return Some((at..at, format!("{newline}{key} = ['{destination}']\n")));
    }
    let lead = if text.is_empty() || text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    Some((
        text.len()..text.len(),
        format!("{lead}[{section}]\n{key} = ['{destination}']\n"),
    ))
}
