//! Route patterns in URL Pattern syntax, for the path part only:
//! `/entries/:id`, `:id(\d+)`, `*`, `{/:slug}?`, `:tag+`, `:tag*`.
//!
//! One parser serves the checker, which reads a pattern written as a
//! literal and checks its names against the parameters' type, and the
//! runtime, which matches requests with it. Matching is a regular
//! expression over the request's *raw* path, so `%2F` stays inside its
//! segment; the runtime decodes each value after.
//!
//! Specificity follows Go 1.22's rule, strictly: a pattern is more
//! specific than another when it matches a strict subset of what the
//! other matches, judged segment by segment (a literal beats a
//! parameter, a parameter beats a wildcard); two patterns that can match
//! the same path with neither more specific are a conflict, including
//! two parameters of different kinds at one position.

use std::fmt::Write as _;

pub mod content_type;
pub mod files;

/// How many times a part may appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    One,
    /// `?`
    Optional,
    /// `+`
    OneOrMore,
    /// `*`
    ZeroOrMore,
}

impl Modifier {
    fn suffix(self) -> &'static str {
        match self {
            Modifier::One => "",
            Modifier::Optional => "?",
            Modifier::OneOrMore => "+",
            Modifier::ZeroOrMore => "*",
        }
    }

    fn optional(self) -> bool {
        matches!(self, Modifier::Optional | Modifier::ZeroOrMore)
    }

    fn repeated(self) -> bool {
        matches!(self, Modifier::OneOrMore | Modifier::ZeroOrMore)
    }
}

/// One piece of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Text matched as written.
    Text(String),
    /// `:name`, `:name(regex)`, an unnamed `(regex)`, or `*`.
    Capture {
        name: Option<String>,
        /// The constraint, already in the engine's syntax (`\d` is
        /// `[0-9]`, as in a `regex` template).
        regex: Option<String>,
        /// `*`: anything, slashes included.
        wildcard: bool,
        /// A `/` before it, taken into it so that `?` makes the slash
        /// optional too: `/posts/:slug?` matches `/posts`.
        prefix: String,
        modifier: Modifier,
    },
    /// `{…}`, optionally with a modifier: `{/:slug}?`.
    Group {
        parts: Vec<Part>,
        modifier: Modifier,
    },
}

/// A parsed pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub source: String,
    pub parts: Vec<Part>,
}

/// What's wrong with a pattern, and where (a byte offset in it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternError {
    pub at: usize,
    pub message: String,
}

/// A named parameter: its name, and whether it may be absent or repeat,
/// which decide the field type it needs (`T | null`, `T[]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub optional: bool,
    pub repeated: bool,
}

/// How two patterns relate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// No path matches both.
    Disjoint,
    /// Every path the second matches that the first also matches, the
    /// first takes: it's more specific.
    MoreSpecific,
    LessSpecific,
    /// Some path matches both and neither is more specific.
    Conflict,
}

/// What's wrong with a group's prefix (`addRoutes(group, prefix =
/// '/admin')`), which must be fixed segments: it starts with `/`,
/// doesn't end with one, and has no parameter, wildcard or group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrefixProblem {
    /// `''`, written: leaving `prefix` out says the same.
    Empty,
    /// `admin`: the fix is `/admin`.
    NoLeadingSlash,
    /// `/admin/`, or `/`: the fix removes the last `/`.
    TrailingSlash,
    /// `:org` in `/orgs/:org`, as a byte range of the prefix.
    Varying(std::ops::Range<usize>),
    /// Not a pattern at all.
    Invalid(PatternError),
}

/// Checks a group's prefix: fixed segments, starting with `/` and not
/// ending with one.
pub fn check_prefix(prefix: &str) -> Result<(), PrefixProblem> {
    if prefix.is_empty() {
        return Err(PrefixProblem::Empty);
    }
    if !prefix.starts_with('/') {
        return Err(PrefixProblem::NoLeadingSlash);
    }
    let pattern = parse(prefix).map_err(PrefixProblem::Invalid)?;
    if let Some(at) = pattern.first_varying() {
        return Err(PrefixProblem::Varying(at));
    }
    if prefix.ends_with('/') {
        return Err(PrefixProblem::TrailingSlash);
    }
    Ok(())
}

/// A group's pattern under a prefix already checked: `/users` under
/// `/admin` is `/admin/users`, and `/` is `/admin` itself. No prefix
/// (`''`) leaves the pattern as it is.
pub fn join_prefix(prefix: &str, pattern: &str) -> String {
    if pattern == "/" && !prefix.is_empty() {
        return prefix.to_string();
    }
    format!("{prefix}{pattern}")
}

pub fn parse(source: &str) -> Result<Pattern, PatternError> {
    if !source.starts_with('/') {
        return Err(PatternError {
            at: 0,
            message: "a route's pattern is a path, starting with `/`".into(),
        });
    }
    let mut parser = Parser {
        source,
        at: 0,
        names: Vec::new(),
    };
    let parts = parser.parts(false)?;
    Ok(Pattern {
        source: source.to_string(),
        parts,
    })
}

