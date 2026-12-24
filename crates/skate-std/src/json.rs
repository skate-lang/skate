//! `@skate.json`: JSON text read into values of a type, or into `Json`
//! values, and values written as JSON text.
//!
//! Text is parsed into a `Json` tree first ([`parse`]), then a typed
//! decode reads the tree ([`decode`]). The parser is strict: RFC 8259
//! JSON only, no duplicate member names, nesting at most [`DEPTH`] deep.

use std::cell::Cell;

use indexmap::IndexMap;
use rust_decimal::Decimal;
use skate_bytecode::{FunctionId, Layout, TypeDesc, Width};
use skate_vm::{Args, Json, Key, Narrowing, Trap, Value, Vm, written_fields};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.json.Json.decode", json_decode),
    ("@skate.json.Json.encode", json_encode),
    ("@skate.json.Json.fromData", json_from),
    ("@skate.json.Json.get", get),
    ("@skate.json.Json.at", at),
    ("@skate.json.Json.readAs", read_as),
    ("@skate.json.Json.keys", keys),
    ("@skate.json.Json.isNull", is_null),
    ("@skate.json.InvalidJson.message", invalid_json_message),
];

/// How deep arrays and objects may nest, read or written: as deep as
/// any walk over a value goes ([`skate_vm::depth`]), so every `Json`
/// value, whether read or made by `Json.fromData`, can be walked whole.
const DEPTH: usize = skate_vm::depth::MAX_DEPTH;

/// Why text isn't JSON, and where: the byte offset.
#[derive(Debug, PartialEq)]
pub struct Invalid {
    at: usize,
    reason: String,
}

/// JSON text as a `Json` value, without checking the run's limits: for
/// text written from values the run already holds (read back from
/// `Json.encode`). Text from outside, a request's body or a database's
/// JSON column, goes through [`parse_within`].
pub fn parse(text: &str) -> Result<Value, Invalid> {
    parse_checked(text, None).map_err(|stop| match stop {
        Stop::Invalid(invalid) => invalid,
        Stop::Limit(_) => unreachable!("nothing checks the limits"),
    })
}

/// JSON text as a `Json` value, checking the run's limits as the tree
/// grows: the tree is many times the size of its text (a node for each
/// `1,`), so a large text stops near the memory limit rather than once
/// it's parsed whole.
pub(crate) fn parse_within(vm: &Vm<'_>, text: &str) -> Result<Result<Value, Invalid>, Trap> {
    let check = |pending: usize| {
        vm.check_limits()?;
        vm.room_for(pending)
    };
    match parse_checked(text, Some(&check)) {
        Ok(value) => Ok(Ok(value)),
        Err(Stop::Invalid(invalid)) => Ok(Err(invalid)),
        Err(Stop::Limit(trap)) => Err(trap),
    }
}

/// Why parsing stopped: the text isn't JSON, or the run reached a limit.
enum Stop {
    Invalid(Invalid),
    Limit(Trap),
}

/// How many values are made between two checks of the run's limits,
/// by the parser and by the typed decode after it.
const CHECK_EVERY: usize = 1024;

/// What an object's member takes, besides its name's text: the name and
/// value, and its slot in the hash index.
const MEMBER: usize = size_of::<(String, Value)>() + 2 * size_of::<usize>();

/// Asked, now and then, whether the run has room for the bytes of the
/// arrays and objects still open: they aren't counted until they close.
type Check<'t> = &'t dyn Fn(usize) -> Result<(), Trap>;

fn parse_checked(text: &str, check: Option<Check<'_>>) -> Result<Value, Stop> {
    let mut parser = Parser {
        text,
        bytes: text.as_bytes(),
        at: 0,
        depth: 0,
        check,
        made: 0,
        pending: 0,
        stopped: None,
    };
    let parsed = parse_with(&mut parser);
    match parser.stopped {
        Some(trap) => Err(Stop::Limit(trap)),
        None => parsed.map_err(Stop::Invalid),
    }
}

fn parse_with(parser: &mut Parser<'_>) -> Result<Value, Invalid> {
    let text = parser.text;
    if text.starts_with('\u{feff}') {
        return Err(
            parser.invalid("the text starts with a byte order mark, which JSON doesn't allow")
        );
    }
    parser.space();
    let value = parser.value()?;
    parser.space();
    if parser.at < parser.bytes.len() {
        return Err(parser.invalid(format!(
            "{} after the value: JSON text holds one value",
            parser.shown()
        )));
    }
    Ok(value)
}

struct Parser<'t> {
    text: &'t str,
    bytes: &'t [u8],
    at: usize,
    depth: usize,
    /// Checks the run's limits, every [`CHECK_EVERY`] values.
    check: Option<Check<'t>>,
    made: usize,
    /// The bytes of the items and members of the arrays and objects
    /// still open, which the count doesn't see until each is made.
    pending: usize,
    /// The trap a check gave: parsing stops with it, whatever reason
    /// the parser's own error then gives.
    stopped: Option<Trap>,
}

