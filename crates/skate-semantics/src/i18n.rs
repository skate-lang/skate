//! Translated messages: the message files `addMessages('i18n/pages')` reads
//! (`i18n/pages.en.mf2`, `i18n/pages.fr.mf2`), each message read into
//! what code sees of it: a path of names (`entry.count`, from
//! `[entry]` and `count`), the placeholders it takes and of what kind,
//! and its text, variants and placeholders in order, ready to become a
//! template.
//!
//! This module knows the message files and nothing of the checker: it reads
//! them ([`read_message_file`]) and works out each message's type across the
//! languages that must hold every message ([`type_messages`]), with the
//! diagnostics for what doesn't fit. `check/i18n.rs` turns the result
//! into types and IR.

use std::collections::BTreeMap;
use std::ops::Range;

use skate_diagnostics::{Diagnostic, FileId};
use skate_mf2::message::{Body, Expression, Key, Operand, Part, Pattern};
use skate_mf2::resource::{Entry, Resource};

use crate::collect::span;
use crate::ir::{Selection, Slot, TemplatePart, Variant};

/// What a placeholder takes in code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// `{$name}` or `{$name :string}`: a `string`.
    String,
    /// `{$count :integer}`: an `integer`.
    Integer,
    /// `{$price :number}`: a `decimal`.
    Decimal,
    /// `{#link}…{/link}`: an `Html<{ content: Html }>`, given the words
    /// it wraps as `content`.
    Markup,
}

impl Kind {
    /// How a diagnostic names it: the Skate type, and how a message file
    /// writes it.
    pub fn show(self) -> &'static str {
        match self {
            Kind::String => "a `string` (`{$name}` or `:string`)",
            Kind::Integer => "an `integer` (`:integer`)",
            Kind::Decimal => "a `decimal` (`:number`)",
            Kind::Markup => "markup (`{#…}…{/…}`)",
        }
    }

    /// The Skate type it takes.
    pub fn type_name(self) -> &'static str {
        match self {
            Kind::String => "string",
            Kind::Integer => "integer",
            Kind::Decimal => "decimal",
            Kind::Markup => "Html<{ content: Html }>",
        }
    }

    /// Whether a selector of this kind chooses by plural category.
    pub fn is_number(self) -> bool {
        matches!(self, Kind::Integer | Kind::Decimal)
    }
}

/// A placeholder a message takes, and where it's first written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub name: String,
    pub kind: Kind,
    /// In the message file.
    pub range: Range<usize>,
}

/// A message's text, as code will build it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Placeholder(String, Kind),
    /// `{#link}…{/link}` and the pieces it wraps.
    Wrap(String, Vec<Piece>),
    /// `.match`: each selector's placeholder and whether it's a number
    /// (chosen by plural category), then the variants, each a key per
    /// selector (`None` for `*`) and its pieces.
    Select {
        selectors: Vec<(String, bool)>,
        variants: Vec<(Vec<Option<String>>, Vec<Piece>)>,
    },
}

/// One message of a message file.
#[derive(Debug, Clone)]
pub struct Message {
    /// The names code reads it by: `["entry", "count"]` for `count`
    /// under `[entry]`, `["greetingCasual"]` for `greeting-casual`.
    pub path: Vec<String>,
    /// The key as the file writes it, with its section: `entry.count`.
    pub written: String,
    /// The key, in the file.
    pub key_range: Range<usize>,
    /// The comment above it, for whoever translates it.
    pub note: Option<String>,
    /// The placeholders it takes, in the order they're first written.
    pub placeholders: Vec<Placeholder>,
    /// Its text, or `None` when it couldn't be read (and was reported).
    pub pieces: Option<Vec<Piece>>,
    /// The message as MF2 reads it, for a reader: `Welcome back, {$name}!`.
    pub text: String,
    /// Where its value starts, in the file.
    pub value_at: usize,
    /// The lints its comment acknowledges: `# allow L0015: why`.
    pub allows: Vec<String>,
}

impl Message {
    /// Whether it chooses between variants.
    pub fn selects(&self) -> bool {
        self.pieces
            .as_ref()
            .is_some_and(|p| p.iter().any(|piece| matches!(piece, Piece::Select { .. })))
    }
}

/// A message file, once read.
#[derive(Debug, Clone)]
pub struct ParsedMessageFile {
    pub file: FileId,
    /// The locale its name ends with: `fr` for `pages.fr.mf2`.
    pub locale: String,
    /// The file's name as shown: `i18n/pages.fr.mf2`.
    pub name: String,
    /// Where its `@locale` is, or the start of the file.
    pub head: Range<usize>,
    pub messages: Vec<Message>,
    /// The keys of the missing messages that a comment acknowledges:
    /// `# allow L0016 entry.count: drafted in English for now`.
    pub allowed_gaps: Vec<String>,
}

impl ParsedMessageFile {
    pub fn find(&self, written: &str) -> Option<&Message> {
        self.messages.iter().find(|m| m.written == written)
    }
}

