//! `skate check --translations`: a report of a program's translations,
//! for translators and project leads.
//!
//! - `missing` (the default): each locale's missing messages, with the
//!   default language's text and the locale each falls back to;
//! - `all`: each locale's every message, its own wording or where it
//!   comes from (`← fr`), side by side for two or more locales.
//!
//! `--locale` chooses the locales (by default, every partial one for
//! `missing` and every served one for `all`), `--match` the keys (as the
//! `.mf2` file writes them, `*` matching any characters, dots too), and
//! the prefixes the groups. A pattern or a locale that finds nothing is
//! said so, not silently left empty.

use serde_json::{Value, json};
use skate_diagnostics::Files;
use skate_mf2::locale::{Served, is_same_tag, name_language};
use skate_semantics::Analysis;
use skate_semantics::i18n::{GroupReport, MessageFileReport, TranslatorReport};

/// Which report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum View {
    Missing,
    All,
}

/// What `--translations` was asked for.
pub struct Options<'a> {
    pub view: View,
    pub locales: &'a [String],
    pub patterns: &'a [String],
    pub prefixes: &'a [String],
}

/// The report, for people and as data.
pub struct Report {
    pub human: String,
    pub json: Value,
}

/// A message as a locale shows it: its own wording, or another
/// locale's.
struct Shown<'a> {
    prefix: &'a str,
    key: &'a str,
    /// The locale whose message file the text is from.
    from: &'a str,
    own: bool,
    text: &'a str,
    file: &'a str,
    line: usize,
    /// The default language's text.
    source: &'a str,
}

/// Whether `key` matches `pattern`, where `*` is any run of characters.
fn is_match(pattern: &str, key: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == key;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !key.starts_with(first) || key.len() < first.len() + last.len() || !key.ends_with(last) {
        return false;
    }
    let mut rest = &key[first.len()..key.len() - last.len()];
    for middle in &parts[1..parts.len() - 1] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    true
}

/// The text a report shows of a message: its first line, with `…` when
/// it has more.
fn show_text(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() {
        format!("{first} …")
    } else {
        first.to_string()
    }
}

fn find_message_file<'a>(group: &'a GroupReport, locale: &str) -> Option<&'a MessageFileReport> {
    group
        .message_files
        .iter()
        .find(|c| is_same_tag(&c.locale, locale))
}