impl Parser<'_> {
    fn invalid(&self, reason: impl Into<String>) -> Invalid {
        Invalid {
            at: self.at,
            reason: reason.into(),
        }
    }

    /// What's at the current position, for a reason.
    fn shown(&self) -> String {
        match self.text[self.at..].chars().next() {
            None => "the end of the text".to_string(),
            Some(c) if c.is_control() => format!("the character U+{:04X}", c as u32),
            Some(c) => format!("`{c}`"),
        }
    }

    fn space(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.at) {
            self.at += 1;
        }
    }

    fn value(&mut self) -> Result<Value, Invalid> {
        self.made += 1;
        if self.made.is_multiple_of(CHECK_EVERY)
            && let Some(check) = self.check
            // Twice: a growing buffer may have room for as many again.
            && let Err(trap) = check(self.pending.saturating_mul(2))
        {
            self.stopped = Some(trap);
            return Err(self.invalid("stopped at the run's limits"));
        }
        let json = match self.bytes.get(self.at) {
            Some(b'{') => self.nested(Self::object)?,
            Some(b'[') => self.nested(Self::array)?,
            Some(b'"') => Json::String(self.string()?),
            Some(b'-' | b'0'..=b'9') => Json::Number(self.number()?),
            Some(b't') => self.word("true", Json::Bool(true))?,
            Some(b'f') => self.word("false", Json::Bool(false))?,
            Some(b'n') => self.word("null", Json::Null)?,
            Some(b'\'') => {
                return Err(
                    self.invalid("expected a value, found `'`: JSON strings use double quotes")
                );
            }
            _ => return Err(self.invalid(format!("expected a value, found {}", self.shown()))),
        };
        Ok(Value::json(json))
    }

    fn nested(&mut self, read: fn(&mut Self) -> Result<Json, Invalid>) -> Result<Json, Invalid> {
        if self.depth == DEPTH {
            return Err(self.invalid(format!("arrays and objects nest more than {DEPTH} deep")));
        }
        self.depth += 1;
        let json = read(self)?;
        self.depth -= 1;
        Ok(json)
    }

    fn word(&mut self, word: &str, json: Json) -> Result<Json, Invalid> {
        if self.text[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(json)
        } else {
            Err(self.invalid(format!("expected a value, found {}", self.shown())))
        }
    }

    fn array(&mut self) -> Result<Json, Invalid> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.bytes.get(self.at) == Some(&b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.space();
            if self.bytes.get(self.at) == Some(&b']') {
                return Err(self.invalid("expected a value after `,`: JSON has no trailing commas"));
            }
            items.push(self.value()?);
            self.pending += size_of::<Value>();
            self.space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    self.pending -= items.len() * size_of::<Value>();
                    return Ok(Json::Array(items));
                }
                _ => {
                    return Err(self.invalid(format!(
                        "expected `,` or `]` in the array, found {}",
                        self.shown()
                    )));
                }
            }
        }
    }

    fn object(&mut self) -> Result<Json, Invalid> {
        self.at += 1;
        let mut members = IndexMap::new();
        let mut held = 0;
        self.space();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
            return Ok(Json::Object(members));
        }
        loop {
            self.space();
            match self.bytes.get(self.at) {
                Some(b'"') => {}
                Some(b'}') => {
                    return Err(self
                        .invalid("expected a member name after `,`: JSON has no trailing commas"));
                }
                _ => {
                    return Err(self.invalid(format!(
                        "expected a member name in double quotes, found {}",
                        self.shown()
                    )));
                }
            }
            let start = self.at;
            let name = self.string()?;
            if members.contains_key(&name) {
                self.at = start;
                return Err(self.invalid(format!(
                    "the object has two members named {}",
                    quoted(&name)
                )));
            }
            self.space();
            if self.bytes.get(self.at) != Some(&b':') {
                return Err(self.invalid(format!(
                    "expected `:` after the member name, found {}",
                    self.shown()
                )));
            }
            self.at += 1;
            self.space();
            let value = self.value()?;
            let member = MEMBER + name.len();
            members.insert(name, value);
            self.pending += member;
            held += member;
            self.space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    self.pending -= held;
                    return Ok(Json::Object(members));
                }
                _ => {
                    return Err(self.invalid(format!(
                        "expected `,` or `}}` in the object, found {}",
                        self.shown()
                    )));
                }
            }
        }
    }

    fn string(&mut self) -> Result<String, Invalid> {
        let open = self.at;
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.text[self.at..].chars().next() else {
                self.at = open;
                return Err(self.invalid("the string has no closing `\"`"));
            };
            match c {
                '"' => {
                    self.at += 1;
                    return Ok(out);
                }
                '\\' => out.push(self.escape()?),
                c if c < ' ' => {
                    return Err(self.invalid(format!(
                        "the character U+{:04X} must be escaped in a string{}",
                        c as u32,
                        if c == '\n' { " (as `\\n`)" } else { "" }
                    )));
                }
                c => {
                    out.push(c);
                    self.at += c.len_utf8();
                }
            }
        }
    }

    /// The escape at `\`, moving past it.
    fn escape(&mut self) -> Result<char, Invalid> {
        let c = match self.bytes.get(self.at + 1) {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => return self.unicode(),
            _ => {
                let what: String = self.text[self.at..].chars().take(2).collect();
                return Err(self.invalid(format!(
                    "`{what}` isn't an escape: JSON has `\\\"`, `\\\\`, `\\/`, `\\b`, `\\f`, `\\n`, `\\r`, `\\t`, and `\\uXXXX`"
                )));
            }
        };
        self.at += 2;
        Ok(c)
    }

    /// A `\uXXXX` escape, or two for a character outside the BMP.
    fn unicode(&mut self) -> Result<char, Invalid> {
        let first = self.hex4()?;
        if !(0xD800..0xE000).contains(&first) {
            return char::from_u32(first).ok_or_else(|| self.invalid("not a character"));
        }
        let start = self.at - 6;
        if first < 0xDC00 && self.text[self.at..].starts_with("\\u") {
            let second = self.hex4()?;
            if (0xDC00..0xE000).contains(&second) {
                let c = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                return char::from_u32(c).ok_or_else(|| self.invalid("not a character"));
            }
        }
        self.at = start;
        Err(self.invalid(format!(
            "`\\u{first:04X}` is half of a surrogate pair, without the other half"
        )))
    }

    fn hex4(&mut self) -> Result<u32, Invalid> {
        let digits = self.text.get(self.at + 2..self.at + 6);
        match digits.filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit())) {
            Some(digits) => {
                self.at += 6;
                Ok(u32::from_str_radix(digits, 16).unwrap_or(0))
            }
            None => Err(self.invalid("`\\u` needs four hexadecimal digits")),
        }
    }

    /// A number's text: `-`, digits without a leading zero, then an
    /// optional fraction and exponent.
    fn number(&mut self) -> Result<String, Invalid> {
        let start = self.at;
        let digits = |p: &mut Self| {
            let from = p.at;
            while p.bytes.get(p.at).is_some_and(u8::is_ascii_digit) {
                p.at += 1;
            }
            p.at - from
        };
        if self.bytes[self.at] == b'-' {
            self.at += 1;
        }
        let whole = self.at;
        match digits(self) {
            0 => return Err(self.invalid(format!("expected a digit, found {}", self.shown()))),
            n if n > 1 && self.bytes[whole] == b'0' => {
                self.at = whole;
                return Err(self.invalid(
                    "a number can't start with `0` unless it's `0` itself or a fraction (`0.5`)",
                ));
            }
            _ => {}
        }
        if self.bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            if digits(self) == 0 {
                return Err(self.invalid(format!(
                    "expected a digit after `.`, found {}",
                    self.shown()
                )));
            }
        }
        if let Some(b'e' | b'E') = self.bytes.get(self.at) {
            self.at += 1;
            if let Some(b'+' | b'-') = self.bytes.get(self.at) {
                self.at += 1;
            }
            if digits(self) == 0 {
                return Err(self.invalid(format!(
                    "expected a digit in the exponent, found {}",
                    self.shown()
                )));
            }
        }
        Ok(self.text[start..self.at].to_string())
    }
}

/// Line and column, from 1 (the column in characters), of a byte offset.
pub(crate) fn position(text: &str, at: usize) -> (i64, i64) {
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line as i64, column as i64)
}