/// Reads one message file: the file's own diagnostics (E0740–E0744), then
/// Skate's rules for a message file: its `@locale` is the one its name ends
/// with (E0749), each key can be read as names (E0746), and each message
/// uses only what Skate formats (E0745).
pub fn read_message_file(
    file: FileId,
    name: &str,
    text: &str,
    locale: &str,
) -> (ParsedMessageFile, Vec<Diagnostic>) {
    let (resource, mut diagnostics) = skate_mf2::parse_resource(text, file);
    let head = check_locale(&resource, file, name, locale, &mut diagnostics);
    let messages = resource
        .list_entries()
        .filter_map(|entry| read_entry(entry, file, &mut diagnostics))
        .collect();
    let message_file = ParsedMessageFile {
        file,
        locale: locale.to_string(),
        name: name.to_string(),
        head,
        messages,
        allowed_gaps: find_allowed_gaps(&resource),
    };
    (message_file, diagnostics)
}

/// E0749: a file whose `@locale` isn't the one its name ends with.
/// Returns where its `@locale` is.
fn check_locale(
    resource: &Resource,
    file: FileId,
    name: &str,
    locale: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Range<usize> {
    let Some(metadata) = resource.find_locale() else {
        // Reported by the parser (E0741).
        return 0..0;
    };
    let Some(value) = &metadata.value else {
        return metadata.range.clone();
    };
    let written = value.text.trim();
    if written != locale {
        let renamed = rename_locale(name, locale, written);
        diagnostics.push(
            Diagnostic::error(
                "E0749",
                format!("`{name}` says it's in `{written}`, but its name says `{locale}`"),
            )
            .primary(span(file, value.range.clone()), format!("its name ends `.{locale}.mf2`"))
            .note("A message file's name and its `@locale` both say which language it's in, and the two must agree. So a file copied for a new language can't keep the old `@locale`.")
            .help(format!(
                "if the file is in `{locale}`, write `@locale {locale}`; if it's in `{written}`, rename it to `{renamed}`"
            )),
        );
    }
    metadata.range.clone()
}

/// `i18n/pages.fr.mf2` with `fr` as `de`: `i18n/pages.de.mf2`.
fn rename_locale(name: &str, from: &str, to: &str) -> String {
    let suffix = format!(".{from}.mf2");
    match name.strip_suffix(&suffix) {
        Some(stem) => format!("{stem}.{to}.mf2"),
        None => name.to_string(),
    }
}

/// An entry as a message: its key as names, and its text.
fn read_entry(entry: &Entry, file: FileId, diagnostics: &mut Vec<Diagnostic>) -> Option<Message> {
    let written = entry.show_key();
    let key_range = entry.id.range.clone();
    let mut path = Vec::new();
    for part in &entry.key {
        match map_key_part(&part.name, part.escaped) {
            Ok(name) => path.push(name),
            Err(problem) => {
                diagnostics.push(unmappable_key(
                    file,
                    part.range.clone(),
                    &written,
                    &part.written,
                    problem,
                ));
                return None;
            }
        }
    }
    let comment = entry
        .comment
        .as_ref()
        .map(|c| c.read_text())
        .unwrap_or_default();
    let allows: Vec<String> = comment
        .lines()
        .filter_map(read_allow)
        .map(|(code, _)| code)
        .collect();
    // The note for whoever translates it, without the `# allow` lines.
    let note = comment
        .lines()
        .filter(|line| read_allow(line).is_none())
        .collect::<Vec<_>>()
        .join("\n");
    let note = (!note.trim().is_empty()).then_some(note);
    let mut reader = MessageReader {
        file,
        key: &written,
        value: &entry.value,
        diagnostics,
        placeholders: Vec::new(),
        declared: Vec::new(),
        ok: true,
    };
    let pieces = entry
        .message
        .as_ref()
        .and_then(|message| reader.read(message));
    let placeholders = std::mem::take(&mut reader.placeholders);
    Some(Message {
        path,
        written,
        key_range,
        note,
        placeholders,
        pieces,
        text: entry.value.text.clone(),
        value_at: entry.value.range.start,
        allows,
    })
}

/// `allow L0015: the reason` (a comment's text, after `#`): the code,
/// and the rest. A reason is required: an `allow` without one is no
/// acknowledgement.
fn read_allow(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("allow ")?;
    let (code, reason) = rest.split_once(':')?;
    let code = code.trim();
    let reason = reason.trim();
    (!reason.is_empty() && code.starts_with('L')).then(|| (code.to_string(), reason.to_string()))
}

/// The keys of the missing messages that a message file's comments
/// acknowledge, anywhere in the file:
/// `# allow L0016 entry.count: drafted in English for now`.
fn find_allowed_gaps(resource: &Resource) -> Vec<String> {
    let mut comments: Vec<String> = resource
        .head
        .comments
        .iter()
        .map(|c| c.read_text())
        .collect();
    for item in &resource.items {
        match item {
            skate_mf2::resource::Item::Comment(comment) => comments.push(comment.read_text()),
            skate_mf2::resource::Item::Entry(entry) => {
                comments.extend(entry.comment.as_ref().map(|c| c.read_text()));
            }
            skate_mf2::resource::Item::Section(section) => {
                comments.extend(section.comment.as_ref().map(|c| c.read_text()));
            }
            _ => {}
        }
    }
    comments
        .iter()
        .flat_map(|text| text.lines().map(str::to_string).collect::<Vec<_>>())
        .filter_map(|line| read_allow(&line))
        .filter_map(|(code, _)| {
            code.strip_prefix("L0016 ")
                .map(|key| key.trim().to_string())
        })
        .collect()
}

/// Why a part of a key can't be a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyProblem {
    Digit,
    /// Holds a character a name can't: a symbol, an invisible
    /// character, a compatibility form of a letter.
    NotAName,
    Escaped,
    /// Starts or ends with `-`, or has two together.
    Hyphen,
}

