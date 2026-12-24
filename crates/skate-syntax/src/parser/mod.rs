//! The parser: turns tokens into a stream of events that the builder turns
//! into a tree.
//!
//! The parser only sees tokens that aren't whitespace or comments, so no
//! grammar rule ever has to skip them; the builder puts them back. Grammar
//! rules open a [`Marker`] where a node starts and complete it with the
//! node's kind once they know it; [`CompletedMarker::precede`] wraps an
//! already-parsed node in a new parent (how `a + b` wraps `a`).
//!
//! Errors go to a side list, never into the tree. At most one error is
//! kept per position, so one mistake gives one diagnostic.

pub(crate) mod event;
pub(crate) mod grammar;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub(crate) use event::Event;

use crate::SyntaxKind::{self, *};
use crate::error::SyntaxError;
use crate::lexer::LexedStr;

/// Steps without consuming a token before the parser is considered stuck
/// (a bug in a grammar rule).
const STEP_LIMIT: u32 = 10_000;

pub(crate) struct Parser<'t> {
    lexed: &'t LexedStr<'t>,
    /// Lexer indices of the tokens the parser sees (not trivia).
    tokens: Vec<usize>,
    /// Tokens the parser split into parts, by position in `tokens`: each
    /// part's kind and range (`>=` closing `Map<string, string>=`).
    parts: HashMap<usize, (SyntaxKind, Range<usize>)>,
    pos: usize,
    events: Vec<Event>,
    errors: Vec<SyntaxError>,
    /// Where the recorded errors start: one error per position.
    error_starts: HashSet<usize>,
    steps: Cell<u32>,
    /// Whether an `is` test may bind a name here (`x is name: Type`):
    /// only inside an `if` or `while` condition.
    pub(crate) bindings_allowed: bool,
    /// Whether the last statement had an error: a `;` right after it is
    /// that statement's, not a stray one.
    pub(crate) previous_statement_failed: bool,
    /// How many ternary then-branches enclose the current position; there
    /// a `:` after `is Type` belongs to the ternary.
    pub(crate) ternary_depth: u32,
    /// The `?` of the ternary completed last, to point at when it turns
    /// out to be nested in another.
    pub(crate) last_ternary: Range<usize>,
    /// Where each parenthesised expression holding a ternary starts, so
    /// a ternary nested inside parentheses is still found.
    pub(crate) paren_ternaries: HashSet<usize>,
    /// Whether the statements being parsed are inside a block, not at a
    /// file's top level.
    pub(crate) in_block: bool,
    /// Where the last top-level import ends, for moving another there.
    pub(crate) last_import_end: Option<usize>,
}

impl<'t> Parser<'t> {
    pub(crate) fn new(lexed: &'t LexedStr<'t>) -> Self {
        let tokens = (0..lexed.len())
            .filter(|&index| !lexed.kind(index).is_trivia())
            .collect();
        Parser {
            lexed,
            tokens,
            parts: HashMap::new(),
            pos: 0,
            events: Vec::new(),
            errors: Vec::new(),
            error_starts: HashSet::new(),
            steps: Cell::new(0),
            bindings_allowed: false,
            previous_statement_failed: false,
            ternary_depth: 0,
            last_ternary: 0..0,
            paren_ternaries: HashSet::new(),
            in_block: false,
            last_import_end: None,
        }
    }

    pub(crate) fn finish(self) -> (Vec<Event>, Vec<SyntaxError>) {
        (self.events, self.errors)
    }

    /// The kind of the token `n` places ahead (`EOF` past the end).
    pub(crate) fn nth(&self, n: usize) -> SyntaxKind {
        let steps = self.steps.get();
        assert!(steps < STEP_LIMIT, "the parser is stuck");
        self.steps.set(steps + 1);
        self.kind_at(self.pos + n)
    }

    /// The kind of the token at position `at` in `tokens`, or of the
    /// part of one it is.
    fn kind_at(&self, at: usize) -> SyntaxKind {
        if let Some((kind, _)) = self.parts.get(&at) {
            return *kind;
        }
        self.tokens
            .get(at)
            .map_or(EOF, |&index| self.lexed.kind(index))
    }