fn invalid_json(vm: &Vm<'_>, text: &str, invalid: Invalid) -> Value {
    let (line, column) = position(text, invalid.at);
    let error = vm.std_record(
        "InvalidJson",
        &[
            ("line", Value::Int(line)),
            ("column", Value::Int(column)),
            ("reason", Value::str(invalid.reason)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// What a decode found wrong: every issue, as `(path, reason)`, up to
/// `max`; `truncated` once one more was found than `max` allows, after
/// which the decode stops looking.
pub struct Issues {
    pub list: Vec<(String, String)>,
    max: Option<usize>,
    pub truncated: bool,
}

impl Issues {
    pub fn new(max: Option<usize>) -> Self {
        Issues {
            list: Vec::new(),
            max,
            truncated: false,
        }
    }

    pub fn push(&mut self, path: impl Into<String>, reason: impl Into<String>) {
        if self.max.is_some_and(|max| self.list.len() >= max) {
            self.truncated = true;
            return;
        }
        self.list.push((path.into(), reason.into()));
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && !self.truncated
    }
}

/// A decoder's `maxIssues` argument: `null` for no limit. Fewer than one
/// would report nothing while still failing, so it's refused.
pub fn max_issues(value: &Value) -> Result<Option<usize>, Trap> {
    match value {
        Value::Null => Ok(None),
        Value::Int(n) if *n >= 1 => Ok(Some(usize::try_from(*n).unwrap_or(usize::MAX))),
        Value::Int(n) => Err(panic(format!(
            "`maxIssues` is {n}: a decoder reports at least one issue, or `null` for every one"
        ))),
        _ => Err(wrong("`maxIssues` that isn't an integer")),
    }
}

/// A failed `Result` of the standard error type `type_name`
/// (`DecodeError`, or `InvalidBody` for a request's body) holding the
/// issues.
pub fn issues_failure(vm: &Vm<'_>, type_name: &str, issues: Issues) -> Value {
    Value::failure(issues_record(vm, None, type_name, issues), Vec::new())
}

/// The error record itself: of the record type `ty` when one is given
/// (a `Validator`'s `check` names it), else of the standard type named.
fn issues_record(vm: &Vm<'_>, ty: Option<&TypeDesc>, type_name: &str, issues: Issues) -> Value {
    let list = issues
        .list
        .into_iter()
        .map(|(path, reason)| {
            vm.std_record(
                "Issue",
                &[("path", Value::str(path)), ("reason", Value::str(reason))],
            )
        })
        .collect();
    let values = [
        ("issues", Value::array(list)),
        ("truncated", Value::Bool(issues.truncated)),
    ];
    match ty {
        Some(TypeDesc::Record { tag, .. }) => {
            let code = vm.code();
            let layout = &code.layouts[usize::from(tag.0)];
            let fields = layout
                .fields
                .iter()
                .map(|f| {
                    let name = &code.fields[usize::from(f.0)];
                    values
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default()
                })
                .collect();
            Value::record(tag.0, fields)
        }
        _ => vm.std_record(type_name, &values),
    }
}

/// `text` read as a value of `ty`: the value, or a failed `Result` (an
/// `InvalidJson`, or a `DecodeError` holding every issue); or the trap,
/// when the run reaches a limit while the text is read.
pub fn decode_text(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    text: &str,
    max: Option<usize>,
) -> Result<Result<Value, Failed>, Trap> {
    Ok(match parse_within(vm, text)? {
        Ok(json) => read(vm, ty, &json, Source::Json, Paths::Pointer, max)?.map_err(Failed::Issues),
        Err(invalid) => Err(Failed::Invalid(invalid_json(vm, text, invalid))),
    })
}

/// Why a decode of text failed: the text wasn't JSON (the failed
/// `Result` is ready), or its value didn't fit (the issues, for the
/// caller to put in the error it fails with).
pub enum Failed {
    Invalid(Value),
    Issues(Issues),
}

/// A `Json` tree already in hand, read as a value of `ty`: what
/// `decode_text` does once it has parsed. A form uses it, having built
/// its tree from the form's fields; a `multipart` one's files are
/// `FormFile` values in the tree, which only a `FormFile` field takes.
pub fn decode_form(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
    multipart: bool,
    max: Option<usize>,
) -> Result<Result<Value, Issues>, Trap> {
    let from = if multipart {
        Source::Multipart
    } else {
        Source::Form
    };
    read(vm, ty, value, from, Paths::Pointer, max)
}

/// A URL's query read into a type, as a form is (text read as the
/// field's type, a repeated name filling an array), with issues named by
/// the parameters: a query is no document to point into.
pub fn decode_query(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
    max: Option<usize>,
) -> Result<Result<Value, Issues>, Trap> {
    read(vm, ty, value, Source::Query, Paths::Names, max)
}

/// A route's values, read from text into the parameters' type: a
/// repeated parameter arrives as an array, an absent optional one as
/// `null`. Paths in issues are the parameters' names.
pub fn decode_path(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
) -> Result<Result<Value, Issues>, Trap> {
    read(vm, ty, value, Source::Path, Paths::Names, Some(100))
}

/// The same for a tree built from environment variables, which are text
/// as a form's values are -- and differ from a form in one way that
/// matters: a name cannot repeat, so nothing fills an array.
pub fn decode_environment(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
    max: Option<usize>,
) -> Result<Result<Value, Issues>, Trap> {
    // A variable is named `PORT`: there is no document for a pointer to
    // point into.
    read(vm, ty, value, Source::Environment, Paths::Names, max)
}

/// The same for a profile's parameters, which arrive typed, as JSON's
/// values do. A parameter is named as its key in `skate.toml`
/// (`payments`), as for the environment. The value may be shown, since
/// the file it came from is committed.
pub fn decode_parameters(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
    max: Option<usize>,
) -> Result<Result<Value, Issues>, Trap> {
    read(vm, ty, value, Source::Json, Paths::Names, max)
}

/// A tree `@skate.toml` built from TOML text, read as a value of `ty`
/// as JSON's is: tables are objects and numbers their text, so one
/// decoder holds the rules. Unlike JSON, TOML tells `3` from `3.0`, so
/// a float is never read as an integer. Its dates and times have no `Json`
/// node, so they are [`TomlMoment`] leaves. Issues are named by JSON
/// Pointers, as every document's are, so a `Validator`'s paths work for
/// both formats.
pub fn decode_toml(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
    max: Option<usize>,
) -> Result<Result<Value, Issues>, Trap> {
    read(vm, ty, value, Source::Toml, Paths::Pointer, max)
}

/// A TOML date or time: a leaf of the tree [`decode_toml`] reads, held
/// in a handle since no `Json` node is one. Only an offset date-time is
/// an instant, and so only it reads into a `Timestamp`.
#[derive(Debug, Clone, PartialEq)]
pub struct TomlMoment {
    pub kind: MomentKind,
    /// As TOML writes it, for an issue to show.
    pub text: String,
    /// The instant, for an offset date-time a `Timestamp` can hold.
    pub micros: Option<i64>,
    /// Its second is 60, which TOML allows and a `Timestamp` doesn't.
    pub leap_second: bool,
}

/// TOML's four kinds of date and time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MomentKind {
    /// `1979-05-27T07:32:00Z`: an instant.
    Offset,
    /// `1979-05-27T07:32:00`: a clock reading, on no particular clock.
    LocalDateTime,
    /// `1979-05-27`.
    LocalDate,
    /// `07:32:00`.
    LocalTime,
}

impl MomentKind {
    /// What TOML calls it.
    fn to_name(self) -> &'static str {
        match self {
            MomentKind::Offset => "offset date-time",
            MomentKind::LocalDateTime => "local date-time",
            MomentKind::LocalDate => "local date",
            MomentKind::LocalTime => "local time",
        }
    }
}

/// The moment a tree's leaf holds, if it's one.
fn find_moment(value: &Value) -> Option<TomlMoment> {
    match value {
        Value::Handle(handle) => handle.state.borrow().downcast_ref::<TomlMoment>().cloned(),
        _ => None,
    }
}

/// How a place in the value is named: a JSON Pointer (RFC 6901) into a
/// document, or, where there's no document, the bare name at the top
/// (`PORT`) and a pointer below it.
#[derive(Clone, Copy, PartialEq)]
enum Paths {
    Pointer,
    Names,
}

/// A tree read as a value of `ty`: the value or its issues, or a trap
/// when the run reaches a limit while the value is made.
fn read(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    value: &Value,
    from: Source,
    paths: Paths,
    max: Option<usize>,
) -> Result<Result<Value, Issues>, Trap> {
    let checks = Checks::default();
    let mut decoding = Decoding {
        vm,
        from,
        paths,
        issues: Issues::new(max),
        checks: &checks,
    };
    let decoded = decoding.decode(ty, value, "");
    if let Some(trap) = checks.stopped.take() {
        return Err(trap);
    }
    Ok(match decoded {
        Some(value) if decoding.issues.is_empty() => Ok(value),
        _ => Err(decoding.issues),
    })
}

/// The run's limits, checked as a decode makes values: shared by the
/// trial decodes a union or a secret makes, which can read as much.
#[derive(Default)]
struct Checks {
    made: std::cell::Cell<usize>,
    stopped: std::cell::Cell<Option<Trap>>,
}

/// Runs a `Validator`'s rules on a decoded value, adding an issue for
/// each that doesn't hold; `null` (no validator) adds none. A rule is a
/// program's function, so it may trap.
pub fn run_rules(
    vm: &mut Vm<'_>,
    validator: &Value,
    value: &Value,
    issues: &mut Issues,
) -> Result<(), Trap> {
    if matches!(validator, Value::Null) {
        return Ok(());
    }
    let Value::Array(rules) = vm.field(validator, "rules") else {
        return Err(wrong("a validator without rules"));
    };
    for rule in rules.iter() {
        let holds = vm.field(rule, "holds");
        match vm.call_value(&holds, vec![value.clone()])? {
            Value::Bool(true) => {}
            Value::Bool(false) => issues.push(
                vm.field(rule, "path").as_str().to_string(),
                vm.field(rule, "reason").as_str().to_string(),
            ),
            _ => return Err(wrong("a rule that didn't return a boolean")),
        }
        if issues.truncated {
            break;
        }
    }
    Ok(())
}

/// `validator.check(value, Failure)`: success, or a failed `Failure`
/// holding every broken rule.
pub(crate) fn validator_check(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let validator = vm.arg(args, 0).clone();
    let value = vm.arg(args, 1).clone();
    let Value::Type(ty) = vm.arg(args, 2).clone() else {
        return Err(wrong("`check` without a failure type"));
    };
    // The failure is built from `issues` and `truncated` alone, so a
    // type with fields of its own can't be one: there'd be nothing to
    // put in them.
    if let TypeDesc::Record { tag, .. } = &*ty {
        let code = vm.code();
        let layout = &code.layouts[usize::from(tag.0)];
        let extra = layout
            .fields
            .iter()
            .map(|f| code.fields[usize::from(f.0)].as_str())
            .find(|name| !matches!(*name, "issues" | "truncated"));
        if let Some(extra) = extra {
            return Err(panic(format!(
                "`check` can't fail with `{}`: it has a field `{extra}` of its own, and a check has only its issues to give it",
                skate_bytecode::type_text(code, &ty)
            )));
        }
    }
    let mut issues = Issues::new(None);
    run_rules(vm, &validator, &value, &mut issues)?;
    if issues.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::failure(
        issues_record(vm, Some(&ty), "DecodeError", issues),
        Vec::new(),
    ))
}

/// Where the tree came from. JSON says what each value is -- `1` is a
/// number and `"1"` is a string -- while a form's values are all text,
/// so there the field's type says how to read its text.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Json,
    /// A urlencoded form, all text.
    Form,
    /// A URL's query: text, read as a form is, except that an integer
    /// has one spelling, as in a path.
    Query,
    /// A multipart form: text, and files.
    Multipart,
    Environment,
    /// A route's values, from a request's path.
    Path,
    /// A TOML document, which says what each value is, as JSON does.
    Toml,
}

impl Source {
    /// Whether every value arrived as text, so the field's type says how
    /// to read it rather than the value saying what it is.
    fn is_text(self) -> bool {
        matches!(
            self,
            Source::Form | Source::Query | Source::Multipart | Source::Environment | Source::Path
        )
    }

    /// Whether it's a form, either encoding, or a query, which is read
    /// as one.
    fn is_form(self) -> bool {
        matches!(self, Source::Form | Source::Query | Source::Multipart)
    }
}

