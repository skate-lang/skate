//! A reply read into the type the program named: strictly, with three
//! stated conversions, and a `DecodeError` naming every place that
//! doesn't fit.
//!
//! 1. A bulk string is text, read into the declared type: Redis stores
//!    and sends numbers as strings, so `GET counter` is an `integer` and
//!    a hash's fields fill a record. `"12a"` into `integer` is an issue.
//! 2. The integers 0 and 1 read as a `boolean`: Redis answers yes or no
//!    with them (`SISMEMBER`, `EXISTS`), even over RESP3.
//! 3. A record reads from a map by its fields' names, or from an array
//!    of exactly one item per field, in order (`ZRANGE … WITHSCORES`'s
//!    pairs).
//!
//! An issue's path is a JSON Pointer into the reply (`/0/score`), and
//! its reason the house form: "should be `integer`, but it's the text
//! "abc"".

use indexmap::{IndexMap, IndexSet};
use rust_decimal::Decimal;
use skate_bytecode::{TypeDesc, Width};
use skate_resp::Frame;
use skate_vm::{Key, Value, Vm};

use crate::json::{Issues, substitute};

/// The most issues one reply reports: past that, "and more".
const MAX_ISSUES: usize = 100;

/// The first error reply anywhere in `frame`: one inside an array (as a
/// script or `EXEC` can give) fails the call as one at the top does.
pub(crate) fn first_error(frame: &Frame) -> Option<&[u8]> {
    match frame {
        Frame::Error(text) => Some(text),
        Frame::Array(items) | Frame::Set(items) | Frame::Push(items) => {
            items.iter().find_map(first_error)
        }
        Frame::Map(pairs) => pairs
            .iter()
            .find_map(|(key, value)| first_error(key).or_else(|| first_error(value))),
        _ => None,
    }
}

/// `frame` as a value of `ty`, or every issue with it.
pub(crate) fn read(vm: &Vm<'_>, ty: &TypeDesc, frame: &Frame) -> Result<Value, Issues> {
    let mut reading = Reading {
        vm,
        issues: Issues::new(Some(MAX_ISSUES)),
    };
    match reading.read(ty, frame, "") {
        Some(value) if reading.issues.is_empty() => Ok(value),
        _ => Err(reading.issues),
    }
}

struct Reading<'v, 'a> {
    vm: &'v Vm<'a>,
    issues: Issues,
}

impl Reading<'_, '_> {
    fn wanted(&mut self, path: &str, ty: &TypeDesc, found: &str) {
        let expected = skate_bytecode::type_text(self.vm.code(), ty);
        self.issues
            .push(path, format!("should be `{expected}`, but it's {found}"));
    }

    fn mismatch(&mut self, path: &str, ty: &TypeDesc, frame: &Frame) -> Option<Value> {
        self.wanted(path, ty, &found(frame));
        None
    }

    /// Whether `frame` reads as `ty`, reporting nothing: for a union's
    /// members and a secret's contents.
    fn trial(&self, ty: &TypeDesc, frame: &Frame, path: &str) -> Option<Value> {
        let mut trial = Reading {
            vm: self.vm,
            issues: Issues::new(Some(1)),
        };
        trial
            .read(ty, frame, path)
            .filter(|_| trial.issues.is_empty())
    }

