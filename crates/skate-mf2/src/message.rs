//! One Unicode MessageFormat 2 message: `Welcome back, {$name}!`, or a
//! `.match` choosing between variants.
//!
//! The grammar is MF2's `message.abnf`, all of it: simple and complex
//! messages, `.input` and `.local` declarations, `.match` with its
//! variants, expressions with functions, options and attributes, and
//! markup. Which functions exist is not this module's business: `{$x
//! :anything}` parses, and the caller decides what it may name.
//!
//! [`parse_message`] reports the first syntax error, or else every data
//! model error (a duplicate declaration, a `.match` without a `*`
//! variant, …), each with the range it's about and words for a reader
//! who has never seen MF2 before. Ranges are byte offsets into the text
//! given; the resource parser maps them back into the file.

use std::ops::Range;

use unicode_normalization::UnicodeNormalization;

/// A parsed message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub declarations: Vec<Declaration>,
    pub body: Body,
}

/// What a message shows: one pattern, or one of several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// A simple message, or a complex one's `{{…}}`.
    Pattern(Pattern),
    Matcher(Matcher),
}

/// `.input {$count :integer}` or `.local $total = {$count :integer}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declaration {
    /// The expression's operand is the variable declared.
    Input {
        expression: Expression,
        range: Range<usize>,
    },
    Local {
        variable: Variable,
        expression: Expression,
        range: Range<usize>,
    },
}

impl Declaration {
    /// The variable this declares.
    pub fn variable(&self) -> &Variable {
        match self {
            Declaration::Input { expression, .. } => match &expression.operand {
                Some(Operand::Variable(variable)) => variable,
                // The parser only makes an input from a variable.
                _ => unreachable!("an `.input` declares a variable"),
            },
            Declaration::Local { variable, .. } => variable,
        }
    }

    pub fn expression(&self) -> &Expression {
        match self {
            Declaration::Input { expression, .. } | Declaration::Local { expression, .. } => {
                expression
            }
        }
    }

    pub fn range(&self) -> Range<usize> {
        match self {
            Declaration::Input { range, .. } | Declaration::Local { range, .. } => range.clone(),
        }
    }
}

/// `.match $count` and its variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    pub selectors: Vec<Variable>,
    pub variants: Vec<Variant>,
    pub range: Range<usize>,
}

/// `one {{{$count} entry}}`: keys, one per selector, and a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub keys: Vec<Key>,
    pub pattern: Pattern,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Literal(Literal),
    /// `*`, which matches anything.
    CatchAll(Range<usize>),
}

impl Key {
    pub fn range(&self) -> Range<usize> {
        match self {
            Key::Literal(literal) => literal.range.clone(),
            Key::CatchAll(range) => range.clone(),
        }
    }
}

/// Text, placeholders and markup, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub parts: Vec<Part>,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(Text),
    Expression(Expression),
    Markup(Markup),
}

/// Text, with MF2's escapes (`\{`, `\}`, `\|`, `\\`) resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub value: String,
    pub range: Range<usize>,
}

/// `{$name}`, `{$count :integer}`, `{|literal|}`, `{:function}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub operand: Option<Operand>,
    pub function: Option<Function>,
    pub attributes: Vec<Attribute>,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operand {
    Literal(Literal),
    Variable(Variable),
}

/// `|quoted|` or `unquoted`, with escapes resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    pub value: String,
    pub quoted: bool,
    pub range: Range<usize>,
}

/// `$name`. The name is without the `$`, normalised to NFC, as MF2
/// compares names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub range: Range<usize>,
}

/// `:number minimumFractionDigits=2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: Identifier,
    pub options: Vec<FunctionOption>,
    pub range: Range<usize>,
}

/// `name` or `namespace:name`, normalised to NFC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identifier {
    pub namespace: Option<String>,
    pub name: String,
    pub range: Range<usize>,
}

impl std::fmt::Display for Identifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.namespace {
            Some(namespace) => write!(f, "{namespace}:{}", self.name),
            None => f.write_str(&self.name),
        }
    }
}

/// `name=value` on a function or markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionOption {
    pub name: Identifier,
    pub value: Operand,
    pub range: Range<usize>,
}

/// `@name` or `@name=literal`: information for tools, which formatting
/// ignores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: Identifier,
    pub value: Option<Literal>,
    pub range: Range<usize>,
}

/// `{#link}`, `{/link}` or `{#br/}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Markup {
    pub kind: MarkupKind,
    pub name: Identifier,
    pub options: Vec<FunctionOption>,
    pub attributes: Vec<Attribute>,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkupKind {
    Open,
    Close,
    Standalone,
}

