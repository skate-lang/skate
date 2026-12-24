//! A message resource file: a head with `@locale` and `---`, then
//! `key = message` entries, `[section]` headers and comments.
//!
//! The grammar is `resource.abnf` from `github.com/w3c/message-resources`
//! at commit `8ad2f5913ce6132b10625fa21969d5fc974987ab` (2026-10-20),
//! which Skate pins: a later draft is a Skate update.
//!
//! Every node keeps the exact text it was read from, so
//! [`Resource::write`] gives the file back byte for byte, comments,
//! blank lines and line endings included, and a tool can change one
//! entry and leave the rest as the author wrote it. Every node also has
//! its range in the file, and each entry's message has a map from the
//! message's text back into the file, so a diagnostic about a
//! placeholder points at the placeholder.

use std::ops::Range;

use skate_diagnostics::{Diagnostic, FileId, Span};

use crate::message::{self, ErrorKind, Message, MessageError};

/// A parsed resource file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub head: Head,
    pub items: Vec<Item>,
}

/// Everything up to and including the `---` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// The comments above the metadata, which describe the whole file.
    pub comments: Vec<Comment>,
    pub metadata: Vec<Metadata>,
    /// The `---` line, when there is one.
    pub separator: Option<Range<usize>>,
    pub range: Range<usize>,
    pub source: String,
}

/// What follows the head, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// An empty line, or one of only spaces and tabs.
    Blank(Blank),
    /// A comment not directly above an entry or section, which describes
    /// nothing in particular.
    Comment(Comment),
    Section(Section),
    Entry(Entry),
    /// Lines that couldn't be read, kept as they are.
    Invalid(Invalid),
}