/// A form value retyped for the field it fills: text read as the number
/// or boolean the type wants, and one value filling a one-item array.
/// `None` leaves it as it is, so the mismatch names the text.
fn as_form_value(ty: &TypeDesc, json: &Json, from: Source) -> Option<Json> {
    match (ty, json) {
        // A path is an identifier: `42` is the entry, and `042` or
        // `+42` would be a second URL for it, so an integer there is
        // read only in its one spelling. So is a query's (`?page=2`,
        // not `02`, `2.0` or `2e0`): one URL per page.
        (TypeDesc::Int(_) | TypeDesc::IntLiteral(_), Json::String(text))
            if from == Source::Path || from == Source::Query =>
        {
            canonical_integer(text).then(|| Json::Number(text.clone()))
        }
        (
            TypeDesc::Int(_) | TypeDesc::IntLiteral(_) | TypeDesc::Float(_) | TypeDesc::Decimal,
            Json::String(text),
        ) if looks_numeric(text) => Some(Json::Number(text.clone())),
        (TypeDesc::Bool | TypeDesc::BoolLiteral(_), Json::String(text))
            if text == "true" || text == "false" =>
        {
            Some(Json::Bool(text == "true"))
        }
        // A name given once fills an array of one: `tag=a` and
        // `tag=a&tag=b` differ only in how many values arrived. An
        // environment variable cannot repeat, so there one value is
        // never the first of several: wrapping it would turn
        // `TAGS=a,b` into the single tag `a,b` and call it a list. The
        // mismatch names the text instead.
        (TypeDesc::Array(_), Json::String(_) | Json::Number(_) | Json::Bool(_))
            if from.is_form() =>
        {
            Some(Json::Array(vec![Value::json(json.clone())]))
        }
        _ => None,
    }
}

/// `0`, `42`, `-7`: no sign but a minus, no leading zeros, no `-0`.
pub(crate) fn canonical_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && text != "-0"
}

