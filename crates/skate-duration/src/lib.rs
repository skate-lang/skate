//! A duration as text, in microseconds: the one reader and writer
//! that `Duration.parse`, a `Duration` field in JSON or `skate.toml`, and
//! `skate.toml`'s own settings share, so the grammar exists once.
//!
//! Exactly two forms are read:
//!
//! 1. **The short form:** an optional `-`, then one or more parts, each
//!    a whole number and a unit, with the units from largest to smallest,
//!    each at most once, and nothing between: `14d`, `36h`, `1h30m`,
//!    `250ms`, `-5m`, `0s`. Units are `d` (24 hours), `h`, `m` (minutes),
//!    `s` and `ms`. A number has no leading zeros (`0` itself is fine),
//!    no fraction and no sign of its own.
//! 2. **ISO 8601, exact units only:** an optional `-`, `P`, then days
//!    (`nD`) and/or `T` followed by hours, minutes and seconds (`nH`,
//!    `nM`, `nS`, in that order, each at most once), seconds with up to
//!    six fractional digits after a `.`: `P14D`, `PT36H`, `PT1H30M`,
//!    `PT0.25S`. Years, months (`M` before `T`) and weeks have no fixed
//!    length here and are refused, as is a `,` for the decimal point.
//!
//! Everything else is refused, and the error lists both forms. Written
//! out, a duration is ISO 8601 with days as hours (`PT336H`), so any reader
//! gets it back exactly.

/// Microseconds in each unit.
const MS: i128 = 1_000;
const SECOND: i128 = 1_000_000;
const MINUTE: i128 = 60 * SECOND;
const HOUR: i128 = 60 * MINUTE;
const DAY: i128 = 24 * HOUR;

/// What every refusal ends with: the two forms, with examples.
pub const FORMS: &str = "a duration is written `14d`, `36h`, `1h30m`, or `250ms` (units `d`, `h`, `m`, `s`, `ms`, largest first), or in ISO 8601 as `P14D`, `PT36H`, `PT1H30M`, or `PT0.25S` (days, hours, minutes, and seconds only)";

/// The duration `text` writes, in microseconds, or why it isn't one.
pub fn parse(text: &str) -> Result<i64, String> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let micros = if let Some(iso) = rest.strip_prefix('P') {
        iso_form(iso)
    } else {
        short_form(rest)
    }
    .map_err(|why| format!("`{text}` isn't a duration: {why}; {FORMS}"))?;
    let micros = if negative { -micros } else { micros };
    i64::try_from(micros).map_err(|_| {
        format!("`{text}` is too long a duration: a `Duration` holds at most about 292,000 years")
    })
}

/// The short form, after any `-`.
fn short_form(text: &str) -> Result<i128, String> {
    if text.is_empty() {
        return Err("there's nothing to read".to_string());
    }
    // Largest first, each at most once: the order of this list is the
    // order parts must come in.
    let units: [(&str, i128); 5] = [
        ("d", DAY),
        ("h", HOUR),
        ("ms", MS),
        ("m", MINUTE),
        ("s", SECOND),
    ];
    let rank = |unit: &str| match unit {
        "d" => 0,
        "h" => 1,
        "m" => 2,
        "s" => 3,
        _ => 4,
    };
    let mut total: i128 = 0;
    let mut last: Option<usize> = None;
    let mut rest = text;
    while !rest.is_empty() {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return Err(format!("`{rest}` doesn't start with a whole number"));
        }
        let (number, after) = rest.split_at(digits);
        if number.len() > 1 && number.starts_with('0') {
            return Err(format!("`{number}` has a leading zero"));
        }
        let Some((unit, per)) = units.iter().find(|(unit, _)| after.starts_with(unit)) else {
            let what: String = after.chars().take(3).collect();
            return Err(if what.is_empty() {
                format!("`{number}` has no unit")
            } else if what.starts_with('.') || what.starts_with(',') {
                "a number can't have a fraction: write `1h30m`, not `1.5h`".to_string()
            } else {
                format!("`{what}` isn't a unit")
            });
        };
        // `30sec`, `5mins`: a unit that runs on into a word is the word.
        if after[unit.len()..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            let word: String = after
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .collect();
            return Err(format!("`{word}` isn't a unit"));
        }
        let order = rank(unit);
        if last.is_some_and(|previous| previous >= order) {
            return Err("its units go from largest to smallest, each once".to_string());
        }
        last = Some(order);
        let number: i128 = number
            .parse()
            .map_err(|_| format!("`{number}` is too large"))?;
        total = number
            .checked_mul(*per)
            .and_then(|part| total.checked_add(part))
            .ok_or_else(|| "it's too long".to_string())?;
        rest = &after[unit.len()..];
    }
    Ok(total)
}