impl Item {
    /// The exact text the item was read from, with its line ending.
    pub fn source(&self) -> &str {
        match self {
            Item::Blank(item) => &item.source,
            Item::Comment(item) => &item.source,
            Item::Section(item) => &item.source,
            Item::Entry(item) => &item.source,
            Item::Invalid(item) => &item.source,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blank {
    pub range: Range<usize>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub range: Range<usize>,
    pub source: String,
}

/// One or more `#` lines in a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// Each line's text after its `#`.
    pub lines: Vec<String>,
    pub range: Range<usize>,
    pub source: String,
}

impl Comment {
    /// The comment as prose: its lines, each without the one space that
    /// usually follows `#`, joined by line breaks.
    pub fn read_text(&self) -> String {
        self.lines
            .iter()
            .map(|line| line.strip_prefix(' ').unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `@locale fr-CA`: a property of the file, a section or an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub name: String,
    pub name_range: Range<usize>,
    pub value: Option<Value>,
    pub range: Range<usize>,
}

/// `[button.save]`: the entries below it, up to the next section, are
/// under this path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub comment: Option<Comment>,
    pub metadata: Vec<Metadata>,
    pub id: Id,
    pub range: Range<usize>,
    pub source: String,
}

/// `key = message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The comment directly above it, for whoever translates it.
    pub comment: Option<Comment>,
    pub metadata: Vec<Metadata>,
    pub id: Id,
    /// The section's path, then the entry's own id.
    pub key: Vec<IdPart>,
    pub value: Value,
    /// The value read as a message, when it is a valid one.
    pub message: Option<Message>,
    /// The whole entry, its comment and metadata included.
    pub range: Range<usize>,
    pub source: String,
}

impl Entry {
    /// The key as the file spells it, with its section: `button.save`.
    pub fn show_key(&self) -> String {
        show_path(&self.key)
    }
}

/// The parts of a path, as written, joined by dots.
pub fn show_path(parts: &[IdPart]) -> String {
    parts
        .iter()
        .map(|part| part.written.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

/// `button.save`: parts separated by dots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Id {
    pub parts: Vec<IdPart>,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdPart {
    /// With its escapes resolved: `button:save` for `button\:save`.
    pub name: String,
    /// As written in the file.
    pub written: String,
    /// Whether it uses an escape.
    pub escaped: bool,
    pub range: Range<usize>,
}

/// A value: an entry's message, or a metadata value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// What MF2 reads: escapes resolved, each line trimmed, and empty
    /// lines at the start and end left out.
    pub text: String,
    /// The value in the file, from its first character to its last.
    pub range: Range<usize>,
    /// For each byte of `text`, the range in the file it was read from.
    origins: Vec<Range<usize>>,
}

impl Value {
    /// Where a range of `text` is in the file.
    pub fn locate(&self, range: Range<usize>) -> Range<usize> {
        if self.origins.is_empty() {
            return self.range.end..self.range.end;
        }
        let at = |i: usize| self.origins[i.min(self.origins.len() - 1)].clone();
        if range.start >= self.origins.len() {
            let end = self.origins.last().map_or(self.range.end, |o| o.end);
            return end..end;
        }
        let start = at(range.start).start;
        if range.end <= range.start {
            return start..start;
        }
        start..at(range.end - 1).end.max(start)
    }
}

/// Reads a resource, reporting what's wrong with it as diagnostics in
/// `file`. Whatever couldn't be read is kept as [`Item::Invalid`], so
/// the file is still written back as it was.
pub fn parse_resource(text: &str, file: FileId) -> (Resource, Vec<Diagnostic>) {
    let mut reader = Reader {
        text,
        file,
        diagnostics: Vec::new(),
    };
    let resource = reader.read_resource();
    (resource, reader.diagnostics)
}

impl Resource {
    /// The file's text: exactly what was read, unless items were
    /// changed.
    pub fn write(&self) -> String {
        let mut out = self.head.source.clone();
        for item in &self.items {
            out.push_str(item.source());
        }
        out
    }

    /// The `@locale` metadata's value, as written.
    pub fn find_locale(&self) -> Option<&Metadata> {
        self.head.metadata.iter().find(|m| m.name == "locale")
    }

    /// The entries, in order.
    pub fn list_entries(&self) -> impl Iterator<Item = &Entry> {
        self.items.iter().filter_map(|item| match item {
            Item::Entry(entry) => Some(entry),
            _ => None,
        })
    }

    /// The entry whose key, as written, is `key` (`button.save`).
    pub fn find_entry(&self, key: &str) -> Option<&Entry> {
        self.list_entries().find(|entry| entry.show_key() == key)
    }
}

/// One physical line: where it starts, where its text ends (before
/// `\n` or `\r\n`) and where the next one starts.
#[derive(Debug, Clone, Copy)]
struct Line {
    start: usize,
    content_end: usize,
    end: usize,
}

/// The first reading of the lines: what each starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Blank,
    Comment,
    Metadata,
    Section,
    Separator,
    /// Starts with a space or tab, and continues nothing.
    Indented,
    Entry,
}

/// Lines `first..last` of the file, read as one item: its first line and
/// the indented lines that continue it.
#[derive(Debug, Clone)]
struct Logical {
    start: Start,
    range: Range<usize>,
    /// Where its text ends: before the line ending of its last line.
    content_end: usize,
}

impl Logical {
    fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

struct Reader<'a> {
    text: &'a str,
    file: FileId,
    diagnostics: Vec<Diagnostic>,
}

/// What a line holds once its line ending is gone.
fn split_lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    for piece in text.split_inclusive('\n') {
        let end = start + piece.len();
        let content = piece
            .strip_suffix('\n')
            .map(|p| p.strip_suffix('\r').unwrap_or(p))
            .unwrap_or(piece);
        lines.push(Line {
            start,
            content_end: start + content.len(),
            end,
        });
        start = end;
    }
    lines
}

fn is_blank(text: &str) -> bool {
    text.chars().all(|c| c == ' ' || c == '\t')
}

/// A character `content` allows: anything but control characters (tab
/// aside) and the Unicode line and paragraph separators, which could be
/// mistaken for line breaks.
fn is_allowed(c: char) -> bool {
    c == '\t' || !(c.is_control() || c == '\u{2028}' || c == '\u{2029}')
}

/// The resource format's `id-char`.
fn is_id_char(c: char) -> bool {
    let n = c as u32;
    c.is_ascii_alphanumeric()
        || c == '_'
        || c == '-'
        || matches!(n,
            0xA1..=0x1FFF
            | 0x200C..=0x200D
            | 0x2030..=0x205E
            | 0x2070..=0x2FEF
            | 0x3001..=0xD7FF
            | 0xF900..=0xFDCF
            | 0xFDF0..=0xFFFD
            | 0x10000..=0xEFFFF)
}

/// What an id may escape: ASCII and Latin-1 symbols, and the general
/// symbols and punctuation.
fn is_symbol(c: char) -> bool {
    let n = c as u32;
    matches!(n,
        0x21..=0x2F
        | 0x3A..=0x40
        | 0x5B..=0x60
        | 0x7B..=0x7E
        | 0xA1..=0xBF
        | 0xD7
        | 0xF7
        | 0x2010..=0x2027
        | 0x2030..=0x205E
        | 0x2190..=0x2BFF)
}

/// A character as an error shows it.
fn show(c: char) -> String {
    if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
        format!("U+{:04X}", c as u32)
    } else {
        format!("`{c}`")
    }
}

/// What a backslash in a value or an id stands for.
enum Escape {
    /// One character: `\n`, `\t`, `A`, `\ `, or in an id a symbol.
    Char(char),
    /// One of MF2's own escapes, passed on as written: `\{`.
    Message(char),
    /// A line break and the next line's indentation: nothing.
    Join,
}

/// A piece of a value as read, before its lines are trimmed.
struct Unit {
    text: String,
    from: Range<usize>,
    /// Escaped, so trimming leaves it.
    kept: bool,
    /// A line break in the file.
    newline: bool,
}

impl<'a> Reader<'a> {
    fn span(&self, range: Range<usize>) -> Span {
        Span {
            file: self.file,
            start: range.start,
            end: range.end,
        }
    }

    /// E0740: a line the resource format can't read.
    fn unreadable(
        &mut self,
        range: Range<usize>,
        message: impl Into<String>,
        label: impl Into<String>,
        help: impl Into<String>,
    ) {
        let diagnostic = Diagnostic::error("E0740", message)
            .primary(self.span(range), label)
            .help(help);
        self.diagnostics.push(diagnostic);
    }