/// A part of a key as a Skate name: a hyphen is dropped and the letter
/// after it made a capital (`greeting-casual` is `greetingCasual`). The
/// result follows the name rule, and is composed (NFC) like any name,
/// so two keys spelled with `é` composed and decomposed are one name.
pub fn map_key_part(part: &str, escaped: bool) -> Result<String, KeyProblem> {
    if escaped {
        return Err(KeyProblem::Escaped);
    }
    if part.starts_with(char::is_numeric) {
        return Err(KeyProblem::Digit);
    }
    if part.starts_with('-') || part.ends_with('-') || part.contains("--") {
        return Err(KeyProblem::Hyphen);
    }
    let mut name = String::with_capacity(part.len());
    let mut upper = false;
    for c in part.chars() {
        if c == '-' {
            upper = true;
        } else if upper {
            // A letter without case stays itself.
            name.extend(c.to_uppercase());
            upper = false;
        } else {
            name.push(c);
        }
    }
    if !skate_syntax::names::is_name(&name) {
        return Err(KeyProblem::NotAName);
    }
    Ok(skate_syntax::names::normalized(&name).into_owned())
}

/// E0746: a part of a key that code couldn't name.
fn unmappable_key(
    file: FileId,
    range: Range<usize>,
    key: &str,
    part: &str,
    problem: KeyProblem,
) -> Diagnostic {
    let (label, why, help) = match problem {
        KeyProblem::Digit => (
            "starts with a digit",
            "A name in code can't start with a digit.",
            format!(
                "rename it so it starts with a letter: `{}`",
                suggest_letter_start(part)
            ),
        ),
        KeyProblem::NotAName => (
            "holds a character a name can't",
            "Each part of a key becomes a name in code, which is letters from any script, marks, digits, and `_` (and `-` here, which is dropped).",
            {
                let plain = skate_syntax::names::plain(part);
                match skate_syntax::names::problem(&part.replace('-', "")) {
                    Some(why) if plain != part && map_key_part(&plain, false).is_ok() => {
                        format!("rename it `{plain}`: the part `{part}` {why}")
                    }
                    Some(why) => format!("rename it: the part `{part}` {why}"),
                    None => "rename it with letters, digits, `_`, and `-` only".to_string(),
                }
            },
        ),
        KeyProblem::Escaped => (
            "uses an escape",
            "An escaped character (`\\:`, `\\.`) can't be part of a name in code.",
            "rename it with letters, digits, `_`, and `-` only".to_string(),
        ),
        KeyProblem::Hyphen => (
            "has a hyphen at its start or end, or two together",
            "A hyphen in a key is dropped and the letter after it made a capital (`greeting-casual` is `greetingCasual`), which needs a letter on each side.",
            format!(
                "rename it with one hyphen between words: `{}`",
                part.split('-')
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join("-")
            ),
        ),
    };
    Diagnostic::error(
        "E0746",
        format!("the key `{key}` can't be read as a name in code"),
    )
    .primary(span(file, range), label)
    .note(why)
    .help(help)
}

/// A name for a part that starts with digits: one digit spelt out
/// (`2fa` as `two-fa`, which code reads as `twoFa`), more moved to the
/// end (`404-page` as `page-404`).
fn suggest_letter_start(part: &str) -> String {
    const WORDS: [&str; 10] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
    let rest = part[digits.len()..].trim_start_matches(['-', '_']);
    match (digits.parse::<usize>(), rest.is_empty()) {
        (Ok(n), false) if digits.len() == 1 => format!("{}-{rest}", WORDS[n]),
        (_, false) => format!("{rest}-{digits}"),
        (_, true) => format!("n{digits}"),
    }
}

/// Reads one message's MF2 into pieces, noting its placeholders.
struct MessageReader<'a> {
    file: FileId,
    key: &'a str,
    value: &'a skate_mf2::resource::Value,
    diagnostics: &'a mut Vec<Diagnostic>,
    placeholders: Vec<Placeholder>,
    /// What `.input` declared: each variable's kind.
    declared: Vec<(String, Kind)>,
    ok: bool,
}