/// ISO 8601, after any `-` and the `P`.
fn iso_form(text: &str) -> Result<i128, String> {
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let mut total: i128 = 0;
    let mut any = false;
    if !date.is_empty() {
        let Some(days) = date.strip_suffix('D') else {
            return Err(
                if date.contains('Y') || date.contains('M') || date.contains('W') {
                    "years, months, and weeks have no fixed length: write days (`P14D`) or hours"
                        .to_string()
                } else {
                    format!("`{date}` isn't a number of days (`14D`)")
                },
            );
        };
        total = whole(days)?
            .checked_mul(DAY)
            .ok_or_else(|| "it's too long".to_string())?;
        any = true;
    }
    if let Some(time) = time {
        if time.is_empty() {
            return Err("`T` has nothing after it".to_string());
        }
        let mut rest = time;
        let mut last = 0;
        while !rest.is_empty() {
            let end = rest
                .find(|c: char| c.is_ascii_alphabetic())
                .ok_or_else(|| format!("`{rest}` has no unit"))?;
            let (number, after) = rest.split_at(end);
            let unit = &after[..1];
            let order = match unit {
                "H" => 1,
                "M" => 2,
                "S" => 3,
                _ => return Err(format!("`{unit}` isn't an hour, minute, or second")),
            };
            if order <= last {
                return Err("hours, minutes, and seconds go in that order, each once".to_string());
            }
            last = order;
            let part = if unit == "S" {
                seconds(number)?
            } else {
                let per = if unit == "H" { HOUR } else { MINUTE };
                whole(number)?
                    .checked_mul(per)
                    .ok_or_else(|| "it's too long".to_string())?
            };
            total = total
                .checked_add(part)
                .ok_or_else(|| "it's too long".to_string())?;
            rest = &after[1..];
        }
        any = true;
    }
    if !any {
        return Err("`P` has nothing after it".to_string());
    }
    Ok(total)
}

fn whole(text: &str) -> Result<i128, String> {
    if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit()) {
        return Err(if text.contains(',') || text.contains('.') {
            "only seconds may have a fraction".to_string()
        } else {
            format!("`{text}` isn't a whole number")
        });
    }
    text.parse().map_err(|_| format!("`{text}` is too large"))
}

/// Seconds, with up to six fractional digits after a `.`.
fn seconds(text: &str) -> Result<i128, String> {
    if text.contains(',') {
        return Err("the decimal point is `.`, not `,`".to_string());
    }
    let (whole_part, fraction) = text.split_once('.').unwrap_or((text, ""));
    let mut micros = whole(whole_part)?
        .checked_mul(SECOND)
        .ok_or_else(|| "it's too long".to_string())?;
    if text.contains('.') {
        if fraction.is_empty()
            || fraction.len() > 6
            || !fraction.chars().all(|c| c.is_ascii_digit())
        {
            return Err("seconds have one to six digits after the `.`".to_string());
        }
        let padded = format!("{fraction:0<6}");
        micros += padded
            .parse::<i128>()
            .map_err(|_| "a bad fraction".to_string())?;
    }
    Ok(micros)
}

