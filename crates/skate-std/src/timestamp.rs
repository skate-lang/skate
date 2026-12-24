//! `@skate.timestamp`: instants on the UTC timeline.
//!
//! A `Timestamp` is `opaque(s64)` holding **microseconds** since the
//! Unix epoch, so at runtime it is an `s64` and nothing else: there is
//! no wrapper and no tag. Every native here therefore takes or returns
//! a plain integer, and what keeps the number from being mistaken for a
//! count of anything else is the checker, not the representation.
//!
//! Microseconds because that is Postgres's precision, so a
//! `timestamptz` column round-trips exactly.

use jiff::Timestamp as Instant;
use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[
    ("@skate.timestamp.Timestamp.now", now),
    ("@skate.timestamp.Timestamp.fromSeconds", from_seconds),
    (
        "@skate.timestamp.Timestamp.fromMilliseconds",
        from_milliseconds,
    ),
    (
        "@skate.timestamp.Timestamp.fromMicroseconds",
        from_microseconds,
    ),
    ("@skate.timestamp.Timestamp.parse", parse),
    ("@skate.timestamp.Timestamp.toSeconds", to_seconds),
    ("@skate.timestamp.Timestamp.toMilliseconds", to_milliseconds),
    ("@skate.timestamp.Timestamp.toMicroseconds", to_microseconds),
    ("@skate.timestamp.Timestamp.toIso", to_iso),
    // A hook's native is named for its package, not its type.
    ("@skate.timestamp.@compare", crate::compare_values),
    ("@skate.timestamp.@toString", to_iso),
    ("@skate.errors.InvalidTimestamp.message", invalid_message),
    ("@skate.timestamp.Duration.parse", parse_duration),
    ("@skate.timestamp.Duration.toIso", duration_iso),
];

/// The microseconds a `Timestamp` holds, from the value the VM has.
fn micros(vm: &Vm<'_>, args: Args) -> i64 {
    vm.arg(args, 0).as_int()
}

fn out_of_range(what: &str, value: i64) -> Trap {
    Trap::new(
        TrapKind::IntegerOverflow,
        format!("`{what}({value})` is outside the range of a `Timestamp`"),
    )
}

/// The instant now: a test's clock once `advanceTime` has moved it,
/// the real one otherwise.
fn now(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(crate::timers::now()))
}

fn from_seconds(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let seconds = vm.arg(args, 0).as_int();
    seconds
        .checked_mul(1_000_000)
        .filter(|&micros| Instant::from_microsecond(micros).is_ok())
        .map(Value::Int)
        .ok_or_else(|| out_of_range("Timestamp.fromSeconds", seconds))
}

fn from_milliseconds(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let millis = vm.arg(args, 0).as_int();
    millis
        .checked_mul(1_000)
        .filter(|&micros| Instant::from_microsecond(micros).is_ok())
        .map(Value::Int)
        .ok_or_else(|| out_of_range("Timestamp.fromMilliseconds", millis))
}

fn from_microseconds(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let micros = vm.arg(args, 0).as_int();
    if Instant::from_microsecond(micros).is_err() {
        return Err(out_of_range("Timestamp.fromMicroseconds", micros));
    }
    Ok(Value::Int(micros))
}

/// Division that rounds **toward the past** rather than toward zero, so
/// truncating an instant before 1970 doesn't move it forward: Rust's `/`
/// gives -1 for `-1_500_000 / 1_000_000`, and the second before the
/// epoch is -2.
fn floor_div(micros: i64, per: i64) -> i64 {
    micros.div_euclid(per)
}

fn to_seconds(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(floor_div(micros(vm, args), 1_000_000)))
}

fn to_milliseconds(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(floor_div(micros(vm, args), 1_000)))
}

fn to_microseconds(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(micros(vm, args)))
}