/// Whether the text is written as a JSON number is, so that reading it as
/// a number isn't a guess.
fn looks_numeric(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    if chars.peek() == Some(&'-') {
        chars.next();
    }
    let mut digits = 0;
    let mut rest = String::new();
    for c in chars {
        if c.is_ascii_digit() && rest.is_empty() {
            digits += 1;
        } else {
            rest.push(c);
        }
    }
    if digits == 0 {
        return false;
    }
    // A fraction and an exponent, each optional, and nothing else.
    let rest = rest.strip_prefix('.').map_or(rest.as_str(), |fraction| {
        fraction.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let rest = rest.strip_prefix(['e', 'E']).unwrap_or(rest);
    let rest = rest.strip_prefix(['+', '-']).unwrap_or(rest);
    rest.chars().all(|c| c.is_ascii_digit())
}

pub(crate) fn node(value: &Value) -> &Json {
    match value {
        Value::Json(json) => json,
        _ => &Json::Null,
    }
}

struct Decoding<'v, 'a> {
    vm: &'v Vm<'a>,
    from: Source,
    paths: Paths,
    issues: Issues,
    checks: &'v Checks,
}

impl Decoding<'_, '_> {
    /// Whether the run has reached a limit: checked every
    /// [`CHECK_EVERY`] values, and once it has, every decode stops.
    fn is_stopped(&self) -> bool {
        let made = self.checks.made.get() + 1;
        self.checks.made.set(made);
        if made.is_multiple_of(CHECK_EVERY)
            && let Err(trap) = self.vm.check_limits()
        {
            self.checks.stopped.set(Some(trap));
        }
        let stopped = self.checks.stopped.take();
        let is = stopped.is_some();
        self.checks.stopped.set(stopped);
        is
    }

    /// `path` and then the member `name`: `/lines` and `price` make
    /// `/lines/price`; `~` and `/` in a name are written `~0` and `~1`.
    fn member(&self, path: &str, name: &str) -> String {
        if self.paths == Paths::Names && path.is_empty() {
            return name.to_string();
        }
        format!("{path}/{}", name.replace('~', "~0").replace('/', "~1"))
    }

    fn mismatch(&mut self, path: &str, ty: &TypeDesc, json: &Json) -> Option<Value> {
        let found = found(json, self.from);
        self.wanted(path, ty, &found);
        None
    }

    /// A file a form sent, as an issue names it: by the name the
    /// browser gave it.
    fn file_found(&self, value: &Value) -> String {
        let name = self.vm.field(value, "clientName");
        format!("a file, {}", quoted(name.as_str()))
    }

    /// Text sent for a `FormFile` field: urlencoded, the form is missing
    /// the `enctype` a file input needs, the mistake every first upload
    /// makes; multipart, the field's input isn't a file input.
    fn text_for_file(&mut self, path: &str, json: &Json) {
        let sent = found(json, self.from);
        let name = path.rsplit('/').next().unwrap_or(path);
        let fix = if self.from != Source::Multipart {
            "add `enctype=\"multipart/form-data\"` to the `<form>`, which a file input needs"
                .to_string()
        } else {
            format!("make its input a file input, `<input type=\"file\" name=\"{name}\" />`")
        };
        self.issues.push(
            path,
            format!("should be a file, but the form sent text, {sent}: {fix}"),
        );
    }

    fn wanted(&mut self, path: &str, ty: &TypeDesc, found: &str) {
        let expected = skate_bytecode::type_text(self.vm.code(), ty);
        self.issues
            .push(path, format!("should be `{expected}`, but it's {found}"));
    }

    /// A `Json` tree read as a value of `ty`: the value, or `None` with
    /// what was wrong added to the issues. Every member and item is
    /// read, so one decode reports everything; nothing is half-filled.
    fn decode(&mut self, ty: &TypeDesc, value: &Value, path: &str) -> Option<Value> {
        if self.issues.truncated || self.is_stopped() {
            return None;
        }
        // A secret is read as what it holds, then wrapped, from every
        // source this decoder reads (JSON, a form, the environment).
        // What failed to decode isn't shown: it may be the secret.
        if let TypeDesc::Secret(inner) = ty {
            let mut trial = Decoding {
                vm: self.vm,
                from: self.from,
                paths: self.paths,
                issues: Issues::new(Some(1)),
                checks: self.checks,
            };
            return match trial.decode(inner, value, path) {
                Some(found) if trial.issues.is_empty() => Some(Value::secret(found)),
                _ => {
                    self.wanted(path, ty, "something else (not shown, since it's a secret)");
                    None
                }
            };
        }
        // A file a multipart form sent, and a field that takes one.
        let file_tag = form_file_tag(self.vm);
        let is_file = matches!(value, Value::Record(record) if Some(record.tag) == file_tag);
        let wants_file = matches!(ty, TypeDesc::Record { tag, .. } if Some(tag.0) == file_tag);
        if is_file {
            match ty {
                _ if wants_file => return Some(value.clone()),
                // One file fills an array of one, as one value does.
                TypeDesc::Array(item) => {
                    return self
                        .decode(item, value, &format!("{path}/0"))
                        .map(|file| Value::array(vec![file]));
                }
                TypeDesc::Union(_) => {}
                _ => {
                    let sent = self.file_found(value);
                    self.wanted(path, ty, &sent);
                    return None;
                }
            }
        } else if wants_file && self.from.is_form() {
            self.text_for_file(path, node(value));
            return None;
        }
        // A TOML date or time, one type at a time: a union tries each
        // member below, and each comes back here.
        if let Some(moment) = find_moment(value)
            && !matches!(ty, TypeDesc::Union(_))
        {
            return self.read_moment(ty, &moment, path);
        }
        let json = node(value);
        if self.from.is_text()
            && let Some(retyped) = as_form_value(ty, json, self.from)
        {
            return self.decode(ty, &Value::json(retyped), path);
        }
        match (ty, json) {
            // The checker refuses a `Json` from TOML, which has values
            // JSON hasn't; a generic function's type can still get here.
            (TypeDesc::Json, _) if self.from == Source::Toml => {
                self.issues.push(
                    path,
                    "should be `Json`, which `Toml.decode` doesn't read: TOML has dates and times that JSON can't hold, so name the shape with a record, array, or `Map` type",
                );
                None
            }
            (TypeDesc::Json, _) => Some(value.clone()),
            // The first member that fits. A value that fits none is one
            // issue, at the union: why each member failed would be a
            // guess at which one was meant.
            (TypeDesc::Union(members), _) => {
                for member in members {
                    let mut trial = Decoding {
                        vm: self.vm,
                        from: self.from,
                        paths: self.paths,
                        issues: Issues::new(Some(1)),
                        checks: self.checks,
                    };
                    if let Some(found) = trial.decode(member, value, path)
                        && trial.issues.is_empty()
                    {
                        return Some(found);
                    }
                }
                if is_file {
                    let sent = self.file_found(value);
                    self.wanted(path, ty, &sent);
                    return None;
                }
                // Text where a file may go: the reason it can't be one is
                // the useful thing to say.
                if self.from.is_form()
                    && members.iter().any(
                        |m| matches!(m, TypeDesc::Record { tag, .. } if Some(tag.0) == file_tag),
                    )
                    && !matches!(json, Json::Null)
                {
                    self.text_for_file(path, json);
                    return None;
                }
                if let Some(moment) = find_moment(value) {
                    self.wanted(path, ty, &describe_moment(&moment));
                    return None;
                }
                self.mismatch(path, ty, json)
            }
            (TypeDesc::Null, Json::Null) => Some(Value::Null),
            (TypeDesc::Bool, Json::Bool(b)) => Some(Value::Bool(*b)),
            (TypeDesc::BoolLiteral(literal), Json::Bool(b)) if literal == b => {
                Some(Value::Bool(*b))
            }
            (TypeDesc::String, Json::String(text)) => Some(Value::str(text.as_str())),
            // An instant arrives as text, in any of the forms the accept
            // list names: strict about what it means, liberal about how it
            // is spelled.
            (TypeDesc::Timestamp, Json::String(text)) => match crate::timestamp::from_wire(text) {
                Some(instant) => Some(Value::Int(instant)),
                None => self.mismatch(path, ty, json),
            },
            // A span arrives as text in either form `Duration.parse` reads.
            (TypeDesc::Duration, Json::String(text)) => match skate_duration::parse(text) {
                Ok(micros) => Some(Value::Int(micros)),
                Err(_) => self.mismatch(path, ty, json),
            },
            (TypeDesc::StrLiteral(literal), Json::String(text)) if literal == text => {
                Some(Value::str(text.as_str()))
            }
            // TOML tells `3` from `3.0`, so a float is never an integer,
            // even a whole one: the writer meant one or the other.
            (TypeDesc::Int(_) | TypeDesc::IntLiteral(_), Json::Number(text))
                if self.from == Source::Toml && is_toml_float(text) =>
            {
                self.read_float_as_integer(path, ty, text)
            }
            (TypeDesc::Int(width), Json::Number(text)) => match integer(*width, text) {
                Some(n) => Some(n),
                None => self.mismatch(path, ty, json),
            },
            (TypeDesc::IntLiteral(literal), Json::Number(text)) => {
                match whole(text).filter(|n| n == literal) {
                    Some(n) if i64::try_from(n).is_ok() => Some(Value::Int(n as i64)),
                    // The widest whole number is 64 bits, so a literal type
                    // outside that range has no value to decode into.
                    _ => self.mismatch(path, ty, json),
                }
            }
            (TypeDesc::Float(_), Json::Number(text)) => {
                match text.parse::<f64>().ok().filter(|f| f.is_finite()) {
                    Some(f) => Some(Value::Float(f)),
                    None => self.mismatch(path, ty, json),
                }
            }
            (TypeDesc::Decimal, Json::Number(text)) => match exact_decimal(text) {
                Some(d) => Some(Value::decimal(d)),
                None => self.mismatch(path, ty, json),
            },
            (TypeDesc::Array(item), Json::Array(items)) => {
                let mut out = Some(Vec::with_capacity(items.len()));
                for (i, element) in items.iter().enumerate() {
                    let read = self.decode(item, element, &format!("{path}/{i}"));
                    match (read, &mut out) {
                        (Some(v), Some(out)) => out.push(v),
                        _ => out = None,
                    }
                    if self.issues.truncated {
                        return None;
                    }
                }
                out.map(Value::array)
            }
            // A JSON object read as a `Map`, its members in the order they
            // were written. The checker lets through only `string` keys.
            (TypeDesc::Map(_, value_ty), Json::Object(members)) => {
                let mut map = Some(IndexMap::with_capacity(members.len()));
                for (name, member) in members {
                    let member_path = self.member(path, name);
                    let read = self.decode(value_ty, member, &member_path);
                    match (read, &mut map) {
                        (Some(item), Some(map)) => {
                            map.insert(Key(Value::str(name.as_str())), item);
                        }
                        _ => map = None,
                    }
                    if self.issues.truncated {
                        return None;
                    }
                }
                map.map(Value::map)
            }
            (
                TypeDesc::Record {
                    tag,
                    args,
                    defaults,
                },
                Json::Object(members),
            ) => {
                let code = self.vm.code();
                let layout = &code.layouts[usize::from(tag.0)];
                let mut fields = Some(Vec::with_capacity(layout.fields.len()));
                for (at, (field, field_ty)) in
                    layout.fields.iter().zip(&layout.field_types).enumerate()
                {
                    let name = &code.fields[usize::from(field.0)];
                    let field_ty = substitute(field_ty, args);
                    let field_path = self.member(path, name);
                    let defaulted = default_of(layout, defaults, at).is_some();
                    let read = match members.get(name.as_str()) {
                        // Only an absent key takes the default: `null` is
                        // a value, which the field may not hold.
                        Some(member)
                            if defaulted
                                && matches!(node(member), Json::Null)
                                && !allows_null(&field_ty) =>
                        {
                            let expected = skate_bytecode::type_text(code, &field_ty);
                            self.issues.push(
                                &field_path,
                                format!("should be `{expected}`, but it's `null`; leave `{name}` out to get its default"),
                            );
                            None
                        }
                        Some(member) => self.decode(&field_ty, member, &field_path),
                        // Filled in once the whole value has been read:
                        // a default is the program's code, run by
                        // `run_setters`.
                        None if defaulted => Some(absent()),
                        // A file input left empty sends no file.
                        None if matches!(&field_ty, TypeDesc::Record { tag, .. } if Some(tag.0) == form_file_tag(self.vm)) =>
                        {
                            self.issues
                                .push(&field_path, "is missing: no file was chosen, so choose one");
                            None
                        }
                        // One that may be left empty needs a default to
                        // take when it is.
                        None if matches!(&field_ty, TypeDesc::Union(members) if members.iter().any(|m| matches!(m, TypeDesc::Record { tag, .. } if Some(tag.0) == form_file_tag(self.vm)))) =>
                        {
                            self.issues.push(
                                &field_path,
                                format!("is missing: no file was chosen, and `{name}` has no default; give it `= null` if the input may be left empty"),
                            );
                            None
                        }
                        None => {
                            match near_miss(members.keys().map(|k| k.as_str()), name) {
                                Some(why) => self.issues.push(&field_path, why),
                                None => self.wanted(&field_path, &field_ty, "missing"),
                            }
                            None
                        }
                    };
                    match (read, &mut fields) {
                        (Some(v), Some(fields)) => fields.push(v),
                        _ => fields = None,
                    }
                    if self.issues.truncated {
                        return None;
                    }
                }
                fields.map(|fields| Value::record(tag.0, fields))
            }
            _ => self.mismatch(path, ty, json),
        }
    }
}

impl Decoding<'_, '_> {
    /// A TOML date or time read as a value of `ty`, which only an
    /// offset date-time into a `Timestamp` is. A local one names no
    /// instant, and Skate has no type for it yet, so the issue says how
    /// to write it as something Skate can read.
    fn read_moment(&mut self, ty: &TypeDesc, moment: &TomlMoment, path: &str) -> Option<Value> {
        let timestamp = matches!(ty, TypeDesc::Timestamp);
        if let (true, Some(micros)) = (timestamp, moment.micros) {
            return Some(Value::Int(micros));
        }
        let expected = skate_bytecode::type_text(self.vm.code(), ty);
        let found = describe_moment(moment);
        let text = &moment.text;
        let what = moment.kind.to_name();
        let reason = match moment.kind {
            MomentKind::Offset if timestamp && moment.leap_second => format!(
                "should be `{expected}`, but it's {found}, a leap second, which a `Timestamp` can't hold; write the second before it, :59"
            ),
            // Every instant TOML writes is in range but the year 9999's
            // last 26 hours, in UTC.
            MomentKind::Offset if timestamp => format!(
                "should be `{expected}`, but it's {found}, which is after the last instant a `Timestamp` holds, 9999-12-30T22:00:00.999999Z"
            ),
            MomentKind::LocalDateTime if timestamp => format!(
                "should be `{expected}`, but it's {found}, which has no offset: Skate has no type for a {what} yet, so add the offset, such as {text}Z for UTC"
            ),
            MomentKind::LocalDate if timestamp => format!(
                "should be `{expected}`, but it's {found}: Skate has no type for a {what} yet, so give it a time and an offset, such as {text}T00:00:00Z"
            ),
            // Quoting is the fix only where text is wanted.
            _ if !timestamp && !matches!(ty, TypeDesc::String) => {
                format!("should be `{expected}`, but it's {found}")
            }
            MomentKind::Offset => format!(
                "should be `{expected}`, but it's {found}; quote it, '{text}', to read it as a `string`"
            ),
            // A time of day is no instant, whatever the field.
            MomentKind::LocalDateTime | MomentKind::LocalDate | MomentKind::LocalTime => format!(
                "should be `{expected}`, but it's {found}: Skate has no type for a {what} yet, so quote it, '{text}', to read it as a `string`"
            ),
        };
        self.issues.push(path, reason);
        None
    }
}

impl Decoding<'_, '_> {
    /// A TOML float for an integer field, which is always an issue. It
    /// names the integer to write when the float is a whole number the
    /// field takes (`3.0`, `1e3`), and is a plain mismatch otherwise.
    fn read_float_as_integer(&mut self, path: &str, ty: &TypeDesc, text: &str) -> Option<Value> {
        let n = whole(text).filter(|n| match ty {
            TypeDesc::Int(width) => integer(*width, &n.to_string()).is_some(),
            TypeDesc::IntLiteral(literal) => n == literal,
            _ => false,
        });
        let Some(n) = n else {
            return self.mismatch(path, ty, &Json::Number(text.to_string()));
        };
        let expected = skate_bytecode::type_text(self.vm.code(), ty);
        self.issues.push(
            path,
            format!(
                "should be `{expected}`, but it's the float {text}: write {n}, since TOML reads a number with a `.` or an exponent as a float"
            ),
        );
        None
    }
}

/// Whether a number in the tree `@skate.toml` builds was a TOML float.
/// A TOML integer arrives as decimal digits and a sign, and a float's
/// text always has a `.` or an exponent, or is `inf` or `nan`.
fn is_toml_float(text: &str) -> bool {
    !text.chars().all(|c| c.is_ascii_digit() || c == '-')
}

/// A TOML date or time as an issue shows it.
fn describe_moment(moment: &TomlMoment) -> String {
    format!("the {} {}", moment.kind.to_name(), moment.text)
}

/// Why a field is missing when a key given is the field spelled another
/// way: its letters composed differently (`cafe` and U+0301 for
/// `café`), or letters that only look like the field's (a Cyrillic `а`
/// in `admin`). A key is matched exactly, since Skate never changes the
/// data it's given, so this says what the eye can't see.
fn near_miss<'k>(keys: impl Iterator<Item = &'k str>, field: &str) -> Option<String> {
    use unicode_normalization::UnicodeNormalization;
    let points = |text: &str| -> String {
        text.chars()
            .filter(|c| !c.is_ascii())
            .map(|c| format!("U+{:04X}", c as u32))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let skeleton: String = unicode_security::skeleton(field).collect();
    let mut looks_alike = None;
    for key in keys {
        if key == field {
            continue;
        }
        if key.nfc().eq(field.chars()) {
            return Some(format!(
                "is missing; the key given as `{key}` ({}) is this field with its letters composed differently ({}), and keys are matched exactly",
                points(key),
                points(field)
            ));
        }
        if looks_alike.is_none()
            && !(key.is_ascii() && field.is_ascii())
            && unicode_security::skeleton(key).eq(skeleton.chars())
        {
            looks_alike = Some(format!(
                "is missing; the key given as `{key}` ({}) only looks like it, and keys are matched exactly",
                points(key)
            ));
        }
    }
    looks_alike
}

/// A decoded value finished as building it in code would: each field
/// whose key was absent given its default, then every stored field that
/// has a setter passed through it. Done after decoding, which only
/// reads: defaults and setters are the program's code, so they may
/// trap. Every decoder's value goes through here before the program
/// sees it, since an absent field holds only a marker until then.
pub fn run_setters(vm: &mut Vm<'_>, ty: &TypeDesc, value: Value) -> Result<Value, Trap> {
    let any_layout = vm
        .code()
        .layouts
        .iter()
        .any(|l| !l.field_setters.is_empty() || !l.defaults.is_empty());
    if !any_layout && !carries_defaults(ty) {
        return Ok(value);
    }
    gate_value(vm, ty, value)
}

/// What a decoder puts in a field whose key is absent and that has a
/// default, until `run_setters` calls the default. No decoded value is ever a
/// type, so the marker can't be mistaken for one.
pub(crate) fn absent() -> Value {
    Value::Type(std::rc::Rc::new(TypeDesc::Other(ABSENT.to_string())))
}

const ABSENT: &str = "absent field";

fn is_absent(value: &Value) -> bool {
    matches!(value, Value::Type(ty) if matches!(&**ty, TypeDesc::Other(text) if text == ABSENT))
}

/// The default of the field at `at` in a record of this layout: a named
/// type's is its layout's, and a record type with no name carries its
/// own in its descriptor.
pub(crate) fn default_of(
    layout: &Layout,
    defaults: &[(u16, FunctionId)],
    at: usize,
) -> Option<FunctionId> {
    layout
        .defaults
        .iter()
        .chain(defaults)
        .find(|(i, _)| usize::from(*i) == at)
        .map(|&(_, function)| function)
}

/// Whether a descriptor has a record type with no name that has
/// defaults, anywhere inside it.
fn carries_defaults(ty: &TypeDesc) -> bool {
    match ty {
        TypeDesc::Record { args, defaults, .. } => {
            !defaults.is_empty() || args.iter().any(carries_defaults)
        }
        TypeDesc::Array(item) | TypeDesc::Set(item) | TypeDesc::Secret(item) => {
            carries_defaults(item)
        }
        TypeDesc::Map(key, value) => carries_defaults(key) || carries_defaults(value),
        TypeDesc::Union(members) => members.iter().any(carries_defaults),
        _ => false,
    }
}

fn gate_value(vm: &mut Vm<'_>, ty: &TypeDesc, value: Value) -> Result<Value, Trap> {
    match (ty, value) {
        (
            TypeDesc::Record {
                tag,
                args,
                defaults,
            },
            Value::Record(record),
        ) if record.tag == tag.0 => {
            let layout = vm.code().layouts[usize::from(tag.0)].clone();
            let mut fields: Vec<Value> = record.fields.to_vec();
            // The fields read first, each finished; those left out take
            // their defaults, in the type's order; then the setters, as
            // building the value in code runs them.
            for (at, field_ty) in layout.field_types.iter().enumerate() {
                let value = std::mem::replace(&mut fields[at], Value::Null);
                fields[at] = if is_absent(&value) {
                    match default_of(&layout, defaults, at) {
                        Some(default) => vm.call(default.0, Vec::new())?,
                        None => return Err(wrong("an absent field without a default")),
                    }
                } else {
                    gate_value(vm, &substitute(field_ty, args), value)?
                };
            }
            for &(at, setter) in &layout.field_setters {
                let at = usize::from(at);
                let value = std::mem::replace(&mut fields[at], Value::Null);
                fields[at] = vm.call(setter.0, vec![value])?;
            }
            Ok(Value::record(tag.0, fields))
        }
        (TypeDesc::Array(item_ty), Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items.iter() {
                out.push(gate_value(vm, item_ty, item.clone())?);
            }
            Ok(Value::array(out))
        }
        (TypeDesc::Map(_, value_ty), Value::Map(entries)) => {
            let mut out = IndexMap::with_capacity(entries.len());
            for (key, item) in entries.iter() {
                out.insert(key.clone(), gate_value(vm, value_ty, item.clone())?);
            }
            Ok(Value::map(out))
        }
        (TypeDesc::Set(item_ty), Value::Set(members)) => {
            let mut out = indexmap::IndexSet::with_capacity(members.len());
            for member in members.iter() {
                out.insert(Key(gate_value(vm, item_ty, member.0.clone())?));
            }
            Ok(Value::set(out))
        }
        (TypeDesc::Secret(inner), Value::Secret(hidden)) => {
            Ok(Value::secret(gate_value(vm, inner, hidden.0.clone())?))
        }
        (TypeDesc::Union(members), value) => match member_of(ty, &value).cloned() {
            Some(member) if !matches!(member, TypeDesc::Union(_)) => gate_value(vm, &member, value),
            _ => {
                let _ = members;
                Ok(value)
            }
        },
        (_, value) => Ok(value),
    }
}

fn allows_null(ty: &TypeDesc) -> bool {
    match ty {
        TypeDesc::Null => true,
        TypeDesc::Union(members) => members.iter().any(allows_null),
        _ => false,
    }
}

/// The tag of `@skate.http`'s `FormFile`, the record a form's file
/// arrives as.
pub(crate) fn form_file_tag(vm: &Vm<'_>) -> Option<u16> {
    vm.code()
        .std_types
        .iter()
        .find(|(name, _)| name == "FormFile")
        .map(|(_, tag)| tag.0)
}

/// A JSON value as a `DecodeError` shows it.
fn found(json: &Json, from: Source) -> String {
    // An environment variable's value is never shown. A `DATABASE_URL`
    // or an `API_TOKEN` that fails to decode would otherwise put a
    // credential in the boot log and on the development error page, and the
    // decoder cannot know which variable holds a secret. The type it
    // wanted is the actionable half, and a literal union lists the
    // values it would have accepted.
    if from == Source::Environment {
        return "not one".to_string();
    }
    match json {
        Json::Null => "`null`".to_string(),
        Json::Bool(b) => format!("`{b}`"),
        Json::Number(text) if from == Source::Toml && is_toml_float(text) => {
            format!("the float {text}")
        }
        Json::Number(text) => format!("the number {text}"),
        Json::String(text) => {
            let start: String = text.chars().take(40).collect();
            let more = if start.len() < text.len() { "…" } else { "" };
            format!("the string {}{more}", quoted(&start))
        }
        Json::Array(items) => format!("an array of {}", count(items.len(), "item")),
        Json::Object(_) if from == Source::Toml => "a table".to_string(),
        Json::Object(_) => "an object".to_string(),
    }
}

fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_string(text, &mut out);
    out
}

pub(crate) use skate_vm::substitute;

/// A number's value if it's whole: `3`, `3.0` and `3e0` are.
fn whole(text: &str) -> Option<i128> {
    if let Ok(n) = text.parse::<i128>() {
        return Some(n);
    }
    let d = exact_decimal(text)?.normalize();
    (d.scale() == 0).then(|| d.mantissa())
}

fn integer(width: Width, text: &str) -> Option<Value> {
    let n = whole(text)?;
    let fits = match width {
        Width::S8 => i8::try_from(n).is_ok(),
        Width::S16 => i16::try_from(n).is_ok(),
        Width::S32 => i32::try_from(n).is_ok(),
        Width::S64 => i64::try_from(n).is_ok(),
        Width::U8 => u8::try_from(n).is_ok(),
        Width::U16 => u16::try_from(n).is_ok(),
        Width::U32 => u32::try_from(n).is_ok(),
        Width::U64 => u64::try_from(n).is_ok(),
        _ => false,
    };
    if !fits {
        return None;
    }
    Some(match width {
        // `u64` as its bits.
        Width::U64 => Value::Int(n as u64 as i64),
        _ => Value::Int(n as i64),
    })
}

/// A number as a `decimal`, if it is one exactly (no rounding).
fn exact_decimal(text: &str) -> Option<Decimal> {
    if text.contains(['e', 'E']) {
        Decimal::from_scientific(text).ok()
    } else {
        Decimal::from_str_exact(text).ok()
    }
}

/// Plain data as JSON: records as objects (fields in declared order),
/// arrays as arrays, `decimal`s as numbers with their decimal places,
/// `Json` values as they were read.
///
/// `ty` is what the compiler says the value is, passed with it at every
/// call site that writes JSON. It is a *refinement*, never the shape to
/// follow: a runtime value says what it is, except where a type hides
/// its representation, so the descriptor is read only where that makes
/// a difference -- a `Timestamp` is written as RFC 3339 rather than as
/// the microseconds it holds. The exception is a record type: a record
/// is written with only the fields its type lists, named or not
/// (`skate_vm::written_fields`), since the type is what the call wrote
/// to say what leaves the program -- `Json.encode(Public, user)` writes
/// a `User extends Public` without the fields only `User` has.
///
/// Arrays and objects nest at most [`DEPTH`] deep, as [`parse`] reads
/// them, so what's written can be read back; a value deeper than that
/// is a trap rather than a stack overflow.
///
/// The text is written once per path to each part, so a value holding
/// one part many times over writes it each time (`a = [a, a]` forty
/// times is 2^40 numbers): every [`WRITTEN_BETWEEN_CHECKS`] bytes, the
/// run's memory and time limits are checked, counting the text as it
/// will count once made, and stop it there rather than once it has all
/// been written.
pub fn encode(
    vm: &Vm<'_>,
    ty: Option<&TypeDesc>,
    value: &Value,
    out: &mut String,
) -> Result<(), Trap> {
    let checked = Cell::new(out.len());
    let nesting = Nesting {
        depth: 0,
        top: ty,
        checked: &checked,
    };
    write_value(vm, ty, value, out, &nesting)
}

/// How many bytes of JSON [`encode`] writes between looks at the run's
/// limits.
const WRITTEN_BETWEEN_CHECKS: usize = 64 * 1024;

/// Where [`write_value`] is in the value [`encode`] was given: how many
/// arrays and objects deep, and the type the whole value was given as,
/// for the trap past [`DEPTH`]; and how long the text was when the
/// run's limits were last checked.
#[derive(Clone, Copy)]
struct Nesting<'t> {
    depth: usize,
    top: Option<&'t TypeDesc>,
    checked: &'t Cell<usize>,
}

