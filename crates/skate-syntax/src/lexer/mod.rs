//! Turns source text into tokens.
//!
//! Every byte belongs to exactly one token, including whitespace and
//! comments, so the tokens always reproduce the source exactly. Mistakes
//! produce an error alongside the best-guess token and lexing carries on,
//! so one typo costs one diagnostic.
//!
//! The lexer has no context: keywords are always keyword tokens, and the
//! parser accepts them where a member name or object key is expected
//! (`routes.match(…)`, `{ class: 'card' }`).
//!
//! The one exception is template literals, which need a stack of modes:
//! inside a template the lexer reads text up to the next interpolation or
//! closing backtick; inside an interpolation it reads ordinary code again,
//! counting braces so the right `}` closes the interpolation.
//! Interpolations may contain further templates.

use std::ops::Range;

use crate::SyntaxKind::{self, *};
use crate::error::{Fix, SyntaxError};
pub(crate) use hidden::visible;

/// Whether `c` shows as nothing, or changes how the text around it
/// shows: never part of a name.
pub(crate) fn is_hidden(c: char) -> bool {
    hidden(c).is_some()
}
use hidden::{Hidden, describe, escape, hidden};

use crate::names::{
    compatibility, compatibility_kind, emoji_at, is_flag_letter, is_name, is_name_continue,
    is_name_start, is_skin_tone, normalized,
};

/// U+200D ZERO WIDTH JOINER, which joins emoji into one (`👨‍👩‍👧`).
const JOINER: char = '\u{200D}';

/// One part of a name as written: letters, or emoji.
#[derive(Debug)]
enum Part {
    /// Letters, digits and `_`.
    Letters,
    /// A whole emoji, or emoji joined by U+200D that Unicode doesn't
    /// list as one; `joiners` are the offsets of those joiners.
    Emoji { joiners: Vec<usize> },
    /// A piece of an emoji on its own: a skin tone or a flag letter.
    Piece(char),
}

/// A part of a name and where it is.
type Placed = (Range<usize>, Part);

/// Why `0..3` and `0..count` are refused (E0010).
pub(crate) const RANGE_NOTE: &str =
    "`..` isn't an operator: how ranges are written is still to be decided.";

/// What to write for the range `low..high` instead (E0010).
pub(crate) fn range_help(low: &str, high: &str) -> String {
    format!(
        "count with a `while` loop: `mutable number = {low}; while (number < {high}) {{ …; number += 1; }}`; for an array's positions, loop over `items.enumerate()`, which gives each item with its index"
    )
}

mod brackets;
mod hidden;
#[cfg(test)]
mod tests;
mod unicode;

/// The tokens of one source file.
#[derive(Debug)]
pub struct LexedStr<'a> {
    text: &'a str,
    kinds: Vec<SyntaxKind>,
    /// Start offset of each token, plus one final entry: the text length.
    starts: Vec<usize>,
    errors: Vec<SyntaxError>,
    /// For each bracket token, the index of its partner (`None` when
    /// unbalanced or not a bracket).
    matching: Vec<Option<usize>>,
}

impl<'a> LexedStr<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut lexer = Lexer {
            text,
            pos: 0,
            kinds: Vec::new(),
            starts: Vec::new(),
            errors: Vec::new(),
            modes: vec![Mode::Code {
                interpolation: None,
                depth: 0,
            }],
        };
        while lexer.pos < text.len() {
            if lexer.in_template() {
                lexer.template_token();
            } else {
                lexer.token();
            }
        }
        lexer.report_unclosed();
        lexer.starts.push(text.len());
        let matching = brackets::match_brackets(&lexer.kinds);
        LexedStr {
            text,
            kinds: lexer.kinds,
            starts: lexer.starts,
            errors: lexer.errors,
            matching,
        }
    }

    /// The index of the bracket that pairs with the bracket at `index`:
    /// `(`/`)`, `[`/`]`, `{`/`}` and interpolation `{`/`}`. `None` for
    /// anything else, or a bracket without a partner.
    pub fn matching(&self, index: usize) -> Option<usize> {
        self.matching[index]
    }

    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    /// The source text.
    pub fn source(&self) -> &'a str {
        self.text
    }

    /// The length of the source text in bytes.
    pub fn text_len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    pub fn kind(&self, index: usize) -> SyntaxKind {
        self.kinds[index]
    }

    pub fn range(&self, index: usize) -> Range<usize> {
        self.starts[index]..self.starts[index + 1]
    }

    pub fn text(&self, index: usize) -> &'a str {
        &self.text[self.range(index)]
    }

    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }

    /// `(kind, text)` for every token, in order.
    pub fn tokens(&self) -> impl Iterator<Item = (SyntaxKind, &'a str)> + '_ {
        (0..self.len()).map(|index| (self.kind(index), self.text(index)))
    }
}

struct Lexer<'a> {
    text: &'a str,
    pos: usize,
    kinds: Vec<SyntaxKind>,
    starts: Vec<usize>,
    errors: Vec<SyntaxError>,
    /// Never empty; the bottom entry is the file's top-level code.
    modes: Vec<Mode>,
}

#[derive(Debug, Clone, Copy)]
enum Mode {
    /// Ordinary code: the top level, or inside an interpolation
    /// (`interpolation` is the offset of the interpolation's `{`). `depth`
    /// counts unclosed `{` within it.
    Code {
        interpolation: Option<usize>,
        depth: u32,
    },
    /// Template text; `start` is the offset of the template's first byte.
    Template { start: usize },
}

/// A character that may start a name, before the exclusions the name
/// check reports (invisible and compatibility characters).
fn is_ident_start(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic() || c == '_'
    } else {
        unicode_ident::is_xid_start(c)
    }
}

const NAME_RULE: &str = "A name starts with a letter or `_`, from any script. After that it can hold letters, marks (such as accents), digits, and `_`.";

/// The phrase for one character of a compatibility `kind`, in a label:
/// "the full-width form".
fn compatibility_form(kind: &str) -> &'static str {
    match kind {
        "full-width letters" => "the full-width form",
        "half-width letters" => "the half-width form",
        "a ligature" => "a ligature",
        "mathematical letters" => "a mathematical form",
        "circled or enclosed letters" => "an enclosed form",
        "a superscript or subscript" => "a superscript or subscript form",
        "Roman numeral characters" => "a Roman numeral form",
        _ => "a compatibility form",
    }
}

/// E0011 for a name whose first character can't start one: a digit
/// from another script, or a mark with no letter before it.
fn bad_start(c: char, range: Range<usize>, shown: &str, whole: Range<usize>) -> SyntaxError {
    let code = c as u32;
    if c.is_numeric() && shown.chars().all(char::is_numeric) {
        return SyntaxError::new(
            "E0011",
            format!("numbers are written with the digits 0 to 9, not `{shown}`"),
            whole,
            format!("U+{code:04X} is a digit from another script"),
        )
        .help(format!(
            "write the number with the digits `0` to `9`; inside a name, after its first character, `{c}` is fine"
        ));
    }
    if c.is_numeric() {
        return SyntaxError::new(
            "E0011",
            format!(
                "a name can't start with a digit, and `{shown}` starts with `{c}` (U+{code:04X})"
            ),
            range,
            "a digit",
        )
        .note(NAME_RULE)
        .help(format!("put a letter or `_` first, such as `_{shown}`"));
    }
    if unicode_normalization::char::is_combining_mark(c) {
        let rest = &shown[c.len_utf8()..];
        return SyntaxError::new(
            "E0011",
            format!("a name can't start with an accent or other mark on its own (U+{code:04X})"),
            range,
            "this mark has no letter before it",
        )
        .note("A mark written as a separate character attaches to the letter before it. Here there isn't one, so it would attach to whatever comes before the name.")
        .help(format!(
            "put the letter it belongs to first, or remove the mark, leaving `{rest}`"
        ));
    }
    SyntaxError::new(
        "E0011",
        format!("a name can't start with `{c}` (U+{code:04X})"),
        range,
        "not a letter or `_`",
    )
    .note(NAME_RULE)
    .help(format!("put a letter or `_` first, such as `_{shown}`"))
}

