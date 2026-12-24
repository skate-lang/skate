//! `@skate.toml`: TOML text read into values of a type.
//!
//! The `toml` crate parses the text, which is then built into the tree
//! `@skate.json`'s decoder reads ([`crate::json::decode_toml`]), so a
//! record, a default or an issue means the same in both formats. This
//! file is the only one that calls the crate, so a Skate built without
//! `@skate.toml` leaves it out.

use indexmap::IndexMap;
use skate_vm::{Args, Json, Trap, Value, Vm};
use toml::Spanned;
use toml::de::{DeString, DeTable, DeValue};
use toml::value::{Datetime, Offset};

use crate::json::{MomentKind, TomlMoment};
use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.toml.Toml.decode", toml_decode),
    ("@skate.toml.InvalidToml.message", invalid_toml_message),
];

/// Why text isn't TOML, and where: the byte offset.
#[derive(Debug, PartialEq)]
pub struct Invalid {
    at: usize,
    reason: String,
}

/// TOML text as the tree the decoder reads: tables as objects, arrays
/// as arrays, numbers as their text, and dates and times as
/// [`TomlMoment`] leaves. An integer's text is decimal digits and a
/// sign, and a float's keeps its `.` or exponent, which is how the
/// decoder tells them apart.
pub fn parse(text: &str) -> Result<Value, Invalid> {
    match DeTable::parse(text) {
        Ok(table) => {
            refuse_too_deep(table.get_ref())?;
            find_unreadable(table.get_ref())?;
            Ok(build_table(table.get_ref()))
        }
        Err(error) => Err(Invalid {
            at: error.span().map_or(0, |span| span.start),
            reason: error.message().trim().to_string(),
        }),
    }
}

/// The first number the parser passed whose text isn't one: it checks a
/// number's characters, and leaves its value to whoever reads it, so
/// `1_000` followed by stray bytes, an integer past 64 bits, or a float
/// past `f64` (`1e400`) reach here. Each is refused as the `toml`
/// crate's own reader refuses it, where it starts.
fn find_unreadable(table: &DeTable<'_>) -> Result<(), Invalid> {
    let mut pending: Vec<&Spanned<DeValue<'_>>> = table.values().collect();
    while let Some(value) = pending.pop() {
        let refused = match value.get_ref() {
            DeValue::Integer(integer) => i64::from_str_radix(integer.as_str(), integer.radix())
                .is_err()
                .then_some("the integer is out of range: TOML's integers are 64-bit"),
            DeValue::Float(float) => float
                .as_str()
                .parse::<f64>()
                .map_or(true, |f| f.is_infinite() && !float.as_str().contains("inf"))
                .then_some("the float is out of range"),
            DeValue::Array(items) => {
                pending.extend(items.iter());
                None
            }
            DeValue::Table(table) => {
                pending.extend(table.values());
                None
            }
            _ => None,
        };
        if let Some(reason) = refused {
            return Err(Invalid {
                at: value.span().start,
                reason: reason.to_string(),
            });
        }
    }
    Ok(())
}

/// Refuses a document whose tables and arrays nest deeper than any walk
/// over a value goes (`skate_vm::depth::MAX_DEPTH`), at the first value
/// past it. The parser limits each way of nesting on its own, but not
/// their product: 50 inline tables, each opened by a key of 51 dotted
/// parts, parse to 2,550 levels. Walked with a list, not by recursion.
fn refuse_too_deep(table: &DeTable<'_>) -> Result<(), Invalid> {
    let deep = skate_vm::depth::MAX_DEPTH;
    let mut waiting: Vec<(&toml::Spanned<DeValue<'_>>, usize)> =
        table.values().map(|value| (value, 1)).collect();
    while let Some((value, depth)) = waiting.pop() {
        let inner: Vec<&toml::Spanned<DeValue<'_>>> = match value.get_ref() {
            DeValue::Table(table) => table.values().collect(),
            DeValue::Array(items) => items.iter().collect(),
            _ => continue,
        };
        if depth >= deep {
            return Err(Invalid {
                at: value.span().start,
                reason: format!(
                    "tables and arrays nest more than {deep} deep here, more than a value may"
                ),
            });
        }
        waiting.extend(inner.into_iter().map(|value| (value, depth + 1)));
    }
    Ok(())
}

fn build_table(table: &DeTable<'_>) -> Value {
    let members: IndexMap<String, Value> = table
        .iter()
        .map(|(key, value)| (key.get_ref().to_string(), build_value(value.get_ref())))
        .collect();
    Value::json(Json::Object(members))
}