struct Parser<'a> {
    source: &'a str,
    at: usize,
    names: Vec<String>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.at..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn error<T>(&self, at: usize, message: impl Into<String>) -> Result<T, PatternError> {
        Err(PatternError {
            at,
            message: message.into(),
        })
    }

    fn modifier(&mut self) -> Modifier {
        let modifier = match self.peek() {
            Some('?') => Modifier::Optional,
            Some('+') => Modifier::OneOrMore,
            Some('*') => Modifier::ZeroOrMore,
            _ => return Modifier::One,
        };
        self.bump();
        modifier
    }

    fn parts(&mut self, in_group: bool) -> Result<Vec<Part>, PatternError> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let flush = |parts: &mut Vec<Part>, text: &mut String| {
            if !text.is_empty() {
                parts.push(Part::Text(encode_literal(&std::mem::take(text))));
            }
        };
        while let Some(c) = self.peek() {
            let start = self.at;
            match c {
                '\\' => {
                    self.bump();
                    match self.bump() {
                        Some(escaped) => text.push(escaped),
                        None => return self.error(start, "a `\\` at the end escapes nothing"),
                    }
                }
                ':' | '(' | '*' => {
                    // A `/` just before a parameter belongs to it, so
                    // `?` can make the slash optional too. Not inside a
                    // group, which says its own prefix.
                    let prefix = if !in_group && text.ends_with('/') {
                        text.pop();
                        String::from("/")
                    } else {
                        String::new()
                    };
                    flush(&mut parts, &mut text);
                    parts.push(self.capture(prefix)?);
                }
                '{' => {
                    if in_group {
                        return self.error(start, "groups `{…}` can't be nested");
                    }
                    self.bump();
                    flush(&mut parts, &mut text);
                    let inner = self.parts(true)?;
                    if self.bump() != Some('}') {
                        return self.error(start, "this `{` is never closed with `}`");
                    }
                    let modifier = self.modifier();
                    if modifier.repeated() && contains_name(&inner) {
                        return self.error(
                            start,
                            "a group with a named parameter can't repeat: repeat the parameter instead (`:tag+`)",
                        );
                    }
                    parts.push(Part::Group {
                        parts: inner,
                        modifier,
                    });
                }
                '}' if in_group => break,
                '}' => return self.error(start, "a `}` with no `{` before it"),
                '?' | '+' => {
                    return self.error(
                        start,
                        format!(
                            "`{c}` goes after a parameter, a `*`, or a group, and there's none here; write `\\{c}` for the character"
                        ),
                    );
                }
                _ => {
                    self.bump();
                    text.push(c);
                }
            }
        }
        flush(&mut parts, &mut text);
        Ok(parts)
    }

    fn capture(&mut self, prefix: String) -> Result<Part, PatternError> {
        let start = self.at;
        let mut name = None;
        let mut regex = None;
        let mut wildcard = false;
        match self.bump() {
            Some(':') => {
                let begin = self.at;
                // A parameter's name is a Skate name, in any script, as
                // the field of the type it fills; read broadly, so a
                // character a name can't hold is named in the error.
                while let Some(c) = self.peek() {
                    // An emoji is read whole, with its joiners and
                    // variation selectors.
                    if let Some((length, _)) =
                        skate_syntax::names::emoji_at(&self.source[self.at..])
                    {
                        self.at += length;
                        continue;
                    }
                    let ok = c == '_'
                        || skate_syntax::names::is_skin_tone(c)
                        || skate_syntax::names::is_flag_letter(c)
                        || c.is_alphanumeric()
                        || skate_syntax::names::is_name_continue(c)
                        || (!c.is_ascii() && skate_syntax::names::compatibility(c).is_some());
                    if !ok || (self.at == begin && c.is_ascii_digit()) {
                        break;
                    }
                    self.bump();
                }
                if self.at == begin {
                    return self.error(start, "a `:` names a parameter: `:id`");
                }
                let written = &self.source[begin..self.at];
                if let Some(why) = skate_syntax::names::problem(written) {
                    return self.error(
                        start,
                        format!("`:{written}` can't name a parameter: it {why}"),
                    );
                }
                // Compared with the type's fields, which are composed.
                let found = skate_syntax::names::normalized(written).into_owned();
                if self.names.contains(&found) {
                    return self.error(start, format!("`:{found}` is named twice"));
                }
                self.names.push(found.clone());
                name = Some(found);
                if self.peek() == Some('(') {
                    self.bump();
                    regex = Some(self.regex(start)?);
                }
            }
            Some('(') => regex = Some(self.regex(start)?),
            _ => wildcard = true,
        }
        let modifier = self.modifier();
        Ok(Part::Capture {
            name,
            regex,
            wildcard,
            prefix,
            modifier,
        })
    }

    /// The constraint after `(`, up to its `)`, checked and translated.
    fn regex(&mut self, start: usize) -> Result<String, PatternError> {
        let begin = self.at;
        let mut depth = 0;
        let mut in_class = false;
        loop {
            let Some(c) = self.bump() else {
                return self.error(start, "this `(` is never closed with `)`");
            };
            match c {
                '\\' => {
                    self.bump();
                }
                '[' => in_class = true,
                ']' => in_class = false,
                '(' if !in_class => depth += 1,
                ')' if !in_class && depth == 0 => break,
                ')' if !in_class => depth -= 1,
                _ => {}
            }
        }
        let raw = &self.source[begin..self.at - 1];
        if raw.is_empty() {
            return self.error(
                start,
                "an empty `()` matches nothing: write a pattern inside",
            );
        }
        let translated = translate(raw);
        if let Err(error) = regex_syntax::ParserBuilder::new()
            .build()
            .parse(&translated)
        {
            let message = error.to_string();
            let why = message
                .lines()
                .last()
                .unwrap_or("")
                .trim()
                .trim_start_matches("error: ");
            return self.error(
                start,
                format!("this constraint isn't a pattern the engine can run: {why}"),
            );
        }
        if has_capture(&translated) {
            return self.error(
                start,
                "a constraint can't capture: write `(?:…)` for a group inside it",
            );
        }
        Ok(translated)
    }
}

fn contains_name(parts: &[Part]) -> bool {
    parts.iter().any(|part| match part {
        Part::Capture { name, .. } => name.is_some(),
        Part::Group { parts, .. } => contains_name(parts),
        Part::Text(_) => false,
    })
}