    fn read_resource(&mut self) -> Resource {
        let lines = split_lines(self.text);
        let logicals = self.group_lines(&lines);
        let separator = logicals.iter().position(|l| l.start == Start::Separator);
        let (head, body) = match separator {
            Some(at) => {
                let head = self.read_head(&logicals[..=at]);
                (head, &logicals[at + 1..])
            }
            None => {
                self.refuse_headless(&logicals);
                // What would have been the head: the comments, empty
                // lines and metadata before the first message.
                let lead = logicals
                    .iter()
                    .position(|l| {
                        !matches!(l.start, Start::Blank | Start::Comment | Start::Metadata)
                    })
                    .unwrap_or(logicals.len());
                let end = logicals[..lead].last().map_or(0, |l| l.range.end);
                let metadata = logicals[..lead]
                    .iter()
                    .filter(|l| l.start == Start::Metadata)
                    .filter_map(|l| self.read_metadata(l))
                    .collect();
                let head = Head {
                    comments: Vec::new(),
                    metadata,
                    separator: None,
                    range: 0..end,
                    source: self.text[..end].to_string(),
                };
                (head, &logicals[lead..])
            }
        };
        let items = self.read_body(body);
        let resource = Resource { head, items };
        self.refuse_duplicates(&resource);
        resource
    }