/// Why a message can't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageError {
    pub kind: ErrorKind,
    /// What it's about, in the message's text.
    pub range: Range<usize>,
    /// The headline: what is wrong.
    pub message: String,
    /// Said at `range`.
    pub label: String,
    /// Something to do about it.
    pub help: Option<String>,
    /// Another place that explains it (the first declaration of a
    /// variable declared twice), with what to say there.
    pub related: Option<(Range<usize>, String)>,
}

/// The kinds of error MF2 names, as its conformance tests spell them
/// ([`ErrorKind::name`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    Syntax,
    VariantKeyMismatch,
    MissingFallbackVariant,
    MissingSelectorAnnotation,
    DuplicateDeclaration,
    DuplicateOptionName,
    DuplicateVariant,
}

impl ErrorKind {
    /// MF2's name for it: `syntax-error`, `duplicate-declaration`, …
    pub fn name(self) -> &'static str {
        match self {
            ErrorKind::Syntax => "syntax-error",
            ErrorKind::VariantKeyMismatch => "variant-key-mismatch",
            ErrorKind::MissingFallbackVariant => "missing-fallback-variant",
            ErrorKind::MissingSelectorAnnotation => "missing-selector-annotation",
            ErrorKind::DuplicateDeclaration => "duplicate-declaration",
            ErrorKind::DuplicateOptionName => "duplicate-option-name",
            ErrorKind::DuplicateVariant => "duplicate-variant",
        }
    }
}

/// Reads `source` as a message: the first syntax error, or else every
/// data model error, if it isn't a valid one.
pub fn parse_message(source: &str) -> Result<Message, Vec<MessageError>> {
    let mut parser = Parser { src: source, at: 0 };
    let message = parser.read_message().map_err(|error| vec![*error])?;
    let errors = check_data_model(&message);
    if errors.is_empty() {
        Ok(message)
    } else {
        Err(errors)
    }
}

type Parsed<T> = Result<T, Box<MessageError>>;

struct Parser<'a> {
    src: &'a str,
    at: usize,
}

/// MF2's whitespace: space, tab, CR, LF and the ideographic space.
pub(crate) fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{3000}')
}

/// The bidirectional marks and isolates MF2 lets stand around names and
/// between tokens.
fn is_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_name_start(c: char) -> bool {
    let n = c as u32;
    c.is_ascii_alphabetic()
        || c == '+'
        || c == '_'
        || matches!(n,
            0xA1..=0x61B
            | 0x61D..=0x167F
            | 0x1681..=0x1FFF
            | 0x200B..=0x200D
            | 0x2010..=0x2027
            | 0x2030..=0x205E
            | 0x2060..=0x2065
            | 0x206A..=0x2FFF
            | 0x3001..=0xD7FF
            | 0xE000..=0xFDCF
            | 0xFDF0..=0xFFFD)
        || (0x10000..=0x10FFFD).contains(&n) && (n & 0xFFFF) < 0xFFFE
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.'
}