    /// The byte range of the token at position `at`, or of the part of
    /// one it is.
    fn range_at(&self, at: usize) -> Option<Range<usize>> {
        if let Some((_, range)) = self.parts.get(&at) {
            return Some(range.clone());
        }
        self.tokens.get(at).map(|&index| self.lexed.range(index))
    }

    /// Splits the current token after its first character, into `first`
    /// and `rest`: `>=` after a type argument list is the list's `>` and
    /// then `=`, as the lexer can't know that `Map<string, string>=` closes
    /// a list.
    pub(crate) fn split_current(&mut self, first: SyntaxKind, rest: SyntaxKind) {
        let range = self.current_range();
        let Some(c) = self.text_at(range.clone()).chars().next() else {
            return;
        };
        let middle = range.start + c.len_utf8();
        let index = self.tokens[self.pos];
        self.tokens.insert(self.pos + 1, index);
        self.parts.insert(self.pos, (first, range.start..middle));
        self.parts.insert(self.pos + 1, (rest, middle..range.end));
    }

    /// How many tokens have been consumed (for progress checks).
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    pub(crate) fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    pub(crate) fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    pub(crate) fn at_any(&self, kinds: &[SyntaxKind]) -> bool {
        kinds.contains(&self.current())
    }

    pub(crate) fn at_eof(&self) -> bool {
        self.at(EOF)
    }