/// A duration written in ISO 8601, days as hours so any reader gets it back
/// exactly: `PT336H`, `PT1H30M`, `PT0.25S`, `-PT5M`, `PT0S`.
pub fn to_iso(micros: i64) -> String {
    let magnitude = i128::from(micros).abs();
    let sign = if micros < 0 { "-" } else { "" };
    if magnitude == 0 {
        return "PT0S".to_string();
    }
    let hours = magnitude / HOUR;
    let minutes = magnitude % HOUR / MINUTE;
    let whole_seconds = magnitude % MINUTE / SECOND;
    let fraction = magnitude % SECOND;
    let mut out = format!("{sign}PT");
    if hours > 0 {
        out.push_str(&format!("{hours}H"));
    }
    if minutes > 0 {
        out.push_str(&format!("{minutes}M"));
    }
    if whole_seconds > 0 || fraction > 0 {
        out.push_str(&whole_seconds.to_string());
        if fraction > 0 {
            let digits = format!("{fraction:06}");
            out.push('.');
            out.push_str(digits.trim_end_matches('0'));
        }
        out.push('S');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000_000;

    #[test]
    fn the_short_form() {
        assert_eq!(parse("14d"), Ok(14 * 24 * 3600 * S));
        assert_eq!(parse("36h"), Ok(36 * 3600 * S));
        assert_eq!(parse("1h30m"), Ok(5400 * S));
        assert_eq!(parse("250ms"), Ok(250_000));
        assert_eq!(parse("90s"), Ok(90 * S));
        assert_eq!(
            parse("1d2h3m4s5ms"),
            Ok(((24 + 2) * 3600 + 3 * 60 + 4) * S + 5000)
        );
        assert_eq!(parse("-5m"), Ok(-300 * S));
        assert_eq!(parse("0s"), Ok(0));
    }

    #[test]
    fn iso_8601_exact_units() {
        assert_eq!(parse("P14D"), Ok(14 * 24 * 3600 * S));
        assert_eq!(parse("PT36H"), Ok(36 * 3600 * S));
        assert_eq!(parse("PT1H30M"), parse("1h30m"));
        assert_eq!(parse("PT0.25S"), Ok(250_000));
        assert_eq!(parse("PT0.000001S"), Ok(1));
        assert_eq!(parse("P1DT1H"), Ok(25 * 3600 * S));
        assert_eq!(parse("-PT5M"), Ok(-300 * S));
    }

    #[test]
    fn everything_else_is_refused_with_both_forms() {
        for text in [
            "",
            "1.5h",
            "01h",
            "1m30h",
            "1h1h",
            "P1M",
            "P1W",
            "P1Y",
            "3 weeks",
            "14",
            "h",
            "P",
            "PT",
            "PT1,5S",
            "PT0.1234567S",
            "PT1S1M",
            "14D",
            "p14d",
            "+5m",
            "1d ",
            " 1d",
            "5mins",
        ] {
            let error = parse(text).expect_err(text);
            assert!(error.contains("ISO 8601"), "{text}: {error}");
        }
    }

    #[test]
    fn too_long_is_refused() {
        assert!(parse("999999999999d").is_err());
        assert!(parse("106751991d").is_ok());
        assert!(parse("106751992d").is_err());
    }

    #[test]
    fn written_as_iso_with_days_as_hours() {
        assert_eq!(to_iso(14 * 24 * 3600 * S), "PT336H");
        assert_eq!(to_iso(5400 * S), "PT1H30M");
        assert_eq!(to_iso(250_000), "PT0.25S");
        assert_eq!(to_iso(-300 * S), "-PT5M");
        assert_eq!(to_iso(0), "PT0S");
        assert_eq!(to_iso(1), "PT0.000001S");
        for micros in [1, 250_000, 5400 * S, -7 * S, i64::MAX, i64::MIN + 1] {
            assert_eq!(parse(&to_iso(micros)), Ok(micros), "{micros}");
        }
    }
}