    /// Each line, or each run of an item's first line and the indented
    /// lines continuing it.
    fn group_lines(&mut self, lines: &[Line]) -> Vec<Logical> {
        let mut logicals = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            let content = &self.text[line.start..line.content_end];
            let start = match content.chars().next() {
                None => Start::Blank,
                Some(_) if is_blank(content) => Start::Blank,
                Some(' ' | '\t') => Start::Indented,
                Some('#') => Start::Comment,
                Some('@') => Start::Metadata,
                Some('[') => Start::Section,
                Some('-') if content.trim_end_matches([' ', '\t']) == "---" => Start::Separator,
                Some(_) => Start::Entry,
            };
            let mut last = i;
            // Entries, metadata and section headers continue on indented
            // lines, with blank lines between them.
            if matches!(start, Start::Entry | Start::Metadata | Start::Section) {
                let mut probe = i + 1;
                while probe < lines.len() {
                    let next = lines[probe];
                    let text = &self.text[next.start..next.content_end];
                    if is_blank(text) {
                        probe += 1;
                        continue;
                    }
                    if text.starts_with([' ', '\t']) {
                        last = probe;
                        probe += 1;
                        continue;
                    }
                    break;
                }
            }
            logicals.push(Logical {
                start,
                range: line.start..lines[last].end,
                content_end: lines[last].content_end,
            });
            i = last + 1;
        }
        logicals
    }

    /// E0741: a file with no `---`.
    fn refuse_headless(&mut self, logicals: &[Logical]) {
        let first = logicals
            .iter()
            .find(|l| !matches!(l.start, Start::Blank | Start::Comment));
        let at = first.map_or(0..0, |l| l.range.start..l.range.start);
        let metadata = logicals.iter().any(|l| l.start == Start::Metadata);
        let mut diagnostic = Diagnostic::error(
            "E0741",
            "this file has no head: it needs `@locale` and a `---` line before its messages",
        )
        .primary(self.span(at.clone()), "expected the head before this")
        .note("A message file starts with its head, which says which language its messages are in, and a `---` line that ends it.");
        if !metadata {
            diagnostic = diagnostic.suggest(
                "start the file with the language it's written in, then `---`:",
                [skate_diagnostics::Edit::insert(
                    self.span(at),
                    "@locale en\n---\n\n",
                )],
                skate_diagnostics::Applicability::NeedsReview,
            );
        } else {
            diagnostic = diagnostic.help("put a `---` line after the `@locale` line");
        }
        self.diagnostics.push(diagnostic);
    }

    fn read_head(&mut self, logicals: &[Logical]) -> Head {
        let separator = logicals.last().expect("the head ends with `---`");
        let range = 0..separator.range.end;
        let mut comments: Vec<Comment> = Vec::new();
        let mut metadata: Vec<Metadata> = Vec::new();
        let mut previous: Option<Start> = None;
        for logical in &logicals[..logicals.len() - 1] {
            match logical.start {
                Start::Blank => {
                    if !metadata.is_empty() {
                        self.diagnostics.push(
                            Diagnostic::error(
                                "E0741",
                                "the head's metadata must come right before `---`",
                            )
                            .primary(
                                self.span(logical.range.start..logical.content_end),
                                "an empty line after the metadata",
                            )
                            .secondary(
                                self.span(separator.range.start..separator.content_end),
                                "the head ends here",
                            )
                            .help("remove the empty line, so the metadata is directly above `---`"),
                        );
                    }
                }
                Start::Comment => {
                    if !metadata.is_empty() {
                        self.diagnostics.push(
                            Diagnostic::error(
                                "E0741",
                                "a comment in the head goes above its metadata",
                            )
                            .primary(
                                self.span(logical.range.start..logical.content_end),
                                "after `@locale`",
                            )
                            .help("move the comment above the `@locale` line"),
                        );
                    }
                    let line = self.read_comment_line(logical);
                    match comments.last_mut() {
                        Some(comment) if previous == Some(Start::Comment) => {
                            comment.lines.push(line);
                            comment.range.end = logical.range.end;
                            comment.source = self.text[comment.range.clone()].to_string();
                        }
                        _ => comments.push(Comment {
                            lines: vec![line],
                            range: logical.range(),
                            source: self.text[logical.range()].to_string(),
                        }),
                    }
                }
                Start::Metadata => {
                    if let Some(read) = self.read_metadata(logical) {
                        metadata.push(read);
                    }
                }
                Start::Section | Start::Entry => {
                    self.diagnostics.push(
                        Diagnostic::error(
                            "E0741",
                            "messages go after the `---` line, not before it",
                        )
                        .primary(self.span(logical.range.start..logical.content_end), "before `---`")
                        .secondary(self.span(separator.range.start..separator.content_end), "the head ends here")
                        .note("Above `---` is the head, which describes the whole file; the messages follow it.")
                        .help("move this below the `---` line"),
                    );
                }
                Start::Indented => self.refuse_indented(logical),
                Start::Separator => unreachable!("the first `---` ends the head"),
            }
            previous = Some(logical.start);
        }
        let locales: Vec<&Metadata> = metadata.iter().filter(|m| m.name == "locale").collect();
        if locales.is_empty() {
            let at = separator.range.start..separator.range.start;
            self.diagnostics.push(
                Diagnostic::error("E0741", "this file doesn't say which language it's in")
                    .primary(self.span(separator.range.start..separator.content_end), "the head ends here without `@locale`")
                    .note("Every message file names its language in the head, as `@locale` and a language tag, so it can be checked against the file's name.")
                    .suggest(
                        "add `@locale` and the file's language, right above `---`:",
                        [skate_diagnostics::Edit::insert(self.span(at), "@locale en\n")],
                        skate_diagnostics::Applicability::NeedsReview,
                    ),
            );
        } else if let [first, again, ..] = locales.as_slice() {
            let (first, again) = (first.range.clone(), again.range.clone());
            self.diagnostics.push(
                Diagnostic::error("E0741", "the head names its language twice")
                    .primary(self.span(again.clone()), "again here")
                    .secondary(self.span(first), "first here")
                    .help("keep one `@locale` line"),
            );
        }
        let after_separator = &self.text[separator.range.start..separator.content_end];
        debug_assert!(after_separator.trim_end_matches([' ', '\t']) == "---");
        Head {
            comments,
            metadata,
            separator: Some(separator.range.start..separator.range.start + 3),
            source: self.text[range.clone()].to_string(),
            range,
        }
    }

    fn read_body(&mut self, logicals: &[Logical]) -> Vec<Item> {
        let mut items = Vec::new();
        let mut comment: Option<Comment> = None;
        let mut metadata: Vec<Metadata> = Vec::new();
        // Where the comment and metadata waiting for their target start.
        let mut pending_start: Option<usize> = None;
        let mut section: Vec<IdPart> = Vec::new();
        // Gives back the waiting comment, unattached.
        let flush = |items: &mut Vec<Item>, comment: &mut Option<Comment>| {
            if let Some(comment) = comment.take() {
                items.push(Item::Comment(comment));
            }
        };
        for logical in logicals {
            match logical.start {
                Start::Blank => {
                    if !metadata.is_empty() {
                        self.refuse_detached(&metadata, logical, "an empty line");
                        let start = pending_start.take().unwrap_or(logical.range.start);
                        self.keep_invalid(
                            &mut items,
                            &mut comment,
                            &mut metadata,
                            start..logical.range.start,
                        );
                    }
                    flush(&mut items, &mut comment);
                    pending_start = None;
                    items.push(Item::Blank(Blank {
                        range: logical.range(),
                        source: self.text[logical.range()].to_string(),
                    }));
                }
                Start::Comment => {
                    if !metadata.is_empty() {
                        self.refuse_detached(&metadata, logical, "a comment");
                        let start = pending_start.take().unwrap_or(logical.range.start);
                        self.keep_invalid(
                            &mut items,
                            &mut comment,
                            &mut metadata,
                            start..logical.range.start,
                        );
                    }
                    let line = self.read_comment_line(logical);
                    match &mut comment {
                        Some(comment) => {
                            comment.lines.push(line);
                            comment.range.end = logical.range.end;
                            comment.source = self.text[comment.range.clone()].to_string();
                        }
                        None => {
                            pending_start = Some(logical.range.start);
                            comment = Some(Comment {
                                lines: vec![line],
                                range: logical.range(),
                                source: self.text[logical.range()].to_string(),
                            });
                        }
                    }
                }
                Start::Metadata => {
                    pending_start.get_or_insert(logical.range.start);
                    if let Some(read) = self.read_metadata(logical) {
                        metadata.push(read);
                    }
                }
                Start::Section => {
                    let start = pending_start.take().unwrap_or(logical.range.start);
                    let range = start..logical.range.end;
                    match self.read_section(logical) {
                        Some(id) => {
                            section = id.parts.clone();
                            items.push(Item::Section(Section {
                                comment: comment.take(),
                                metadata: std::mem::take(&mut metadata),
                                id,
                                source: self.text[range.clone()].to_string(),
                                range,
                            }));
                        }
                        None => {
                            section.clear();
                            self.keep_invalid(&mut items, &mut comment, &mut metadata, range);
                        }
                    }
                }
                Start::Entry => {
                    let start = pending_start.take().unwrap_or(logical.range.start);
                    let range = start..logical.range.end;
                    match self.read_entry(logical, &section) {
                        Some((id, key, value, message)) => items.push(Item::Entry(Entry {
                            comment: comment.take(),
                            metadata: std::mem::take(&mut metadata),
                            id,
                            key,
                            value,
                            message,
                            source: self.text[range.clone()].to_string(),
                            range,
                        })),
                        None => self.keep_invalid(&mut items, &mut comment, &mut metadata, range),
                    }
                }
                Start::Separator => {
                    let start = pending_start.take().unwrap_or(logical.range.start);
                    self.diagnostics.push(
                        Diagnostic::error("E0741", "a second `---` line")
                            .primary(self.span(logical.range.start..logical.content_end), "the head has already ended")
                            .note("`---` ends the head, once, at the top of the file. Below it, a line is a message, a `[section]`, or a `#` comment.")
                            .help("remove this line; to divide the messages, use a `# comment` or a `[section]`"),
                    );
                    self.keep_invalid(
                        &mut items,
                        &mut comment,
                        &mut metadata,
                        start..logical.range.end,
                    );
                }
                Start::Indented => {
                    let start = pending_start.take().unwrap_or(logical.range.start);
                    self.refuse_indented(logical);
                    self.keep_invalid(
                        &mut items,
                        &mut comment,
                        &mut metadata,
                        start..logical.range.end,
                    );
                }
            }
        }
        if let Some(last) = metadata.last() {
            let range = last.range.clone();
            self.diagnostics.push(
                Diagnostic::error(
                    "E0740",
                    "this metadata describes nothing: no message follows it",
                )
                .primary(self.span(range), "nothing after it")
                .help("put the message it describes on the next line, or remove it"),
            );
            let start = pending_start.unwrap_or(metadata[0].range.start);
            let end = self.text.len();
            self.keep_invalid(&mut items, &mut comment, &mut metadata, start..end);
            return items;
        }
        flush(&mut items, &mut comment);
        items
    }

    /// Lines that couldn't be read, with whatever comment and metadata
    /// waited for them.
    fn keep_invalid(
        &self,
        items: &mut Vec<Item>,
        comment: &mut Option<Comment>,
        metadata: &mut Vec<Metadata>,
        range: Range<usize>,
    ) {
        comment.take();
        metadata.clear();
        items.push(Item::Invalid(Invalid {
            source: self.text[range.clone()].to_string(),
            range,
        }));
    }

    /// E0740: metadata followed by something it can't describe.
    fn refuse_detached(&mut self, metadata: &[Metadata], logical: &Logical, what: &str) {
        let Some(last) = metadata.last() else {
            return;
        };
        let range = last.range.clone();
        self.diagnostics.push(
            Diagnostic::error("E0740", format!("{what} comes between this metadata and the message it describes"))
                .primary(self.span(range), "describes the next message")
                .secondary(self.span(logical.range.start..logical.content_end), "but this comes between them")
                .note("Metadata describes the message or section directly below it, so nothing may come between them; a comment goes above the metadata.")
                .help(if what == "a comment" {
                    "move the comment above the metadata"
                } else {
                    "remove the empty line, so the metadata is right above its message"
                }),
        );
    }

    /// E0740: an indented line that continues nothing.
    fn refuse_indented(&mut self, logical: &Logical) {
        let text = &self.text[logical.range.start..logical.content_end];
        let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
        self.unreadable(
            logical.range.start..logical.range.start + indent,
            "an indented line that continues nothing",
            "this indentation",
            "an indented line continues the message above it, and a comment can't be continued. Remove the indentation to start a new line, or write `#` at the start of each comment line",
        );
    }

    fn read_comment_line(&mut self, logical: &Logical) -> String {
        let text = &self.text[logical.range.start + 1..logical.content_end];
        if let Some((i, c)) = text.char_indices().find(|(_, c)| !is_allowed(*c)) {
            let at = logical.range.start + 1 + i;
            self.unreadable(
                at..at + c.len_utf8(),
                format!("a comment can't hold the character {}", show(c)),
                "here",
                "remove it",
            );
        }
        text.to_string()
    }

    /// `@name` and an optional value.
    fn read_metadata(&mut self, logical: &Logical) -> Option<Metadata> {
        let mut at = logical.range.start + 1;
        let part = self.read_id_part(&mut at, logical.content_end)?;
        let name_range = part.range.clone();
        let rest = &self.text[at..logical.content_end];
        let value = if rest.is_empty() {
            None
        } else if rest.starts_with([' ', '\t']) {
            let skipped = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            Some(self.read_value(at + skipped, logical.content_end)?)
        } else {
            let c = rest.chars().next().unwrap();
            self.unreadable(
                at..at + c.len_utf8(),
                format!("`@{}` needs a space before its value", part.written),
                "add a space here",
                format!("write `@{} value`", part.written),
            );
            return None;
        };
        Some(Metadata {
            name: part.name,
            name_range,
            value,
            range: logical.range.start..logical.content_end,
        })
    }

    /// `[` [ws] id [ws] `]` [ws].
    fn read_section(&mut self, logical: &Logical) -> Option<Id> {
        let end = logical.content_end;
        let mut at = logical.range.start + 1;
        self.skip_ws(&mut at, end);
        let id = self.read_id(&mut at, end)?;
        self.skip_ws(&mut at, end);
        if !self.text[at..end].starts_with(']') {
            let found = self.text[at..end].chars().next();
            let (message, label) = match found {
                None => (
                    "this section header isn't closed with `]`".to_string(),
                    "expected `]` here".to_string(),
                ),
                Some(c) => (
                    format!("expected `]` to end the section header, found {}", show(c)),
                    "expected `]` here".to_string(),
                ),
            };
            self.unreadable(
                at..at + found.map_or(0, char::len_utf8),
                message,
                label,
                format!(
                    "write the section's path in brackets: `[{}]`",
                    show_path(&id.parts)
                ),
            );
            return None;
        }
        at += 1;
        let rest = &self.text[at..end];
        if !is_blank(rest) {
            let skipped = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            self.unreadable(
                at + skipped..end,
                "a section header must be alone on its line",
                "after `]`",
                "put this on a line of its own below the header",
            );
            return None;
        }
        Some(id)
    }

    /// id [ws] `=` [ws] value.
    #[allow(clippy::type_complexity)]
    fn read_entry(
        &mut self,
        logical: &Logical,
        section: &[IdPart],
    ) -> Option<(Id, Vec<IdPart>, Value, Option<Message>)> {
        let end = logical.content_end;
        let mut at = logical.range.start;
        let id = self.read_id(&mut at, end)?;
        let before_ws = at;
        self.skip_ws(&mut at, end);
        let key = show_path(&id.parts);
        if !self.text[at..end].starts_with('=') {
            let line = &self.text[logical.range.start..end];
            if !line.contains('=') {
                // Prose, not an entry: a key made from its first word.
                let word = line
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .find(|w| !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()))
                    .unwrap_or("message")
                    .to_ascii_lowercase();
                let first_line = line.lines().next().unwrap_or("");
                self.unreadable(
                    logical.range.start..logical.range.start + first_line.len(),
                    "this line isn't a message: a message is a key, `=`, and its text",
                    "no `=` on this line",
                    format!("give it a key, `{word} = {first_line}`, or start the line with `#` if it's a note"),
                );
                return None;
            }
            match self.text[at..end].chars().next() {
                None => self.unreadable(
                    id.range.clone(),
                    format!("`{key}` has no message: a line here is `key = message`"),
                    "expected `=` after this",
                    format!("write its message after `=`: `{key} = …`; for a note, start the line with `#`"),
                ),
                Some(c) if at > before_ws && (is_id_char(c) || c == '\\') => {
                    let joined = format!("{key}-{}", self.text[at..end].split(['=', ' ', '\t']).next().unwrap_or(""));
                    self.unreadable(
                        before_ws..at,
                        "a key can't contain a space",
                        "a space in the key",
                        format!("join the words with a hyphen or as one word: `{joined}`; for a note, start the line with `#`"),
                    );
                }
                Some(c) if is_symbol(c) => self.unreadable(
                    at..at + c.len_utf8(),
                    format!("a key can't contain {}", show(c)),
                    "not allowed in a key",
                    "a key holds letters, digits, `_`, and `-`, with `.` between its parts; to keep this character, write `\\` before it",
                ),
                Some(c) => self.unreadable(
                    at..at + c.len_utf8(),
                    format!("expected `=` after the key `{key}`, found {}", show(c)),
                    "expected `=` here",
                    format!("write `{key} = …`"),
                ),
            }
            return None;
        }
        at += 1;
        self.skip_ws(&mut at, end);
        let value = self.read_value(at, end)?;
        let mut full: Vec<IdPart> = section.to_vec();
        full.extend(id.parts.iter().cloned());
        let message = match message::parse_message(&value.text) {
            Ok(message) => Some(message),
            Err(errors) => {
                let shown = show_path(&full);
                for error in errors {
                    let diagnostic = self.message_diagnostic(&shown, &value, error);
                    self.diagnostics.push(diagnostic);
                }
                None
            }
        };
        Some((id, full, value, message))
    }

    /// E0742 or E0743: a message that isn't valid MF2.
    fn message_diagnostic(&self, key: &str, value: &Value, error: MessageError) -> Diagnostic {
        let (code, note) = match error.kind {
            ErrorKind::Syntax => (
                "E0742",
                "A message is text with `{…}` placeholders, written in Unicode MessageFormat 2: `Welcome back, {$name}!`.",
            ),
            _ => (
                "E0743",
                "The message reads as MessageFormat 2, but breaks one of its rules about declarations, options, or variants.",
            ),
        };
        let mut diagnostic = Diagnostic::error(code, format!("in `{key}`, {}", error.message))
            .primary(self.span(value.locate(error.range)), error.label)
            .note(note);
        if let Some((range, label)) = error.related {
            diagnostic = diagnostic.secondary(self.span(value.locate(range)), label);
        }
        if let Some(help) = error.help {
            diagnostic = diagnostic.help(help);
        }
        diagnostic
    }

    fn skip_ws(&self, at: &mut usize, end: usize) {
        while *at < end && matches!(self.text.as_bytes()[*at], b' ' | b'\t') {
            *at += 1;
        }
    }

    /// id-part *([ws] "." [ws] id-part)
    fn read_id(&mut self, at: &mut usize, end: usize) -> Option<Id> {
        let start = *at;
        let mut parts = vec![self.read_id_part(at, end)?];
        loop {
            let save = *at;
            self.skip_ws(at, end);
            if *at < end && self.text.as_bytes()[*at] == b'.' {
                *at += 1;
                self.skip_ws(at, end);
                parts.push(self.read_id_part(at, end)?);
            } else {
                *at = save;
                break;
            }
        }
        Some(Id {
            parts,
            range: start..*at,
        })
    }

    fn read_id_part(&mut self, at: &mut usize, end: usize) -> Option<IdPart> {
        let start = *at;
        let mut name = String::new();
        let mut escaped = false;
        while *at < end {
            let c = self.text[*at..].chars().next().unwrap();
            if c == '\\' {
                match self.read_escape(at, end, true)? {
                    Escape::Char(c) | Escape::Message(c) => name.push(c),
                    Escape::Join => {}
                }
                escaped = true;
            } else if is_id_char(c) {
                name.push(c);
                *at += c.len_utf8();
            } else {
                break;
            }
        }
        if *at == start {
            let found = self.text[*at..end].chars().next();
            match found {
                Some(c) => self.unreadable(
                    *at..*at + c.len_utf8(),
                    format!("expected a name, found {}", show(c)),
                    "a name starts here",
                    "a key or section name holds letters, digits, `_`, and `-`; to use another symbol in one, write `\\` before it",
                ),
                None => self.unreadable(
                    *at..*at,
                    "expected a name here",
                    "nothing here",
                    "write a name of letters, digits, `_`, and `-`",
                ),
            }
            return None;
        }
        Some(IdPart {
            name,
            written: self.text[start..*at].to_string(),
            escaped,
            range: start..*at,
        })
    }

    /// The escape at `at` (a backslash), moving past it.
    fn read_escape(&mut self, at: &mut usize, end: usize, in_id: bool) -> Option<Escape> {
        let start = *at;
        *at += 1;
        let rest = &self.text[*at..];
        let Some(c) = rest.chars().next() else {
            self.unreadable(
                start..*at,
                "a `\\` at the end of the file escapes nothing",
                "here",
                "remove it, or write `\\\\` for a backslash",
            );
            return None;
        };
        // A line break and the next line's indentation join the lines.
        let newline = if rest.starts_with("\r\n") {
            Some(2)
        } else if rest.starts_with('\n') {
            Some(1)
        } else {
            None
        };
        if let Some(len) = newline {
            let after = *at + len;
            let indent = self.text[after..]
                .len()
                .saturating_sub(self.text[after..].trim_start_matches([' ', '\t']).len());
            if indent == 0 || after > end {
                self.unreadable(
                    start..start + 1,
                    "a `\\` at the end of a line continues it on the next, which must be indented",
                    "continues the line",
                    "indent the next line, or remove the `\\`",
                );
                return None;
            }
            *at = after + indent;
            return Some(Escape::Join);
        }
        let hex = |digits: usize, at: &mut usize, me: &mut Self| -> Option<char> {
            let text = me.text.get(*at + 1..*at + 1 + digits);
            let parsed = text
                .filter(|t| t.chars().all(|c| c.is_ascii_hexdigit()))
                .and_then(|t| u32::from_str_radix(t, 16).ok())
                .and_then(char::from_u32);
            match parsed {
                Some(c) => {
                    *at += 1 + digits;
                    Some(c)
                }
                None => {
                    let shown = &me.text[start..(*at + 1).min(end)];
                    me.unreadable(
                        start..(*at + 1 + digits).min(end).max(*at + 1),
                        format!("`{shown}` needs {digits} hexadecimal digits naming a character"),
                        "not a character",
                        match digits {
                            2 => "write two digits, `\\x09` for a tab",
                            4 => "write four digits, `\\u00A0` for a no-break space",
                            _ => "write six digits, `\\U01F600` for 😀",
                        },
                    );
                    None
                }
            }
        };
        let escape = match c {
            '\\' if in_id => Escape::Char('\\'),
            '\\' | '{' | '|' | '}' if !in_id => Escape::Message(c),
            ' ' | '\t' => Escape::Char(c),
            'n' => Escape::Char('\n'),
            'r' => Escape::Char('\r'),
            't' => Escape::Char('\t'),
            'x' => return hex(2, at, self).map(Escape::Char),
            'u' => return hex(4, at, self).map(Escape::Char),
            'U' => return hex(6, at, self).map(Escape::Char),
            c if in_id && is_symbol(c) => Escape::Char(c),
            c => {
                let help = if in_id {
                    "a key's escapes are `\\` before a symbol (`\\:`), or `\\n`, `\\t`, `\\x09`, `\\u0009`".to_string()
                } else {
                    format!(
                        "to show a backslash, write two: `\\\\{c}`. A message's other escapes are `\\{{`, `\\}}`, `\\|`, `\\n`, `\\t`, `\\u00A0`, and `\\ ` for a space kept at the start or end of a line"
                    )
                };
                self.unreadable(
                    start..*at + c.len_utf8(),
                    format!("`\\{c}` isn't an escape"),
                    "not an escape",
                    help,
                );
                return None;
            }
        };
        *at += c.len_utf8();
        Some(escape)
    }

    /// A value from `start` to `end`: its escapes resolved, each line
    /// trimmed, and empty lines dropped from its start and end.
    fn read_value(&mut self, start: usize, end: usize) -> Option<Value> {
        let mut units: Vec<Unit> = Vec::new();
        let mut at = start;
        let mut ok = true;
        while at < end {
            let c = self.text[at..].chars().next().unwrap();
            match c {
                '\\' => {
                    let from = at;
                    match self.read_escape(&mut at, end, false) {
                        Some(Escape::Char(c)) => units.push(Unit {
                            text: c.to_string(),
                            from: from..at,
                            kept: true,
                            newline: false,
                        }),
                        Some(Escape::Message(c)) => units.push(Unit {
                            text: format!("\\{c}"),
                            from: from..at,
                            kept: true,
                            newline: false,
                        }),
                        Some(Escape::Join) => {}
                        None => {
                            ok = false;
                            at = (from + 2).min(end);
                            while !self.text.is_char_boundary(at) {
                                at += 1;
                            }
                        }
                    }
                }
                '\r' if self.text[at..].starts_with("\r\n") => {
                    units.push(Unit {
                        text: "\n".into(),
                        from: at..at + 2,
                        kept: false,
                        newline: true,
                    });
                    at += 2;
                }
                '\n' => {
                    units.push(Unit {
                        text: "\n".into(),
                        from: at..at + 1,
                        kept: false,
                        newline: true,
                    });
                    at += 1;
                }
                c if !is_allowed(c) => {
                    self.unreadable(
                        at..at + c.len_utf8(),
                        format!("a message can't hold the character {} as it is", show(c)),
                        "here",
                        format!("write it as an escape, `\\u{:04X}`, or remove it", c as u32),
                    );
                    ok = false;
                    at += c.len_utf8();
                }
                c => {
                    units.push(Unit {
                        text: c.to_string(),
                        from: at..at + c.len_utf8(),
                        kept: false,
                        newline: false,
                    });
                    at += c.len_utf8();
                }
            }
        }
        if !ok {
            return None;
        }
        // Split into lines, trim each, and drop empty ones at either end.
        let mut lines: Vec<(Vec<Unit>, Option<Range<usize>>)> = vec![(Vec::new(), None)];
        for unit in units {
            if unit.newline {
                lines.last_mut().unwrap().1 = Some(unit.from.clone());
                lines.push((Vec::new(), None));
            } else {
                lines.last_mut().unwrap().0.push(unit);
            }
        }
        let is_trimmed = |u: &Unit| !u.kept && (u.text == " " || u.text == "\t");
        for (line, _) in &mut lines {
            while line.last().is_some_and(is_trimmed) {
                line.pop();
            }
            let leading = line.iter().take_while(|u| is_trimmed(u)).count();
            line.drain(..leading);
        }
        let first = lines.iter().position(|(l, _)| !l.is_empty());
        let last = lines.iter().rposition(|(l, _)| !l.is_empty());
        let mut text = String::new();
        let mut origins = Vec::new();
        if let (Some(first), Some(last)) = (first, last) {
            for (i, (line, newline)) in lines[first..=last].iter().enumerate() {
                for unit in line {
                    text.push_str(&unit.text);
                    origins.extend(std::iter::repeat_n(unit.from.clone(), unit.text.len()));
                }
                if first + i < last {
                    text.push('\n');
                    origins.push(newline.clone().unwrap_or(end..end));
                }
            }
        }
        let range = start..end;
        Some(Value {
            text,
            range,
            origins,
        })
    }

    /// E0744: a key given twice in one file.
    fn refuse_duplicates(&mut self, resource: &Resource) {
        let mut seen: Vec<(Vec<String>, Range<usize>)> = Vec::new();
        for entry in resource.list_entries() {
            let names: Vec<String> = entry.key.iter().map(|p| p.name.clone()).collect();
            let at = entry.id.range.clone();
            if let Some((_, first)) = seen.iter().find(|(n, _)| *n == names) {
                let shown = entry.show_key();
                self.diagnostics.push(
                    Diagnostic::error("E0744", format!("`{shown}` is in this file twice"))
                        .primary(self.span(at), "again here")
                        .secondary(self.span(first.clone()), "first here")
                        .note("Each message has one key, so code that reads it gets one text.")
                        .help(format!(
                            "remove one of them, or rename this one if it's a different message: `{}2`",
                            entry.id.parts.last().map_or("", |p| p.written.as_str())
                        )),
                );
            } else {
                seen.push((names, at));
            }
        }
    }
}