    /// The text of the token `n` places ahead (empty past the end).
    pub(crate) fn nth_text(&self, n: usize) -> &'t str {
        self.range_at(self.pos + n)
            .map_or("", |range| self.text_at(range))
    }

    /// The byte range of the token `n` places ahead (an empty range at the
    /// end of the text past the end).
    pub(crate) fn nth_range(&self, n: usize) -> Range<usize> {
        self.range_at(self.pos + n).unwrap_or_else(|| {
            let end = self.lexed.text_len();
            end..end
        })
    }

    /// The source text in `range`.
    pub(crate) fn text_at(&self, range: Range<usize>) -> &'t str {
        &self.lexed.source()[range]
    }

    pub(crate) fn current_range(&self) -> Range<usize> {
        self.nth_range(0)
    }

    /// Whether a lexer error lies on the line before `offset`, or runs up
    /// to it: an unclosed string, template or interpolation there may have
    /// swallowed what should have come next.
    pub(crate) fn lexer_error_reaches(&self, offset: usize) -> bool {
        let line_start = self.lexed.source()[..offset]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        self.lexed.errors().iter().any(|error| {
            error.range.start < offset
                && (error.range.end >= offset || error.range.start >= line_start)
        })
    }

    /// The length of the whole source text.
    pub(crate) fn text_len(&self) -> usize {
        self.lexed.text_len()
    }

    /// The kind of the previous token, or `EOF` at the start.
    pub(crate) fn previous_kind(&self) -> SyntaxKind {
        match self.pos.checked_sub(1) {
            Some(at) => self.kind_at(at),
            None => EOF,
        }
    }

    /// The text of the previous token, or `""` at the start.
    pub(crate) fn previous_text(&self) -> &'t str {
        match self.pos.checked_sub(1).and_then(|at| self.range_at(at)) {
            Some(range) => self.text_at(range),
            None => "",
        }
    }

    /// An empty range just after the previous token: where a missing token
    /// should go.
    pub(crate) fn after_previous(&self) -> Range<usize> {
        let end = match self.pos.checked_sub(1).and_then(|at| self.range_at(at)) {
            Some(range) => range.end,
            None => 0,
        };
        end..end
    }

    /// Index into the bracket table: the partner of the token `n` ahead,
    /// as a number of tokens ahead of the current one.
    pub(crate) fn matching_offset(&self, n: usize) -> Option<usize> {
        let index = *self.tokens.get(self.pos + n)?;
        let partner = self.lexed.matching(index)?;
        let partner_pos = self.tokens.binary_search(&partner).ok()?;
        partner_pos.checked_sub(self.pos)
    }

    /// Consumes the current token, which must be `kind`.
    pub(crate) fn bump(&mut self, kind: SyntaxKind) {
        assert!(
            self.eat(kind),
            "expected {kind:?}, found {:?}",
            self.current()
        );
    }

    /// Consumes the current token, whatever it is.
    pub(crate) fn bump_any(&mut self) {
        if self.at_eof() {
            return;
        }
        let event = match self.parts.get(&self.pos) {
            Some((kind, range)) => Event::Part {
                kind: *kind,
                len: range.len(),
            },
            None => Event::Token,
        };
        self.pos += 1;
        self.steps.set(0);
        self.events.push(event);
    }

    /// Consumes the current token if it's `kind`.
    pub(crate) fn eat(&mut self, kind: SyntaxKind) -> bool {
        if !self.at(kind) {
            return false;
        }
        self.bump_any();
        true
    }

    /// Consumes `kind` or reports what was expected (consuming nothing).
    pub(crate) fn expect(&mut self, kind: SyntaxKind, what: &str) -> bool {
        if self.eat(kind) {
            return true;
        }
        self.error_expected(what);
        false
    }

    /// "expected X, found Y" at the current token (or just after the
    /// previous one at the end of the file or a line).
    pub(crate) fn error_expected(&mut self, what: &str) {
        let found = self.describe_current();
        let range = if self.at_eof() {
            self.after_previous()
        } else {
            self.current_range()
        };
        let mut error = SyntaxError::new(
            "E0100",
            format!("expected {what}, found {found}"),
            range,
            format!("expected {what}"),
        );
        if self.current().is_reserved() {
            error = error.note(grammar::reserved_advice(self.nth_text(0)));
        } else {
            let (note, help) = self.expected_advice(what);
            error = error.note(note);
            if let Some(help) = help {
                error = error.help(help);
            }
        }
        self.error(error);
    }

    /// What E0100 can add for a reader who doesn't yet know the grammar:
    /// what belongs here, and the fix where there's one to name. The
    /// mistake is often just before where parsing stopped, which the
    /// general note says so that nobody stares at the wrong token.
    fn expected_advice(&self, what: &str) -> (String, Option<String>) {
        let general = "Skate stopped reading here because this doesn't fit what comes before it. The mistake is often just before this point: a missing or extra symbol.";
        if self.at_eof() {
            return (
                String::from(
                    "The file ended before this was finished, which usually means something was opened and never closed.",
                ),
                Some(String::from(
                    "check that each `(`, `[`, and `{` has its match",
                )),
            );
        }
        if what == "`)`" && self.at(EQ) {
            return (
                String::from(
                    "`=` assigns a value, and an assignment is a statement of its own, so it can't go inside a condition or an expression.",
                ),
                Some(String::from("to compare two values, write `==`")),
            );
        }
        if what == "`)`" {
            return (
                String::from("This `(` is still open. Each `(` needs a matching `)`."),
                Some(String::from(
                    "add the `)`, or remove what's extra before this point",
                )),
            );
        }
        if what == "a name for the declaration" {
            return (
                String::from("A declaration gives a value a name."),
                Some(String::from(
                    "write the name after the keyword: `constant total = 5;`",
                )),
            );
        }
        if what == "`=` and a value" {
            return (
                String::from("A declaration gives its name a value with `=`."),
                Some(String::from("add `=` between them: `constant total = 5;`")),
            );
        }
        if what == "`:` and the other branch" {
            return (
                String::from(
                    "A ternary has two branches, one for each answer: `(condition) ? a : b`.",
                ),
                Some(String::from(
                    "add `:` and the value for when the condition is false",
                )),
            );
        }
        if what == "a field or function name" {
            return (
                String::from("Only a name can follow `.`: it reads a field or calls a function."),
                Some(String::from(
                    "to read an item by its position, use brackets: `items[5]`",
                )),
            );
        }
        if let Some(operator) = what.strip_prefix("an expression after ") {
            return (
                format!("{operator} needs a value after it."),
                Some(format!("write the value, or remove {operator}")),
            );
        }
        if what.starts_with("a type") || what.starts_with("a return type") {
            return (
                String::from(
                    "A type goes here, such as `string`, `integer[]`, or a type you declared.",
                ),
                None,
            );
        }
        if what.starts_with("an expression") || what.starts_with("a value") {
            return (
                String::from(
                    "A value goes here: a literal such as `5` or `'text'`, a name, or a call.",
                ),
                None,
            );
        }
        (String::from(general), None)
    }

    /// A short description of the current token for messages.
    pub(crate) fn describe_current(&self) -> String {
        match self.current() {
            EOF => "the end of the file".to_string(),
            kind if kind.is_keyword() || kind.is_reserved() => {
                format!("the keyword `{}`", crate::lexer::visible(self.nth_text(0)))
            }
            IDENT => format!("the name `{}`", crate::lexer::visible(self.nth_text(0))),
            STRING => "a string".to_string(),
            INT_NUMBER | FRACTION_NUMBER => format!("the number `{}`", self.nth_text(0)),
            TEMPLATE_START => "a template literal".to_string(),
            _ => format!("`{}`", self.nth_text(0)),
        }
    }

    /// Records an error, unless one was already recorded at the same
    /// position.
    pub(crate) fn error(&mut self, error: SyntaxError) {
        if self.error_starts.insert(error.range.start) {
            self.errors.push(error);
        }
    }

    /// Records an error in place of any recorded at the same position.
    pub(crate) fn replace_error(&mut self, error: SyntaxError) {
        if !self.error_starts.insert(error.range.start) {
            self.errors
                .retain(|old| old.range.start != error.range.start);
        }
        self.errors.push(error);
    }

    pub(crate) fn error_count(&self) -> usize {
        self.errors.len()
    }

    /// Wraps the current token in an `ERROR` node, reporting `message`
    /// unless the token is already an error token from the lexer (which
    /// reported it).
    pub(crate) fn err_and_bump(&mut self, message: &str) {
        let m = self.start();
        if !self.at(ERROR) {
            let found = self.describe_current();
            self.error(SyntaxError::new(
                "E0100",
                format!("{message}, found {found}"),
                self.current_range(),
                "unexpected here",
            )
            .note("Skate stopped reading here because this doesn't fit what comes before it. The mistake is often just before this point: a missing or extra symbol."));
        }
        self.bump_any();
        m.complete(self, ERROR);
    }

    pub(crate) fn start(&mut self) -> Marker {
        let pos = self.events.len();
        self.events.push(Event::tombstone());
        Marker { pos }
    }
}