fn build_value(value: &DeValue<'_>) -> Value {
    match value {
        DeValue::String(text) => Value::json(Json::String(text.to_string())),
        DeValue::Integer(integer) => Value::json(Json::Number(to_decimal_digits(
            integer.as_str(),
            integer.radix(),
        ))),
        DeValue::Float(float) => Value::json(Json::Number(to_number_text(float.as_str()))),
        DeValue::Boolean(on) => Value::json(Json::Bool(*on)),
        DeValue::Datetime(datetime) => Value::handle(to_moment(datetime)),
        DeValue::Array(items) => Value::json(Json::Array(
            items
                .iter()
                .map(|item| build_value(item.get_ref()))
                .collect(),
        )),
        DeValue::Table(table) => build_table(table),
    }
}

/// A TOML integer in decimal, as JSON writes a number: `0xff` is `255`.
/// TOML's integers are 64-bit, and [`find_unreadable`] has refused any
/// wider.
fn to_decimal_digits(digits: &str, radix: u32) -> String {
    let digits = digits.replace('_', "");
    match i128::from_str_radix(&digits, radix) {
        Ok(n) => n.to_string(),
        Err(_) => digits,
    }
}

/// A TOML float as JSON's number text, so a `decimal` is read exactly
/// as it was written. `inf` and `nan` stay as they are: no number type
/// reads them, so each is an issue naming what was written.
fn to_number_text(text: &str) -> String {
    let text = text.replace('_', "");
    text.strip_prefix('+').unwrap_or(&text).to_string()
}

/// A date, a time or both, with what kind of moment it is and, for an
/// offset date-time, the instant.
fn to_moment(datetime: &Datetime) -> TomlMoment {
    let kind = match (datetime.date, datetime.time, datetime.offset) {
        (Some(_), Some(_), Some(_)) => MomentKind::Offset,
        (Some(_), Some(_), None) => MomentKind::LocalDateTime,
        (Some(_), None, _) => MomentKind::LocalDate,
        (None, _, _) => MomentKind::LocalTime,
    };
    let micros = match (datetime.date, datetime.time, datetime.offset) {
        (Some(date), Some(time), Some(offset)) => {
            // Written out in full, seconds and offset included, for the
            // one reader of instants: TOML may leave seconds out, and its
            // own display then does too.
            let fraction = time.nanosecond.unwrap_or(0) / 1000;
            let zone = match offset {
                Offset::Z => "Z".to_string(),
                Offset::Custom { minutes } => {
                    let sign = if minutes < 0 { '-' } else { '+' };
                    let minutes = minutes.unsigned_abs();
                    format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
                }
            };
            crate::timestamp::from_wire(&format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{fraction:06}{zone}",
                date.year,
                date.month,
                date.day,
                time.hour,
                time.minute,
                time.second.unwrap_or(0),
            ))
        }
        _ => None,
    };
    TomlMoment {
        kind,
        text: datetime.to_string(),
        micros,
        leap_second: datetime.time.is_some_and(|time| time.second == Some(60)),
    }
}

/// What parsing `text` may take: the `toml` crate's tree, which is
/// outside the run's count, and the tree built from it, which is in it
/// once made. Both are many times the size of the text (a node for each
/// `1,`), so room for them is asked for before parsing: a value, with a
/// key, at each place one can start (after `=`, `,`, `[` or `{`, or on
/// a new line), and the text, which both trees copy.
fn estimate_parse(text: &str) -> usize {
    let starts = text
        .bytes()
        .filter(|byte| matches!(byte, b'=' | b',' | b'[' | b'{' | b'\n'))
        .count()
        + 1;
    let crate_tree = size_of::<Spanned<DeValue<'_>>>() + size_of::<Spanned<DeString<'_>>>();
    let built = skate_vm::heap::estimate_json(0) + size_of::<Value>();
    starts
        .saturating_mul(crate_tree + built)
        .saturating_add(text.len().saturating_mul(2))
}