/// `\d` and `\D` as Skate's `regex` templates read them: ASCII digits
/// only, so a constraint can't pass text `integer` then refuses.
fn translate(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('d') if in_class => out.push_str("0-9"),
                Some('D') if in_class => out.push_str("\\x00-/:-\\x{10FFFF}"),
                Some('d') => out.push_str("[0-9]"),
                Some('D') => out.push_str("[^0-9]"),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            '[' => {
                in_class = true;
                out.push(c);
            }
            ']' => {
                in_class = false;
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Whether a translated constraint has a capturing group.
fn has_capture(regex: &str) -> bool {
    let bytes = regex.as_bytes();
    let mut in_class = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'(' if !in_class => {
                if bytes.get(i + 1) != Some(&b'?') {
                    return true;
                }
                // `(?<name>` and `(?P<name>` capture; `(?<=` would be
                // lookbehind, which the engine refuses anyway.
                if matches!(bytes.get(i + 2), Some(b'<' | b'P')) {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

impl Pattern {
    /// Whether the pattern matches one path only: text alone, with no
    /// parameter, wildcard or group.
    pub fn is_fixed(&self) -> bool {
        self.parts.iter().all(|part| matches!(part, Part::Text(_)))
    }

    /// For a pattern that isn't fixed, the first part that matches more
    /// than one text, as a byte range in `source`: `:name` in
    /// `/css/:name`, up to the next `/`.
    pub fn first_varying(&self) -> Option<std::ops::Range<usize>> {
        if self.is_fixed() {
            return None;
        }
        let bytes = self.source.as_bytes();
        let mut escaped = false;
        for (i, &b) in bytes.iter().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            match b {
                b'\\' => escaped = true,
                b':' | b'*' | b'(' | b'{' => {
                    let end = self.source[i + 1..]
                        .find('/')
                        .map_or(self.source.len(), |at| i + 1 + at);
                    return Some(i..end);
                }
                _ => {}
            }
        }
        Some(0..self.source.len())
    }

    /// The named parameters, in order.
    pub fn params(&self) -> Vec<Param> {
        let mut out = Vec::new();
        collect_params(&self.parts, false, &mut out);
        out
    }

    /// Whether the pattern has a capture with no name (`*`, `(…)`),
    /// whose text reaches no field.
    pub fn has_unnamed(&self) -> bool {
        fn walk(parts: &[Part]) -> bool {
            parts.iter().any(|part| match part {
                Part::Capture { name, .. } => name.is_none(),
                Part::Group { parts, .. } => walk(parts),
                Part::Text(_) => false,
            })
        }
        walk(&self.parts)
    }

    /// The regular expression matching a raw path, anchored, with a
    /// named group for each named parameter.
    pub fn regex(&self) -> String {
        let mut out = String::from("^");
        write_parts(&self.parts, &mut out);
        out.push('$');
        out
    }

    /// The path for these values, each percent-encoded. `value` gives a
    /// parameter's values (one, several for a repeated one, none for an
    /// absent optional one).
    pub fn fill(&self, value: &dyn Fn(&str) -> Vec<String>) -> Result<String, String> {
        let mut out = String::new();
        fill_parts(&self.parts, value, &mut out)?;
        if out.is_empty() {
            out.push('/');
        }
        Ok(out)
    }

    /// The shapes this pattern's paths can take, segment by segment: one
    /// per way of including or leaving out its optional parts.
    fn variants(&self) -> Vec<Vec<Segment>> {
        let mut pieces: Vec<Vec<Piece>> = vec![Vec::new()];
        expand(&self.parts, &mut pieces, &mut false);
        pieces.iter().map(|p| segments(p)).collect()
    }

    /// Every shape this pattern's paths can take, segment by segment,
    /// for a router to index; `None` when they can't all be listed (more
    /// than 256 shapes, or a group that repeats, `{/x}+`), for a router
    /// to try the pattern some other way.
    pub fn shapes(&self) -> Option<Vec<Vec<Segment>>> {
        let mut pieces: Vec<Vec<Piece>> = vec![Vec::new()];
        let mut capped = false;
        expand(&self.parts, &mut pieces, &mut capped);
        (!capped).then(|| pieces.iter().map(|p| segments(p)).collect())
    }

    /// How this pattern relates to `other`: which wins a path both
    /// match, or whether they conflict.
    pub fn relation(&self, other: &Pattern) -> Relation {
        let (mine, theirs) = (self.variants(), other.variants());
        // Whether every shape of one is inside some shape of the other:
        // the paths it matches are a subset of the other's.
        let mut overlap = false;
        let mine_inside = mine.iter().all(|a| {
            theirs.iter().any(|b| {
                let rel = compare(a, b);
                overlap |= !matches!(rel, Rel::Disjoint);
                matches!(rel, Rel::Equal | Rel::More)
            })
        });
        let theirs_inside = theirs.iter().all(|b| {
            mine.iter().any(|a| {
                let rel = compare(a, b);
                overlap |= !matches!(rel, Rel::Disjoint);
                matches!(rel, Rel::Equal | Rel::Less)
            })
        });
        // `all` stops early, so look at every pair for an overlap.
        if !overlap {
            overlap = mine.iter().any(|a| {
                theirs
                    .iter()
                    .any(|b| !matches!(compare(a, b), Rel::Disjoint))
            });
        }
        match (overlap, mine_inside, theirs_inside) {
            (false, _, _) => Relation::Disjoint,
            (true, true, false) => Relation::MoreSpecific,
            (true, false, true) => Relation::LessSpecific,
            // The same paths, or some in common with neither inside the
            // other.
            _ => Relation::Conflict,
        }
    }
}

fn collect_params(parts: &[Part], optional: bool, out: &mut Vec<Param>) {
    for part in parts {
        match part {
            Part::Capture {
                name: Some(name),
                modifier,
                ..
            } => out.push(Param {
                name: name.clone(),
                optional: optional || modifier.optional(),
                repeated: modifier.repeated(),
            }),
            Part::Capture { .. } | Part::Text(_) => {}
            Part::Group { parts, modifier } => {
                collect_params(parts, optional || modifier.optional(), out);
            }
        }
    }
}

fn escape(text: &str) -> String {
    regex_syntax::escape(text)
}

/// The name of the regex group that captures the parameter `name`: the
/// name itself, unless the regex engine can't take it as one, as for an
/// emoji, which is then spelled by its code points (`emoji.1F194` for
/// `:🆔`). A Skate name never holds a `.`, so the two can't meet.
pub fn group_name(name: &str) -> std::borrow::Cow<'_, str> {
    if name.chars().all(|c| c == '_' || c.is_alphanumeric()) {
        return std::borrow::Cow::Borrowed(name);
    }
    let points: Vec<String> = name.chars().map(|c| format!("{:X}", c as u32)).collect();
    std::borrow::Cow::Owned(format!("emoji.{}", points.join(".")))
}

fn write_parts(parts: &[Part], out: &mut String) {
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(&escape(text)),
            Part::Capture {
                name,
                regex,
                wildcard,
                prefix,
                modifier,
            } => {
                let inner = match (regex, wildcard) {
                    (Some(regex), _) => format!("(?:{regex})"),
                    (None, true) => String::from(".*"),
                    (None, false) => String::from("[^/]+"),
                };
                let prefix = escape(prefix);
                // A repeated parameter captures every repetition, slashes
                // and all, and the runtime splits it.
                let body = if modifier.repeated() {
                    format!("{inner}(?:{prefix}{inner})*")
                } else {
                    inner
                };
                let captured = match name {
                    Some(name) => format!("(?<{}>{body})", group_name(name)),
                    None => format!("(?:{body})"),
                };
                if modifier.optional() {
                    let _ = write!(out, "(?:{prefix}{captured})?");
                } else {
                    let _ = write!(out, "{prefix}{captured}");
                }
            }
            Part::Group { parts, modifier } => {
                out.push_str("(?:");
                write_parts(parts, out);
                out.push(')');
                out.push_str(modifier.suffix());
            }
        }
    }
}

/// A literal as a browser sends it in a path, which is how it's matched
/// and filled: text beyond ASCII in NFC, percent-encoded as UTF-8
/// (`café` is `caf%C3%A9`). ASCII stays as written.
fn encode_literal(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    if text.is_ascii() {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.nfc() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// Percent-encodes a value for one path segment: everything but the
/// characters a segment may hold as they are (RFC 3986 `pchar`).
pub fn encode_segment(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        let plain = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
            );
        if plain {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn fill_parts(
    parts: &[Part],
    value: &dyn Fn(&str) -> Vec<String>,
    out: &mut String,
) -> Result<(), String> {
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Capture { name: None, .. } => {
                return Err(
                    "the pattern has a part with no name (`*` or `(…)`), which no value can fill"
                        .into(),
                );
            }
            Part::Capture {
                name: Some(name),
                prefix,
                modifier,
                ..
            } => {
                let values = value(name);
                if values.is_empty() {
                    if modifier.optional() {
                        continue;
                    }
                    if modifier.repeated() {
                        return Err(format!(
                            "`{name}` is an empty array, and `:{name}+` needs at least one value; {CHECK_FIRST}"
                        ));
                    }
                    return Err(format!("`{name}` has no value"));
                }
                for v in &values {
                    refuse_segment(name, v, modifier.repeated())?;
                    out.push_str(prefix);
                    out.push_str(&encode_segment(v));
                }
            }
            Part::Group { parts, modifier } => {
                let mut inner = String::new();
                match fill_parts(parts, value, &mut inner) {
                    Ok(()) => out.push_str(&inner),
                    Err(_) if modifier.optional() && !names_given(parts, value) => {}
                    Err(error) => return Err(error),
                }
            }
        }
    }
    Ok(())
}

/// What a refusal to fill says to do.
const CHECK_FIRST: &str =
    "check the value where it's chosen (such as at sign-up), so it never reaches a link";

/// A value whose segment wouldn't lead to the route it fills: `''`,
/// which makes an empty segment, and `.` or `..`, which a browser
/// resolves away (percent-encoding can't stop it: `%2E%2E` is `..` too).
fn refuse_segment(name: &str, value: &str, item: bool) -> Result<(), String> {
    let why = match value {
        "" => "an empty segment makes a link the route doesn't match",
        "." => "a browser reads `.` as the folder it's in, so the link would lead elsewhere",
        ".." => "a browser reads `..` as the folder above, so the link would lead elsewhere",
        _ => return Ok(()),
    };
    let holds = if item { "holds" } else { "is" };
    Err(format!(
        "`{name}` {holds} {value:?}, and {why}; {CHECK_FIRST}"
    ))
}

fn names_given(parts: &[Part], value: &dyn Fn(&str) -> Vec<String>) -> bool {
    parts.iter().any(|part| match part {
        Part::Capture {
            name: Some(name), ..
        } => !value(name).is_empty(),
        Part::Group { parts, .. } => names_given(parts, value),
        _ => false,
    })
}

/// A piece of one expanded shape: text, or a capture.
#[derive(Debug, Clone)]
enum Piece {
    Text(String),
    /// A capture's kind: its constraint, `None` for a plain parameter.
    Param(Option<String>),
    /// A wildcard or a repeated parameter: one or more segments.
    Rest,
}

/// Every way of including or leaving out optional parts. A pattern with
/// too many is capped at about 256 shapes, which weakens the conflict
/// check; `capped` says that, or that a group repeats, for a router that
/// can't index a shape it wasn't given.
fn expand(parts: &[Part], pieces: &mut Vec<Vec<Piece>>, capped: &mut bool) {
    for part in parts {
        match part {
            Part::Text(text) => {
                for p in pieces.iter_mut() {
                    p.push(Piece::Text(text.clone()));
                }
            }
            Part::Capture {
                regex,
                wildcard,
                prefix,
                modifier,
                ..
            } => {
                let piece = if *wildcard || modifier.repeated() {
                    Piece::Rest
                } else {
                    Piece::Param(regex.clone())
                };
                let mut with: Vec<Vec<Piece>> = pieces
                    .iter()
                    .map(|p| {
                        let mut p = p.clone();
                        p.push(Piece::Text(prefix.clone()));
                        p.push(piece.clone());
                        p
                    })
                    .collect();
                if modifier.optional() && pieces.len() < 256 {
                    pieces.append(&mut with);
                } else {
                    *capped |= modifier.optional();
                    *pieces = with;
                }
            }
            Part::Group { parts, modifier } => {
                let mut with = pieces.clone();
                expand(parts, &mut with, capped);
                // A repeated group (`{/x}+`) is listed once, which the
                // conflict check accepts and a router can't.
                *capped |= modifier.repeated();
                if modifier.optional() && pieces.len() < 256 {
                    pieces.append(&mut with);
                } else {
                    *capped |= modifier.optional();
                    *pieces = with;
                }
            }
        }
    }
}

/// One segment of a pattern's shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Text the path's segment must be, as written (raw, not decoded).
    Literal(String),
    /// A parameter's segment, by its kind: the constraint, or the whole
    /// segment's shape when text sits beside the parameter.
    Param(Option<String>),
    Rest,
}

fn segments(pieces: &[Piece]) -> Vec<Segment> {
    // Each segment as text and the captures in it.
    let mut segs: Vec<(String, Vec<Piece>)> = vec![(String::new(), Vec::new())];
    for piece in pieces {
        match piece {
            Piece::Text(text) => {
                for c in text.chars() {
                    if c == '/' {
                        segs.push((String::new(), Vec::new()));
                    } else {
                        let last = segs.last_mut().expect("one segment at least");
                        last.0.push(c);
                    }
                }
            }
            other => {
                let last = segs.last_mut().expect("one segment at least");
                last.0.push('\u{0}');
                last.1.push(other.clone());
            }
        }
    }
    // The leading `/` makes an empty first segment.
    if segs
        .first()
        .is_some_and(|(t, c)| t.is_empty() && c.is_empty())
    {
        segs.remove(0);
    }
    segs.into_iter()
        .map(|(text, captures)| match captures.as_slice() {
            [] => Segment::Literal(text),
            _ if captures.iter().any(|c| matches!(c, Piece::Rest)) => Segment::Rest,
            [Piece::Param(constraint)] if text == "\u{0}" => Segment::Param(constraint.clone()),
            _ => Segment::Param(Some(format!("{text:?}{captures:?}"))),
        })
        .collect()
}

enum Rel {
    Disjoint,
    Equal,
    More,
    Less,
    Incomparable,
}

fn compare(a: &[Segment], b: &[Segment]) -> Rel {
    let mut more = false;
    let mut less = false;
    let mut i = 0;
    loop {
        match (a.get(i), b.get(i)) {
            (None, None) => break,
            (Some(Segment::Rest), Some(Segment::Rest)) => break,
            (Some(Segment::Rest), Some(_)) => {
                less = true;
                break;
            }
            (Some(_), Some(Segment::Rest)) => {
                more = true;
                break;
            }
            (None, Some(_)) | (Some(_), None) => return Rel::Disjoint,
            (Some(x), Some(y)) => match (x, y) {
                (Segment::Literal(p), Segment::Literal(q)) if p == q => {}
                (Segment::Literal(_), Segment::Literal(_)) => return Rel::Disjoint,
                (Segment::Literal(_), Segment::Param(_)) => more = true,
                (Segment::Param(_), Segment::Literal(_)) => less = true,
                (Segment::Param(p), Segment::Param(q)) if p == q => {}
                (Segment::Param(_), Segment::Param(_)) => return Rel::Incomparable,
                _ => unreachable!("rests are handled above"),
            },
        }
        i += 1;
    }
    match (more, less) {
        (false, false) => Rel::Equal,
        (true, false) => Rel::More,
        (false, true) => Rel::Less,
        (true, true) => Rel::Incomparable,
    }
}

/// Every pair of `patterns` that some path could match both of, by
/// their places, the earlier first, with perhaps a few that none could:
/// what a conflict check compares, instead of every pair. Patterns are
/// put in buckets segment by segment, as a tree of routes would hold
/// them: two whose shapes part at a literal segment are never compared,
/// so a table of a thousand routes under different first segments makes
/// few pairs. A pattern whose shapes can't all be listed is paired with
/// every other.
pub fn find_overlapping(patterns: &[&Pattern]) -> Vec<(usize, usize)> {
    let mut found = std::collections::HashSet::new();
    let mut listed: Vec<Vec<Vec<Segment>>> = Vec::with_capacity(patterns.len());
    let mut unlisted = Vec::new();
    for (i, pattern) in patterns.iter().enumerate() {
        match pattern.shapes() {
            Some(shapes) => listed.push(shapes),
            None => {
                unlisted.push(i);
                listed.push(Vec::new());
            }
        }
    }
    for &i in &unlisted {
        for j in 0..patterns.len() {
            if i != j {
                found.insert((i.min(j), i.max(j)));
            }
        }
    }
    let shapes: Vec<(usize, &[Segment])> = listed
        .iter()
        .enumerate()
        .flat_map(|(i, shapes)| shapes.iter().map(move |shape| (i, shape.as_slice())))
        .collect();
    pair_shapes(&shapes, &mut found);
    let mut found: Vec<(usize, usize)> = found.into_iter().collect();
    found.sort_unstable();
    found
}

/// Adds to `found` every pair of patterns among `shapes` (each a
/// pattern's place and the rest of one of its shapes, from the same
/// segment on) whose shapes a path could follow both of from here.
fn pair_shapes(
    shapes: &[(usize, &[Segment])],
    found: &mut std::collections::HashSet<(usize, usize)>,
) {
    if shapes.len() < 2 {
        return;
    }
    let mut pair = |a: usize, b: usize| {
        if a != b {
            found.insert((a.min(b), a.max(b)));
        }
    };
    let mut ended = Vec::new();
    let mut params = Vec::new();
    let mut kinds: Vec<(&Option<String>, Vec<usize>)> = Vec::new();
    let mut literals: std::collections::HashMap<&str, Vec<(usize, &[Segment])>> =
        std::collections::HashMap::new();
    for &(i, shape) in shapes {
        match shape.split_first() {
            None => ended.push(i),
            // The rest of the path, whatever it is: every shape here.
            Some((Segment::Rest, _)) => {
                for &(j, _) in shapes {
                    pair(i, j);
                }
            }
            Some((Segment::Param(kind), after)) => {
                params.push((i, after));
                match kinds.iter_mut().find(|(k, _)| *k == kind) {
                    Some((_, places)) => places.push(i),
                    None => kinds.push((kind, vec![i])),
                }
            }
            Some((Segment::Literal(text), after)) => {
                literals.entry(text.as_str()).or_default().push((i, after));
            }
        }
    }
    for (at, &a) in ended.iter().enumerate() {
        for &b in &ended[at + 1..] {
            pair(a, b);
        }
    }
    // Two kinds of parameter at one position conflict whatever follows
    // (the strict rule), so they're compared here.
    for (at, (_, some)) in kinds.iter().enumerate() {
        for (_, others) in &kinds[at + 1..] {
            for &a in some {
                for &b in others {
                    pair(a, b);
                }
            }
        }
    }
    // A parameter takes any segment, so it goes on with every literal's
    // shapes as well as with the other parameters'.
    pair_shapes(&params, found);
    for bucket in literals.into_values() {
        if params.is_empty() {
            pair_shapes(&bucket, found);
        } else {
            let mut both = bucket;
            both.extend(params.iter().copied());
            pair_shapes(&both, found);
        }
    }
}

/// Whether some path could match two of these shapes: one pattern's, as
/// [`Pattern::shapes`] gives them. Most patterns' shapes can't
/// (`/posts{/:slug}?` is one segment or two); `/docs{/v1}?/*`'s can.
pub fn shapes_overlap(shapes: &[Vec<Segment>]) -> bool {
    shapes.iter().enumerate().any(|(i, a)| {
        shapes[i + 1..]
            .iter()
            .any(|b| !matches!(compare(a, b), Rel::Disjoint))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_is_fixed_segments_joined_before_the_pattern() {
        assert_eq!(check_prefix("/admin"), Ok(()));
        assert_eq!(check_prefix("/api/v1"), Ok(()));
        assert_eq!(check_prefix(""), Err(PrefixProblem::Empty));
        assert_eq!(check_prefix("admin"), Err(PrefixProblem::NoLeadingSlash));
        assert_eq!(check_prefix("/admin/"), Err(PrefixProblem::TrailingSlash));
        assert_eq!(check_prefix("/"), Err(PrefixProblem::TrailingSlash));
        assert_eq!(
            check_prefix("/orgs/:org/x"),
            Err(PrefixProblem::Varying(6..10))
        );
        assert_eq!(check_prefix("/files/*"), Err(PrefixProblem::Varying(7..8)));
        assert_eq!(join_prefix("/admin", "/users"), "/admin/users");
        // A group's root is the prefix itself, with no slash added.
        assert_eq!(join_prefix("/admin", "/"), "/admin");
        assert_eq!(join_prefix("/admin", "/feed{/}?"), "/admin/feed{/}?");
        assert_eq!(join_prefix("", "/"), "/");
        assert_eq!(join_prefix("", "/users"), "/users");
    }

    #[test]
    fn shapes_list_every_way_a_path_can_look() {
        use Segment::{Literal, Param, Rest};
        let lit = |text: &str| Literal(text.to_string());
        assert_eq!(
            p("/posts{/:slug}?").shapes(),
            Some(vec![vec![lit("posts")], vec![lit("posts"), Param(None)]])
        );
        assert_eq!(
            p("/").shapes(),
            Some(vec![vec![lit("")]]),
            "the root is one empty segment, as the path `/` is"
        );
        assert_eq!(
            p("/entries{/}?").shapes(),
            Some(vec![vec![lit("entries")], vec![lit("entries"), lit("")]])
        );
        assert_eq!(
            p("/n/:id(\\d+)/*").shapes(),
            Some(vec![vec![
                lit("n"),
                Param(Some("[0-9]+".to_string())),
                Rest
            ]])
        );
        // A repeated group matches any number of times, which no list of
        // shapes holds; nine optional parts are 512 shapes.
        assert_eq!(p("/a{/b}+").shapes(), None);
        assert_eq!(
            p("/a{/b}?{/c}?{/d}?{/e}?{/f}?{/g}?{/h}?{/i}?")
                .shapes()
                .map(|s| s.len()),
            Some(256)
        );
        assert_eq!(
            p("/a{/b}?{/c}?{/d}?{/e}?{/f}?{/g}?{/h}?{/i}?{/j}?").shapes(),
            None
        );
    }

    #[test]
    fn some_patterns_have_shapes_one_path_can_take_twice() {
        let overlap = |source: &str| shapes_overlap(&p(source).shapes().unwrap());
        assert!(!overlap("/posts{/:slug}?"));
        assert!(!overlap("/tags/:tag*"));
        assert!(!overlap("/entries{/}?"));
        // `/docs/v1/intro` is both `/docs/*` and `/docs/v1/*`.
        assert!(overlap("/docs{/v1}?/*"));
    }

    fn p(source: &str) -> Pattern {
        parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"))
    }

    #[test]
    fn params_and_their_shapes() {
        let params = p("/posts/:year(\\d+)/:slug?/{tags/:tag+}?").params();
        let shown: Vec<(&str, bool, bool)> = params
            .iter()
            .map(|p| (p.name.as_str(), p.optional, p.repeated))
            .collect();
        assert_eq!(
            shown,
            [
                ("year", false, false),
                ("slug", true, false),
                ("tag", true, true)
            ]
        );
        // The regex the runtime matches with is valid for the engine.
        assert!(regex_syntax::parse(&p("/posts/:year(\\d+)/:slug?/{tags/:tag+}?").regex()).is_ok());
    }

    /// A parameter's name is a Skate name in any script, composed as the
    /// field it fills is. The case that runs is
    /// `corpus/features/unicode_names`.
    #[test]
    fn a_parameter_is_named_in_any_script() {
        let names = |source: &str| -> Vec<String> {
            p(source).params().into_iter().map(|p| p.name).collect()
        };
        assert_eq!(names("/u/:名前"), ["名前"]);
        // Written with `e` and a separate accent, read composed.
        assert_eq!(names("/u/:pre\u{301}nom"), ["pr\u{e9}nom"]);
        assert!(regex_syntax::parse(&p("/u/:名前/:pre\u{301}nom").regex()).is_ok());
        // Full-width letters can't name one, and the error says why.
        let error = parse("/u/:ｉｄ").expect_err("not a name");
        assert_eq!(
            error.message,
            "`:ｉｄ` can't name a parameter: it is written with full-width letters (`ｉ` for `i`)"
        );
        // A digit can't start one, in any script.
        assert!(parse("/u/:1d").is_err());
    }

    #[test]
    fn the_regex_keeps_a_parameter_inside_its_segment() {
        assert_eq!(p("/entries/:id").regex(), "^/entries/(?<id>[^/]+)$");
        // An emoji can't name a regex group, so it's spelled by its code
        // points; a name in any script is itself.
        assert_eq!(p("/u/:🆔").regex(), "^/u/(?<emoji.1F194>[^/]+)$");
        assert_eq!(p("/u/:prénom").regex(), "^/u/(?<prénom>[^/]+)$");
        assert_eq!(p("/posts/:slug?").regex(), "^/posts(?:/(?<slug>[^/]+))?$");
        assert_eq!(p("/n/:id(\\d+)").regex(), "^/n/(?<id>(?:[0-9]+))$");
    }

    #[test]
    fn mistakes_are_reported_where_they_are() {
        let error = parse("/entries/:").unwrap_err();
        assert_eq!(error.at, 9);
        assert!(parse("entries").is_err());
        assert!(parse("/a/:id/:id").unwrap_err().message.contains("twice"));
        assert!(parse("/a/:id((?=x))").is_err());
        assert!(
            parse("/a/:id((x))")
                .unwrap_err()
                .message
                .contains("capture")
        );
        assert!(parse("/a/{b").is_err());
        assert!(parse("/a?").is_err());
    }

    #[test]
    fn a_literal_beyond_ascii_is_matched_as_a_browser_sends_it() {
        // `café` written precomposed and decomposed (`e` and U+0301)
        // are one literal, in NFC, as a browser encodes it.
        for source in ["/caf\u{E9}/:id", "/cafe\u{301}/:id"] {
            let pattern = p(source);
            let regex = regex::Regex::new(&pattern.regex()).expect("a regex");
            assert!(regex.is_match("/caf%C3%A9/7"), "{source}");
            assert!(!regex.is_match("/caf\u{E9}/7"), "{source}");
            assert!(!regex.is_match("/cafe%CC%81/7"), "{source}");
            assert_eq!(
                pattern.fill(&|_| vec!["7".to_string()]),
                Ok("/caf%C3%A9/7".to_string())
            );
        }
        assert_eq!(p("/a.b-c_d~").fill(&|_| Vec::new()), Ok("/a.b-c_d~".into()));
    }

    #[test]
    fn fill_encodes_each_value() {
        let pattern = p("/entries/:id/:name?");
        let filled = pattern
            .fill(&|name| match name {
                "id" => vec!["7".into()],
                _ => vec![],
            })
            .unwrap();
        assert_eq!(filled, "/entries/7");
        let filled = pattern
            .fill(&|name| match name {
                "id" => vec!["a/b".into()],
                _ => vec!["x y".into()],
            })
            .unwrap();
        assert_eq!(filled, "/entries/a%2Fb/x%20y");
        assert!(p("/files/*").fill(&|_| vec![]).is_err());
    }

    #[test]
    fn fill_refuses_a_segment_that_would_not_lead_back() {
        let one = p("/names/:name");
        for bad in ["", ".", ".."] {
            let error = one.fill(&|_| vec![bad.to_string()]).unwrap_err();
            assert!(
                error.starts_with(&format!("`name` is {bad:?}, and ")),
                "{error}"
            );
        }
        // Dots inside a value are a name like any other.
        assert_eq!(
            one.fill(&|_| vec!["...".into()]),
            Ok("/names/...".to_string())
        );
        assert_eq!(
            one.fill(&|_| vec![".a".into()]),
            Ok("/names/.a".to_string())
        );
        let many = p("/tags/:tag+");
        let error = many.fill(&|_| vec!["a".into(), "..".into()]).unwrap_err();
        assert!(error.starts_with("`tag` holds \"..\", and "), "{error}");
        let error = many.fill(&|_| vec![]).unwrap_err();
        assert!(error.starts_with("`tag` is an empty array"), "{error}");
        let any = p("/tags/:tag*");
        assert_eq!(any.fill(&|_| vec![]), Ok("/tags".to_string()));
        assert!(any.fill(&|_| vec![String::new()]).is_err());
        // An optional parameter given a value is checked as any other.
        assert!(p("/posts/:slug?").fill(&|_| vec![".".into()]).is_err());
    }

    #[test]
    fn a_literal_beats_a_parameter_whatever_the_order() {
        let literal = p("/entries/new");
        let param = p("/entries/:id");
        assert_eq!(literal.relation(&param), Relation::MoreSpecific);
        assert_eq!(param.relation(&literal), Relation::LessSpecific);
        assert_eq!(
            p("/files/:name").relation(&p("/files/*")),
            Relation::MoreSpecific
        );
        assert_eq!(p("/a").relation(&p("/b")), Relation::Disjoint);
        assert_eq!(p("/a/:x").relation(&p("/a/:x/b")), Relation::Disjoint);
    }

    #[test]
    fn two_kinds_of_parameter_at_one_position_conflict() {
        assert_eq!(
            p("/entries/:id").relation(&p("/entries/:slug")),
            Relation::Conflict
        );
        assert_eq!(
            p("/entries/:id(\\d+)").relation(&p("/entries/:slug")),
            Relation::Conflict
        );
        // A path both match, with each more specific somewhere.
        assert_eq!(p("/:a/b").relation(&p("/a/:b")), Relation::Conflict);
        assert_eq!(p("/x").relation(&p("/x")), Relation::Conflict);
    }

    #[test]
    fn optional_parts_are_judged_in_every_shape() {
        // `/posts` is one of `/posts/:slug?`'s shapes, so a literal
        // `/posts` is more specific there and disjoint elsewhere.
        assert_eq!(
            p("/posts").relation(&p("/posts/:slug?")),
            Relation::MoreSpecific
        );
    }

    /// Every pair of `patterns` some path could match both of, comparing
    /// every pair: what [`find_overlapping`] must never miss.
    fn overlapping_by_every_pair(patterns: &[Pattern]) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        for later in 0..patterns.len() {
            for earlier in 0..later {
                if patterns[later].relation(&patterns[earlier]) != Relation::Disjoint {
                    found.push((earlier, later));
                }
            }
        }
        found
    }

    fn conflicts(patterns: &[Pattern], pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
        pairs
            .iter()
            .copied()
            .filter(|&(a, b)| patterns[b].relation(&patterns[a]) == Relation::Conflict)
            .collect()
    }

    /// The pairs found by segment hold every pair that overlaps, so they
    /// find the same conflicts as comparing every pair: on tables of
    /// each kind a router meets, and on patterns built at random from
    /// pieces that overlap in every way (literals, parameters with and
    /// without constraints, text beside a parameter, optional parts,
    /// wildcards, repeats and a repeated group, which can't be listed).
    #[test]
    fn pairs_found_by_segment_find_the_conflicts_every_pair_does() {
        let mut tables: Vec<Vec<String>> = vec![
            (0..200)
                .map(|i| match i % 5 {
                    0 => format!("/section{i}/list"),
                    1 => format!("/section{i}/items/:id"),
                    2 => format!("/section{i}/:owner/items/:id"),
                    3 => format!("/section{i}/by-year/:year(\\d{{4}})"),
                    _ => format!("/section{i}/files/*"),
                })
                .collect(),
            (0..200).map(|i| format!("/assets/chunk{i}.js")).collect(),
            (0..200)
                .map(|i| match i % 4 {
                    0 => format!("/:tenant/r{i}"),
                    1 => format!("/:tenant/r{i}/:id"),
                    2 => format!("/:tenant/r{i}/:id/edit"),
                    _ => format!("/api/r{i}/:id"),
                })
                .chain([
                    "/:tenant/r1/:id(\\d+)".into(),
                    "/api/r3/:slug([a-z]+)".into(),
                ])
                .collect(),
            [
                "/",
                "/*",
                "/posts{/:slug}?",
                "/posts/:slug",
                "/posts/new",
                "/docs{/v1}?/*",
                "/docs/:version/*",
                "/a{/b}+",
                "/a/b",
                "/a/:x",
                "/files/:rest+",
                "/files/:id(\\d+)",
                "/files/v-:id",
                "/feed{/}?",
                "/feed",
            ]
            .map(String::from)
            .to_vec(),
        ];
        // A small generator, so the tables are the same on every run.
        let mut seed: u64 = 173;
        let mut next = |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        let pieces = [
            "/a",
            "/b",
            "/:x",
            "/:y(\\d+)",
            "/v-:z",
            "{/:o}?",
            "{/c}?",
            "/*",
            "/:r+",
            "{/d}+",
        ];
        for _ in 0..40 {
            let table = (0..30)
                .map(|_| {
                    let parts = 1 + next(4);
                    let mut source = String::new();
                    for part in 0..parts {
                        // A path starts with `/`, and each parameter
                        // gets a name of its own.
                        let piece = pieces[next(if part == 0 { 5 } else { pieces.len() })];
                        let named = piece
                            .replace(":x", &format!(":x{part}"))
                            .replace(":y", &format!(":y{part}"))
                            .replace(":z", &format!(":z{part}"))
                            .replace(":o", &format!(":o{part}"))
                            .replace(":r", &format!(":r{part}"));
                        source.push_str(&named);
                    }
                    source
                })
                .filter(|source: &String| parse(source).is_ok())
                .collect();
            tables.push(table);
        }
        for (at, table) in tables.iter().enumerate() {
            let patterns: Vec<Pattern> = table.iter().map(|s| p(s)).collect();
            let shown: Vec<&Pattern> = patterns.iter().collect();
            let by_segment = find_overlapping(&shown);
            let every = overlapping_by_every_pair(&patterns);
            for pair in &every {
                assert!(
                    by_segment.contains(pair),
                    "table {at}: `{}` and `{}` overlap, and weren't paired",
                    table[pair.0],
                    table[pair.1]
                );
            }
            let mut all_pairs: Vec<(usize, usize)> = (0..patterns.len())
                .flat_map(|b| (0..b).map(move |a| (a, b)))
                .collect();
            all_pairs.sort_unstable();
            assert_eq!(
                conflicts(&patterns, &by_segment),
                conflicts(&patterns, &all_pairs),
                "table {at}"
            );
        }
        // The tables of a router's kind pair far fewer than every pair,
        // and the random ones do find conflicts to agree on.
        let first: Vec<Pattern> = tables[0].iter().map(|s| p(s)).collect();
        let shown: Vec<&Pattern> = first.iter().collect();
        assert!(find_overlapping(&shown).len() < 10);
        let found: usize = tables[4..]
            .iter()
            .map(|table| {
                let patterns: Vec<Pattern> = table.iter().map(|s| p(s)).collect();
                let shown: Vec<&Pattern> = patterns.iter().collect();
                conflicts(&patterns, &find_overlapping(&shown)).len()
            })
            .sum();
        assert!(found > 40, "only {found} conflicts in the random tables");
    }
}