pub fn build(analysis: &Analysis, files: &Files, options: &Options) -> Report {
    let mut human = String::new();
    let mut locales_json = Vec::new();
    let mut unserved: Vec<String> = Vec::new();
    let mut matched = vec![false; options.patterns.len()];
    for translator in &analysis.translators {
        report_translator(
            translator,
            files,
            options,
            &mut human,
            &mut locales_json,
            &mut unserved,
            &mut matched,
        );
    }
    if analysis.translators.is_empty() {
        human.push_str("No translations: the program calls no `addMessages`.\n");
    }
    let unmatched: Vec<&String> = options
        .patterns
        .iter()
        .zip(&matched)
        .filter(|(_, found)| !**found)
        .map(|(pattern, _)| pattern)
        .collect();
    for pattern in &unmatched {
        human.push_str(&format!("No message's key matches `--match {pattern}`.\n"));
    }
    for tag in &unserved {
        human.push_str(&format!(
            "`--locale {tag}` isn't served: no message file is in it.\n"
        ));
    }
    let unknown: Vec<&String> = options
        .prefixes
        .iter()
        .filter(|prefix| {
            !analysis
                .translators
                .iter()
                .any(|t| t.groups.iter().any(|g| &g.prefix == *prefix))
        })
        .collect();
    for prefix in &unknown {
        human.push_str(&format!(
            "`{prefix}` isn't a prefix the program's `addMessages` names.\n"
        ));
    }
    let view = match options.view {
        View::Missing => "missing",
        View::All => "all",
    };
    Report {
        human,
        json: json!({
            "view": view,
            "locales": locales_json,
            "unmatchedPatterns": unmatched,
            "unservedLocales": unserved,
            "unknownPrefixes": unknown,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn report_translator(
    translator: &TranslatorReport,
    files: &Files,
    options: &Options,
    human: &mut String,
    locales_json: &mut Vec<Value>,
    unserved: &mut Vec<String>,
    matched: &mut [bool],
) {
    let served = translator.list_served();
    let chooser = Served {
        locales: &served,
        fallback: &translator.fallback,
        default: &translator.default,
    };
    let is_complete = |tag: &str| translator.complete.iter().any(|c| is_same_tag(c, tag));
    let mut chosen: Vec<String> = Vec::new();
    for tag in options.locales {
        match served.iter().find(|s| is_same_tag(s, tag)) {
            Some(found) => chosen.push(found.clone()),
            None => {
                if !unserved.contains(tag) {
                    unserved.push(tag.clone());
                }
            }
        }
    }
    if options.locales.is_empty() {
        chosen = served
            .iter()
            .filter(|s| options.view == View::All || !is_complete(s))
            .cloned()
            .collect();
    }
    let groups: Vec<&GroupReport> = translator
        .groups
        .iter()
        .filter(|g| options.prefixes.is_empty() || options.prefixes.contains(&g.prefix))
        .collect();
    // Each chosen locale's messages, as it shows them.
    let mut shown: Vec<(String, Vec<Shown>)> = Vec::new();
    for locale in &chosen {
        let chain = chooser.list_chain(locale);
        let mut messages = Vec::new();
        for group in &groups {
            for key in &group.keys {
                let hits: Vec<usize> = options
                    .patterns
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| is_match(p, key))
                    .map(|(i, _)| i)
                    .collect();
                if !options.patterns.is_empty() && hits.is_empty() {
                    continue;
                }
                for i in hits {
                    matched[i] = true;
                }
                let source = find_message_file(group, &translator.default)
                    .and_then(|c| c.messages.iter().find(|(k, _, _)| k == key))
                    .map_or("", |(_, text, _)| text.as_str());
                let found = chain.iter().find_map(|from| {
                    let message_file = find_message_file(group, from)?;
                    let (_, text, at) = message_file.messages.iter().find(|(k, _, _)| k == key)?;
                    Some((message_file, text, *at))
                });
                let Some((message_file, text, at)) = found else {
                    continue;
                };
                let own = is_same_tag(&message_file.locale, locale);
                if options.view == View::Missing && own {
                    continue;
                }
                messages.push(Shown {
                    prefix: &group.prefix,
                    key,
                    from: &message_file.locale,
                    own,
                    text,
                    file: &message_file.name,
                    line: files.get(message_file.file).position(at).line,
                    source,
                });
            }
        }
        shown.push((locale.clone(), messages));
    }
    let total: usize = groups.iter().map(|g| g.keys.len()).sum();
    match options.view {
        View::Missing => write_missing(human, &shown, total),
        View::All if shown.len() >= 2 => write_columns(human, &shown),
        View::All => write_all(human, &shown),
    }
    for (locale, messages) in &shown {
        locales_json.push(json!({
            "locale": locale,
            "language": name_language(locale).trim_matches('`'),
            "complete": is_complete(locale),
            "messages": messages.iter().map(|m| json!({
                "prefix": m.prefix,
                "key": m.key,
                "own": m.own,
                "from": m.from,
                "text": m.text,
                "file": m.file,
                "line": m.line,
                "sourceText": m.source,
            })).collect::<Vec<_>>(),
        }));
    }
}

/// Each locale's missing messages, by group: the key, where it comes
/// from, and the default's text.
fn write_missing(out: &mut String, shown: &[(String, Vec<Shown>)], total: usize) {
    if shown.is_empty() {
        out.push_str("Nothing is missing: every language served is complete.\n");
    }
    for (locale, messages) in shown {
        let language = name_language(locale);
        if messages.is_empty() {
            out.push_str(&format!("{locale} ({language}): nothing missing\n"));
            continue;
        }
        out.push_str(&format!(
            "{locale} ({language}): {} of {} missing\n",
            messages.len(),
            count(total, "message")
        ));
        write_rows(out, messages, |m| {
            format!("← {}  {}", m.from, show_text(m.source))
        });
    }
}

/// One locale's every message, by group.
fn write_all(out: &mut String, shown: &[(String, Vec<Shown>)]) {
    for (locale, messages) in shown {
        out.push_str(&format!(
            "{locale} ({}): {}\n",
            name_language(locale),
            count(messages.len(), "message")
        ));
        write_rows(out, messages, |m| {
            if m.own {
                show_text(m.text)
            } else {
                format!("← {}  {}", m.from, show_text(m.text))
            }
        });
    }
}

/// `1 message`, `2 messages`.
fn count(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// Rows under each group's prefix, the keys in a column.
fn write_rows(out: &mut String, messages: &[Shown], cell: impl Fn(&Shown) -> String) {
    let width = messages
        .iter()
        .map(|m| m.key.chars().count())
        .max()
        .unwrap_or(0);
    let mut prefix = "";
    for message in messages {
        if message.prefix != prefix {
            prefix = message.prefix;
            out.push_str(&format!("  {prefix}\n"));
        }
        let pad = width - message.key.chars().count();
        out.push_str(&format!(
            "    {}{}  {}\n",
            message.key,
            " ".repeat(pad),
            cell(message)
        ));
    }
}

/// Two or more locales side by side: a column for the keys, then one
/// per locale, its own wording or an arrow to where it comes from.
fn write_columns(out: &mut String, shown: &[(String, Vec<Shown>)]) {
    let Some((_, first)) = shown.first() else {
        return;
    };
    let cell = |message: &Shown| {
        if message.own {
            show_text(message.text)
        } else {
            format!("← {}", message.from)
        }
    };
    // Every locale reports the same keys, in the same order.
    let mut prefix: &str = "";
    let rows: Vec<(&str, &str, Vec<String>)> = first
        .iter()
        .enumerate()
        .map(|(i, m)| {
            (
                m.prefix,
                m.key,
                shown
                    .iter()
                    .map(|(_, ms)| ms.get(i).map(cell).unwrap_or_default())
                    .collect(),
            )
        })
        .collect();
    let key_width = rows
        .iter()
        .map(|(p, k, _)| k.chars().count().max(p.chars().count()))
        .max()
        .unwrap_or(0);
    let widths: Vec<usize> = shown
        .iter()
        .enumerate()
        .map(|(i, (locale, _))| {
            rows.iter()
                .map(|(_, _, cells)| cells[i].chars().count())
                .max()
                .unwrap_or(0)
                .max(locale.chars().count())
        })
        .collect();
    let line = |out: &mut String, first: &str, cells: &[String]| {
        let mut text = format!("{first}{}", " ".repeat(key_width - first.chars().count()));
        for (i, cell) in cells.iter().enumerate() {
            text.push_str("  ");
            text.push_str(cell);
            if i + 1 < cells.len() {
                text.push_str(&" ".repeat(widths[i] - cell.chars().count()));
            }
        }
        out.push_str(text.trim_end());
        out.push('\n');
    };
    for (group, key, cells) in &rows {
        if *group != prefix {
            prefix = *group;
            let locales: Vec<String> = shown.iter().map(|(l, _)| l.clone()).collect();
            line(out, group, &locales);
        }
        line(out, key, cells);
    }
}

#[cfg(test)]
mod tests {
    use super::is_match;

    #[test]
    fn a_star_matches_any_characters_dots_too() {
        assert!(is_match("button*", "button.save"));
        assert!(is_match("button.*", "button.save"));
        assert!(is_match("*.save", "button.save"));
        assert!(is_match("b*t*e", "button.save"));
        assert!(!is_match("button.*", "buttons"));
        assert!(!is_match("save", "button.save"));
        assert!(is_match("title", "title"));
    }
}