/// `Toml.decode($Value, text, maxIssues, rules)`: as `Json.decode`.
fn toml_decode(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 0).clone() else {
        return Err(wrong("`Toml.decode` without a type"));
    };
    let text = vm.arg(args, 1).as_str().to_string();
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    vm.room_for(estimate_parse(&text))?;
    let tree = match parse(&text) {
        Ok(tree) => tree,
        Err(invalid) => return Ok(invalid_toml(vm, &text, invalid)),
    };
    match crate::json::decode_toml(vm, &ty, &tree, max)? {
        Err(issues) => Ok(crate::json::issues_failure(vm, "DecodeError", issues)),
        Ok(value) => {
            let value = crate::json::run_setters(vm, &ty, value)?;
            crate::json::checked(vm, value, &rules, max, "DecodeError")
        }
    }
}

fn invalid_toml(vm: &Vm<'_>, text: &str, invalid: Invalid) -> Value {
    let (line, column) = crate::json::position(text, invalid.at);
    let error = vm.std_record(
        "InvalidToml",
        &[
            ("line", Value::Int(line)),
            ("column", Value::Int(column)),
            ("reason", Value::str(invalid.reason)),
        ],
    );
    Value::failure(error, Vec::new())
}

fn invalid_toml_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let line = vm.field(error, "line").as_int();
    let column = vm.field(error, "column").as_int();
    let reason = vm.field(error, "reason").as_str().to_string();
    Ok(Value::str(format!(
        "invalid TOML at line {line}, column {column}: {reason}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_failure(text: &str) -> (i64, i64, String) {
        let invalid = parse(text).expect_err("invalid");
        let (line, column) = crate::json::position(text, invalid.at);
        (line, column, invalid.reason)
    }

    fn parse_moment(text: &str) -> TomlMoment {
        let table = DeTable::parse(text).expect("TOML");
        let value = table.get_ref().get("at").expect("an `at` key");
        match value.get_ref() {
            DeValue::Datetime(datetime) => to_moment(datetime),
            other => panic!("not a date or time: {other:?}"),
        }
    }

    /// `build_value` recurses once a level, and the decoder after it,
    /// which is safe because the parser refuses a document nested as
    /// deep as any walk over a value goes (`skate_vm::depth`) in each
    /// way TOML nests: a table header, a dotted key and inline tables.
    /// 100,000 levels are refused too, without overflowing the stack of
    /// a worker's thread; 20 are read.
    #[test]
    fn a_document_nested_too_deep_is_refused() {
        let nest = |levels: usize| {
            [
                format!("[{}a]\n", "a.".repeat(levels)),
                format!("{}a = 1\n", "a.".repeat(levels)),
                format!("x = {}1{}\n", "{a = ".repeat(levels), "}".repeat(levels)),
            ]
        };
        let deep = skate_vm::depth::MAX_DEPTH;
        let read = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                [20, deep, 100_000].map(|levels| nest(levels).map(|text| parse(&text).is_ok()))
            })
            .expect("a thread")
            .join()
            .expect("parsed");
        assert_eq!(read, [[true; 3], [false; 3], [false; 3]]);
    }

    /// Numbers the parser passes but can't be read, found by the
    /// `toml_build` fuzz target: stray bytes after an integer's digits,
    /// and integers and floats past their range, are refused where they
    /// start, as the `toml` crate's own reader refuses them; the largest
    /// that fit are read.
    #[test]
    fn a_number_that_cant_be_read_is_refused() {
        for text in [
            "a = 1_000\0\0872036854775808\n",
            "a = 9223372036854775808\n",
            "a = -9223372036854775809\n",
            "a = 0xffffffffffffffffff\n",
            "a = 1e400\n",
            "a = [1, { b = -1e309 }]\n",
        ] {
            assert!(text.parse::<toml::Table>().is_err(), "{text:?}");
            let invalid = parse(text).expect_err(text);
            assert!(invalid.reason.contains("out of range"), "{text:?}");
        }
        for text in [
            "a = 9223372036854775807\n",
            "a = -9223372036854775808\n",
            "a = 0x7fffffffffffffff\n",
            "a = 1.7976931348623157e308\n",
            "a = [-inf, nan, 1e-400]\n",
        ] {
            assert!(text.parse::<toml::Table>().is_ok(), "{text:?}");
            assert!(parse(text).is_ok(), "{text:?}");
        }
    }

    /// Inline tables opened by dotted keys nest as their product, which
    /// the parser doesn't limit: refused past 128 levels in all, at the
    /// value that goes past, and read at 128. An array is a level too.
    #[test]
    fn nesting_is_counted_across_inline_tables_and_dotted_keys() {
        // `x = {a.a.….a = {…}}`, `x` a level and each inline table as
        // many as its key has parts; or arrays inside the innermost.
        let nest = |parts: &[usize], arrays: usize| {
            let opened: String = parts
                .iter()
                .map(|&count| format!("{{{} = ", vec!["a"; count].join(".")))
                .collect();
            format!(
                "x = {opened}{}1{}{}\n",
                "[".repeat(arrays),
                "]".repeat(arrays),
                "}".repeat(parts.len())
            )
        };
        let texts = [
            nest(&[32, 32, 32, 31], 0),
            nest(&[32, 32, 32, 32], 0),
            nest(&[51; 50], 0),
            nest(&[32, 32, 32], 31),
            nest(&[32, 32, 32], 32),
        ];
        let read = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                texts.map(|text| parse(&text).map(|_| ()).map_err(|invalid| invalid.reason))
            })
            .expect("a thread")
            .join()
            .expect("parsed");
        let too_deep = Err(String::from(
            "tables and arrays nest more than 128 deep here, more than a value may",
        ));
        assert_eq!(
            read,
            [Ok(()), too_deep.clone(), too_deep.clone(), Ok(()), too_deep,]
        );
    }

    #[test]
    fn says_where_the_text_stops_being_toml() {
        // The column counts characters, not bytes: `é` is two bytes.
        let (line, column, reason) = find_failure("name = 'é'\nport = \n");
        assert_eq!((line, column), (2, 8));
        assert!(!reason.is_empty());
        let (line, column, _) = find_failure("a = 1\na = 2\n");
        assert_eq!((line, column), (2, 1));
    }

    #[test]
    fn integers_are_written_in_decimal() {
        assert_eq!(to_decimal_digits("ff", 16), "255");
        assert_eq!(to_decimal_digits("755", 8), "493");
        assert_eq!(to_decimal_digits("1_000", 10), "1000");
        assert_eq!(
            to_decimal_digits("-9223372036854775808", 10),
            "-9223372036854775808"
        );
    }

    #[test]
    fn floats_keep_their_digits() {
        assert_eq!(to_number_text("1.50"), "1.50");
        assert_eq!(to_number_text("+1_000.25"), "1000.25");
        assert_eq!(to_number_text("-inf"), "-inf");
    }

    #[test]
    fn an_offset_is_applied() {
        let utc = parse_moment("at = 2026-11-23T09:30:00Z");
        let plus_two = parse_moment("at = 2026-11-23T09:30:00+02:00");
        let minus_half = parse_moment("at = 2026-11-23T09:30:00-00:30");
        assert_eq!(utc.kind, MomentKind::Offset);
        let utc = utc.micros.expect("an instant");
        assert_eq!(plus_two.micros, Some(utc - 2 * 3_600_000_000));
        assert_eq!(minus_half.micros, Some(utc + 30 * 60_000_000));
    }

    #[test]
    fn seconds_and_fractions_are_optional_and_cut_at_microseconds() {
        let whole = parse_moment("at = 2026-11-23T09:30Z")
            .micros
            .expect("instant");
        let fine = parse_moment("at = 2026-11-23T09:30:00.123456789Z");
        assert_eq!(fine.micros, Some(whole + 123_456));
    }

    #[test]
    fn local_moments_have_no_instant() {
        for (text, kind) in [
            ("at = 2026-11-23T09:30:00", MomentKind::LocalDateTime),
            ("at = 2026-11-23", MomentKind::LocalDate),
            ("at = 09:30:00", MomentKind::LocalTime),
        ] {
            let moment = parse_moment(text);
            assert_eq!((moment.kind, moment.micros), (kind, None), "{text}");
        }
    }

    #[test]
    fn an_offset_date_time_a_timestamp_cant_hold_has_no_instant() {
        // TOML allows a leap second; a `Timestamp` has none.
        let leap = parse_moment("at = 2016-12-31T23:59:60Z");
        assert_eq!((leap.micros, leap.leap_second), (None, true));
        // A `Timestamp`'s last second starts at 9999-12-30T22:00:00Z,
        // a day before the year ends, so every TOML year fits but the
        // last day of the last; an offset moves the edge with it.
        let last = parse_moment("at = 9999-12-30T22:00:00Z");
        assert_eq!(last.micros, Some(253_402_207_200_000_000));
        let past = parse_moment("at = 9999-12-30T22:00:01Z");
        assert_eq!((past.micros, past.leap_second), (None, false));
        let east = parse_moment("at = 9999-12-30T23:00:00+01:00");
        assert_eq!(east.micros, last.micros);
    }
}
