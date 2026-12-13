//! The `sql` language's tokenizer: what each interpolation in a SQL
//! template is.
//!
//! It doesn't parse SQL or know the schema. It follows the text far
//! enough to know where each interpolation sits: in plain SQL (a value to
//! bind, or a query to splice), inside `"…"` (an identifier), right after
//! an `ORDER BY` item (a sort direction), or somewhere no value can go
//! safely (inside `'…'`, a comment, after a `$`). Errors point into the
//! template's segments by [`Loc`].

use std::ops::Range;

/// A template's parts: unescaped text, interpolations, and placeholders.
/// An interpolation or placeholder always has a text segment on each side,
/// and is kept as written, braces included, for the errors that name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Segment<'a> {
    Text(&'a str),
    /// `{id}`.
    Interpolation(&'a str),
    /// `{$id}`.
    Placeholder(&'a str),
}

/// The longest interpolation an error quotes; a longer one is `{…}`.
const QUOTED_LENGTH: usize = 30;

/// A byte range in a text segment, or (empty) a whole interpolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Loc {
    pub segment: usize,
    pub range: Range<usize>,
}

/// Where an interpolation sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Plain SQL: a value is bound, a query spliced in.
    Value,
    /// The whole of a `"…"`: a quoted identifier.
    Identifier,
    /// Right after an `ORDER BY` item: `ASC` or `DESC`.
    Direction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Item {
    Text(String),
    Interpolation { segment: usize, place: Place },
    Placeholder { segment: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SqlError {
    pub code: &'static str,
    pub message: String,
    pub primary: Loc,
    pub label: String,
    pub note: String,
    pub help: Option<String>,
    /// A mechanical fix: the text to put at each place.
    pub fix: Option<(String, Vec<(Loc, String)>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Plain,
    /// In `'…'`, opened at this unit.
    Text(usize),
    /// In `"…"`, opened at this unit.
    Quoted(usize),
    LineComment,
    /// In `/* … */`, opened at this unit, this many levels deep: Postgres
    /// nests block comments, so `/* a /* b */ c */` is one comment. Read
    /// as SQLite does (unnested), the `c */` would be live SQL that the
    /// server never runs, and an interpolation there would look live.
    BlockComment(usize, u32),
    /// In `E'…'` (Postgres's escaped text), opened at this unit: a `\`
    /// takes the next character with it, so `\'` doesn't end the text.
    EscapedText(usize),
    /// In a dollar-quoted text, `$$…$$` or `$tag$…$tag$` (Postgres),
    /// opened at this unit; the tag is `dollar_tag`.
    DollarText(usize),
}

/// The last thing read in plain SQL, for telling an `ORDER BY` item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    Nothing,
    /// A name, number, string, `)` or value: something a sort direction
    /// can follow.
    Item,
    Other,
}

#[derive(Debug, Clone, Copy)]
enum Unit {
    Char { c: char, segment: usize, at: usize },
    Interpolation(usize),
    Placeholder(usize),
}

/// Words after which an `ORDER BY` list has ended.
const ENDS_ORDER_BY: [&str; 7] = [
    "LIMIT",
    "OFFSET",
    "FETCH",
    "UNION",
    "EXCEPT",
    "INTERSECT",
    "FOR",
];

/// Words in an `ORDER BY` list that a sort direction can't follow.
const NOT_ITEMS: [&str; 10] = [
    "BY", "ASC", "DESC", "NULLS", "FIRST", "LAST", "COLLATE", "AND", "OR", "NOT",
];

pub(crate) fn tokenize(segments: &[Segment<'_>]) -> (Vec<Item>, Vec<SqlError>) {
    let mut units = Vec::new();
    for (segment, part) in segments.iter().enumerate() {
        match part {
            Segment::Text(text) => {
                units.extend(
                    text.char_indices()
                        .map(|(at, c)| Unit::Char { c, segment, at }),
                )
            }
            Segment::Interpolation(_) => units.push(Unit::Interpolation(segment)),
            Segment::Placeholder(_) => units.push(Unit::Placeholder(segment)),
        }
    }
    let written = segments
        .iter()
        .map(|part| match *part {
            Segment::Text(_) => String::new(),
            Segment::Interpolation(text) | Segment::Placeholder(text) => text.to_string(),
        })
        .collect();
    let mut t = Tokenizer {
        units,
        pos: 0,
        items: Vec::new(),
        text: String::new(),
        errors: Vec::new(),
        state: State::Plain,
        dollar_tag: String::new(),
        order_by: None,
        depth: 0,
        last: Last::Nothing,
        word: String::new(),
        previous_word: String::new(),
        written,
    };
    t.run();
    (t.items, t.errors)
}

struct Tokenizer {
    units: Vec<Unit>,
    pos: usize,
    items: Vec<Item>,
    text: String,
    errors: Vec<SqlError>,
    state: State,
    /// The tag of the dollar-quoted text being read (`tag` for `$tag$`).
    dollar_tag: String,
    /// Inside an `ORDER BY` list, opened at this parenthesis depth.
    order_by: Option<u32>,
    depth: u32,
    last: Last,
    /// The word being read, and the one before it.
    word: String,
    previous_word: String,
    /// Each segment's interpolation or placeholder as written, empty for
    /// text.
    written: Vec<String>,
}

impl Tokenizer {
    fn run(&mut self) {
        while let Some(unit) = self.units.get(self.pos).copied() {
            match unit {
                Unit::Char { c, .. } => self.char(c),
                Unit::Interpolation(segment) => self.read_value(segment, false),
                Unit::Placeholder(segment) => self.read_value(segment, true),
            }
        }
        self.end_word();
        match self.state {
            State::Text(at) => {
                let loc = self.loc(at);
                self.error(
                    "E0667",
                    "a `'…'` text is never closed".into(),
                    loc,
                    "opened here",
                    "A SQL text literal ends at the next `'` (a `'` inside it is written `''`).",
                    Some("close it with `'`, or pass the text as a value: `{text}`".into()),
                    None,
                );
            }
            State::Quoted(at) => {
                let loc = self.loc(at);
                self.error(
                    "E0667",
                    "a `\"…\"` identifier is never closed".into(),
                    loc,
                    "opened here",
                    "A quoted identifier ends at the next `\"`.",
                    Some("close it with `\"`".into()),
                    None,
                );
            }
            State::EscapedText(at) | State::DollarText(at) => {
                let loc = self.loc(at);
                self.error(
                    "E0667",
                    "a SQL text is never closed".into(),
                    loc,
                    "opened here",
                    "An `E'…'` text ends at the next `'` not escaped by `\\`; a `$$…$$` text at the same `$tag$` it opened with.",
                    Some("close it, or pass the text as a value: `{text}`".into()),
                    None,
                );
            }
            State::BlockComment(at, _) => {
                let loc = self.loc(at);
                self.error(
                    "E0667",
                    "a `/* … */` comment is never closed".into(),
                    loc,
                    "opened here",
                    "A block comment ends at `*/`.",
                    Some("close it with `*/`".into()),
                    None,
                );
            }
            State::Plain | State::LineComment => {}
        }
        if !self.text.is_empty() {
            self.items.push(Item::Text(std::mem::take(&mut self.text)));
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        match self.units.get(self.pos + ahead)? {
            Unit::Char { c, .. } => Some(*c),
            _ => None,
        }
    }

    fn loc(&self, index: usize) -> Loc {
        match self.units.get(index) {
            Some(Unit::Char { c, segment, at }) => Loc {
                segment: *segment,
                range: *at..*at + c.len_utf8(),
            },
            Some(Unit::Interpolation(segment) | Unit::Placeholder(segment)) => Loc {
                segment: *segment,
                range: 0..0,
            },
            None => Loc {
                segment: 0,
                range: 0..0,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn error(
        &mut self,
        code: &'static str,
        message: String,
        primary: Loc,
        label: &str,
        note: &str,
        help: Option<String>,
        fix: Option<(String, Vec<(Loc, String)>)>,
    ) {
        self.errors.push(SqlError {
            code,
            message,
            primary,
            label: label.to_string(),
            note: note.to_string(),
            help,
            fix,
        });
    }

    fn take(&mut self, c: char) {
        self.text.push(c);
        self.pos += 1;
    }

    fn char(&mut self, c: char) {
        match self.state {
            State::Plain => self.plain(c),
            State::Text(_) => {
                if c == '\'' {
                    if self.peek(1) == Some('\'') {
                        self.take(c);
                    } else {
                        self.state = State::Plain;
                        self.last = Last::Item;
                    }
                }
                self.take(c);
            }
            State::Quoted(_) => {
                if c == '"' {
                    self.state = State::Plain;
                    self.last = Last::Item;
                }
                self.take(c);
            }
            State::LineComment => {
                if c == '\n' {
                    self.state = State::Plain;
                }
                self.take(c);
            }
            State::BlockComment(at, depth) => {
                if c == '/' && self.peek(1) == Some('*') {
                    self.take('/');
                    self.take('*');
                    self.state = State::BlockComment(at, depth + 1);
                    return;
                }
                if c == '*' && self.peek(1) == Some('/') {
                    self.take('*');
                    self.take('/');
                    self.state = if depth > 1 {
                        State::BlockComment(at, depth - 1)
                    } else {
                        State::Plain
                    };
                    return;
                }
                self.take(c);
            }
            State::EscapedText(_) => {
                if c == '\\' && self.peek(1).is_some() {
                    self.take(c);
                    let next = self.peek(0).expect("checked");
                    self.take(next);
                    return;
                }
                if c == '\'' {
                    if self.peek(1) == Some('\'') {
                        self.take(c);
                    } else {
                        self.state = State::Plain;
                        self.last = Last::Item;
                    }
                }
                self.take(c);
            }
            State::DollarText(_) => {
                if c == '$' && self.closes_dollar() {
                    let length = self.dollar_tag.chars().count() + 2;
                    for _ in 0..length {
                        let next = self.peek(0).expect("matched");
                        self.take(next);
                    }
                    self.state = State::Plain;
                    self.last = Last::Item;
                    return;
                }
                self.take(c);
            }
        }
    }

    /// Whether the `$` here, and what follows, is the `$tag$` that closes
    /// the dollar-quoted text being read.
    fn closes_dollar(&self) -> bool {
        let tag: Vec<char> = self.dollar_tag.chars().collect();
        tag.iter()
            .enumerate()
            .all(|(i, c)| self.peek(1 + i) == Some(*c))
            && self.peek(1 + tag.len()) == Some('$')
    }

    /// After a `$` in plain SQL: the name or digits that follow it, and
    /// whether another `$` closes them (`$tag$` opens a dollar-quoted
    /// text; `$1` or `$name` is a parameter marker).
    fn dollar_word(&self) -> (String, bool) {
        let mut word = String::new();
        let mut ahead = 1;
        while let Some(c) = self.peek(ahead) {
            if c.is_alphanumeric() || c == '_' {
                word.push(c);
                ahead += 1;
            } else {
                break;
            }
        }
        (word, self.peek(ahead) == Some('$'))
    }

    fn plain(&mut self, c: char) {
        if c.is_alphanumeric() || c == '_' {
            self.word.push(c);
            self.take(c);
            return;
        }
        // `E'…'`: the `E` read as a word just before the quote.
        let escaped = c == '\'' && self.word.eq_ignore_ascii_case("e");
        self.end_word();
        match c {
            '\'' if escaped => self.state = State::EscapedText(self.pos),
            '\'' => self.state = State::Text(self.pos),
            // A `$` before an interpolation is E0661's, in `read_value`.
            '$' if matches!(self.units.get(self.pos + 1), Some(Unit::Char { .. })) => {
                let (word, closed) = self.dollar_word();
                let starts_with_digit = word.chars().next().is_some_and(|c| c.is_ascii_digit());
                if closed && !starts_with_digit {
                    // `$$` or `$tag$`: a dollar-quoted text.
                    let at = self.pos;
                    self.take('$');
                    for c in word.chars() {
                        self.take(c);
                    }
                    self.take('$');
                    self.dollar_tag = word;
                    self.state = State::DollarText(at);
                    return;
                }
                if !word.is_empty() {
                    let loc = self.loc(self.pos);
                    self.error(
                        "E0668",
                        format!("`${word}` in a SQL template"),
                        loc,
                        "a parameter marker",
                        "Values go in interpolations, and each is bound as a parameter for you; the template's own text can't name parameters.",
                        Some("put the value in an interpolation: `WHERE id = {id}`".into()),
                        None,
                    );
                }
            }
            '"' => {
                // `"{x}"`: the interpolation is the whole identifier and
                // writes the quotes itself.
                if let Some(Unit::Interpolation(segment)) = self.units.get(self.pos + 1).copied()
                    && self.peek(2) == Some('"')
                {
                    self.pos += 3;
                    self.push_interpolation(segment, Place::Identifier);
                    self.last = Last::Item;
                    return;
                }
                self.state = State::Quoted(self.pos);
            }
            '-' if self.peek(1) == Some('-') => self.state = State::LineComment,
            '/' if self.peek(1) == Some('*') => {
                // Both characters, so `/*/` isn't read as opening and
                // closing at once.
                let at = self.pos;
                self.take('/');
                self.take('*');
                self.state = State::BlockComment(at, 1);
                return;
            }
            '(' => {
                self.depth += 1;
                self.last = Last::Other;
            }
            ')' => {
                self.depth = self.depth.saturating_sub(1);
                if self.order_by.is_some_and(|depth| self.depth < depth) {
                    self.order_by = None;
                }
                self.last = Last::Item;
            }
            ';' => {
                self.order_by = None;
                self.last = Last::Other;
            }
            '?' => {
                let loc = self.loc(self.pos);
                self.error(
                    "E0668",
                    "`?` in a SQL template".into(),
                    loc,
                    "a parameter marker",
                    "Values go in interpolations, and each is bound as a parameter for you; the template's own text can't name parameters.",
                    Some("put the value in an interpolation: `WHERE id = {id}`".into()),
                    None,
                );
            }
            c if c.is_whitespace() => {}
            '.' | ',' => self.last = Last::Other,
            _ => self.last = Last::Other,
        }
        self.take(c);
    }

    fn end_word(&mut self) {
        if self.word.is_empty() {
            return;
        }
        let word = std::mem::take(&mut self.word).to_ascii_uppercase();
        if word == "BY" && self.previous_word == "ORDER" {
            self.order_by = Some(self.depth);
        } else if ENDS_ORDER_BY.contains(&word.as_str()) {
            self.order_by = None;
        }
        self.last = if NOT_ITEMS.contains(&word.as_str()) {
            Last::Other
        } else {
            Last::Item
        };
        self.previous_word = word;
    }

    /// The interpolation or placeholder as written, braces included, or
    /// `{…}` for an interpolation too long to quote.
    fn show_slot(&self, segment: usize, placeholder: bool) -> String {
        let written = &self.written[segment];
        if placeholder || (written.chars().count() <= QUOTED_LENGTH && !written.contains('\n')) {
            written.clone()
        } else {
            "{…}".to_string()
        }
    }

    /// What a help calls the value: a placeholder's name, or an
    /// interpolation's expression when it's a name or a field path.
    fn find_slot_name(&self, segment: usize, placeholder: bool) -> Option<String> {
        let inner = self.written[segment]
            .strip_prefix('{')?
            .strip_suffix('}')?
            .trim();
        let inner = if placeholder {
            inner.strip_prefix('$')?.trim()
        } else {
            inner
        };
        let is_path = inner.split('.').all(|part| {
            part.starts_with(|c: char| c.is_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_alphanumeric() || c == '_')
        });
        is_path.then(|| inner.to_string())
    }

    fn read_value(&mut self, segment: usize, placeholder: bool) {
        self.end_word();
        let shown = self.show_slot(segment, placeholder);
        let described = if placeholder {
            format!("the placeholder `{shown}`")
        } else {
            format!("the interpolation `{shown}`")
        };
        // The help that builds a text value whole, in Skate: in the
        // interpolation, or in the `fill` that gives the placeholder its
        // value.
        let build_whole = |checker: &Self| {
            match checker.find_slot_name(segment, placeholder) {
            Some(name) if placeholder => format!("make the placeholder the whole value, `LIKE {{${name}}}`, and fill it with the text built in Skate: `.fill({{ {name}: `%{{term}}%` }})`"),
            None if placeholder => "make the placeholder the whole value and fill it with the text built in Skate: `LIKE {$pattern}` and `.fill({ pattern: `%{term}%` })`".to_string(),
            name => {
                let term = name.unwrap_or_else(|| "term".to_string());
                format!("put the whole value in the interpolation, built in Skate: `LIKE {{`%{{{term}}}%`}}`")
            }
        }
        };
        match self.state {
            State::Plain => {
                if self.text.ends_with('$') && self.pos > 0 {
                    let dollar = self.loc(self.pos - 1);
                    let note = if placeholder {
                        "In SQL a `$` before a value is never valid; a placeholder is written `{$name}`, with its `$` inside the braces."
                    } else {
                        "In SQL a `$` before a value is never valid; an interpolation is written `{value}`, without `$` (which is JavaScript's template syntax)."
                    };
                    self.error(
                        "E0661",
                        format!("`$` before {described} in a SQL template"),
                        dollar.clone(),
                        "this `$`",
                        note,
                        None,
                        Some(("remove the `$`".into(), vec![(dollar, String::new())])),
                    );
                    self.text.pop();
                }
                let direction = self.order_by.is_some() && self.last == Last::Item;
                if placeholder {
                    if direction {
                        self.error(
                            "E0665",
                            format!("{described} can't be a sort direction"),
                            locate_interpolation(segment),
                            "after an `ORDER BY` item",
                            "A placeholder's value is bound as a parameter, and a parameter can't be `ASC` or `DESC`.",
                            Some("use an interpolation with the direction: `ORDER BY name {direction}`, where `direction` is `'ASC' | 'DESC'`".into()),
                            None,
                        );
                    } else {
                        self.flush();
                        self.items.push(Item::Placeholder { segment });
                    }
                } else {
                    let place = if direction {
                        Place::Direction
                    } else {
                        Place::Value
                    };
                    self.push_interpolation(segment, place);
                }
                self.last = Last::Item;
            }
            State::Text(open) => {
                let quote = self.loc(open);
                let closes = self.peek(1) == Some('\'');
                let whole = closes && open + 1 == self.pos;
                // A value bound as a parameter, from an interpolation or a
                // placeholder alike, is text to SQL without the quotes.
                let (fix, help) = if whole {
                    let close = self.loc(self.pos + 1);
                    (
                        Some((
                            "remove the quotes".to_string(),
                            vec![(quote.clone(), String::new()), (close, String::new())],
                        )),
                        None,
                    )
                } else {
                    (None, Some(build_whole(self)))
                };
                self.error(
                    "E0660",
                    format!("{described} can't be inside a `'…'` SQL text"),
                    locate_interpolation(segment),
                    "inside quotes",
                    "Values are bound as parameters, never written into the SQL text, so a value can't break out of the quotes. A bound value is already text to SQL: it needs no quotes.",
                    help,
                    fix,
                );
            }
            State::Quoted(_) => {
                let (message, note, help) = if placeholder {
                    let name = self
                        .find_slot_name(segment, true)
                        .unwrap_or_else(|| "column".to_string());
                    (
                        format!("{described} can't be an identifier"),
                        "A placeholder's value is bound as a parameter, and a parameter can't name a table or a column. A name chosen when the query is built goes in an interpolation, quoted as a whole.",
                        format!(
                            "use an interpolation for a name chosen when the query is built: `\"{{{name}}}\"`"
                        ),
                    )
                } else {
                    let name = self
                        .find_slot_name(segment, false)
                        .unwrap_or_else(|| "name".to_string());
                    (
                        format!("{described} is only part of a `\"…\"` identifier"),
                        "An identifier from an interpolation is quoted as a whole, with any `\"` in it doubled, so it can only ever be one name.",
                        format!(
                            "make the interpolation the whole identifier, built in Skate: `\"{{prefix + {name}}}\"`"
                        ),
                    )
                };
                self.error(
                    if placeholder { "E0665" } else { "E0663" },
                    message,
                    locate_interpolation(segment),
                    "inside `\"…\"`",
                    note,
                    Some(help),
                    None,
                );
            }
            State::EscapedText(_) | State::DollarText(_) => {
                let help = if placeholder {
                    "make the placeholder the whole value and fill it with the text built in Skate"
                } else {
                    "put the whole value in the interpolation, built in Skate"
                };
                self.error(
                    "E0660",
                    format!("{described} can't be inside a SQL text"),
                    locate_interpolation(segment),
                    "inside a text",
                    "Values are bound as parameters, never written into the SQL text, so a value can't break out of the quotes. A bound value is already text to SQL: it needs no quotes.",
                    Some(help.into()),
                    None,
                );
            }
            State::LineComment | State::BlockComment(..) => {
                self.error(
                    "E0664",
                    format!("{described} can't be inside a SQL comment"),
                    locate_interpolation(segment),
                    "inside a comment",
                    "A comment is never run, so a value there does nothing; it would only look as if it did.",
                    Some(format!("move `{shown}` out of the comment, or remove it")),
                    None,
                );
            }
        }
        self.pos += 1;
    }

    fn push_interpolation(&mut self, segment: usize, place: Place) {
        self.flush();
        self.items.push(Item::Interpolation { segment, place });
    }

    fn flush(&mut self) {
        if !self.text.is_empty() {
            self.items.push(Item::Text(std::mem::take(&mut self.text)));
        }
    }
}

fn locate_interpolation(segment: usize) -> Loc {
    Loc {
        segment,
        range: 0..0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `{}` is an interpolation and `{$}` a placeholder.
    fn run(template: &str) -> String {
        let mut segments = Vec::new();
        let mut rest = template;
        loop {
            let next = [rest.find("{}"), rest.find("{$}")]
                .into_iter()
                .flatten()
                .min();
            let Some(at) = next else { break };
            segments.push(Segment::Text(&rest[..at]));
            if rest[at..].starts_with("{$}") {
                segments.push(Segment::Placeholder("{$value}"));
                rest = &rest[at + 3..];
            } else {
                segments.push(Segment::Interpolation("{value}"));
                rest = &rest[at + 2..];
            }
        }
        segments.push(Segment::Text(rest));
        let (items, errors) = tokenize(&segments);
        let mut out = String::new();
        for item in items {
            out.push_str(&match item {
                Item::Text(text) => format!("[{text}]"),
                Item::Interpolation { place, .. } => format!("<{place:?}>"),
                Item::Placeholder { .. } => "<$>".to_string(),
            });
        }
        for error in errors {
            out.push_str(&format!(" {}", error.code));
            if let Some((_, edits)) = error.fix {
                out.push_str(&format!("(fix {})", edits.len()));
            }
        }
        out
    }

    #[test]
    fn places() {
        assert_eq!(
            run("SELECT * FROM users WHERE id = {}"),
            "[SELECT * FROM users WHERE id = ]<Value>"
        );
        assert_eq!(
            run("SELECT \"{}\" FROM t"),
            "[SELECT ]<Identifier>[ FROM t]"
        );
        assert_eq!(
            run("WHERE a = {$} AND b = {}"),
            "[WHERE a = ]<$>[ AND b = ]<Value>"
        );
        assert_eq!(
            run("SELECT 'it''s', \"a\"\"b\" FROM t WHERE x = {}"),
            "[SELECT 'it''s', \"a\"\"b\" FROM t WHERE x = ]<Value>"
        );
        assert_eq!(run("{}"), "<Value>");
        assert_eq!(run("-- a {x}\nSELECT 1"), "[-- a {x}\nSELECT 1]");
    }

    #[test]
    fn sort_directions() {
        assert_eq!(run("ORDER BY name {}"), "[ORDER BY name ]<Direction>");
        assert_eq!(run("ORDER BY {}"), "[ORDER BY ]<Value>");
        assert_eq!(
            run("ORDER BY a ASC, b {}, c"),
            "[ORDER BY a ASC, b ]<Direction>[, c]"
        );
        assert_eq!(run("ORDER BY a, {}"), "[ORDER BY a, ]<Value>");
        assert_eq!(
            run("ORDER BY lower(name) {} LIMIT {}"),
            "[ORDER BY lower(name) ]<Direction>[ LIMIT ]<Value>"
        );
        assert_eq!(run("ORDER BY t.name {}"), "[ORDER BY t.name ]<Direction>");
        assert_eq!(
            run("ORDER BY \"{}\" {}"),
            "[ORDER BY ]<Identifier>[ ]<Direction>"
        );
        assert_eq!(
            run("WHERE id IN (SELECT id FROM t ORDER BY a) AND x = {}"),
            "[WHERE id IN (SELECT id FROM t ORDER BY a) AND x = ]<Value>"
        );
        assert_eq!(run("ORDER BY a {$}"), "[ORDER BY a ] E0665");
    }

    #[test]
    fn mistakes() {
        assert_eq!(run("WHERE name = '{}'"), "[WHERE name = ''] E0660(fix 2)");
        assert_eq!(
            run("WHERE name LIKE '%{}%'"),
            "[WHERE name LIKE '%%'] E0660"
        );
        assert_eq!(
            run("WHERE price = ${}"),
            "[WHERE price = ]<Value> E0661(fix 1)"
        );
        assert_eq!(
            run("SELECT \"user_{}\" FROM t"),
            "[SELECT \"user_\" FROM t] E0663"
        );
        assert_eq!(run("SELECT 1 /* {} */"), "[SELECT 1 /*  */] E0664");
        assert_eq!(run("SELECT 1 -- {}"), "[SELECT 1 -- ] E0664");
        assert_eq!(run("SELECT \"{$}\""), "[SELECT \"\"] E0665");
        assert_eq!(run("WHERE a = 'open"), "[WHERE a = 'open] E0667");
        assert_eq!(run("WHERE id = ?"), "[WHERE id = ?] E0668");
        assert_eq!(run("WHERE id = $1"), "[WHERE id = $1] E0668");
        assert_eq!(run("WHERE id = $name"), "[WHERE id = $name] E0668");
    }

    /// Postgres reads these differently from SQLite; each was a way for
    /// an interpolation to look live while the server treats it as text or
    /// a comment, or for a value's text to end what it's in.
    #[test]
    fn postgres_texts_and_comments() {
        // Nested comments: the second `*/` closes the outer one, so the
        // interpolation is inside the comment, not after it.
        assert_eq!(
            run("SELECT 1 /* a /* b */ \"{}\" */"),
            "[SELECT 1 /* a /* b */ \"\" */] E0664"
        );
        assert_eq!(
            run("SELECT 1 /* a /* b */ c */ WHERE x = {}"),
            "[SELECT 1 /* a /* b */ c */ WHERE x = ]<Value>"
        );
        // `E'…'`: `\'` doesn't close it, so the interpolation is inside.
        assert_eq!(run("SELECT E'it\\'s {}'"), "[SELECT E'it\\'s '] E0660");
        assert_eq!(
            run("SELECT E'a\\nb' WHERE x = {}"),
            "[SELECT E'a\\nb' WHERE x = ]<Value>"
        );
        // An ordinary `'…'` keeps SQL's rule: `\` is just a character.
        assert_eq!(
            run("SELECT 'a\\' WHERE x = {}"),
            "[SELECT 'a\\' WHERE x = ]<Value>"
        );
        // Dollar-quoted texts, with and without a tag.
        assert_eq!(run("SELECT $$ {} $$"), "[SELECT $$  $$] E0660");
        assert_eq!(
            run("SELECT $fn$ a $$ b $fn$ WHERE x = {}"),
            "[SELECT $fn$ a $$ b $fn$ WHERE x = ]<Value>"
        );
        assert_eq!(run("SELECT $$open"), "[SELECT $$open] E0667");
        // `${}` is still E0661's.
        assert_eq!(
            run("WHERE price = ${}"),
            "[WHERE price = ]<Value> E0661(fix 1)"
        );
    }
}