/// A character as it should appear in a message: itself when it's
/// visible, escaped otherwise.
fn printable(c: char) -> String {
    if hidden(c).is_some() {
        escape(c)
    } else if c.is_control() {
        c.escape_debug().to_string()
    } else {
        c.to_string()
    }
}

const NAME_NOTE: &str = "A name may only hold characters you can see: otherwise two different names would look the same. This one usually arrives with text copied from a web page or a chat.";

const CODE_NOTE: &str = "Code may only hold characters you can see, so that it reads the way Skate reads it. This one usually arrives with text copied from a web page or a chat.";

/// The label under a direction control or a control character.
fn hidden_label(kind: Hidden, c: char) -> String {
    match kind {
        Hidden::Direction => format!(
            "U+{:04X}: invisible, and changes the order of the text after it",
            c as u32
        ),
        _ => format!(
            "U+{:04X}: a terminal acts on it instead of showing it",
            c as u32
        ),
    }
}

/// E0017, for a direction control or a control character in `place`
/// (`"string"`, `"comment"`, …), or in code when that's `None`. The
/// caller adds the fixes, which depend on the place.
fn hidden_error(
    kind: Hidden,
    c: char,
    place: Option<&str>,
    range: Range<usize>,
    label: String,
) -> SyntaxError {
    let (subject, here) = match place {
        Some(place) => (format!("this {place} contains"), ""),
        None => ("there's".to_string(), " here"),
    };
    match kind {
        Hidden::Direction => SyntaxError::new(
            "E0017",
            format!(
                "{subject} a hidden character{here} that reorders the line on screen ({})",
                describe(c)
            ),
            range,
            label,
        )
        .note("With this character a line can display in a different order from the one Skate reads, so code can look as if it's inside a string or a comment when it isn't. Skate refuses it everywhere in a file."),
        _ => SyntaxError::new(
            "E0017",
            format!("{subject} a control character{here} ({})", describe(c)),
            range,
            label,
        )
        .note("A terminal treats this character as a command, so printing the file can hide or rewrite lines. Skate refuses raw control characters other than tab and line breaks."),
    }
}