impl Nesting<'_> {
    /// One array or object further in, or the trap past [`DEPTH`] or
    /// past the run's limits.
    fn enter(&self, vm: &Vm<'_>, out: &str) -> Result<Self, Trap> {
        if out.len() - self.checked.get() >= WRITTEN_BETWEEN_CHECKS {
            self.checked.set(out.len());
            vm.room_for(skate_vm::heap::estimate_text(out.len()))?;
            vm.check_limits()?;
        }
        if self.depth < DEPTH {
            return Ok(Nesting {
                depth: self.depth + 1,
                top: self.top,
                checked: self.checked,
            });
        }
        let what = match self.top {
            Some(ty) => format!("this `{}`", skate_bytecode::type_text(vm.code(), ty)),
            None => "this value".to_string(),
        };
        Err(panic(format!(
            "{what} is too deep for JSON: its arrays and objects nest more than {DEPTH} deep, the most Skate reads back; write a chain as an array instead, its items in order"
        )))
    }
}

fn write_value(
    vm: &Vm<'_>,
    ty: Option<&TypeDesc>,
    value: &Value,
    out: &mut String,
    nesting: &Nesting<'_>,
) -> Result<(), Trap> {
    let held = ty;
    let ty = ty.and_then(|ty| member_of(ty, value));
    if let (Some(TypeDesc::Timestamp), Value::Int(micros)) = (ty, value) {
        write_string(&crate::timestamp::iso(*micros)?, out);
        return Ok(());
    }
    if let (Some(TypeDesc::Duration), Value::Int(micros)) = (ty, value) {
        write_string(&skate_duration::to_iso(*micros), out);
        return Ok(());
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) if f.is_finite() => out.push_str(&f.to_string()),
        Value::Float(f) => {
            return Err(panic(format!("{f} can't be written as JSON")));
        }
        Value::Decimal(d) => out.push_str(&d.decimal().to_string()),
        Value::Str(text) => write_string(text, out),
        Value::Array(items) => {
            let item_ty = match ty {
                Some(TypeDesc::Array(item)) => Some(&**item),
                _ => None,
            };
            let inner = nesting.enter(vm, out)?;
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(vm, item_ty, item, out, &inner)?;
            }
            out.push(']');
        }
        Value::Record(record) => {
            let code = vm.code();
            // A union's member is found by the record's own layout, and
            // `member_of` knows no other: the descriptor as given finds
            // a named parent or an anonymous record type in a union too.
            let fields = written_fields(code, ty.or(held), record, Narrowing::Every)
                .ok_or_else(|| wrong("JSON of a record without a field its type lists"))?;
            let inner = nesting.enter(vm, out)?;
            out.push('{');
            for (i, (field, field_ty, item)) in fields.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(&code.fields[usize::from(field.0)], out);
                out.push(':');
                write_value(vm, Some(&field_ty), item, out, &inner)?;
            }
            out.push('}');
        }
        // A `Map` is written as an object, in its own order. Only a
        // `string` key names a member; the checker refuses any other.
        Value::Map(map) => {
            let value_ty = match ty {
                Some(TypeDesc::Map(_, value)) => Some(&**value),
                _ => None,
            };
            let inner = nesting.enter(vm, out)?;
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                let Value::Str(name) = &key.0 else {
                    return Err(wrong("JSON of a `Map` whose keys aren't strings"));
                };
                if i > 0 {
                    out.push(',');
                }
                write_string(name, out);
                out.push(':');
                write_value(vm, value_ty, item, out, &inner)?;
            }
            out.push('}');
        }
        Value::Json(json) => match &***json {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Number(text) => out.push_str(text),
            Json::String(text) => write_string(text, out),
            Json::Array(items) => {
                let inner = nesting.enter(vm, out)?;
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    // A `Json` tree came off the wire: every value in it
                    // is a JSON value and nothing in it is opaque, so
                    // there is no type to carry down.
                    write_value(vm, None, item, out, &inner)?;
                }
                out.push(']');
            }
            Json::Object(members) => {
                let inner = nesting.enter(vm, out)?;
                out.push('{');
                for (i, (name, item)) in members.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(name, out);
                    out.push(':');
                    write_value(vm, None, item, out, &inner)?;
                }
                out.push('}');
            }
        },
        _ => return Err(wrong("JSON of a value that isn't plain data")),
    }
    Ok(())
}