impl MessageReader<'_> {
    fn read(&mut self, message: &skate_mf2::Message) -> Option<Vec<Piece>> {
        for declaration in &message.declarations {
            match declaration {
                skate_mf2::message::Declaration::Input { expression, .. } => {
                    let variable = declaration.variable();
                    let kind = self.read_function(expression);
                    if let Some(kind) = kind {
                        self.declared.push((variable.name.clone(), kind));
                        self.note(&variable.name, kind, variable.range.clone());
                    }
                }
                skate_mf2::message::Declaration::Local { range, .. } => {
                    self.unsupported(
                        range.clone(),
                        "a `.local` declaration",
                        "Declare what the message takes with `.input`, and format it where it's shown.",
                    );
                }
            }
        }
        let pieces = match &message.body {
            Body::Pattern(pattern) => self.read_pattern(pattern),
            Body::Matcher(matcher) => {
                let selectors: Vec<(String, bool)> = matcher
                    .selectors
                    .iter()
                    .map(|variable| {
                        let kind = self.kind_of(&variable.name).unwrap_or(Kind::String);
                        (variable.name.clone(), kind.is_number())
                    })
                    .collect();
                let variants = matcher
                    .variants
                    .iter()
                    .map(|variant| {
                        let keys = variant
                            .keys
                            .iter()
                            .map(|key| match key {
                                Key::Literal(literal) => Some(literal.value.clone()),
                                Key::CatchAll(_) => None,
                            })
                            .collect();
                        (keys, self.read_pattern(&variant.pattern))
                    })
                    .collect();
                vec![Piece::Select {
                    selectors,
                    variants,
                }]
            }
        };
        self.ok.then_some(pieces)
    }

    fn read_pattern(&mut self, pattern: &Pattern) -> Vec<Piece> {
        // The markup opened and not yet closed, each with the pieces
        // before it; the innermost last.
        let mut open: Vec<(&skate_mf2::message::Markup, Vec<Piece>)> = Vec::new();
        let mut pieces = Vec::new();
        for part in &pattern.parts {
            match part {
                Part::Text(text) => push_text(&mut pieces, &text.value),
                Part::Expression(expression) => {
                    if let Some(piece) = self.read_expression(expression) {
                        match piece {
                            Piece::Text(text) => push_text(&mut pieces, &text),
                            other => pieces.push(other),
                        }
                    }
                }
                Part::Markup(markup) => {
                    if let Some(option) = markup.options.first() {
                        self.unsupported(
                            option.range.clone(),
                            &format!("an option on markup, `{}`", option.name),
                            "Write the markup without options: the code that fills it writes the tag.",
                        );
                    }
                    let name = markup.name.to_string();
                    match markup.kind {
                        skate_mf2::message::MarkupKind::Open => {
                            open.push((markup, std::mem::take(&mut pieces)));
                        }
                        skate_mf2::message::MarkupKind::Close => match open.pop() {
                            Some((opening, before)) if opening.name.to_string() == name => {
                                self.note(&name, Kind::Markup, opening.name.range.clone());
                                let inner = std::mem::replace(&mut pieces, before);
                                pieces.push(Piece::Wrap(name, inner));
                            }
                            Some((opening, _)) => {
                                let other = opening.name.to_string();
                                self.unsupported(
                                        markup.range.clone(),
                                        &format!("`{{/{name}}}` while `{{#{other}}}` is open"),
                                        &format!("Close `{{#{other}}}` with `{{/{other}}}` first: the markup opened last closes first."),
                                    );
                                return Vec::new();
                            }
                            None => {
                                self.unsupported(
                                    markup.range.clone(),
                                    &format!("`{{/{name}}}` with no `{{#{name}}}` before it"),
                                    &format!(
                                        "Open it where the words it wraps start: `{{#{name}}}`."
                                    ),
                                );
                            }
                        },
                        skate_mf2::message::MarkupKind::Standalone => {
                            self.unsupported(
                                markup.range.clone(),
                                &format!("markup that wraps nothing, `{{#{name}/}}`"),
                                "Wrap the words it marks, `{#link}the rules{/link}`, or leave it to the code around the message.",
                            );
                        }
                    }
                }
            }
        }
        if let Some((opening, _)) = open.pop() {
            let name = opening.name.to_string();
            self.unsupported(
                opening.range.clone(),
                &format!("`{{#{name}}}` that isn't closed"),
                &format!("Close it where the words it wraps end: `{{/{name}}}`."),
            );
        }
        pieces
    }

    /// A placeholder, or literal text.
    fn read_expression(&mut self, expression: &Expression) -> Option<Piece> {
        let kind = match &expression.function {
            Some(_) => Some(self.read_function(expression)?),
            None => None,
        };
        match &expression.operand {
            Some(Operand::Variable(variable)) => {
                let kind = match (kind, self.kind_of(&variable.name)) {
                    (Some(kind), _) | (None, Some(kind)) => kind,
                    (None, None) => Kind::String,
                };
                self.note(&variable.name, kind, variable.range.clone());
                Some(Piece::Placeholder(variable.name.clone(), kind))
            }
            Some(Operand::Literal(literal)) => {
                if kind.is_some_and(|k| k != Kind::String) {
                    self.unsupported(
                        expression.range.clone(),
                        "a number written in the message",
                        "Write the number as text, or pass it in as a placeholder.",
                    );
                    return None;
                }
                Some(Piece::Text(literal.value.clone()))
            }
            None => {
                self.unsupported(
                    expression.range.clone(),
                    "a function with nothing to format",
                    "Give the function a placeholder to format: `{$count :integer}`.",
                );
                None
            }
        }
    }

    /// The kind a function annotation gives: `:string`, `:integer` or
    /// `:number`, with no options.
    fn read_function(&mut self, expression: &Expression) -> Option<Kind> {
        let function = expression.function.as_ref()?;
        let name = function.name.to_string();
        let kind = match name.as_str() {
            "string" => Kind::String,
            "integer" => Kind::Integer,
            "number" => Kind::Decimal,
            _ => {
                let help = match name.as_str() {
                    "date" | "time" | "datetime" => "Skate can't format dates here until it has time zones. Pass the date in as text the app has formatted, `{$signed}`.".to_string(),
                    _ => "Skate formats `:string`, `:integer`, and `:number`: use one of them.".to_string(),
                };
                self.unsupported(
                    function.name.range.clone(),
                    &format!("the function `:{name}`"),
                    &help,
                );
                return None;
            }
        };
        if let Some(option) = function.options.first() {
            self.unsupported(
                option.range.clone(),
                &format!("the option `{}`", option.name),
                &format!(
                    "Write `:{name}` without options: Skate formats it for the visitor's language."
                ),
            );
            return None;
        }
        Some(kind)
    }

    /// What `.input` declared `name` as.
    fn kind_of(&self, name: &str) -> Option<Kind> {
        self.declared
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, kind)| *kind)
    }

    /// Notes a placeholder; one used as two kinds is E0750.
    fn note(&mut self, name: &str, kind: Kind, range: Range<usize>) {
        let at = self.value.locate(range);
        match self.placeholders.iter().find(|p| p.name == name) {
            Some(first) if first.kind != kind => {
                let diagnostic = kind_clash(
                    self.file,
                    at,
                    self.file,
                    first.range.clone(),
                    self.key,
                    name,
                    first.kind,
                    kind,
                );
                self.diagnostics.push(diagnostic);
                self.ok = false;
            }
            Some(_) => {}
            None => self.placeholders.push(Placeholder {
                name: name.to_string(),
                kind,
                range: at,
            }),
        }
    }

    /// E0745: something MF2 has that Skate doesn't format.
    fn unsupported(&mut self, range: Range<usize>, what: &str, help: &str) {
        self.ok = false;
        let at = self.value.locate(range);
        self.diagnostics.push(
            Diagnostic::error("E0745", format!("in `{}`, Skate can't format {what}", self.key))
                .primary(span(self.file, at), "not supported")
                .note("A message may use text, placeholders (`{$name}`, `{$count :integer}`, `{$price :number}`), and `.match`.")
                .help(help.to_string()),
        );
    }
}