/// Characters that look like part of a name, including some a name
/// can't hold (a superscript `²`), which stay inside the one token so
/// they cost one diagnostic.
fn is_wordlike(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        c.is_alphanumeric() || unicode_ident::is_xid_continue(c)
    }
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.rest().chars().nth(n)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat_while(&mut self, predicate: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&predicate) {
            self.bump();
        }
    }

    fn push(&mut self, kind: SyntaxKind, start: usize) {
        debug_assert!(self.pos > start, "tokens are never empty");
        self.kinds.push(kind);
        self.starts.push(start);
        if matches!(kind, STRING | TEMPLATE_TEXT | COMMENT) {
            self.hidden_in_text(kind, start);
        }
    }

    fn error(&mut self, error: SyntaxError) {
        self.errors.push(error);
    }

    fn token(&mut self) {
        let start = self.pos;
        let c = self.peek().expect("not at end");
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                self.eat_while(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
                self.push(WHITESPACE, start);
            }
            // A byte order mark as the file's first character says the
            // file is UTF-8, which it must be anyway: skipped, and
            // removed by the formatter.
            '\u{FEFF}' if start == 0 => {
                self.bump();
                self.push(WHITESPACE, start);
            }
            '0'..='9' | '#' | '*' if self.keycap().is_some() => {
                let length = self.keycap().expect("checked by the guard");
                self.keycap_name(start, length);
            }
            c if !c.is_ascii()
                && (emoji_at(self.rest()).is_some() || is_skin_tone(c) || is_flag_letter(c)) =>
            {
                self.word(start)
            }
            c if hidden(c).is_some() => self.hidden_in_code(start, c),
            '/' if self.rest().starts_with("//") => {
                self.eat_while(|c| c != '\n');
                self.push(COMMENT, start);
            }
            '/' if self.rest().starts_with("/*") => self.block_comment(start),
            '#' => self.hash_comment(start),
            '\'' | '"' => self.string(start, c),
            '‘' | '’' | '“' | '”' | '«' | '»' => self.curly_string(start, c),
            '0'..='9' => self.number(start),
            // Right after a name or a closing bracket, `x.5` is a field
            // access gone wrong, not a number.
            // `.5`, but not after something a `.` could follow
            // (`point.5`, `point .5`): that's a member access gone wrong.
            '.' if self.peek_at(1).is_some_and(|c| c.is_ascii_digit())
                && !self.text[..start]
                    .trim_end_matches([' ', '\t'])
                    .ends_with(|c: char| is_wordlike(c) || c == ')' || c == ']') =>
            {
                self.leading_dot_number(start)
            }
            '$' | '@' => self.sigil_name(start, c),
            '`' => self.template_start(start),
            '{' | '}' => self.brace(start, c),
            c if is_wordlike(c) => self.word(start),
            c if c.is_whitespace() => self.unusual_whitespace(start, c),
            _ => self.punctuation(start, c),
        }
    }

    fn punctuation(&mut self, start: usize, c: char) {
        if let Some(&(text, kind)) = SyntaxKind::PUNCTUATION
            .iter()
            .find(|(text, _)| self.rest().starts_with(text))
        {
            self.pos += text.len();
            self.push(kind, start);
            return;
        }
        self.bump();
        let range = start..self.pos;
        let error = match c {
            '&' => SyntaxError::new(
                "E0016",
                "`&` on its own isn't an operator in Skate",
                range.clone(),
                "bitwise operator",
            )
            .note("Skate has no bitwise operators; logical \"and\" is `&&`.")
            .fix("use `&&` for logical \"and\"", range, "&&", false),
            '^' | '~' => SyntaxError::new(
                "E0016",
                format!("`{c}` isn't an operator in Skate"),
                range,
                "bitwise operator",
            )
            .note("Skate has no bitwise operators.")
            .help(if c == '^' {
                "for \"one or the other, not both\" on booleans, write `a != b`; for a power, multiply"
            } else {
                "for \"not\" on a boolean, compare with `false`: `value == false`"
            }),
            _ => SyntaxError::new(
                "E0001",
                format!("unexpected character `{}`", printable(c)),
                range,
                "not part of any Skate token",
            )
            .help(if c == '\\' {
                "remove it; in a string, write a backslash as `\\\\`"
            } else {
                "remove it, or put it in a string if it's meant as text"
            }),
        };
        self.error(error);
        self.push(ERROR, start);
    }

    fn word(&mut self, start: usize) {
        let kind = self.name_body(start);
        self.push(kind, start);
    }

    /// Reads a name from `start`, reports what's wrong with it, and
    /// returns the kind of token it is: a name, a keyword, or an error
    /// for digits from another script.
    fn name_body(&mut self, start: usize) -> SyntaxKind {
        let (parts, inside) = self.name_parts();
        // The name as it shows on screen: without the hidden characters
        // between its letters, but with the ones inside an emoji.
        let shown: String = self.text[start..self.pos]
            .char_indices()
            .filter(|&(i, _)| !inside.iter().any(|&(at, _)| at == start + i))
            .map(|(_, c)| c)
            .collect();
        for &(at, c) in &inside {
            self.hidden_in_name(start, at, c, &shown, inside.len() == 1);
        }
        let letters = parts.iter().any(|(_, part)| matches!(part, Part::Letters));
        if parts.iter().any(|(_, part)| !matches!(part, Part::Letters)) {
            if letters {
                self.mixed_name(start, &parts, &shown);
            } else {
                self.emoji_name(start, &parts);
            }
            return IDENT;
        }
        if !self.check_name(start, &shown) {
            // Digits from another script were meant as a number, not a
            // name, so the checker isn't told about an unknown name.
            let number = shown.chars().all(char::is_numeric);
            return if number { ERROR } else { IDENT };
        }
        // Keywords are recognised in the spelling names are compared in.
        SyntaxKind::from_word(&normalized(&shown)).unwrap_or(IDENT)
    }

    /// Reads the parts of a name: runs of letters, digits and `_`, and
    /// emoji, in the order written. Returns them with the hidden
    /// characters found between two runs of letters, which stay inside
    /// the name so it's still one token and costs one diagnostic.
    fn name_parts(&mut self) -> (Vec<Placed>, Vec<(usize, char)>) {
        let seen = |c: char| is_wordlike(c) && hidden(c).is_none();
        let mut parts = Vec::new();
        let mut inside: Vec<(usize, char)> = Vec::new();
        loop {
            let from = self.pos;
            if let Some(part) = self.emoji_part() {
                parts.push((from..self.pos, part));
                continue;
            }
            // `ℹ` is a letter, but `ℹ` with U+FE0F is an emoji.
            while self
                .peek()
                .is_some_and(|c| seen(c) && emoji_at(self.rest()).is_none())
            {
                self.bump();
            }
            if self.pos > from {
                parts.push((from..self.pos, Part::Letters));
                continue;
            }
            let run: usize = self
                .rest()
                .chars()
                .take_while(|&c| hidden(c).is_some())
                .map(char::len_utf8)
                .sum();
            let after = &self.rest()[run..];
            let between_letters = matches!(parts.last(), Some((_, Part::Letters)))
                && after.starts_with(seen)
                && emoji_at(after).is_none();
            if run == 0 || !between_letters {
                break;
            }
            inside.extend(
                self.rest()[..run]
                    .char_indices()
                    .map(|(i, c)| (self.pos + i, c)),
            );
            self.pos += run;
        }
        (parts, inside)
    }

    /// Reads one emoji, or emoji joined by U+200D that Unicode doesn't
    /// list as one, or a piece of an emoji on its own.
    fn emoji_part(&mut self) -> Option<Part> {
        if let Some((length, _)) = emoji_at(self.rest()) {
            self.pos += length;
            let mut joiners = Vec::new();
            while let Some(after) = self.rest().strip_prefix(JOINER)
                && let Some((length, _)) = emoji_at(after)
            {
                joiners.push(self.pos);
                self.pos += JOINER.len_utf8() + length;
            }
            return Some(Part::Emoji { joiners });
        }
        let c = self.peek()?;
        if is_skin_tone(c) || is_flag_letter(c) {
            self.bump();
            return Some(Part::Piece(c));
        }
        None
    }

    /// E0026, for a name that joins letters and emoji.
    fn mixed_name(&mut self, start: usize, parts: &[Placed], shown: &str) {
        let is_letters = |part: &Part| matches!(part, Part::Letters);
        let letters: Vec<&str> = parts
            .iter()
            .filter(|(_, part)| is_letters(part))
            .map(|(range, _)| &self.text[range.clone()])
            .collect();
        let emoji: Vec<&(Range<usize>, Part)> =
            parts.iter().filter(|(_, part)| !is_letters(part)).collect();
        let emoji_text: String = emoji
            .iter()
            .map(|(range, _)| normalized(&self.text[range.clone()]).into_owned())
            .collect();
        let some_emoji = if emoji.len() == 1 {
            "an emoji"
        } else {
            "emoji"
        };
        let label = match parts {
            [(_, first), _] if is_letters(first) => format!("letters, then {some_emoji}"),
            [_, _] => format!("{some_emoji}, then letters"),
            [(_, first), _, (_, last)] if is_letters(first) && is_letters(last) => {
                format!("letters either side of {some_emoji}")
            }
            _ => "letters and emoji, mixed".to_string(),
        };
        let choices: Vec<String> = [normalized(&letters.join("_")).into_owned(), emoji_text]
            .into_iter()
            .filter(|choice| is_name(choice))
            .map(|choice| format!("`{choice}`"))
            .collect();
        let help = match choices.as_slice() {
            [one, other] => format!("choose one: {one} or {other}"),
            [one] => format!("write it with letters only or emoji only, such as {one}"),
            _ => "write it with letters, digits, and `_` only, or with emoji only".to_string(),
        };
        self.error(
            SyntaxError::new(
                "E0026",
                format!("`{shown}` joins letters and {some_emoji} in one name"),
                start..self.pos,
                label,
            )
            .note("A name is made of letters, digits, and `_`, or of emoji only. If they could mix, `price➖discount` would be one name that reads as a subtraction.")
            .help(help),
        );
    }

    /// E0027, for each part of an emoji name that isn't a whole emoji.
    fn emoji_name(&mut self, start: usize, parts: &[Placed]) {
        for (index, (range, part)) in parts.iter().enumerate() {
            let written = &self.text[range.clone()];
            // What's left of the name without this part.
            let without = format!(
                "{}{}",
                &self.text[start..range.start],
                &self.text[range.end..self.pos]
            );
            let error = match part {
                Part::Letters => continue,
                Part::Emoji { joiners } if joiners.is_empty() => continue,
                Part::Emoji { joiners } => {
                    let apart: String = {
                        let mut text = written.to_string();
                        for &at in joiners.iter().rev() {
                            let at = at - range.start;
                            text.replace_range(at..at + JOINER.len_utf8(), "");
                        }
                        text
                    };
                    let leaving = format!(
                        "{}{}{}",
                        &self.text[start..range.start],
                        apart,
                        &self.text[range.end..self.pos]
                    );
                    // Each emoji joined, named apart: a joined emoji
                    // prints as its parts in a terminal anyway.
                    let mut cuts = vec![range.start];
                    for &at in joiners {
                        cuts.extend([at, at + JOINER.len_utf8()]);
                    }
                    cuts.push(range.end);
                    let joined: Vec<String> = cuts
                        .chunks(2)
                        .map(|cut| format!("`{}`", normalized(&self.text[cut[0]..cut[1]])))
                        .collect();
                    let joined = match joined.as_slice() {
                        [first, last] => format!("{first} and {last}"),
                        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
                        [] => String::new(),
                    };
                    let mut error = SyntaxError::new(
                        "E0027",
                        format!(
                            "{joined} joined by U+200D ZERO WIDTH JOINER aren't one of Unicode's recommended emoji"
                        ),
                        range.clone(),
                        "Unicode doesn't list these joined as one emoji",
                    )
                    .note(format!(
                        "Most devices show emoji joined this way side by side, as `{apart}`, so it would look the same as that name."
                    ));
                    error.fixes.push(Fix {
                        message: format!("remove the joiner, leaving `{}`", normalized(&leaving)),
                        edits: joiners
                            .iter()
                            .map(|&at| (at..at + JOINER.len_utf8(), String::new()))
                            .collect(),
                        mechanical: false,
                    });
                    error
                }
                Part::Piece(c) if is_skin_tone(*c) => {
                    let label = format!("U+{:04X}, a skin-tone modifier", *c as u32);
                    let after = index
                        .checked_sub(1)
                        .map(|before| &parts[before])
                        .filter(|(before, part)| {
                            before.end == range.start && matches!(part, Part::Emoji { .. })
                        })
                        .map(|(before, _)| &self.text[before.clone()]);
                    let error = match after {
                        Some(emoji) => SyntaxError::new(
                            "E0027",
                            format!("`{emoji}` doesn't take a skin tone, so `{written}` after it is on its own"),
                            range.clone(),
                            label,
                        )
                        .note("Only emoji of people and hands take a skin tone, as in `👍🏽`. Alone, a skin-tone modifier has no agreed appearance."),
                        None => SyntaxError::new(
                            "E0027",
                            format!("`{written}` isn't an emoji on its own, so it can't be a name"),
                            range.clone(),
                            label,
                        )
                        .note("A skin-tone modifier changes the emoji before it, as in `👍🏽`. Alone it has no agreed appearance."),
                    };
                    if without.is_empty() {
                        error.help("put it after the emoji it colours, such as `👍🏽`, or choose another name")
                    } else {
                        error.fix(
                            format!("remove it, leaving `{}`", normalized(&without)),
                            range.clone(),
                            "",
                            false,
                        )
                    }
                }
                Part::Piece(c) => {
                    let letter = char::from(b'A' + (*c as u32 - 0x1F1E6) as u8);
                    let error = SyntaxError::new(
                        "E0027",
                        format!("`{written}` is half of a flag, not an emoji on its own"),
                        range.clone(),
                        format!("U+{:04X}, the flag letter {letter}", *c as u32),
                    )
                    .note("A flag is written as two flag letters, its region's code: `🇫🇷` is F then R. One on its own, or a pair that isn't a region, has no agreed appearance.");
                    if without.is_empty() {
                        error.help("write the whole flag, such as `🇫🇷`, or choose another name")
                    } else {
                        error.fix(
                            format!("remove it, leaving `{}`", normalized(&without)),
                            range.clone(),
                            "",
                            false,
                        )
                    }
                }
            };
            self.error(error);
        }
    }

    /// The length of the keycap emoji here, if there's one: a digit,
    /// `#` or `*`, then U+FE0F (which may be left out) and U+20E3.
    fn keycap(&self) -> Option<usize> {
        let rest = self.rest();
        let after = rest.strip_prefix(|c: char| c.is_ascii_digit() || c == '#' || c == '*')?;
        let after = after.strip_prefix('\u{FE0F}').unwrap_or(after);
        let after = after.strip_prefix('\u{20E3}')?;
        Some(rest.len() - after.len())
    }

    /// E0027, for a keycap emoji (`1️⃣`), read as a name so the rest of
    /// the line parses as it was meant.
    fn keycap_name(&mut self, start: usize, length: usize) {
        let c = self.peek().expect("a keycap starts here");
        self.pos += length;
        let written = &self.text[start..self.pos];
        let (what, word, reads) = match c {
            '#' => ("`#`", "hash", "`#` as the start of a comment"),
            '*' => ("`*`", "star", "`*` as multiplication"),
            _ => (
                "a digit",
                [
                    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
                ][c as usize - '0' as usize],
                "a digit as the start of a number",
            ),
        };
        let selector = if written.contains('\u{FE0F}') {
            "U+FE0F and U+20E3"
        } else {
            "U+20E3"
        };
        self.error(
            SyntaxError::new(
                "E0027",
                format!(
                    "`{written}` can't be a name: keycap emoji begin with a digit, `#`, or `*`"
                ),
                start..self.pos,
                format!("{what}, then {selector}"),
            )
            .note(format!(
                "Skate reads {reads}, so a name can't use any of the twelve keycap emoji."
            ))
            .help(format!("use a word, such as `{word}`, or another emoji")),
        );
        self.push(IDENT, start);
    }

    /// Reports what stops the text from `start` to here being a name,
    /// apart from hidden characters inside it, which `word` reports.
    /// `shown` is the text without them. Returns whether it's a name.
    fn check_name(&mut self, start: usize, shown: &str) -> bool {
        if shown.is_ascii() {
            return true;
        }
        // Each character a person can see, with its place in the file.
        let seen: Vec<(Range<usize>, char)> = self.text[start..self.pos]
            .char_indices()
            .filter(|&(_, c)| hidden(c).is_none())
            .map(|(i, c)| (start + i..start + i + c.len_utf8(), c))
            .collect();
        let Some((first_range, first)) = seen.first().cloned() else {
            return true;
        };
        if !is_ident_start(first) && compatibility(first).is_none() {
            self.error(bad_start(first, first_range, shown, start..self.pos));
            return false;
        }
        // A compatibility form has an ordinary spelling to put in its
        // place, when that spelling is itself made of name characters.
        let compatible: Vec<(Range<usize>, char, Option<String>)> = seen
            .iter()
            .enumerate()
            .filter_map(|(index, (range, c))| {
                let plain = compatibility(*c)?;
                let fits = plain.chars().enumerate().all(|(j, p)| {
                    if index == 0 && j == 0 {
                        is_name_start(p)
                    } else {
                        is_name_continue(p)
                    }
                });
                Some((range.clone(), *c, fits.then_some(plain)))
            })
            .collect();
        if let Some((_, c, Some(plain))) = compatible.first()
            && compatible.iter().all(|(_, _, plain)| plain.is_some())
        {
            let fixed: String = seen
                .iter()
                .map(|(range, c)| {
                    compatible
                        .iter()
                        .find(|(at, _, _)| at == range)
                        .and_then(|(_, _, plain)| plain.clone())
                        .unwrap_or_else(|| c.to_string())
                })
                .collect();
            let fixed = normalized(&fixed).into_owned();
            let kind = compatibility_kind(*c);
            let (written, plain): (String, String) = if compatible.len() == 1 {
                (c.to_string(), plain.clone())
            } else {
                compatible
                    .iter()
                    .map(|(_, c, plain)| (c.to_string(), plain.clone().unwrap_or_default()))
                    .unzip()
            };
            let mut error = SyntaxError::new(
                "E0019",
                format!("the name `{shown}` is written with {kind}"),
                start..self.pos,
                format!("`{written}` is {} of `{plain}`", compatibility_form(kind)),
            )
            .note(format!(
                "These are different characters from the ordinary ones, so `{shown}` and `{fixed}` would be two names that read the same. An input method left in full-width mode, or text copied from a document, usually causes this."
            ));
            error.fixes.push(Fix {
                message: format!("write it with ordinary letters: `{fixed}`"),
                edits: compatible
                    .iter()
                    .map(|(range, _, plain)| (range.clone(), plain.clone().unwrap_or_default()))
                    .collect(),
                mechanical: true,
            });
            self.error(error);
            return false;
        }
        let odd = seen
            .iter()
            .enumerate()
            .find(|(index, (_, c))| {
                if *index == 0 {
                    !is_name_start(*c)
                } else {
                    !is_name_continue(*c)
                }
            })
            .map(|(_, found)| found);
        if let Some((range, c)) = odd {
            self.error(
                SyntaxError::new(
                    "E0011",
                    format!(
                        "the name `{shown}` holds `{c}` (U+{:04X}), which can't be part of a name",
                        *c as u32
                    ),
                    range.clone(),
                    "not a letter, mark, digit, or `_`",
                )
                .note(NAME_RULE)
                .help("remove it, or write the name with letters, digits, and `_`"),
            );
            return false;
        }
        true
    }

    /// A hidden character at `at`, between two parts of the name that
    /// starts at `start` and shows as `shown`.
    fn hidden_in_name(&mut self, start: usize, at: usize, c: char, shown: &str, only: bool) {
        let range = at..at + c.len_utf8();
        let before: String = self.text[start..at]
            .chars()
            .filter(|&c| hidden(c).is_none())
            .collect();
        let after = &shown[before.len()..];
        let label = format!("between `{before}` and `{after}`");
        let remove = if only {
            format!("remove it, leaving `{shown}`")
        } else {
            "remove it".to_string()
        };
        let error = match hidden(c).expect("only hidden characters are kept inside a name") {
            Hidden::Invisible => SyntaxError::new(
                "E0018",
                format!(
                    "the name `{shown}` has an invisible character inside it ({})",
                    describe(c)
                ),
                range.clone(),
                label,
            )
            .note(NAME_NOTE),
            kind => hidden_error(kind, c, None, range.clone(), label),
        };
        self.error(error.fix(remove, range, "", true));
    }

    /// A hidden character in code, outside any name. It's read as
    /// whitespace, so the code around it parses as it shows.
    fn hidden_in_code(&mut self, start: usize, c: char) {
        self.bump();
        let range = start..self.pos;
        let error = match hidden(c).expect("only called for a hidden character") {
            Hidden::Invisible => SyntaxError::new(
                "E0018",
                format!("there's an invisible character here ({})", describe(c)),
                range.clone(),
                format!("U+{:04X}: invisible", c as u32),
            )
            .note(CODE_NOTE),
            kind => {
                let label = hidden_label(kind, c);
                hidden_error(kind, c, None, range.clone(), label)
            }
        };
        // A form feed or a next line separates what's either side of
        // it, and a space keeps them apart.
        let (message, replacement) = if c.is_whitespace() {
            ("replace it with a space", " ")
        } else {
            ("remove it", "")
        };
        self.error(error.fix(message, range, replacement, true));
        self.push(WHITESPACE, start);
    }

    /// Direction controls and control characters in a string, template
    /// text or a comment: anything else there is text.
    fn hidden_in_text(&mut self, kind: SyntaxKind, start: usize) {
        let text = &self.text[start..self.pos];
        let found: Vec<(usize, char, Hidden)> = text
            .char_indices()
            .filter_map(|(i, c)| match hidden(c) {
                Some(hidden @ (Hidden::Direction | Hidden::Control)) => {
                    Some((start + i, c, hidden))
                }
                _ => None,
            })
            .collect();
        let place = match kind {
            STRING => "string",
            TEMPLATE_TEXT => "template",
            _ if text.starts_with("///") || text.starts_with("//!") => "doc comment",
            _ => "comment",
        };
        for (at, c, hidden) in found {
            let range = at..at + c.len_utf8();
            let label = hidden_label(hidden, c);
            let error = hidden_error(hidden, c, Some(place), range.clone(), label);
            let error = match kind {
                STRING => {
                    // The whole string with the escape in place, when
                    // it's short enough to read in a message.
                    let escaped = format!(
                        "{}{}{}",
                        visible(&self.text[start..at]),
                        escape(c),
                        visible(&self.text[range.end..self.pos])
                    );
                    let shown = if escaped.chars().count() <= 40 {
                        escaped
                    } else {
                        escape(c)
                    };
                    error.fix("remove it", range.clone(), "", false).fix(
                        format!("or, if the text needs it, write it as an escape: `{shown}`"),
                        range,
                        escape(c),
                        false,
                    )
                }
                // A template has no `\u{…}` escape, but an interpolation
                // can hold a string that has one.
                TEMPLATE_TEXT => {
                    let interpolation = format!("{{'{}'}}", escape(c));
                    error.fix("remove it", range.clone(), "", false).fix(
                        format!(
                            "or, if the text needs it, write it in an interpolation as a string: `{interpolation}`"
                        ),
                        range,
                        interpolation,
                        false,
                    )
                }
                _ => error.fix("remove it", range, "", true),
            };
            self.error(error);
        }
    }

    fn sigil_name(&mut self, start: usize, sigil: char) {
        self.bump();
        if self.peek().is_some_and(is_ident_start) || emoji_at(self.rest()).is_some() {
            let name_start = self.pos;
            self.name_body(name_start);
            self.push(if sigil == '$' { TYPE_VAR } else { HOOK_NAME }, start);
            return;
        }
        let (what, example) = if sigil == '$' {
            ("a type variable name", "`$Item`")
        } else {
            ("a hook name", "`@add`")
        };
        // A space before the name: report it once, and read the rest as
        // the name it was meant to be, so nothing after it fails too.
        let spaces = self.rest().chars().take_while(|&c| c == ' ').count();
        if spaces > 0
            && self.rest()[spaces..]
                .chars()
                .next()
                .is_some_and(is_ident_start)
        {
            let sigil_end = self.pos;
            self.pos += spaces;
            self.eat_while(is_wordlike);
            self.error(
                SyntaxError::new(
                    "E0015",
                    format!("`{sigil}` must be followed directly by {what}"),
                    start..self.pos,
                    "remove the space",
                )
                .note(format!(
                    "For example {example}, with no space after `{sigil}`."
                ))
                .fix("remove the space", sigil_end..sigil_end + spaces, "", true),
            );
            self.push(if sigil == '$' { TYPE_VAR } else { HOOK_NAME }, start);
            return;
        }
        self.error(
            SyntaxError::new(
                "E0015",
                format!("`{sigil}` must be followed directly by {what}"),
                start..self.pos,
                "expected a name right after this",
            )
            .note(format!(
                "For example {example}, with no space after `{sigil}`."
            )),
        );
        self.push(ERROR, start);
    }

    fn unusual_whitespace(&mut self, start: usize, c: char) {
        self.bump();
        self.error(
            SyntaxError::new(
                "E0014",
                format!("unusual whitespace character U+{:04X}", c as u32),
                start..self.pos,
                "looks like a space, but isn't one",
            )
            .note("Skate source only uses spaces, tabs, and line breaks as whitespace. This character often comes from copying text out of a web page or document.")
            .fix("replace it with a normal space", start..self.pos, " ", true),
        );
        self.push(WHITESPACE, start);
    }

    fn block_comment(&mut self, start: usize) {
        let close = self.rest()[2..].find("*/").map(|i| self.pos + 2 + i);
        let end = close.map_or(self.text.len(), |close| close + 2);
        self.pos = end;
        let inner = &self.text[start + 2..close.unwrap_or(end)];

        let line_start = self.text[..start].rfind('\n').map_or(0, |i| i + 1);
        let before = &self.text[line_start..start];
        let after = &self.text[end..];
        let after = &after[..after.find('\n').unwrap_or(after.len())];
        // Alone on its lines, the comment can become line comments without
        // pulling code into a comment or out of one.
        let alone = close.is_some() && before.trim().is_empty() && after.trim().is_empty();
        let indent = if before.trim().is_empty() { before } else { "" };
        let newline = if inner.contains("\r\n") { "\r\n" } else { "\n" };

        let lines: Vec<&str> = inner.lines().collect();
        let last = lines.len().saturating_sub(1);
        let mut comments: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                // The `*` of `/**` and the ` * ` down the left edge are
                // decoration, not text.
                let line = line.trim();
                let line = if i == 0 {
                    line.trim_start_matches('*')
                } else {
                    line.strip_prefix('*').unwrap_or(line)
                };
                let line = if i == last {
                    line.trim_end_matches('*')
                } else {
                    line
                };
                format!("// {}", line.trim()).trim_end().to_string()
            })
            .collect();
        if comments.is_empty() {
            comments.push("//".to_string());
        }
        // The lines holding only `/*` or `*/` add nothing.
        if comments.len() > 1 && comments[0] == "//" {
            comments.remove(0);
        }
        if comments.len() > 1 && comments.last().is_some_and(|line| line == "//") {
            comments.pop();
        }
        let replacement = comments.join(&format!("{newline}{indent}"));
        self.error(
            SyntaxError::new(
                "E0012",
                "Skate only has `//` line comments",
                start..end,
                "block comment",
            )
            .fix("turn it into line comments", start..end, replacement, alone),
        );
        self.push(COMMENT, start);
    }

    fn hash_comment(&mut self, start: usize) {
        self.eat_while(|c| c != '\n');
        // A `#!` line as the file's first two bytes is a comment, read
        // by the operating system to run the file as a script (a
        // "hashbang"): `#!/usr/bin/env skate-run`. The checker requires
        // such a file to export a `main` to run (E0024).
        if start == 0 && self.text.starts_with("#!") {
            self.push(COMMENT, start);
            return;
        }
        self.error(
            SyntaxError::new(
                "E0013",
                "Skate comments start with `//`, not `#`",
                start..self.pos,
                "`#` comment",
            )
            .fix("use `//`", start..start + 1, "//", true),
        );
        self.push(COMMENT, start);
    }

    /// A plain string: single-line, escapes checked but kept raw.
    fn string(&mut self, start: usize, quote: char) {
        let triple = quote.to_string().repeat(3);
        if self.rest().starts_with(&triple) {
            self.triple_quoted(start, &triple);
            return;
        }
        self.bump();
        loop {
            match self.peek() {
                None | Some('\n') | Some('\r') => {
                    let error = SyntaxError::new(
                        "E0002",
                        "this string is never closed",
                        start..self.pos,
                        format!("no closing `{quote}` before the end of the line"),
                    );
                    let error = match self.early_apostrophe(start, quote) {
                        Some(apostrophe) => error
                            .secondary(apostrophe..apostrophe + 1, "this apostrophe ends the string before it")
                            .note("An apostrophe inside `'…'` is written `\\'`, or use double quotes: `\"it's fine\"`.")
                            .fix("escape the apostrophe", apostrophe..apostrophe, "\\", false),
                        None => error
                            .note("Plain strings can't span lines. For text over several lines, use a template literal: `...`.")
                            .fix(
                                format!("close the string with `{quote}`"),
                                self.pos..self.pos,
                                quote.to_string(),
                                false,
                            ),
                    };
                    self.error(error);
                    break;
                }
                Some(c) if c == quote => {
                    self.bump();
                    break;
                }
                Some('\\') => self.escape(),
                Some(_) => {
                    self.bump();
                }
            }
        }
        self.push(STRING, start);
    }

    /// `"""…"""` or `'''…'''`, from Python: one string token up to the
    /// closing triple, which may be on a later line. Without one, only
    /// the rest of the line.
    fn triple_quoted(&mut self, start: usize, triple: &str) {
        self.pos += triple.len();
        let opener = start..self.pos;
        let close = self.rest().find(triple).map(|i| self.pos + i);
        let mut error = SyntaxError::new(
            "E0025",
            "Skate has no triple-quoted strings; use a template literal",
            opener.clone(),
            "triple quote",
        )
        .note("Text over several lines is a template literal: `` `…` ``. For documentation, use `//` comments.");
        match close {
            Some(close) => {
                self.pos = close + triple.len();
                error.fixes.push(Fix {
                    message: "use a template literal".to_string(),
                    edits: vec![
                        (opener, "`".to_string()),
                        (close..self.pos, "`".to_string()),
                    ],
                    mechanical: false,
                });
            }
            None => self.eat_while(|c| !matches!(c, '\n' | '\r')),
        }
        self.error(error);
        self.push(STRING, start);
    }

    /// `“hello”` pasted from a word processor or chat app. Up to the
    /// matching curly quote on the same line is one string, so the text
    /// inside doesn't produce errors of its own.
    fn curly_string(&mut self, start: usize, open: char) {
        self.bump();
        let double = matches!(open, '“' | '”' | '«' | '»');
        let (straight, closers): (char, &[char]) = if double {
            ('"', &['“', '”', '«', '»'])
        } else {
            ('\'', &['‘', '’'])
        };
        let line_end = self
            .rest()
            .find(['\n', '\r'])
            .map_or(self.text.len(), |i| self.pos + i);
        // A `’` directly before a letter is an apostrophe (`‘it’s’`).
        let close = self.text[self.pos..line_end]
            .char_indices()
            .map(|(i, c)| (self.pos + i, c))
            .find(|&(at, c)| {
                closers.contains(&c)
                    && (double || !self.text[at + c.len_utf8()..].starts_with(is_wordlike))
            });
        let mut error = SyntaxError::new(
            "E0023",
            format!("curly quote `{open}` isn't a string delimiter"),
            start..self.pos,
            format!("use `{straight}`"),
        )
        .note("Curly quotes usually come from a word processor or chat app. Skate strings use straight quotes: `'…'` or `\"…\"`.");
        let Some((close, close_char)) = close else {
            error = error.fix(
                format!("replace it with `{straight}`"),
                start..self.pos,
                straight.to_string(),
                false,
            );
            self.error(error);
            self.push(ERROR, start);
            return;
        };
        let inner = &self.text[self.pos..close];
        // With no quote or backslash inside, straight quotes keep the
        // text exactly as written.
        let mechanical = !inner.contains([straight, '\\']);
        let open_range = start..self.pos;
        self.pos = close + close_char.len_utf8();
        error.fixes.push(Fix {
            message: format!("use straight quotes: `{straight}…{straight}`"),
            edits: vec![
                (open_range, straight.to_string()),
                (close..self.pos, straight.to_string()),
            ],
            mechanical,
        });
        self.error(error);
        self.push(STRING, start);
    }

    /// For an unclosed `'…` string starting at `start`, the apostrophe that
    /// probably split an earlier string on the same line in two: in
    /// `'it's fine'`, the string `'it'` ends right before a letter and the
    /// last `'` is left without a partner.
    fn early_apostrophe(&self, start: usize, quote: char) -> Option<usize> {
        if quote != '\'' {
            return None;
        }
        let line_start = self.text[..start].rfind('\n').map_or(0, |i| i + 1);
        let first = self.starts.iter().position(|&s| s >= line_start)?;
        (first..self.kinds.len()).find_map(|index| {
            let end = self.starts.get(index + 1).copied().unwrap_or(start);
            let text = &self.text[self.starts[index]..end];
            let closed = text.len() > 1 && text.starts_with('\'') && text.ends_with('\'');
            let before_word = self.text[end..].starts_with(is_wordlike);
            (self.kinds[index] == STRING && closed && before_word).then_some(end - 1)
        })
    }

    fn escape(&mut self) {
        let start = self.pos;
        self.bump(); // the backslash
        match self.peek() {
            Some('\\' | '\'' | '"' | 'n' | 't' | 'r') => {
                self.bump();
            }
            Some('u') => self.unicode_escape(start),
            None | Some('\n' | '\r') => {} // reported as an unclosed string
            Some(c) => {
                self.bump();
                let mut error = SyntaxError::new(
                    "E0003",
                    format!("unknown escape sequence `\\{}`", printable(c)),
                    start..self.pos,
                    "not a valid escape",
                )
                .note("Strings support `\\\\`, `\\'`, `\\\"`, `\\n`, `\\t`, `\\r`, and `\\u{…}`.");
                // `\$` and `\{` are habits from PHP and template strings:
                // punctuation never needs escaping in a plain string.
                if c == ' ' || c.is_ascii_punctuation() {
                    error = error.fix(
                        format!("remove the backslash; `{c}` needs no escape in a plain string"),
                        start..start + 1,
                        "",
                        false,
                    );
                }
                error = error.fix(
                    "to write a backslash, double it",
                    start..start + 1,
                    "\\\\",
                    false,
                );
                self.error(error);
            }
        }
    }

    fn unicode_escape(&mut self, start: usize) {
        self.bump(); // u
        let braced = self.peek() == Some('{');
        let valid = if braced {
            self.bump();
            let digits_start = self.pos;
            self.eat_while(|c| c.is_ascii_hexdigit());
            let digits = &self.text[digits_start..self.pos];
            let closed = self.peek() == Some('}');
            if closed {
                self.bump();
            }
            closed
                && (1..=6).contains(&digits.len())
                && u32::from_str_radix(digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .is_some()
        } else {
            false
        };
        if !valid {
            let mut error = SyntaxError::new(
                "E0004",
                "invalid Unicode escape",
                start..self.pos,
                "expected `\\u{…}` with 1 to 6 hex digits",
            )
            .note("Write a Unicode character by its code point in hex, e.g. `\\u{e9}` for é or `\\u{1F600}` for 😀. Surrogates (D800–DFFF) aren't characters.");
            // No `{`: most likely a Windows path such as `'C:\users'`.
            if !braced {
                error = error
                    .note("If you meant a backslash followed by `u`, as in a Windows path, write `\\\\u`. Check the string's other backslashes too: `\\n` and `\\t` are escapes, so the `\\n` in `'C:\\new'` is a line break.")
                    .fix(
                        "to write a backslash, double it",
                        start..start + 1,
                        "\\\\",
                        false,
                    );
            }
            self.error(error);
        }
    }

    /// `.5`: a number with no digit before the point.
    fn leading_dot_number(&mut self, start: usize) {
        self.bump(); // .
        self.eat_while(|c| c.is_ascii_digit() || c == '_');
        let text = &self.text[start..self.pos];
        // `0..3`: the `.3` follows a `.`, so this is a range, which
        // Skate doesn't have, and a `0` before `.3` would make `0.0.3`.
        if let Some(before) = self.text[..start].strip_suffix('.') {
            let from = before.trim_end_matches(is_wordlike);
            let low = &before[from.len()..];
            let range = &self.text[from.len()..self.pos];
            let high = &text[1..];
            let low = if low.is_empty() { "0" } else { low };
            self.error(
                SyntaxError::new(
                    "E0010",
                    format!("Skate has no ranges yet, so `{range}` isn't a run of numbers"),
                    from.len()..self.pos,
                    "a range",
                )
                .note(RANGE_NOTE)
                .help(range_help(low, high)),
            );
            self.push(FRACTION_NUMBER, start);
            return;
        }
        self.error(
            SyntaxError::new(
                "E0010",
                "a number needs a digit before the decimal point",
                start..self.pos,
                "missing digit",
            )
            .fix(format!("write `0{text}`"), start..start, "0", true),
        );
        self.push(FRACTION_NUMBER, start);
    }

    fn number(&mut self, start: usize) {
        let base = match (self.peek(), self.peek_at(1)) {
            (Some('0'), Some(prefix @ ('x' | 'o' | 'b' | 'X' | 'O' | 'B'))) => {
                self.bump();
                self.bump();
                if prefix.is_ascii_uppercase() {
                    let lower = prefix.to_ascii_lowercase();
                    self.error(
                        SyntaxError::new(
                            "E0008",
                            format!("number prefixes are lowercase: `0{lower}`, not `0{prefix}`"),
                            start..self.pos,
                            "uppercase prefix",
                        )
                        .fix(
                            format!("write `0{lower}`"),
                            start + 1..start + 2,
                            lower.to_string(),
                            true,
                        ),
                    );
                }
                Some(match prefix.to_ascii_lowercase() {
                    'x' => 16,
                    'o' => 8,
                    _ => 2,
                })
            }
            _ => None,
        };

        let digits_start = self.pos;
        self.eat_while(is_wordlike);
        let mut kind = INT_NUMBER;
        // A fractional part needs a digit right after the point; otherwise
        // the `.` is member access (`1.toString()`).
        if base.is_none()
            && self.peek() == Some('.')
            && self.peek_at(1).is_some_and(|c| c.is_ascii_digit())
        {
            self.bump();
            self.eat_while(is_wordlike);
            kind = FRACTION_NUMBER;
        }
        let end = self.pos;

        if base.is_none()
            && kind == INT_NUMBER
            && self.peek() == Some('.')
            && !self
                .peek_at(1)
                .is_some_and(|c| is_ident_start(c) || c == '.')
        {
            // `1.` followed by nothing usable: a number missing its fraction.
            self.bump();
            let text = &self.text[start..self.pos];
            self.error(
                SyntaxError::new(
                    "E0010",
                    "a number needs a digit after the decimal point",
                    start..self.pos,
                    "missing digit",
                )
                .fix(format!("write `{text}0`"), self.pos..self.pos, "0", true),
            );
            self.push(FRACTION_NUMBER, start);
            return;
        }

        self.check_number(start, digits_start, end, base, kind);
        self.push(kind, start);
    }

    /// Reports the first problem with a number's digits, if any.
    fn check_number(
        &mut self,
        start: usize,
        digits_start: usize,
        end: usize,
        base: Option<u32>,
        kind: SyntaxKind,
    ) {
        let text = &self.text[start..end];
        let digits = &self.text[digits_start..end];
        let radix = base.unwrap_or(10);
        let is_digit = |c: char| c.is_digit(radix);

        // Letters after the digits: suffixes, exponents, stray names.
        if let Some(offset) = digits.find(|c: char| !(is_digit(c) || c == '_' || c == '.')) {
            let at = digits_start + offset;
            let rest = &self.text[at..end];
            let first = rest.chars().next().unwrap_or(' ');
            let in_base = base.is_some() && first.is_ascii_alphanumeric();
            let mut error = if in_base {
                let name = match radix {
                    16 => "hexadecimal",
                    8 => "octal",
                    _ => "binary",
                };
                SyntaxError::new(
                    "E0007",
                    format!("`{first}` isn't a valid {name} digit"),
                    at..at + first.len_utf8(),
                    format!("invalid digit in `{text}`"),
                )
                .note(match radix {
                    16 => "A number starting with `0x` is hexadecimal, so it uses the digits `0` to `9` and the letters `a` to `f`.",
                    8 => "A number starting with `0o` is octal, so it uses only the digits `0` to `7`.",
                    _ => "A number starting with `0b` is binary, so it uses only the digits `0` and `1`.",
                })
            } else {
                SyntaxError::new(
                    "E0009",
                    format!("a number can't be followed directly by letters (`{text}`)"),
                    at..end,
                    "unexpected letters",
                )
            };
            if !in_base && matches!(first, 'e' | 'E') {
                error = error.note("Skate doesn't have exponent notation (`1e3`) yet; write the number out in full, e.g. `1_000`.");
            } else if !in_base {
                error = error.note("Type suffixes like `10u8` don't exist; give the type with an annotation instead (`constant small: u8 = 10;`). If you meant two things, separate them.");
            }
            self.error(error);
            return;
        }

        if base.is_some() && digits.chars().all(|c| c == '_') {
            self.error(
                SyntaxError::new(
                    "E0007",
                    format!("`{text}` has no digits after its prefix"),
                    start..end,
                    "expected digits",
                )
                .note(
                    "Write the digits straight after the prefix, as in `0xff`, `0o17`, or `0b101`.",
                ),
            );
            return;
        }

        // `_` only between two digits.
        let bytes = text.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            if b != b'_' || i < digits_start - start {
                continue;
            }
            let digit_at = |j: usize| bytes.get(j).is_some_and(|&b| (b as char).is_digit(radix));
            if !(i > 0 && digit_at(i - 1) && digit_at(i + 1)) {
                let at = start + i;
                let cleaned: String = {
                    // Keep only underscores that sit between digits.
                    let chars: Vec<char> = text.chars().collect();
                    chars
                        .iter()
                        .enumerate()
                        .filter(|&(j, &c)| {
                            c != '_'
                                || j < digits_start - start
                                || (j > 0
                                    && chars[j - 1].is_digit(radix)
                                    && chars.get(j + 1).is_some_and(|c| c.is_digit(radix)))
                        })
                        .map(|(_, c)| *c)
                        .collect()
                };
                self.error(
                    SyntaxError::new(
                        "E0006",
                        "`_` in a number must sit between two digits",
                        at..at + 1,
                        "misplaced `_`",
                    )
                    .note("Digit separators can't be leading, trailing, doubled, or next to the decimal point: `1_000_000`, `1_000.50`.")
                    .fix(format!("write `{cleaned}`"), start..end, cleaned, true),
                );
                return;
            }
        }

        // A leading zero: `0755` would be octal in C and PHP, so spell it out.
        if base.is_none() && kind == INT_NUMBER && text.len() > 1 && text.starts_with('0') {
            let plain = text.trim_start_matches(['0', '_']);
            let plain = if plain.is_empty() { "0" } else { plain };
            let mut error = SyntaxError::new(
                "E0005",
                format!("numbers can't start with `0` (`{text}`)"),
                start..end,
                "leading zero",
            )
            .note("In C and PHP a leading zero means octal, so `0755` is 493 there. Skate makes the base explicit.");
            if plain == "0" {
                // Zero is zero in every base: nothing to choose between.
                error = error.fix("write `0`", start..end, "0", true);
            } else {
                if plain.chars().all(|c| c.is_digit(8) || c == '_') {
                    error = error.fix(
                        format!("if you meant octal, write `0o{plain}`"),
                        start..end,
                        format!("0o{plain}"),
                        false,
                    );
                }
                error = error.fix(
                    format!("if you meant decimal, write `{plain}`"),
                    start..end,
                    plain.to_string(),
                    false,
                );
            }
            self.error(error);
        } else if base.is_none() && kind == FRACTION_NUMBER && text.starts_with("0") {
            let int_part = text.split('.').next().unwrap_or("");
            if int_part.len() > 1 {
                let trimmed = int_part.trim_start_matches(['0', '_']);
                let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
                let fixed = format!("{trimmed}{}", &text[int_part.len()..]);
                self.error(
                    SyntaxError::new(
                        "E0005",
                        format!("numbers can't start with extra zeros (`{text}`)"),
                        start..end,
                        "leading zero",
                    )
                    .fix(format!("write `{fixed}`"), start..end, fixed, true),
                );
            }
        }
    }

    fn in_template(&self) -> bool {
        matches!(self.modes.last(), Some(Mode::Template { .. }))
    }

    /// The backtick that opens a template. A label (`sql` in
    /// `` sql`…` ``) is a separate name token.
    fn template_start(&mut self, start: usize) {
        self.bump(); // `
        self.push(TEMPLATE_START, start);
        self.modes.push(Mode::Template { start });
    }

    /// `{` and `}` in code: inside an interpolation, the `}` that balances
    /// the interpolation's `{` closes it.
    fn brace(&mut self, start: usize, c: char) {
        self.bump();
        let Some(Mode::Code {
            interpolation,
            depth,
        }) = self.modes.last_mut()
        else {
            unreachable!("braces are lexed in code mode");
        };
        match c {
            '{' => {
                *depth += 1;
                self.push(L_CURLY, start);
            }
            _ if *depth > 0 => {
                *depth -= 1;
                self.push(R_CURLY, start);
            }
            _ if interpolation.is_some() => {
                self.modes.pop();
                self.push(INTERPOLATION_END, start);
            }
            _ => self.push(R_CURLY, start),
        }
    }

    /// One token inside template text: text, an interpolation start, a
    /// placeholder, or the closing backtick.
    fn template_token(&mut self) {
        let start = self.pos;
        match self.peek().expect("not at end") {
            '`' => {
                self.bump();
                self.modes.pop();
                self.push(TEMPLATE_END, start);
            }
            '{' if self.peek_at(1) == Some('$') => self.placeholder(start),
            '{' => {
                self.bump();
                self.push(INTERPOLATION_START, start);
                self.modes.push(Mode::Code {
                    interpolation: Some(start),
                    depth: 0,
                });
            }
            _ => {
                while let Some(c) = self.peek() {
                    match c {
                        '`' | '{' => break,
                        // The escapes `\``, `\{` and `\\` keep the next
                        // character as text; any other backslash is itself.
                        '\\' if matches!(self.peek_at(1), Some('`' | '{' | '\\')) => {
                            self.bump();
                            self.bump();
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
                self.push(TEMPLATE_TEXT, start);
            }
        }
    }

    /// `{$name}` is one token. Anything else starting with `{$` is lexed as
    /// an interpolation, with an error explaining the placeholder form.
    fn placeholder(&mut self, start: usize) {
        let name_start = start + 2;
        let name = &self.text[name_start..];
        if name.starts_with(is_ident_start) || emoji_at(name).is_some() {
            let errors = self.errors.len();
            self.pos = name_start;
            self.name_body(name_start);
            if self.rest().starts_with('}') {
                self.pos += 1;
                self.push(PLACEHOLDER, start);
                return;
            }
            // Not a placeholder after all: said once, below.
            self.errors.truncate(errors);
            self.pos = start;
        }
        let end = self
            .rest()
            .find(['}', '`', '\n'])
            .map_or(self.text.len(), |i| {
                self.pos + i + usize::from(self.rest()[i..].starts_with('}'))
            });
        self.error(
            SyntaxError::new(
                "E0022",
                "this placeholder isn't written correctly",
                start..end,
                "expected `{$name}`",
            )
            .note("A placeholder is `{`, `$`, a name, and `}`, with no spaces: `{$dueDate}`. Its value is supplied later. For a value from the code, use an interpolation without `$`: `{dueDate}`."),
        );
        // Carry on as an interpolation, so the rest of the template still
        // lexes. The `$` becomes an error token without a second
        // diagnostic.
        self.bump();
        self.push(INTERPOLATION_START, start);
        self.modes.push(Mode::Code {
            interpolation: Some(start),
            depth: 0,
        });
        let dollar = self.pos;
        self.bump();
        self.push(ERROR, dollar);
    }

    /// At the end of the file, reports the innermost template or
    /// interpolation that was never closed (one error, however deep the
    /// nesting).
    fn report_unclosed(&mut self) {
        let unclosed: Vec<(usize, bool)> = self
            .modes
            .iter()
            .filter_map(|mode| match *mode {
                Mode::Template { start } => Some((start, true)),
                Mode::Code {
                    interpolation: Some(start),
                    ..
                } => Some((start, false)),
                Mode::Code {
                    interpolation: None,
                    ..
                } => None,
            })
            .collect();
        let Some(&innermost) = unclosed.last() else {
            return;
        };
        // A template opened directly inside an unclosed interpolation
        // usually means the interpolation's `}` is missing and the backtick
        // meant to close the outer template opened a new one instead: blame
        // the interpolation.
        let stray_backtick = match unclosed.as_slice() {
            [.., (_, false), (backtick, true)] => Some(*backtick),
            _ => None,
        };
        let innermost = match (stray_backtick, unclosed.len()) {
            (Some(_), n) if n >= 2 => unclosed[n - 2],
            _ => innermost,
        };
        let error = match innermost {
            (start, true) => {
                let opener_end = self.text[start..].find('`').map_or(start + 1, |i| start + i + 1);
                SyntaxError::new(
                    "E0020",
                    "this template literal is never closed",
                    start..opener_end,
                    "opened here",
                )
                .note("Everything after it up to the end of the file was read as template text. Add the closing backtick where the template should end.")
            }
            (start, false) => SyntaxError::new(
                "E0021",
                "this interpolation in a template literal is never closed",
                start..start + 1,
                "opened here",
            )
            .note("An interpolation `{…}` holds code and ends at the matching `}`. To write a literal `{` in a template, use `\\{`."),
        };
        let error = match stray_backtick {
            Some(backtick) => error.secondary(
                backtick..backtick + 1,
                "this backtick is inside the interpolation, so it starts a new template instead of closing the outer one",
            ),
            None => error,
        };
        self.error(error);
    }
}