/// The start of a node whose kind isn't known yet.
pub(crate) struct Marker {
    pos: usize,
}

impl Marker {
    pub(crate) fn complete(self, p: &mut Parser<'_>, kind: SyntaxKind) -> CompletedMarker {
        match &mut p.events[self.pos] {
            Event::Start { kind: slot, .. } => *slot = kind,
            _ => unreachable!("a marker always points at a start event"),
        }
        p.events.push(Event::Finish);
        CompletedMarker { pos: self.pos }
    }

    /// Drops the marker without creating a node.
    pub(crate) fn abandon(self, p: &mut Parser<'_>) {
        if self.pos == p.events.len() - 1 {
            p.events.pop();
        }
        // Otherwise the tombstone stays and the builder skips it.
    }
}

/// A node that has been parsed and can still get a new parent.
#[derive(Clone, Copy)]
pub(crate) struct CompletedMarker {
    pos: usize,
}

impl CompletedMarker {
    /// Starts a new node that will contain this one.
    pub(crate) fn precede(self, p: &mut Parser<'_>) -> Marker {
        let new = p.start();
        match &mut p.events[self.pos] {
            Event::Start { forward_parent, .. } => *forward_parent = Some(new.pos - self.pos),
            _ => unreachable!(),
        }
        new
    }

    pub(crate) fn kind(self, p: &Parser<'_>) -> SyntaxKind {
        match p.events[self.pos] {
            Event::Start { kind, .. } => kind,
            _ => unreachable!(),
        }
    }
}