    /// `frame` as a value of `ty`: the value, or `None` with what was
    /// wrong added to the issues. Every item is read, so one call
    /// reports everything; nothing is half-filled.
    fn read(&mut self, ty: &TypeDesc, frame: &Frame, path: &str) -> Option<Value> {
        if self.issues.truncated {
            return None;
        }
        match (ty, frame) {
            // Read as what it holds, then wrapped; what didn't fit isn't
            // shown, since it may be the secret.
            (TypeDesc::Secret(inner), _) => match self.trial(inner, frame, path) {
                Some(value) => Some(Value::secret(value)),
                None => {
                    self.wanted(path, ty, "something else (not shown, since it's a secret)");
                    None
                }
            },
            // The first member that fits. One that fits none is one
            // issue, at the union: why each member failed would be a
            // guess at which was meant.
            (TypeDesc::Union(members), _) => {
                for member in members {
                    if let Some(value) = self.trial(member, frame, path) {
                        return Some(value);
                    }
                }
                self.mismatch(path, ty, frame)
            }
            (TypeDesc::Null, Frame::Null) => Some(Value::Null),
            (TypeDesc::String, _) => match text(frame) {
                Some(bytes) => match std::str::from_utf8(bytes) {
                    Ok(text) => Some(Value::str(text)),
                    Err(e) => {
                        let at = e.valid_up_to();
                        self.wanted(
                            path,
                            ty,
                            &format!(
                                "{} that aren't UTF-8 text (byte {at} is 0x{:02x}): declare `bytes` to read them as they are",
                                count(bytes.len(), "byte"),
                                bytes[at]
                            ),
                        );
                        None
                    }
                },
                None => self.mismatch(path, ty, frame),
            },
            (TypeDesc::StrLiteral(literal), Frame::Simple(text) | Frame::Bulk(text))
                if text == literal.as_bytes() =>
            {
                Some(Value::str(literal.as_str()))
            }
            (TypeDesc::Bytes, Frame::Bulk(data) | Frame::Verbatim { text: data, .. }) => {
                Some(Value::bytes(data.clone()))
            }
            (TypeDesc::Int(width), _) => match whole(frame).and_then(|n| integer(*width, n)) {
                Some(value) => Some(value),
                None => self.mismatch(path, ty, frame),
            },
            (TypeDesc::IntLiteral(literal), _) => match whole(frame) {
                Some(n) if n == *literal && i64::try_from(n).is_ok() => Some(Value::Int(n as i64)),
                _ => self.mismatch(path, ty, frame),
            },
            (TypeDesc::Float(_), Frame::Double(double)) => Some(Value::Float(double.value)),
            (TypeDesc::Float(_), Frame::Integer(n)) => Some(Value::Float(*n as f64)),
            (TypeDesc::Float(_), Frame::Bulk(text)) => match float(text) {
                Some(f) => Some(Value::Float(f)),
                None => self.mismatch(path, ty, frame),
            },
            // From the text, so `1.50` keeps its decimal places; `inf` and
            // `nan` aren't decimals.
            (TypeDesc::Decimal, Frame::Bulk(text)) => {
                match std::str::from_utf8(text).ok().and_then(exact_decimal) {
                    Some(d) => Some(Value::decimal(d)),
                    None => self.mismatch(path, ty, frame),
                }
            }
            (TypeDesc::Decimal, Frame::Double(double)) => match exact_decimal(&double.text) {
                Some(d) => Some(Value::decimal(d)),
                None => self.mismatch(path, ty, frame),
            },
            (TypeDesc::Decimal, Frame::Integer(n)) => Some(Value::decimal(Decimal::from(*n))),
            (TypeDesc::Bool, Frame::Boolean(b)) => Some(Value::Bool(*b)),
            (TypeDesc::Bool, Frame::Integer(n @ (0 | 1))) => Some(Value::Bool(*n == 1)),
            (TypeDesc::BoolLiteral(literal), Frame::Boolean(b)) if literal == b => {
                Some(Value::Bool(*b))
            }
            (TypeDesc::BoolLiteral(literal), Frame::Integer(n)) if *n == i64::from(*literal) => {
                Some(Value::Bool(*literal))
            }
            (TypeDesc::Array(item), Frame::Array(items) | Frame::Set(items)) => {
                let mut out = Some(Vec::with_capacity(items.len()));
                for (at, frame) in items.iter().enumerate() {
                    let read = self.read(item, frame, &format!("{path}/{at}"));
                    match (read, &mut out) {
                        (Some(value), Some(out)) => out.push(value),
                        _ => out = None,
                    }
                }
                out.map(Value::array)
            }
            (TypeDesc::Set(item), Frame::Set(items) | Frame::Array(items)) => {
                let mut out = Some(IndexSet::with_capacity(items.len()));
                for (at, frame) in items.iter().enumerate() {
                    let read = self.read(item, frame, &format!("{path}/{at}"));
                    match (read, &mut out) {
                        (Some(value), Some(out)) => {
                            out.insert(Key(value));
                        }
                        _ => out = None,
                    }
                }
                out.map(Value::set)
            }
            (TypeDesc::Map(key_ty, value_ty), Frame::Map(pairs)) => {
                let mut out = Some(IndexMap::with_capacity(pairs.len()));
                for (at, (key, value)) in pairs.iter().enumerate() {
                    let entry = member(path, &key_name(key, at));
                    let key = self.read(key_ty, key, &entry);
                    let value = self.read(value_ty, value, &entry);
                    let twice = match (key, value, &mut out) {
                        (Some(key), Some(value), Some(out)) => {
                            out.insert(Key(key), value).is_some()
                        }
                        _ => {
                            out = None;
                            false
                        }
                    };
                    if twice {
                        self.issues.push(entry, "is in the reply's map twice");
                        out = None;
                    }
                }
                out.map(Value::map)
            }
            (
                TypeDesc::Record {
                    tag,
                    args,
                    defaults,
                },
                Frame::Map(pairs),
            ) => {
                let code = self.vm.code();
                let layout = &code.layouts[usize::from(tag.0)];
                let mut fields = Some(Vec::with_capacity(layout.fields.len()));
                for (at, (field, field_ty)) in
                    layout.fields.iter().zip(&layout.field_types).enumerate()
                {
                    let name = &code.fields[usize::from(field.0)];
                    let field_ty = substitute(field_ty, args);
                    let field_path = member(path, name);
                    let found = pairs
                        .iter()
                        .find(|(key, _)| text(key) == Some(name.as_bytes()))
                        .map(|(_, value)| value);
                    let defaulted = crate::json::default_of(layout, defaults, at).is_some();
                    let read = match found {
                        // Only an absent key takes the default: a null is
                        // a value, which the field may not hold.
                        Some(Frame::Null) if defaulted && !allows_null(&field_ty) => {
                            let expected = skate_bytecode::type_text(code, &field_ty);
                            self.issues.push(
                                field_path,
                                format!("should be `{expected}`, but it's `null`; leave `{name}` out to get its default"),
                            );
                            None
                        }
                        Some(value) => self.read(&field_ty, value, &field_path),
                        // Filled in by `run_setters`, which runs the default.
                        None if defaulted => Some(crate::json::absent()),
                        None => {
                            self.wanted(&field_path, &field_ty, "missing");
                            None
                        }
                    };
                    match (read, &mut fields) {
                        (Some(value), Some(fields)) => fields.push(value),
                        _ => fields = None,
                    }
                }
                fields.map(|fields| Value::record(tag.0, fields))
            }
            (TypeDesc::Record { tag, args, .. }, Frame::Array(items)) => {
                let code = self.vm.code();
                let layout = &code.layouts[usize::from(tag.0)];
                if items.len() != layout.fields.len() {
                    let shown = skate_bytecode::type_text(code, ty);
                    self.wanted(
                        path,
                        ty,
                        &format!(
                            "an array of {}: a record is read from an array by position, one item per field, and `{shown}` has {}",
                            count(items.len(), "item"),
                            count(layout.fields.len(), "field"),
                        ),
                    );
                    return None;
                }
                let mut fields = Some(Vec::with_capacity(items.len()));
                for (at, (field_ty, frame)) in layout.field_types.iter().zip(items).enumerate() {
                    let field_ty = substitute(field_ty, args);
                    let read = self.read(&field_ty, frame, &format!("{path}/{at}"));
                    match (read, &mut fields) {
                        (Some(value), Some(fields)) => fields.push(value),
                        _ => fields = None,
                    }
                }
                fields.map(|fields| Value::record(tag.0, fields))
            }
            _ => self.mismatch(path, ty, frame),
        }
    }
}