/// The microseconds of a `Timestamp` in RFC 3339 with `Z`: what
/// `toIso` gives, and what a `Timestamp` is on a JSON wire (*Opaque
/// types on the wire*), so the JSON codec writes it through here.
pub(crate) fn iso(micros: i64) -> Result<String, Trap> {
    let instant = Instant::from_microsecond(micros).map_err(|error| {
        Trap::new(
            TrapKind::IntegerOverflow,
            format!("a `Timestamp` outside the range jiff can write: {error}"),
        )
    })?;
    // jiff writes RFC 3339 with `Z` and trims a zero fraction, which is
    // the form this type promises.
    Ok(instant.to_string())
}

/// The microseconds of a `Timestamp` in SQLite's own form,
/// `'YYYY-MM-DD HH:MM:SS'` with **six fractional digits or none**.
///
/// **Deliberately not [`iso`], and the two must stay apart.** In a
/// column the stored bytes are also the sort key and the column is
/// shared with other writers, so the conservative form is the store's
/// own convention, not the strictest standard: with both spellings
/// present `'2026-10-29T14:03:00Z' > '2026-10-29 14:03:00'` is true for
/// the same instant, and `ORDER BY` puts 15:03 after 16:03. The
/// fraction is all six digits or absent for the same reason --
/// `'…00.5' = '…00.500000'` is **0** in SQLite, so trimming zeros
/// breaks equality between two writers of the same instant. `toIso`
/// trims, because there the bytes are nobody's sort key.
pub(crate) fn sqlite(micros: i64) -> Result<String, Trap> {
    let instant = Instant::from_microsecond(micros).map_err(|error| {
        Trap::new(
            TrapKind::IntegerOverflow,
            format!("a `Timestamp` outside the range jiff can write: {error}"),
        )
    })?;
    let seconds = instant.strftime("%Y-%m-%d %H:%M:%S").to_string();
    // Rounded toward the past, as `toSeconds` is, so the fraction of an
    // instant before the epoch is the part after the second it is in.
    match micros.rem_euclid(1_000_000) {
        0 => Ok(seconds),
        fraction => Ok(format!("{seconds}.{fraction:06}")),
    }
}

/// The forms an instant is **read** from -- a JSON string, a database
/// column -- as microseconds since the epoch; `None` for anything else.
///
/// Accepted, and nothing else:
///
/// ```text
/// YYYY-MM-DD HH:MM:SS[.f…]            no offset: read as UTC
/// YYYY-MM-DD HH:MM:SS[.f…]Z or z
/// YYYY-MM-DD HH:MM:SS[.f…]±HH:MM
/// ```
///
/// with `T` or `t` in place of the space, and one to nine fractional
/// digits, truncated to the six a `Timestamp` holds.
///
/// **Narrower than SQLite's own parser, deliberately.** SQLite reads a
/// date on its own, a time on its own and a value without seconds, and
/// `datetime('12:30:00')` is `2000-01-01 12:30:00` -- a wrong answer it
/// hands over without complaint. The short forms also sort *before* the
/// 19-character form for the same instant, so they break `=` as well. A
/// comma decimal separator, `+0200` and `+02` are refused because
/// SQLite itself reads them as NULL; lowercase `t` and `z` are accepted
/// because RFC 3339 allows them, even though SQLite cannot read them.
///
/// **Wider than [`parse`], also deliberately.** `Timestamp.parse`
/// refuses text with no offset, because a program being asked for an
/// instant can be told to say which clock it meant. A column or a
/// document is what arrived: a missing offset read as UTC is the only
/// answer available, and the one documented.
pub(crate) fn from_wire(text: &str) -> Option<i64> {
    let number = |text: &str| -> Option<i64> {
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse().ok())?
    };
    let (date, rest) = text.split_at_checked(10)?;
    let (year, month, day) = match *date.split('-').collect::<Vec<_>>() {
        [y, m, d] if (y.len(), m.len(), d.len()) == (4, 2, 2) => {
            (number(y)?, number(m)?, number(d)?)
        }
        _ => return None,
    };
    let rest = rest.strip_prefix([' ', 'T', 't'])?;
    let (time, rest) = rest.split_at_checked(8)?;
    let (hour, minute, second) = match *time.split(':').collect::<Vec<_>>() {
        [h, m, s] if (h.len(), m.len(), s.len()) == (2, 2, 2) => {
            (number(h)?, number(m)?, number(s)?)
        }
        _ => return None,
    };
    let (micros, rest) = match rest.strip_prefix('.') {
        None => (0, rest),
        Some(after) => {
            let end = after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len());
            let (digits, rest) = after.split_at(end);
            if digits.is_empty() || digits.len() > 9 {
                return None;
            }
            // Padded on the right to microseconds and cut there: `.5`
            // is half a second, and a ninth digit is finer than this
            // type holds.
            (number(&format!("{digits:0<6}")[..6])?, rest)
        }
    };
    let offset = match rest {
        "" | "Z" | "z" => 0,
        _ => {
            let (sign, rest) = match rest.split_at_checked(1)? {
                ("+", rest) => (1, rest),
                ("-", rest) => (-1, rest),
                _ => return None,
            };
            match *rest.split(':').collect::<Vec<_>>() {
                [h, m] if (h.len(), m.len()) == (2, 2) => {
                    sign * (number(h)? * 3_600 + number(m)? * 60)
                }
                _ => return None,
            }
        }
    };
    let date = jiff::civil::Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    )
    .ok()?;
    let time = jiff::civil::Time::new(
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        i32::try_from(micros * 1_000).ok()?,
    )
    .ok()?;
    let offset = jiff::tz::Offset::from_seconds(i32::try_from(offset).ok()?).ok()?;
    Some(
        offset
            .to_timestamp(date.to_datetime(time))
            .ok()?
            .as_microsecond(),
    )
}