/// Which member of a union a value is, for the one thing a descriptor
/// knows and a value doesn't: that an integer is a `Timestamp`. A
/// descriptor that isn't a union stands for itself. The SQL driver
/// resolves a bound value's type the same way -- one rule, so a
/// `Timestamp | null` field can't be written one way in JSON and
/// another in a query.
///
/// The members are tried in the order they were written, and the test is
/// the runtime shape, which is all there is to go on: nothing here can
/// tell two members apart that are the same value at runtime. A union of
/// an opaque type and the type it holds can't arise -- E0320 refuses a
/// union that mixes kinds -- but a union of *two* opaque types with the
/// same representation (`Timestamp | Ticket`) is accepted today and
/// resolves to whichever was written first. That is a known defect, and
/// not this function's to fix: the same union takes the wrong arm in
/// `match`, which has no type to read at all.
pub(crate) fn member_of<'t>(ty: &'t TypeDesc, value: &Value) -> Option<&'t TypeDesc> {
    match ty {
        TypeDesc::Union(members) => members.iter().find(|member| shaped_like(member, value)),
        _ => Some(ty),
    }
}

/// Whether a value could be of this type, by what it is at runtime.
fn shaped_like(ty: &TypeDesc, value: &Value) -> bool {
    match (ty, value) {
        (TypeDesc::Null, Value::Null) => true,
        (TypeDesc::Bool | TypeDesc::BoolLiteral(_), Value::Bool(_)) => true,
        (
            TypeDesc::Int(_) | TypeDesc::IntLiteral(_) | TypeDesc::Timestamp | TypeDesc::Duration,
            Value::Int(_),
        ) => true,
        (TypeDesc::Float(_), Value::Float(_)) => true,
        (TypeDesc::Decimal, Value::Decimal(_)) => true,
        (TypeDesc::String | TypeDesc::StrLiteral(_), Value::Str(_)) => true,
        (TypeDesc::Array(_), Value::Array(_)) => true,
        (TypeDesc::Map(..), Value::Map(_)) => true,
        (TypeDesc::Record { tag, .. }, Value::Record(record)) => tag.0 == record.tag,
        (TypeDesc::Json, Value::Json(_)) => true,
        (TypeDesc::Bytes, Value::Bytes(_)) => true,
        (TypeDesc::Secret(_), Value::Secret(_)) => true,
        (TypeDesc::Union(members), _) => members.iter().any(|m| shaped_like(m, value)),
        _ => false,
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // `<` too, so JSON in a page can't end a `<script>`.
            c if c < ' ' || c == '<' || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn json_decode(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 0).clone() else {
        return Err(wrong("`Json.decode` without a type"));
    };
    let text = vm.arg(args, 1).as_str().to_string();
    let max = max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    match decode_text(vm, &ty, &text, max)? {
        Err(Failed::Invalid(failure)) => Ok(failure),
        Err(Failed::Issues(issues)) => Ok(issues_failure(vm, "DecodeError", issues)),
        Ok(value) => {
            let value = run_setters(vm, &ty, value)?;
            checked(vm, value, &rules, max, "DecodeError")
        }
    }
}

/// A decoded value with a validator's rules run on it: the value, or a
/// failed `Result` of the standard type `type_name` with every broken
/// rule. The rules see a value only once it has the type's shape.
pub(crate) fn checked(
    vm: &mut Vm<'_>,
    value: Value,
    rules: &Value,
    max: Option<usize>,
    type_name: &str,
) -> Result<Value, Trap> {
    let mut issues = Issues::new(max);
    run_rules(vm, rules, &value, &mut issues)?;
    if issues.is_empty() {
        Ok(value)
    } else {
        Ok(issues_failure(vm, type_name, issues))
    }
}

fn json_encode(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 0).clone() else {
        return Err(wrong("`Json.encode` without a type"));
    };
    let mut out = String::new();
    encode(vm, Some(&ty), vm.arg(args, 1), &mut out)?;
    Ok(Value::str(out))
}