/// The bytes of a reply that is text: a bulk, simple or verbatim string
/// (without its three-letter format).
fn text(frame: &Frame) -> Option<&[u8]> {
    match frame {
        Frame::Bulk(text) | Frame::Simple(text) | Frame::Verbatim { text, .. } => Some(text),
        _ => None,
    }
}

/// A whole number: an integer, a big number, or a bulk or simple string
/// holding one as Redis writes it (digits after an optional `-`, no
/// leading zeros, no `-0`), which is what `INCR` accepts.
fn whole(frame: &Frame) -> Option<i128> {
    match frame {
        Frame::Integer(n) => Some(i128::from(*n)),
        Frame::BigNumber(digits) => digits.parse().ok(),
        Frame::Bulk(text) | Frame::Simple(text) => {
            let text = std::str::from_utf8(text).ok()?;
            let digits = text.strip_prefix('-').unwrap_or(text);
            let canonical = !digits.is_empty()
                && digits.len() <= 39
                && digits.bytes().all(|b| b.is_ascii_digit())
                && (digits == "0" || !digits.starts_with('0'))
                && text != "-0";
            canonical.then(|| text.parse().ok()).flatten()
        }
        _ => None,
    }
}

/// `n` as an integer of `width`, if it fits: out of range is an issue,
/// never wrapped.
fn integer(width: Width, n: i128) -> Option<Value> {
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

/// A bulk string holding a number as RESP3 writes a double: `inf`,
/// `-inf`, `nan`, or digits with an optional sign, fraction and
/// exponent.
fn float(text: &[u8]) -> Option<f64> {
    match text {
        b"inf" => return Some(f64::INFINITY),
        b"-inf" => return Some(f64::NEG_INFINITY),
        b"nan" => return Some(f64::NAN),
        _ => {}
    }
    let text = std::str::from_utf8(text).ok()?;
    numeric(text).then(|| text.parse().ok()).flatten()
}

/// Digits after an optional sign, with an optional fraction and
/// exponent, and nothing else.
fn numeric(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |at: usize| {
        bytes[at..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut at = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(at);
    if whole == 0 {
        return false;
    }
    at += whole;
    if bytes.get(at) == Some(&b'.') {
        let fraction = digits(at + 1);
        if fraction == 0 {
            return false;
        }
        at += 1 + fraction;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        at += usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
        let exponent = digits(at);
        if exponent == 0 {
            return false;
        }
        at += exponent;
    }
    at == bytes.len()
}

/// A number's text as a `decimal`, exactly (no rounding).
fn exact_decimal(text: &str) -> Option<Decimal> {
    if !numeric(text) {
        return None;
    }
    if text.contains(['e', 'E']) {
        Decimal::from_scientific(text).ok()
    } else {
        Decimal::from_str_exact(text).ok()
    }
}

fn allows_null(ty: &TypeDesc) -> bool {
    match ty {
        TypeDesc::Null => true,
        TypeDesc::Union(members) => members.iter().any(allows_null),
        _ => false,
    }
}

/// `path` and then the member `name`, as a JSON Pointer writes it.
fn member(path: &str, name: &str) -> String {
    format!("{path}/{}", name.replace('~', "~0").replace('/', "~1"))
}

/// A map's key as its path names it: its text or its number, or its
/// place among the entries when it's neither.
fn key_name(key: &Frame, at: usize) -> String {
    match key {
        Frame::Integer(n) => n.to_string(),
        _ => text(key)
            .and_then(|text| std::str::from_utf8(text).ok())
            .map_or_else(|| at.to_string(), str::to_string),
    }
}

fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// Why an array of commands can't be read as `ty`, when `ty` is a
/// record: a pipeline's replies fill a record by name, so only commands
/// named in the call can fill one. The checker refuses this wherever it
/// can see the type; this is for a type a generic function passed on.
pub(crate) fn unnamed_into_record(vm: &Vm<'_>, ty: &TypeDesc) -> Option<Issues> {
    let TypeDesc::Record { .. } = ty else {
        return None;
    };
    let shown = skate_bytecode::type_text(vm.code(), ty);
    let mut issues = Issues::new(Some(1));
    issues.push(
        "",
        format!(
            "should be `{shown}`, but the commands have no names: a pipeline's replies fill a record by name, so each command is named in the call, `{{ field: redis`…` }}`, and nothing was sent"
        ),
    );
    Some(issues)
}

/// A reply as a `DecodeError` shows it.
pub(crate) fn found(frame: &Frame) -> String {
    let start = |text: &str| {
        let start: String = text.chars().take(40).collect();
        let more = if start.len() < text.len() { "…" } else { "" };
        (start, more)
    };
    match frame {
        Frame::Simple(bytes) | Frame::Bulk(bytes) | Frame::Verbatim { text: bytes, .. } => {
            match std::str::from_utf8(bytes) {
                Ok(text) => {
                    let (start, more) = start(text);
                    format!("the text {}{more}", crate::json::quoted(&start))
                }
                Err(_) => format!("{} that aren't UTF-8 text", count(bytes.len(), "byte")),
            }
        }
        Frame::Integer(n) => format!("the integer {n}"),
        Frame::Double(double) => format!("the double {}", double.text),
        Frame::BigNumber(digits) => {
            let (start, more) = start(digits);
            format!("the big number {start}{more}")
        }
        Frame::Boolean(b) => format!("`{b}`"),
        Frame::Null => "`null`".to_string(),
        Frame::Array(items) => format!("an array of {}", count(items.len(), "item")),
        Frame::Set(items) => format!("a set of {}", count(items.len(), "item")),
        Frame::Map(pairs) if pairs.len() == 1 => "a map of 1 entry".to_string(),
        Frame::Map(pairs) => format!("a map of {} entries", pairs.len()),
        Frame::Push(_) => "a push message".to_string(),
        Frame::Error(_) => "an error".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A whole number in text is read only in the spelling Redis writes
    /// and `INCR` accepts.
    #[test]
    fn a_whole_number_in_text_is_read_in_one_spelling() {
        let bulk = |text: &str| whole(&Frame::Bulk(text.as_bytes().to_vec()));
        assert_eq!(bulk("42"), Some(42));
        assert_eq!(bulk("-7"), Some(-7));
        assert_eq!(bulk("0"), Some(0));
        for refused in ["42a", "4.2", "+1", "-0", "007", "", "-", " 1", "1e3"] {
            assert_eq!(bulk(refused), None, "{refused:?}");
        }
        assert_eq!(
            whole(&Frame::BigNumber(
                "-170141183460469231731687303715884105728".into()
            )),
            Some(i128::MIN)
        );
        let fits = |width, n| integer(width, n).map(|value| value.as_int());
        assert_eq!(fits(Width::S64, i128::from(i64::MAX)), Some(i64::MAX));
        assert_eq!(fits(Width::S64, i128::from(i64::MAX) + 1), None);
        assert_eq!(fits(Width::U8, 255), Some(255));
        assert_eq!(fits(Width::U8, 256), None);
        assert_eq!(fits(Width::U64, i128::from(u64::MAX)), Some(-1));
        assert_eq!(fits(Width::U64, -1), None);
    }

    #[test]
    fn a_number_in_text_is_read_as_resp3_writes_a_double() {
        assert_eq!(float(b"1.25"), Some(1.25));
        assert_eq!(float(b"-inf"), Some(f64::NEG_INFINITY));
        assert_eq!(float(b"1e3"), Some(1000.0));
        for refused in [&b"1."[..], b".5", b"1.5x", b"infinity", b"", b"0x10"] {
            assert_eq!(float(refused), None, "{refused:?}");
        }
        assert_eq!(
            exact_decimal("1.50").map(|d| d.to_string()),
            Some("1.50".to_string())
        );
        assert_eq!(exact_decimal("inf"), None);
        assert_eq!(exact_decimal("nan"), None);
    }

    /// An error anywhere in a reply is found, however deep.
    #[test]
    fn an_error_inside_a_reply_is_found() {
        let error = Frame::Error(b"WRONGTYPE nope".to_vec());
        let reply = Frame::Array(vec![
            Frame::Integer(1),
            Frame::Map(vec![(Frame::Bulk(b"k".to_vec()), Frame::Set(vec![error]))]),
        ]);
        assert_eq!(first_error(&reply), Some(&b"WRONGTYPE nope"[..]));
        assert_eq!(first_error(&Frame::Array(vec![Frame::Integer(1)])), None);
    }
}
