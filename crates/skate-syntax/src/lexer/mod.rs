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

use std::ops::Range;

use crate::SyntaxKind::{self, *};
use crate::error::SyntaxError;

#[cfg(test)]
mod tests;

/// The tokens of one source file.
#[derive(Debug)]
pub struct LexedStr<'a> {
    text: &'a str,
    kinds: Vec<SyntaxKind>,
    /// Start offset of each token, plus one final entry: the text length.
    starts: Vec<usize>,
    errors: Vec<SyntaxError>,
}

impl<'a> LexedStr<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut lexer = Lexer {
            text,
            pos: 0,
            kinds: Vec::new(),
            starts: Vec::new(),
            errors: Vec::new(),
        };
        while lexer.pos < text.len() {
            lexer.token();
        }
        lexer.starts.push(text.len());
        LexedStr {
            text,
            kinds: lexer.kinds,
            starts: lexer.starts,
            errors: lexer.errors,
        }
    }

    pub fn len(&self) -> usize {
        self.kinds.len()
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
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Characters that look like part of a name, including non-ASCII letters
/// (which are an error, but should stay inside one token).
fn is_wordlike(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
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
            '/' if self.rest().starts_with("//") => {
                self.eat_while(|c| c != '\n');
                self.push(COMMENT, start);
            }
            '/' if self.rest().starts_with("/*") => self.block_comment(start),
            '#' => self.hash_comment(start),
            '\'' | '"' => self.string(start, c),
            '0'..='9' => self.number(start),
            '.' if self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) => {
                self.leading_dot_number(start)
            }
            '$' | '@' => self.sigil_name(start, c),
            '`' => self.template_placeholder(start),
            c if is_ident_start(c) || c.is_alphabetic() => self.word(start),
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
                "",
            )
            .note("Skate has no bitwise operators; logical \"and\" is `&&`.")
            .fix("use `&&` for logical \"and\"", range, "&&", false),
            '^' | '~' => SyntaxError::new(
                "E0016",
                format!("`{c}` isn't an operator in Skate"),
                range,
                "",
            )
            .note("Skate has no bitwise operators."),
            _ => SyntaxError::new(
                "E0001",
                format!("unexpected character `{}`", c.escape_debug()),
                range,
                "not part of any Skate token",
            ),
        };
        self.error(error);
        self.push(ERROR, start);
    }

    fn word(&mut self, start: usize) {
        self.eat_while(is_wordlike);
        let text = &self.text[start..self.pos];
        if !text.chars().all(is_ident_continue) {
            let error = SyntaxError::new(
                "E0011",
                format!("the name `{text}` contains characters other than ASCII letters, digits and `_`"),
                start..self.pos,
                "non-ASCII name",
            )
            .note("For now, Skate names use only ASCII letters (a–z, A–Z), digits and `_`; rename it using only those.");
            self.error(error);
            self.push(IDENT, start);
            return;
        }
        let kind = SyntaxKind::from_word(text).unwrap_or(IDENT);
        self.push(kind, start);
    }

    fn sigil_name(&mut self, start: usize, sigil: char) {
        self.bump();
        if self.peek().is_some_and(is_ident_start) {
            self.eat_while(is_ident_continue);
            self.push(if sigil == '$' { TYPE_VAR } else { HOOK_NAME }, start);
            return;
        }
        let (what, example) = if sigil == '$' {
            ("a type variable name", "`$Item`")
        } else {
            ("a hook name", "`@add`")
        };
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
            .note("Skate source only uses spaces, tabs and line breaks as whitespace. This character often comes from copying text out of a web page or document.")
            .fix("replace it with a normal space", start..self.pos, " ", true),
        );
        self.push(WHITESPACE, start);
    }

    fn block_comment(&mut self, start: usize) {
        let end = self.rest()[2..]
            .find("*/")
            .map_or(self.text.len(), |i| self.pos + 2 + i + 2);
        let body = &self.text[start..end];
        self.pos = end;
        let replacement = body
            .trim_start_matches("/*")
            .trim_end_matches("*/")
            .lines()
            .map(|line| format!("// {}", line.trim()).trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        self.error(
            SyntaxError::new(
                "E0012",
                "Skate only has `//` line comments",
                start..end,
                "block comment",
            )
            .fix("turn it into line comments", start..end, replacement, false),
        );
        self.push(COMMENT, start);
    }

    fn hash_comment(&mut self, start: usize) {
        self.eat_while(|c| c != '\n');
        self.error(
            SyntaxError::new(
                "E0013",
                "Skate comments start with `//`, not `#`",
                start..self.pos,
                "",
            )
            .fix("use `//`", start..start + 1, "//", true),
        );
        self.push(COMMENT, start);
    }

    /// A plain string: single-line, escapes checked but kept raw.
    fn string(&mut self, start: usize, quote: char) {
        self.bump();
        loop {
            match self.peek() {
                None | Some('\n') | Some('\r') => {
                    self.error(
                        SyntaxError::new(
                            "E0002",
                            "this string is never closed",
                            start..self.pos,
                            format!("no closing `{quote}` before the end of the line"),
                        )
                        .note("Plain strings can't span lines. For text over several lines, use a template literal: `...`.")
                        .fix(
                            format!("close the string with `{quote}`"),
                            self.pos..self.pos,
                            quote.to_string(),
                            false,
                        ),
                    );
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
                self.error(
                    SyntaxError::new(
                        "E0003",
                        format!("unknown escape sequence `\\{}`", c.escape_debug()),
                        start..self.pos,
                        "not a valid escape",
                    )
                    .note(
                        "Strings support `\\\\`, `\\'`, `\\\"`, `\\n`, `\\t`, `\\r` and `\\u{…}`.",
                    )
                    .fix(
                        "to write a backslash, double it",
                        start..start + 1,
                        "\\\\",
                        false,
                    ),
                );
            }
        }
    }

    fn unicode_escape(&mut self, start: usize) {
        self.bump(); // u
        let valid = if self.peek() == Some('{') {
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
            self.error(
                SyntaxError::new(
                    "E0004",
                    "invalid Unicode escape",
                    start..self.pos,
                    "expected `\\u{…}` with 1 to 6 hex digits",
                )
                .note("Write a Unicode character by its code point in hex, e.g. `\\u{e9}` for é or `\\u{1F600}` for 😀. Surrogates (D800–DFFF) aren't characters."),
            );
        }
    }

    /// `.5`: a number with no digit before the point.
    fn leading_dot_number(&mut self, start: usize) {
        self.bump(); // .
        self.eat_while(|c| c.is_ascii_digit() || c == '_');
        let text = &self.text[start..self.pos];
        self.error(
            SyntaxError::new(
                "E0010",
                "a number needs a digit before the decimal point",
                start..self.pos,
                "",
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
                            "",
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
                    "",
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
            self.error(SyntaxError::new(
                "E0007",
                format!("`{text}` has no digits after its prefix"),
                start..end,
                "expected digits",
            ));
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
                    .note("Digit separators can't be leading, trailing, doubled or next to the decimal point: `1_000_000`, `1_000.50`.")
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

    /// Template literals arrive with the template lexer; until then a
    /// backtick is an error token.
    fn template_placeholder(&mut self, start: usize) {
        self.bump();
        self.error(SyntaxError::new(
            "E0001",
            "template literals aren't supported yet",
            start..self.pos,
            "",
        ));
        self.push(ERROR, start);
    }
}