/// A character as a message's error shows it: itself, or its code
/// point when it's invisible.
fn show(c: char) -> String {
    if c.is_control() || is_bidi(c) || is_ws(c) && c != ' ' {
        format!("U+{:04X}", c as u32)
    } else {
        format!("`{c}`")
    }
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.src[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn at_char(&self) -> Range<usize> {
        let len = self.peek().map_or(0, char::len_utf8);
        self.at..self.at + len
    }

    /// Skips MF2's optional whitespace (`o`): whitespace and bidi marks.
    /// Whether any of it was whitespace, as `s` requires.
    fn skip_o(&mut self) -> bool {
        let mut ws = false;
        while let Some(c) = self.peek() {
            if is_ws(c) {
                ws = true;
            } else if !is_bidi(c) {
                break;
            }
            self.bump();
        }
        ws
    }

    fn fail<T>(
        &self,
        range: Range<usize>,
        message: impl Into<String>,
        label: impl Into<String>,
        help: Option<String>,
    ) -> Parsed<T> {
        Err(Box::new(MessageError {
            kind: ErrorKind::Syntax,
            range,
            message: message.into(),
            label: label.into(),
            help,
            related: None,
        }))
    }

    fn read_message(&mut self) -> Parsed<Message> {
        let start = self.at;
        self.skip_o();
        if self.peek() == Some('.') || self.rest().starts_with("{{") {
            return self.read_complex();
        }
        self.at = start;
        let pattern = self.read_pattern(false)?;
        Ok(Message {
            declarations: Vec::new(),
            body: Body::Pattern(pattern),
        })
    }

    fn read_complex(&mut self) -> Parsed<Message> {
        let mut declarations = Vec::new();
        let body = loop {
            self.skip_o();
            let start = self.at;
            if self.rest().starts_with("{{") {
                break Body::Pattern(self.read_quoted_pattern()?);
            }
            if self.rest().starts_with(".match") {
                break Body::Matcher(self.read_matcher()?);
            }
            if self.rest().starts_with(".input") {
                self.at += ".input".len();
                self.skip_o();
                if self.peek() != Some('{') {
                    return self.fail(
                        self.at_char(),
                        "`.input` needs the variable it declares, in braces",
                        "expected `{$…}` here",
                        Some(
                            "write the variable and how to read it: `.input {$count :integer}`"
                                .into(),
                        ),
                    );
                }
                let expression = self.read_expression()?;
                if !matches!(expression.operand, Some(Operand::Variable(_))) {
                    return self.fail(
                        expression.range.clone(),
                        "`.input` declares a variable, and this isn't one",
                        "expected `{$…}`",
                        Some("name the variable with `$`: `.input {$count :integer}`; to give a name to a value, use `.local $name = {…}`".into()),
                    );
                }
                declarations.push(Declaration::Input {
                    expression,
                    range: start..self.at,
                });
                continue;
            }
            if self.rest().starts_with(".local") {
                self.at += ".local".len();
                let ws = self.skip_o();
                if self.peek() != Some('$') || !ws {
                    let (message, label) = if self.peek() == Some('$') {
                        (
                            "`.local` needs a space before its variable",
                            "add a space here",
                        )
                    } else {
                        (
                            "`.local` needs the variable it declares",
                            "expected `$…` here",
                        )
                    };
                    return self.fail(
                        self.at_char(),
                        message,
                        label,
                        Some("write `.local $name = {…}`".into()),
                    );
                }
                let variable = self.read_variable()?;
                self.skip_o();
                if self.peek() != Some('=') {
                    return self.fail(
                        self.at_char(),
                        format!("`.local ${}` needs `=` and its value", variable.name),
                        "expected `=` here",
                        Some(format!("write `.local ${} = {{…}}`", variable.name)),
                    );
                }
                self.bump();
                self.skip_o();
                if self.peek() != Some('{') {
                    return self.fail(
                        self.at_char(),
                        format!("`.local ${}` needs its value, in braces", variable.name),
                        "expected `{` here",
                        Some(format!("write `.local ${} = {{…}}`", variable.name)),
                    );
                }
                let expression = self.read_expression()?;
                declarations.push(Declaration::Local {
                    variable,
                    expression,
                    range: start..self.at,
                });
                continue;
            }
            if self.peek() == Some('.') {
                let end = self.at
                    + 1
                    + self.rest()[1..]
                        .chars()
                        .take_while(|c| is_name_char(*c))
                        .map(char::len_utf8)
                        .sum::<usize>();
                return self.fail(
                    start..end,
                    format!(
                        "`{}` isn't something a message can start with",
                        &self.src[start..end]
                    ),
                    "a message starting with `.` starts with `.input`, `.local`, or `.match`",
                    Some("to show text that starts with a dot, put the text in `{{…}}`: `{{.5 seconds}}`".into()),
                );
            }
            return match self.peek() {
                None => self.fail(
                    self.at..self.at,
                    "the message ends before its text",
                    "expected `{{…}}` or `.match` here",
                    Some("after the declarations, write the text in `{{…}}`".into()),
                ),
                Some(c) => self.fail(
                    self.at_char(),
                    format!(
                        "expected the message's text in `{{{{…}}}}`, found {}",
                        show(c)
                    ),
                    "expected `{{` here",
                    Some("after the declarations, write the text in `{{…}}`".into()),
                ),
            };
        };
        self.skip_o();
        if let Some(c) = self.peek() {
            let end = self.src.len();
            let trimmed = end - (self.src.len() - self.src.trim_end().len());
            return self.fail(
                self.at..trimmed.max(self.at + c.len_utf8()),
                "the message goes on after its end",
                "this is after the message's last `}}`",
                Some("put all the text inside the `{{…}}`".into()),
            );
        }
        Ok(Message { declarations, body })
    }

    fn read_matcher(&mut self) -> Parsed<Matcher> {
        let start = self.at;
        self.at += ".match".len();
        let mut selectors = Vec::new();
        loop {
            let save = self.at;
            let ws = self.skip_o();
            if self.peek() != Some('$') {
                self.at = save;
                break;
            }
            if !ws {
                return self.fail(
                    self.at_char(),
                    "`.match` needs a space before each variable",
                    "add a space here",
                    None,
                );
            }
            selectors.push(self.read_variable()?);
        }
        if selectors.is_empty() {
            self.skip_o();
            return self.fail(
                self.at_char(),
                "`.match` needs the variable it chooses by",
                "expected `$…` here",
                Some(
                    "write `.match $count`, after declaring it: `.input {$count :integer}`".into(),
                ),
            );
        }
        let mut variants = Vec::new();
        loop {
            let ws = self.skip_o();
            if self.peek().is_none() {
                break;
            }
            if variants.is_empty() && !ws {
                return self.fail(
                    self.at_char(),
                    "a variant needs a space before its key",
                    "add a space here",
                    None,
                );
            }
            variants.push(self.read_variant()?);
        }
        if variants.is_empty() {
            return self.fail(
                self.at..self.at,
                "`.match` needs at least one variant",
                "expected a variant here",
                Some("give each case a key and its text, ending with the one for everything else: `* {{…}}`".into()),
            );
        }
        Ok(Matcher {
            selectors,
            variants,
            range: start..self.at,
        })
    }

    fn read_variant(&mut self) -> Parsed<Variant> {
        let start = self.at;
        let mut keys = vec![self.read_key()?];
        loop {
            let ws = self.skip_o();
            if self.rest().starts_with("{{") {
                break;
            }
            match self.peek() {
                None => {
                    return self.fail(
                        self.at..self.at,
                        "this variant has no text",
                        "expected `{{…}}` here",
                        Some("write the variant's text after its keys: `one {{1 entry}}`".into()),
                    );
                }
                Some(_) if !ws => {
                    return self.fail(
                        self.at_char(),
                        "a variant's keys need a space between them, and its text needs `{{…}}`",
                        "expected a space or `{{` here",
                        Some(
                            "write the variant as its keys, then its text: `one {{1 entry}}`"
                                .into(),
                        ),
                    );
                }
                Some(_) => keys.push(self.read_key()?),
            }
        }
        let pattern = self.read_quoted_pattern()?;
        Ok(Variant {
            keys,
            pattern,
            range: start..self.at,
        })
    }

    fn read_key(&mut self) -> Parsed<Key> {
        if self.peek() == Some('*') {
            let start = self.at;
            self.bump();
            return Ok(Key::CatchAll(start..self.at));
        }
        match self.peek() {
            Some(c) if c == '|' || is_name_char(c) => Ok(Key::Literal(self.read_literal()?)),
            Some(c) => self.fail(
                self.at_char(),
                format!("expected a variant's key, found {}", show(c)),
                "expected a key here",
                Some("a key is a word or number (`one`, `0`), `|quoted text|`, or `*` for everything else".into()),
            ),
            None => self.fail(
                self.at..self.at,
                "expected a variant's key",
                "expected a key here",
                None,
            ),
        }
    }

    fn read_quoted_pattern(&mut self) -> Parsed<Pattern> {
        self.at += "{{".len();
        let pattern = self.read_pattern(true)?;
        self.at += "}}".len();
        Ok(pattern)
    }

    /// Text and placeholders up to the end (a simple message) or `}}`.
    fn read_pattern(&mut self, quoted: bool) -> Parsed<Pattern> {
        let start = self.at;
        let open = self.at.saturating_sub(2);
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut text_start = self.at;
        loop {
            match self.peek() {
                None if quoted => {
                    return self.fail(
                        open..open + 2,
                        "this `{{` isn't closed",
                        "the text starting here needs `}}` at its end",
                        Some("end the text with `}}`".into()),
                    );
                }
                None => break,
                Some('}') if quoted && self.rest().starts_with("}}") => break,
                Some('}') => {
                    return self.fail(
                        self.at_char(),
                        "`}` closes nothing here",
                        "no `{` before this",
                        Some("to show a brace, write `\\}`".into()),
                    );
                }
                Some('{') => {
                    if !text.is_empty() {
                        parts.push(Part::Text(Text {
                            value: std::mem::take(&mut text),
                            range: text_start..self.at,
                        }));
                    }
                    parts.push(self.read_placeholder()?);
                    text_start = self.at;
                }
                Some('\\') => {
                    let at = self.at;
                    self.bump();
                    match self.peek() {
                        Some(c @ ('\\' | '{' | '|' | '}')) => {
                            self.bump();
                            text.push(c);
                        }
                        Some(c) => {
                            return self.fail(
                                at..self.at + c.len_utf8(),
                                format!("`\\{c}` isn't an escape a message knows"),
                                "only `\\\\`, `\\{`, `\\|`, and `\\}` are",
                                Some("to show a backslash, write `\\\\`".into()),
                            );
                        }
                        None => {
                            return self.fail(
                                at..self.at,
                                "the message ends with a lone `\\`",
                                "it escapes nothing",
                                Some("to show a backslash, write `\\\\`".into()),
                            );
                        }
                    }
                }
                Some('\0') => {
                    return self.fail(
                        self.at_char(),
                        "a message can't hold the character U+0000",
                        "here",
                        None,
                    );
                }
                Some(c) => {
                    self.bump();
                    text.push(c);
                }
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(Text {
                value: text,
                range: text_start..self.at,
            }));
        }
        Ok(Pattern {
            parts,
            range: start..self.at,
        })
    }

    /// `{…}`: an expression or markup.
    fn read_placeholder(&mut self) -> Parsed<Part> {
        let start = self.at;
        let save = self.at;
        self.bump();
        self.skip_o();
        match self.peek() {
            Some('#' | '/') => {
                self.at = start;
                Ok(Part::Markup(self.read_markup()?))
            }
            _ => {
                self.at = save;
                Ok(Part::Expression(self.read_expression()?))
            }
        }
    }

    /// `{` o (literal / variable) [s function] *(s attribute) o `}`, or
    /// `{` o function *(s attribute) o `}`.
    fn read_expression(&mut self) -> Parsed<Expression> {
        let start = self.at;
        self.bump();
        self.skip_o();
        let operand = match self.peek() {
            Some('$') => Some(Operand::Variable(self.read_variable()?)),
            Some(c) if c == '|' || is_name_char(c) => Some(Operand::Literal(self.read_literal()?)),
            Some(':') => None,
            Some('}') => {
                return self.fail(
                    start..self.at + 1,
                    "`{}` is an empty placeholder",
                    "nothing inside",
                    Some("name what goes here, `{$name}`; to show braces, write `\\{\\}`".into()),
                );
            }
            None => return self.unclosed(start),
            Some(c) => {
                return self.fail(
                    self.at_char(),
                    format!(
                        "expected a value or a function in `{{…}}`, found {}",
                        show(c)
                    ),
                    "expected `$name`, a literal, or `:function` here",
                    Some("write the placeholder as `{$name}`; to show a brace, write `\\{`".into()),
                );
            }
        };
        let mut function = None;
        let save = self.at;
        let ws = self.skip_o();
        if self.peek() == Some(':') {
            if operand.is_some() && !ws {
                return self.missing_space(save);
            }
            function = Some(self.read_function()?);
        } else {
            self.at = save;
        }
        let attributes = self.read_attributes()?;
        self.skip_o();
        self.close(start)?;
        Ok(Expression {
            operand,
            function,
            attributes,
            range: start..self.at,
        })
    }

    /// `}` ending the placeholder opened at `start`.
    fn close(&mut self, start: usize) -> Parsed<()> {
        match self.peek() {
            Some('}') => {
                self.bump();
                Ok(())
            }
            None => self.unclosed(start),
            Some(c) => self.fail(
                self.at_char(),
                format!("expected `}}` to end the placeholder, found {}", show(c)),
                "expected `}` here",
                Some("a placeholder holds one value or function, then its options: `{$price :number minimumFractionDigits=2}`".into()),
            ),
        }
    }

    fn unclosed<T>(&self, start: usize) -> Parsed<T> {
        self.fail(
            start..start + 1,
            "this `{` isn't closed",
            "the placeholder starting here needs `}`",
            Some("end the placeholder with `}`; to show a brace, write `\\{`".into()),
        )
    }

    fn missing_space<T>(&self, at: usize) -> Parsed<T> {
        let c = self.src[at..].chars().next().map_or(String::new(), show);
        self.fail(
            at..at,
            format!("a space is needed before {c}"),
            "add a space here",
            None,
        )
    }

    fn read_function(&mut self) -> Parsed<Function> {
        let start = self.at;
        self.bump();
        let name = self.read_identifier("a function's name, after `:`")?;
        let options = self.read_options()?;
        Ok(Function {
            name,
            options,
            range: start..self.at,
        })
    }

    fn read_options(&mut self) -> Parsed<Vec<FunctionOption>> {
        let mut options = Vec::new();
        loop {
            let save = self.at;
            let ws = self.skip_o();
            match self.peek() {
                Some(c) if is_name_start(c) => {
                    if !ws {
                        return self.missing_space(save);
                    }
                    options.push(self.read_option()?);
                }
                _ => {
                    self.at = save;
                    return Ok(options);
                }
            }
        }
    }

    fn read_option(&mut self) -> Parsed<FunctionOption> {
        let start = self.at;
        let name = self.read_identifier("an option's name")?;
        self.skip_o();
        if self.peek() != Some('=') {
            return self.fail(
                self.at_char(),
                format!("the option `{name}` needs `=` and a value"),
                "expected `=` here",
                Some(format!("write `{name}=value`")),
            );
        }
        self.bump();
        self.skip_o();
        let value = match self.peek() {
            Some('$') => Operand::Variable(self.read_variable()?),
            Some(c) if c == '|' || is_name_char(c) => Operand::Literal(self.read_literal()?),
            _ => {
                return self.fail(
                    self.at_char(),
                    format!("the option `{name}` needs a value after `=`"),
                    "expected a value here",
                    Some(format!(
                        "write `{name}=value`, `{name}=|quoted value|`, or `{name}=$variable`"
                    )),
                );
            }
        };
        Ok(FunctionOption {
            name,
            value,
            range: start..self.at,
        })
    }

    fn read_attributes(&mut self) -> Parsed<Vec<Attribute>> {
        let mut attributes = Vec::new();
        loop {
            let save = self.at;
            let ws = self.skip_o();
            if self.peek() != Some('@') {
                self.at = save;
                return Ok(attributes);
            }
            if !ws {
                return self.missing_space(save);
            }
            let start = self.at;
            self.bump();
            let name = self.read_identifier("an attribute's name, after `@`")?;
            let save = self.at;
            self.skip_o();
            let value = if self.peek() == Some('=') {
                self.bump();
                self.skip_o();
                match self.peek() {
                    Some(c) if c == '|' || is_name_char(c) => Some(self.read_literal()?),
                    _ => {
                        return self.fail(
                            self.at_char(),
                            format!("the attribute `@{name}` needs a value after `=`"),
                            "expected a literal here",
                            Some(format!("write `@{name}=value` or `@{name}=|quoted value|`")),
                        );
                    }
                }
            } else {
                self.at = save;
                None
            };
            attributes.push(Attribute {
                name,
                value,
                range: start..self.at,
            });
        }
    }

    fn read_markup(&mut self) -> Parsed<Markup> {
        let start = self.at;
        self.bump();
        self.skip_o();
        let close = self.bump() == Some('/');
        let name = self.read_identifier("the markup's name")?;
        let options = self.read_options()?;
        let attributes = self.read_attributes()?;
        self.skip_o();
        let kind = if !close && self.peek() == Some('/') {
            self.bump();
            MarkupKind::Standalone
        } else if close {
            MarkupKind::Close
        } else {
            MarkupKind::Open
        };
        self.close(start)?;
        Ok(Markup {
            kind,
            name,
            options,
            attributes,
            range: start..self.at,
        })
    }

    fn read_variable(&mut self) -> Parsed<Variable> {
        let start = self.at;
        self.bump();
        let name = self.read_name("a variable's name, after `$`")?;
        Ok(Variable {
            name,
            range: start..self.at,
        })
    }

    fn read_identifier(&mut self, what: &str) -> Parsed<Identifier> {
        let start = self.at;
        let first = self.read_name(what)?;
        let (namespace, name) = if self.peek() == Some(':') {
            self.bump();
            let name = self.read_name("a name after the `:`")?;
            (Some(first), name)
        } else {
            (None, first)
        };
        Ok(Identifier {
            namespace,
            name,
            range: start..self.at,
        })
    }

    /// `[bidi] name-start *name-char [bidi]`, in NFC.
    fn read_name(&mut self, what: &str) -> Parsed<String> {
        if self.peek().is_some_and(is_bidi) {
            self.bump();
        }
        let start = self.at;
        match self.peek() {
            Some(c) if is_name_start(c) => {}
            Some(c) => {
                return self.fail(
                    self.at_char(),
                    format!("expected {what}, found {}", show(c)),
                    "a name starts with a letter or `_`",
                    None,
                );
            }
            None => {
                return self.fail(
                    self.at..self.at,
                    format!("expected {what}"),
                    "a name starts with a letter or `_`",
                    None,
                );
            }
        }
        while self.peek().is_some_and(is_name_char) {
            self.bump();
        }
        let name: String = self.src[start..self.at].nfc().collect();
        if self.peek().is_some_and(is_bidi) {
            self.bump();
        }
        Ok(name)
    }

    fn read_literal(&mut self) -> Parsed<Literal> {
        let start = self.at;
        if self.peek() != Some('|') {
            while self.peek().is_some_and(is_name_char) {
                self.bump();
            }
            return Ok(Literal {
                value: self.src[start..self.at].to_string(),
                quoted: false,
                range: start..self.at,
            });
        }
        self.bump();
        let mut value = String::new();
        loop {
            match self.peek() {
                Some('|') => {
                    self.bump();
                    break;
                }
                Some('\\') => {
                    let at = self.at;
                    self.bump();
                    match self.peek() {
                        Some(c @ ('\\' | '{' | '|' | '}')) => {
                            self.bump();
                            value.push(c);
                        }
                        _ => {
                            let end = self.at + self.peek().map_or(0, char::len_utf8);
                            return self.fail(
                                at..end,
                                "a quoted literal holds only the escapes `\\\\`, `\\{`, `\\|`, and `\\}`",
                                "not one of them",
                                Some("to put a backslash in it, write `\\\\`".into()),
                            );
                        }
                    }
                }
                Some('\0') => {
                    return self.fail(
                        self.at_char(),
                        "a message can't hold the character U+0000",
                        "here",
                        None,
                    );
                }
                Some(c) => {
                    self.bump();
                    value.push(c);
                }
                None => {
                    return self.fail(
                        start..start + 1,
                        "this `|` isn't closed",
                        "the quoted literal starting here needs a `|` at its end",
                        Some("end it with `|`; to put a `|` in it, write `\\|`".into()),
                    );
                }
            }
        }
        Ok(Literal {
            value,
            quoted: true,
            range: start..self.at,
        })
    }
}

/// The data model errors of a message that parsed: MF2's rules about
/// declarations, options and variants.
pub fn check_data_model(message: &Message) -> Vec<MessageError> {
    let mut errors = Vec::new();
    let error = |kind, range, message: String, label: &str, help: Option<String>| MessageError {
        kind,
        range,
        message,
        label: label.to_string(),
        help,
        related: None,
    };

    // Declarations: each variable once, and never after it was read.
    let mut declared: Vec<&Variable> = Vec::new();
    let mut read: Vec<&Variable> = Vec::new();
    for declaration in &message.declarations {
        let variable = declaration.variable();
        let expression = declaration.expression();
        let mut used = variables_in(expression);
        if let Declaration::Input { .. } = declaration {
            used.retain(|v| v.range != variable.range);
        }
        if let Some(first) = declared.iter().find(|d| d.name == variable.name) {
            errors.push(MessageError {
                related: Some((first.range.clone(), "declared first here".to_string())),
                ..error(
                    ErrorKind::DuplicateDeclaration,
                    variable.range.clone(),
                    format!("`${}` is declared twice", variable.name),
                    "declared again here",
                    Some(format!(
                        "remove one declaration, or give this value another name than `${}`",
                        variable.name
                    )),
                )
            });
        } else if let Some(earlier) = read.iter().find(|r| r.name == variable.name) {
            errors.push(MessageError {
                related: Some((
                    earlier.range.clone(),
                    "read here, before it's declared".to_string(),
                )),
                ..error(
                    ErrorKind::DuplicateDeclaration,
                    variable.range.clone(),
                    format!(
                        "`${}` is declared after it's already been read",
                        variable.name
                    ),
                    "declared here",
                    Some(format!(
                        "move this declaration above the one that reads `${}`",
                        variable.name
                    )),
                )
            });
        } else if let Some(own) = used.iter().find(|u| u.name == variable.name) {
            errors.push(MessageError {
                related: Some((own.range.clone(), "read in its own value".to_string())),
                ..error(
                    ErrorKind::DuplicateDeclaration,
                    variable.range.clone(),
                    format!("`${}` is declared from itself", variable.name),
                    "declared here",
                    Some(format!(
                        "give the new value another name: `.local ${}2 = {{${} …}}`",
                        variable.name, variable.name
                    )),
                )
            });
        }
        declared.push(variable);
        read.extend(used);
    }

    // Options: each name once per function or markup.
    let check_options = |options: &[FunctionOption], errors: &mut Vec<MessageError>| {
        for (i, option) in options.iter().enumerate() {
            if let Some(first) = options[..i]
                .iter()
                .find(|o| o.name.to_string() == option.name.to_string())
            {
                errors.push(MessageError {
                    related: Some((first.range.clone(), "given first here".to_string())),
                    ..error(
                        ErrorKind::DuplicateOptionName,
                        option.range.clone(),
                        format!("the option `{}` is given twice", option.name),
                        "given again here",
                        Some("remove one of them".to_string()),
                    )
                });
            }
        }
    };
    for declaration in &message.declarations {
        if let Some(function) = &declaration.expression().function {
            check_options(&function.options, &mut errors);
        }
    }
    let patterns: Vec<&Pattern> = match &message.body {
        Body::Pattern(pattern) => vec![pattern],
        Body::Matcher(matcher) => matcher.variants.iter().map(|v| &v.pattern).collect(),
    };
    for pattern in patterns {
        for part in &pattern.parts {
            match part {
                Part::Expression(Expression {
                    function: Some(function),
                    ..
                }) => check_options(&function.options, &mut errors),
                Part::Markup(markup) => check_options(&markup.options, &mut errors),
                _ => {}
            }
        }
    }

    let Body::Matcher(matcher) = &message.body else {
        return errors;
    };

    // Each selector is declared with a function, which says how it
    // chooses.
    for selector in &matcher.selectors {
        if !is_annotated(message, &selector.name, 0) {
            let declaration = message
                .declarations
                .iter()
                .find(|d| d.variable().name == selector.name);
            errors.push(MessageError {
                related: declaration
                    .map(|d| (d.range(), "declared here, with no function".to_string())),
                ..error(
                    ErrorKind::MissingSelectorAnnotation,
                    selector.range.clone(),
                    format!(
                        "`.match ${}` needs `${}` declared with a function, which says how to choose",
                        selector.name, selector.name
                    ),
                    "chooses by this",
                    Some(format!(
                        "declare it before `.match`: `.input {{${} :integer}}` to choose by a count (`one`, `few`, `*`), or `.input {{${} :string}}` to choose by its text",
                        selector.name, selector.name
                    )),
                )
            });
        }
    }

    let count = matcher.selectors.len();
    for variant in &matcher.variants {
        if variant.keys.len() != count {
            let range = variant.keys[0].range().start..variant.keys.last().unwrap().range().end;
            errors.push(error(
                ErrorKind::VariantKeyMismatch,
                range,
                format!(
                    "this variant has {} {}, and `.match` chooses by {count} {}",
                    variant.keys.len(),
                    plural(variant.keys.len(), "key", "keys"),
                    plural(count, "variable", "variables")
                ),
                "its keys",
                Some(format!(
                    "give every variant one key for each variable after `.match`, in the same order: {count} here"
                )),
            ));
        }
    }

    if !matcher
        .variants
        .iter()
        .any(|v| v.keys.iter().all(|k| matches!(k, Key::CatchAll(_))))
    {
        let stars = vec!["*"; count].join(" ");
        errors.push(error(
            ErrorKind::MissingFallbackVariant,
            matcher.range.start..matcher.range.start + ".match".len(),
            "this `.match` has no variant for everything else".to_string(),
            "no variant with only `*` keys",
            Some(format!(
                "add a variant whose keys are all `*`, which is shown when no other fits: `{stars} {{{{…}}}}`"
            )),
        ));
    }

    for (i, variant) in matcher.variants.iter().enumerate() {
        let same = matcher.variants[..i].iter().find(|earlier| {
            earlier.keys.len() == variant.keys.len()
                && earlier
                    .keys
                    .iter()
                    .zip(&variant.keys)
                    .all(|(a, b)| same_key(a, b))
        });
        if let Some(earlier) = same {
            errors.push(MessageError {
                related: Some((
                    earlier.range.clone(),
                    "the first variant with these keys".to_string(),
                )),
                ..error(
                    ErrorKind::DuplicateVariant,
                    variant.keys[0].range().start..variant.keys.last().unwrap().range().end,
                    "two variants have the same keys".to_string(),
                    "these keys were used before",
                    Some("remove one of them, or change its keys".to_string()),
                )
            });
        }
    }
    errors
}

fn plural<'a>(n: usize, one: &'a str, other: &'a str) -> &'a str {
    if n == 1 { one } else { other }
}

fn same_key(a: &Key, b: &Key) -> bool {
    match (a, b) {
        (Key::CatchAll(_), Key::CatchAll(_)) => true,
        (Key::Literal(a), Key::Literal(b)) => a.value.nfc().eq(b.value.nfc()),
        _ => false,
    }
}

/// Whether `name` is declared with a function, directly or through a
/// `.local` naming another variable that is.
fn is_annotated(message: &Message, name: &str, depth: usize) -> bool {
    if depth > message.declarations.len() {
        return false;
    }
    let Some(declaration) = message
        .declarations
        .iter()
        .find(|d| d.variable().name == name)
    else {
        return false;
    };
    let expression = declaration.expression();
    if expression.function.is_some() {
        return true;
    }
    match (declaration, &expression.operand) {
        (Declaration::Local { .. }, Some(Operand::Variable(variable))) => {
            is_annotated(message, &variable.name, depth + 1)
        }
        _ => false,
    }
}

/// The variables an expression reads: its operand and its options'
/// values.
fn variables_in(expression: &Expression) -> Vec<&Variable> {
    let mut found = Vec::new();
    if let Some(Operand::Variable(variable)) = &expression.operand {
        found.push(variable);
    }
    if let Some(function) = &expression.function {
        for option in &function.options {
            if let Operand::Variable(variable) = &option.value {
                found.push(variable);
            }
        }
    }
    found
}