fn push_text(pieces: &mut Vec<Piece>, text: &str) {
    if text.is_empty() {
        return;
    }
    match pieces.last_mut() {
        Some(Piece::Text(last)) => last.push_str(text),
        _ => pieces.push(Piece::Text(text.to_string())),
    }
}

/// E0750: one placeholder as two kinds.
#[allow(clippy::too_many_arguments)]
fn kind_clash(
    file: FileId,
    at: Range<usize>,
    first_file: FileId,
    first_at: Range<usize>,
    key: &str,
    name: &str,
    first: Kind,
    second: Kind,
) -> Diagnostic {
    Diagnostic::error(
        "E0750",
        format!(
            "in `{key}`, `${name}` is {} here and {} elsewhere",
            second.show(),
            first.show()
        ),
    )
    .primary(span(file, at), second.show())
    .secondary(span(first_file, first_at), first.show())
    .note("Code fills a placeholder with one value, of one type, for every language.")
    .help(format!(
        "write `${name}` the same way everywhere: `{{${name} :{}}}`",
        match first {
            Kind::String | Kind::Markup => "string",
            Kind::Integer => "integer",
            Kind::Decimal => "number",
        }
    ))
}

/// A message's type: what every message file that must hold it says it
/// takes, together.
#[derive(Debug, Clone)]
pub struct Typed {
    pub path: Vec<String>,
    pub written: String,
    /// Each placeholder and its kind, by name.
    pub placeholders: BTreeMap<String, Kind>,
}

impl Typed {
    /// Whether it's a page (`Html`) rather than text: it has markup.
    pub fn is_html(&self) -> bool {
        self.placeholders.values().any(|kind| *kind == Kind::Markup)
    }
}