/// `Json.fromData(Type, value)`: the tree `Json.encode` writes, read
/// back as a `Json`. Going through the text keeps one set of rules for
/// how a value becomes JSON (an opaque type's wire form, a `decimal`'s
/// places, the fields its type lists).
fn json_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 0).clone() else {
        return Err(wrong("`Json.fromData` without a type"));
    };
    let mut out = String::new();
    encode(vm, Some(&ty), vm.arg(args, 1), &mut out)?;
    // Within the run's limits, as the text was written.
    parse_within(vm, &out)?.map_err(|_| wrong("`Json.encode` wrote text that isn't JSON"))
}

fn get(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = vm.arg(args, 1).as_str();
    Ok(match node(vm.arg(args, 0)) {
        Json::Object(members) => members.get(key).cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    })
}

fn at(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let index = vm.arg(args, 1).as_int();
    Ok(match node(vm.arg(args, 0)) {
        Json::Array(items) => usize::try_from(index)
            .ok()
            .and_then(|i| items.get(i))
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    })
}

/// `json.readAs(T)`: the value read as a `T`, as a typed decode reads it,
/// or `null` when it isn't one.
fn read_as(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`as` without a type"));
    };
    let json = vm.arg(args, 0).clone();
    Ok(read_as_type(vm, &ty, &json)?.unwrap_or(Value::Null))
}

/// A `Json` read as a `ty`, as `readAs` reads it: `None` when it isn't
/// one. A record shape's test on a `Json` is this (`shapes`).
pub(crate) fn read_as_type(
    vm: &mut Vm<'_>,
    ty: &TypeDesc,
    json: &Value,
) -> Result<Option<Value>, Trap> {
    match read(vm, ty, json, Source::Json, Paths::Pointer, Some(1))? {
        Ok(value) => run_setters(vm, ty, value).map(Some),
        Err(_) => Ok(None),
    }
}

fn keys(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(match node(vm.arg(args, 0)) {
        Json::Object(members) => Value::array(
            members
                .keys()
                .map(|name| Value::str(name.as_str()))
                .collect(),
        ),
        _ => Value::Null,
    })
}

fn is_null(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Bool(matches!(node(vm.arg(args, 0)), Json::Null)))
}

fn invalid_json_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let line = vm.field(error, "line").as_int();
    let column = vm.field(error, "column").as_int();
    let reason = vm.field(error, "reason").as_str().to_string();
    Ok(Value::str(format!(
        "invalid JSON at line {line}, column {column}: {reason}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(text: &str) -> (i64, i64, String) {
        let invalid = parse(text).expect_err("invalid");
        let (line, column) = position(text, invalid.at);
        (line, column, invalid.reason)
    }

    #[test]
    fn parses_json() {
        for text in [
            "null",
            " true ",
            "-0.5e+10",
            r#"{"a": [1, 2, {"b": "é😀\n"}], "c": {}}"#,
            "[]",
        ] {
            assert!(parse(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn says_where_and_why() {
        assert_eq!(
            reason("{\n  \"a\": 1,\n}"),
            (
                3,
                1,
                "expected a member name after `,`: JSON has no trailing commas".into()
            )
        );
        assert_eq!(
            reason("[01]").2,
            "a number can't start with `0` unless it's `0` itself or a fraction (`0.5`)"
        );
        assert_eq!(
            reason("{'a': 1}").2,
            "expected a member name in double quotes, found `'`"
        );
        assert_eq!(
            reason(r#"{"a": 1, "a": 2}"#),
            (1, 10, "the object has two members named \"a\"".into())
        );
        assert_eq!(reason("\"abc").2, "the string has no closing `\"`");
        assert_eq!(
            reason("1 2").2,
            "`2` after the value: JSON text holds one value"
        );
        assert_eq!(reason("").2, "expected a value, found the end of the text");
        assert_eq!(
            reason(r#""\ud800""#).2,
            "`\\uD800` is half of a surrogate pair, without the other half"
        );
        assert_eq!(reason("\"é\u{1}\"").1, 3);
        let deep = "[".repeat(DEPTH + 1);
        assert_eq!(
            reason(&deep).2,
            format!("arrays and objects nest more than {DEPTH} deep")
        );
    }

    #[test]
    fn whole_numbers() {
        assert_eq!(whole("3"), Some(3));
        assert_eq!(whole("3.0"), Some(3));
        assert_eq!(whole("1e2"), Some(100));
        assert_eq!(whole("-2.50e1"), Some(-25));
        assert_eq!(whole("3.5"), None);
        assert_eq!(
            whole("170141183460469231731687303715884105727"),
            Some(i128::MAX)
        );
    }

    #[test]
    fn toml_floats_are_told_from_integers_by_their_text() {
        for float in ["3.0", "-0.0", "1e3", "1E3", "inf", "-nan"] {
            assert!(is_toml_float(float), "{float}");
        }
        for integer in ["3", "0", "-9223372036854775808"] {
            assert!(!is_toml_float(integer), "{integer}");
        }
    }

    #[test]
    fn decimals_are_exact() {
        assert_eq!(
            exact_decimal("1.50").map(|d| d.to_string()),
            Some("1.50".into())
        );
        assert_eq!(exact_decimal("1e400"), None);
        assert_eq!(exact_decimal("0.12345678901234567890123456789012"), None);
    }
}