fn to_iso(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(iso(micros(vm, args))?))
}

fn parse(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    match text.parse::<Instant>() {
        Ok(instant) => Ok(Value::ok(Value::Int(instant.as_microsecond()))),
        Err(error) => {
            // jiff's own message names the offset when that's what's
            // wrong; the hint for the commonest case is added here
            // because "no offset" is almost always "meant UTC".
            let mut reason = error.to_string();
            if !has_offset(&text) {
                reason = format!(
                    "{reason} (it has no offset, so it doesn't say which time zone it's in: add `Z` if it's UTC)"
                );
            }
            let error = vm.std_record(
                "InvalidTimestamp",
                &[("text", Value::str(text)), ("reason", Value::str(reason))],
            );
            Ok(Value::failure(error, Vec::new()))
        }
    }
}

/// Whether RFC 3339's offset is present: `Z`, or `+hh:mm` / `-hh:mm`
/// after the time. Only used to add a hint, so it may be approximate --
/// jiff decides what parses.
fn has_offset(text: &str) -> bool {
    let after_date = text.split('T').nth(1).unwrap_or("");
    after_date.ends_with('Z')
        || after_date.ends_with('z')
        || after_date.contains('+')
        || after_date.rsplit(':').count() > 1 && after_date.contains('-')
}

/// `Duration.parse`: the two forms `skate-duration` reads, nothing else.
fn parse_duration(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    match skate_duration::parse(&text) {
        Ok(micros) => Ok(Value::ok(Value::Int(micros))),
        Err(reason) => {
            let error = vm.std_record(
                "InvalidDuration",
                &[("text", Value::str(text)), ("reason", Value::str(reason))],
            );
            Ok(Value::failure(error, Vec::new()))
        }
    }
}

/// A `Duration` in ISO 8601, days as hours.
fn duration_iso(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(skate_duration::to_iso(micros(vm, args))))
}

fn invalid_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let text = vm.field(error, "text").as_str().to_string();
    let reason = vm.field(error, "reason").as_str().to_string();
    Ok(Value::str(format!("`{text}` isn't an instant: {reason}")))
}