/// The messages of a group of message files (one prefix), typed by its
/// complete message files, with the diagnostics for what doesn't fit:
///
/// - a complete message file lacking a message another has (E0753);
/// - a placeholder of two kinds (E0750);
/// - a partial message file with a message (E0752) or a placeholder (E0751)
///   no complete message file has;
/// - two keys read as one name, or a message where another's section
///   is (E0747), and a top-level message called `locale` (E0748).
pub fn type_messages(
    message_files: &[ParsedMessageFile],
    complete: &[String],
) -> (Vec<Typed>, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let is_complete = |message_file: &ParsedMessageFile| {
        complete
            .iter()
            .any(|c| same_locale(c, &message_file.locale))
    };
    let full: Vec<&ParsedMessageFile> = message_files.iter().filter(|c| is_complete(c)).collect();
    // Every key a complete message file has, in the order first seen.
    let mut typed: Vec<Typed> = Vec::new();
    // Where each placeholder's kind was first seen.
    let mut seen: BTreeMap<(String, String), (FileId, Range<usize>)> = BTreeMap::new();
    for message_file in &full {
        for message in &message_file.messages {
            let index = match typed.iter().position(|t| t.written == message.written) {
                Some(index) => index,
                None => {
                    typed.push(Typed {
                        path: message.path.clone(),
                        written: message.written.clone(),
                        placeholders: BTreeMap::new(),
                    });
                    typed.len() - 1
                }
            };
            for placeholder in &message.placeholders {
                let entry = &mut typed[index];
                match entry.placeholders.get(&placeholder.name) {
                    Some(&kind) if kind != placeholder.kind => {
                        let (first_file, first_at) =
                            seen[&(message.written.clone(), placeholder.name.clone())].clone();
                        diagnostics.push(kind_clash(
                            message_file.file,
                            placeholder.range.clone(),
                            first_file,
                            first_at,
                            &message.written,
                            &placeholder.name,
                            kind,
                            placeholder.kind,
                        ));
                    }
                    Some(_) => {}
                    None => {
                        entry
                            .placeholders
                            .insert(placeholder.name.clone(), placeholder.kind);
                        seen.insert(
                            (message.written.clone(), placeholder.name.clone()),
                            (message_file.file, placeholder.range.clone()),
                        );
                    }
                }
            }
        }
    }
    for message_file in &full {
        for message in &typed {
            if message_file.find(&message.written).is_some() {
                continue;
            }
            let (other, at) = full
                .iter()
                .find_map(|c| c.find(&message.written).map(|m| (c, m.key_range.clone())))
                .expect("a typed message is in some complete message file");
            diagnostics.push(
                Diagnostic::error(
                    "E0753",
                    format!("`{}` has no `{}`, which `{}` has", message_file.name, message.written, other.name),
                )
                .primary(span(message_file.file, message_file.head.clone()), format!("`{}` must hold every message", message_file.locale))
                .secondary(span(other.file, at), "here")
                .note(format!(
                    "`{}` is listed in `complete`, so its message files hold every message, and visitors who read it never see another language's text.",
                    message_file.locale
                ))
                .help(format!(
                    "add `{} = …` to `{}`, translated; or, while it's being translated, take `'{}'` out of `complete` and it is served as partial",
                    message.written, message_file.name, message_file.locale
                )),
            );
        }
    }
    for message_file in message_files.iter().filter(|c| !is_complete(c)) {
        for message in &message_file.messages {
            let Some(found) = typed.iter().find(|t| t.written == message.written) else {
                diagnostics.push(
                    Diagnostic::error(
                        "E0752",
                        format!("`{}` has a message no complete message file has: `{}`", message_file.name, message.written),
                    )
                    .primary(span(message_file.file, message.key_range.clone()), "not in any complete message file")
                    .note(format!(
                        "`{}` isn't in `complete`. It translates the messages that the complete message files define, and may leave some out, but it can't add one: code couldn't read that message in the other languages.",
                        message_file.locale
                    ))
                    .help(format!(
                        "add `{}` to a complete message file first, or remove it here (a misspelt key is the usual cause)",
                        message.written
                    )),
                );
                continue;
            };
            for placeholder in &message.placeholders {
                match found.placeholders.get(&placeholder.name) {
                    None => diagnostics.push(
                        Diagnostic::error(
                            "E0751",
                            format!(
                                "in `{}`, `{}` uses `${}`, which no complete message file's message takes",
                                message.written, message_file.name, placeholder.name
                            ),
                        )
                        .primary(span(message_file.file, placeholder.range.clone()), "code doesn't fill this")
                        .note("Code fills the placeholders the complete message files' messages take, so a partial message file's message can only use those.")
                        .help(match found.placeholders.keys().next() {
                            Some(name) => format!("use one of the message's placeholders, such as `{{${name}}}`, or add `${}` to the complete message files' message first", placeholder.name),
                            None => format!("write the message without `${}`, or add it to the complete message files' message first", placeholder.name),
                        }),
                    ),
                    Some(&kind) if kind != placeholder.kind => {
                        let (first_file, first_at) = seen[&(message.written.clone(), placeholder.name.clone())].clone();
                        diagnostics.push(kind_clash(
                            message_file.file,
                            placeholder.range.clone(),
                            first_file,
                            first_at,
                            &message.written,
                            &placeholder.name,
                            kind,
                            placeholder.kind,
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    check_names(&full, &typed, &mut diagnostics);
    (typed, diagnostics)
}

/// E0747 for two keys read as one name, or a message where another's
/// section is; E0748 for a top-level message called `locale`.
fn check_names(full: &[&ParsedMessageFile], typed: &[Typed], diagnostics: &mut Vec<Diagnostic>) {
    let place = |written: &str| -> (FileId, Range<usize>) {
        full.iter()
            .find_map(|c| c.find(written).map(|m| (c.file, m.key_range.clone())))
            .unwrap_or_else(|| (full[0].file, 0..0))
    };
    for (i, message) in typed.iter().enumerate() {
        if message.path.len() == 1 && message.path[0] == "locale" {
            let (file, at) = place(&message.written);
            diagnostics.push(
                Diagnostic::error("E0748", format!("a message can't be called `{}`", message.written))
                    .primary(span(file, at), "`t.locale` is the bound translator's language")
                    .note("A bound translator's `locale` field says which language it reads (`<html lang=\"{t.locale}\">`), so no top-level message can have that name.")
                    .help("rename it, or put it in a section: `languageName`, or `[page]` then `locale`"),
            );
        }
        for earlier in &typed[..i] {
            let clash = if earlier.path == message.path {
                Some("both are read by the name")
            } else if earlier.path.starts_with(&message.path)
                || message.path.starts_with(&earlier.path)
            {
                Some("one is a message and the other a section, by the name")
            } else {
                None
            };
            let Some(why) = clash else { continue };
            let shared = if earlier.path.len() < message.path.len() {
                &earlier.path
            } else {
                &message.path
            };
            let (file, at) = place(&message.written);
            let (first_file, first_at) = place(&earlier.written);
            diagnostics.push(
                Diagnostic::error(
                    "E0747",
                    format!("`{}` and `{}` can't both be read in code", earlier.written, message.written),
                )
                .primary(span(file, at), "this key")
                .secondary(span(first_file, first_at), "and this one")
                .note(format!(
                    "{why} `t.{}` (a hyphen is dropped and the next letter made a capital), so code couldn't tell them apart.",
                    shared.join(".")
                ))
                .help(format!("rename one of them, in every message file: `{}` or `{}`", alternative(&message.written), alternative(&earlier.written))),
            );
        }
    }
}

/// Another key to suggest: the last part with `-other` after it.
fn alternative(written: &str) -> String {
    format!("{written}-other")
}

/// Whether two BCP 47 tags are the same, as tags compare: case aside.
pub fn same_locale(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A message's pieces as a template's parts, in a page (`html`) or as
/// text. A page's text is escaped, and its placeholders are element
/// text.
pub fn build_parts(pieces: &[Piece], locale: &str, html: bool) -> Vec<TemplatePart> {
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text(text) if html => {
                let mut escaped = String::with_capacity(text.len());
                skate_html::escape_text(text, &mut escaped);
                TemplatePart::Text(escaped)
            }
            Piece::Text(text) => TemplatePart::Text(text.clone()),
            Piece::Placeholder(name, kind) => TemplatePart::Format {
                name: name.clone(),
                slot: html.then(element_text),
                locale: locale.to_string(),
                number: kind.is_number(),
            },
            Piece::Wrap(name, inner) => {
                TemplatePart::Wrap(name.clone(), build_parts(inner, locale, html))
            }
            Piece::Select {
                selectors,
                variants,
            } => TemplatePart::Select(Selection {
                locale: locale.to_string(),
                selectors: selectors.clone(),
                variants: variants
                    .iter()
                    .map(|(keys, pieces)| Variant {
                        keys: keys.clone(),
                        parts: build_parts(pieces, locale, html),
                    })
                    .collect(),
            }),
        })
        .collect()
}

/// Where a message's placeholder sits in a page: element text.
fn element_text() -> Slot {
    Slot {
        context: skate_html::Context::Text,
        whole: None,
        attribute: None,
    }
}

/// L0015: a placeholder some complete message files' message takes and
/// others' doesn't. The message's type takes it, so every `fill` gives
/// it; a message file that leaves it out may be right (only French agrees an
/// adjective with `$gender`) or have a typo (`{$nmae}`), so it's a
/// warning that `# allow L0015: why` above the message acknowledges.
pub fn find_partial_placeholders(
    message_files: &[ParsedMessageFile],
    complete: &[String],
) -> Vec<Diagnostic> {
    let full: Vec<&ParsedMessageFile> = message_files
        .iter()
        .filter(|c| complete.iter().any(|t| same_locale(t, &c.locale)))
        .collect();
    let mut lints = Vec::new();
    let mut done: Vec<(String, String)> = Vec::new();
    for message_file in &full {
        for message in message_file.messages.iter().filter(|m| m.pieces.is_some()) {
            for placeholder in &message.placeholders {
                let key = (message.written.clone(), placeholder.name.clone());
                if done.contains(&key) {
                    continue;
                }
                done.push(key);
                let lacking: Vec<&str> = full
                    .iter()
                    .filter_map(|c| c.find(&message.written).map(|m| (c, m)))
                    .filter(|(_, m)| {
                        m.pieces.is_some()
                            && !m.placeholders.iter().any(|p| p.name == placeholder.name)
                    })
                    .map(|(c, _)| c.locale.as_str())
                    .collect();
                if lacking.is_empty() {
                    continue;
                }
                let allowed = full
                    .iter()
                    .filter_map(|c| c.find(&message.written))
                    .any(|m| m.allows.iter().any(|code| code == "L0015"));
                if allowed {
                    continue;
                }
                let name = &placeholder.name;
                lints.push(
                    Diagnostic::warning(
                        "L0015",
                        format!(
                            "`{}` takes `${name}` in `{}` but not in {}",
                            message.written,
                            message_file.locale,
                            list_names(&lacking)
                        ),
                    )
                    .primary(span(message_file.file, placeholder.range.clone()), "only some message files have this")
                    .note("Code fills every placeholder that any complete message file's message takes, so one language can use a placeholder that the others don't need. A misspelt placeholder looks the same, so Skate warns about it.")
                    .help(format!(
                        "if it's misspelt, correct it; if only some languages need it, say so above the message in `{}`: `# allow L0015: {} needs ${name} for …`",
                        message_file.name, message_file.locale
                    )),
                );
            }
        }
    }
    lints
}

/// L0017: a plural message without a variant for a category its
/// language needs: Polish `few` (2–4 items) shows the `*` variant's
/// words, which are wrong for them. A category no count below a million
/// reaches (French `many`) isn't needed: `*` covers it.
pub fn find_missing_categories(message_file: &ParsedMessageFile) -> Vec<Diagnostic> {
    let needed: Vec<(&str, u64)> = skate_mf2::plural::list_categories(&message_file.locale)
        .into_iter()
        .filter(|c| *c != "other")
        .filter_map(|c| {
            skate_mf2::plural::find_smallest_integer(&message_file.locale, c).map(|n| (c, n))
        })
        .collect();
    let mut lints = Vec::new();
    for message in &message_file.messages {
        if message.allows.iter().any(|code| code == "L0017") {
            continue;
        }
        let Some(pieces) = &message.pieces else {
            continue;
        };
        for piece in pieces {
            let Piece::Select {
                selectors,
                variants,
            } = piece
            else {
                continue;
            };
            for (i, (name, plural)) in selectors.iter().enumerate() {
                if !plural {
                    continue;
                }
                let missing: Vec<&(&str, u64)> = needed
                    .iter()
                    .filter(|(category, _)| {
                        !variants.iter().any(|(keys, _)| {
                            keys.get(i).and_then(|k| k.as_deref()) == Some(*category)
                        })
                    })
                    .collect();
                if missing.is_empty() {
                    continue;
                }
                let shown: Vec<String> = missing
                    .iter()
                    .map(|(category, n)| format!("`{category}` ({n}, …)"))
                    .collect();
                let first = missing[0].0;
                lints.push(
                    Diagnostic::warning(
                        "L0017",
                        format!(
                            "`{}` in `{}` has no variant for {}",
                            message.written,
                            message_file.locale,
                            list_names(&shown.iter().map(String::as_str).collect::<Vec<_>>())
                        ),
                    )
                    .primary(span(message_file.file, message.key_range.clone()), format!("`${name}` chooses by plural category"))
                    .note(format!(
                        "`{}` puts some counts in each of these categories. They would show the `*` variant's words, which are usually wrong for those counts.",
                        message_file.locale
                    ))
                    .help(format!(
                        "add a variant for each, with its words: `{first} {{{{…}}}}`; if `*` is right for them, say so above the message: `# allow L0017: …`"
                    )),
                );
            }
        }
    }
    lints
}

/// E0753 for a complete language with no message file in a group at all.
pub fn find_missing_message_files(
    message_files: &[ParsedMessageFile],
    complete: &[String],
    prefix: &str,
) -> Vec<Diagnostic> {
    let Some(first) = message_files.first() else {
        return Vec::new();
    };
    complete
        .iter()
        .filter(|locale| !message_files.iter().any(|c| same_locale(&c.locale, locale)))
        .map(|locale| {
            Diagnostic::error(
                "E0753",
                format!("`{prefix}` has no message file for `{locale}`, which is complete"),
            )
            .primary(span(first.file, first.head.clone()), format!("no `{prefix}.{locale}.mf2` beside this"))
            .note(format!(
                "`{locale}` is listed in `complete`, so it holds every message of every group, and its visitors never see another language's text."
            ))
            .help(format!(
                "add `{prefix}.{locale}.mf2`, starting `@locale {locale}` and `---`, with every message translated; or take `'{locale}'` out of `complete`"
            ))
        })
        .collect()
}

/// `fr`, `fr and de`, `fr, de and it`, each in backticks.
fn list_names(names: &[&str]) -> String {
    let quoted: Vec<String> = names
        .iter()
        .map(|n| {
            if n.starts_with('`') {
                n.to_string()
            } else {
                format!("`{n}`")
            }
        })
        .collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A translator as the program builds it, for `skate check
/// --translations`: its languages, and each group's message files and
/// messages as written.
#[derive(Debug, Clone)]
pub struct TranslatorReport {
    /// Where `Translator.create` is called.
    pub at: (FileId, usize),
    pub default: String,
    pub complete: Vec<String>,
    pub fallback: Vec<(String, String)>,
    pub groups: Vec<GroupReport>,
}

/// One `addMessages` prefix's message files.
#[derive(Debug, Clone)]
pub struct GroupReport {
    pub prefix: String,
    /// The messages the complete message files define, by key as written, in
    /// the order first seen.
    pub keys: Vec<String>,
    pub message_files: Vec<MessageFileReport>,
}

/// One message file's messages: each key as written, its text as MF2 reads
/// it, and where its key starts in the file.
#[derive(Debug, Clone)]
pub struct MessageFileReport {
    pub locale: String,
    pub file: FileId,
    pub name: String,
    pub messages: Vec<(String, String, usize)>,
}

impl TranslatorReport {
    /// The locales its message files are in, each once, in the order found.
    pub fn list_served(&self) -> Vec<String> {
        let mut served: Vec<String> = Vec::new();
        for group in &self.groups {
            for message_file in &group.message_files {
                if !served.iter().any(|s| same_locale(s, &message_file.locale)) {
                    served.push(message_file.locale.clone());
                }
            }
        }
        served
    }
}
