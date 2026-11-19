//! `@skate.bytes`: the `self` functions of `bytes`, and the hex and
//! base64 pairs. The conversions `bytes(text)` and `string(data)` are
//! the language's own, in `skate-vm`'s builtins, since they are
//! conversions rather than members.

use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.bytes.bytes.length", length),
    ("@skate.bytes.bytes.slice", slice),
    ("@skate.bytes.bytes.fromHex", from_hex),
    ("@skate.bytes.bytes.toHex", to_hex),
    ("@skate.bytes.bytes.fromBase64", from_base64),
    ("@skate.bytes.bytes.toBase64", to_base64),
    ("@skate.bytes.bytes.fromBase32", from_base32),
    ("@skate.bytes.bytes.toBase32", to_base32),
    ("@skate.bytes.bytes.generateRandom", random),
];

/// The bytes a `bytes` argument holds, borrowed: a large one (an
/// embedded file) isn't copied to be measured or encoded.
fn data<'v>(vm: &'v Vm<'_>, args: Args) -> Result<&'v [u8], Trap> {
    match vm.arg(args, 0) {
        Value::Bytes(data) => Ok(data),
        _ => Err(panic("a `bytes` function was given something else")),
    }
}

fn length(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data(vm, args)?;
    Ok(Value::Int(
        i64::try_from(data.len()).expect("fewer than 2^63 bytes"),
    ))
}

/// `data.slice(start, end)`: the array's rules, byte for byte.
fn slice(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (start, end) = (vm.arg(args, 1).as_int(), vm.arg(args, 2).as_int());
    if start < 0 || end < 0 {
        let negative = if start < 0 { start } else { end };
        return Err(panic(format!(
            "can't slice from a negative index ({negative}): count from the end with `data.length - {}`",
            negative.unsigned_abs()
        )));
    }
    let data = data(vm, args)?;
    let end = (end as usize).min(data.len());
    let start = (start as usize).min(end);
    Ok(Value::bytes(data[start..end].to_vec()))
}

/// The text a conversion was given.
fn given(vm: &Vm<'_>, args: Args) -> Result<String, Trap> {
    match vm.arg(args, 0) {
        Value::Str(text) => Ok(text.as_str().to_string()),
        _ => Err(panic("a `bytes` conversion was given something else")),
    }
}

/// A failure of `fromHex`, `fromBase64` or `fromBase32`: the character
/// position that stopped the reader, and why, worked out here. The text
/// itself is never kept: what's decoded is often a key or a token, and
/// an error is what reaches logs and error pages.
fn refused(vm: &mut Vm<'_>, error: &str, at: usize, reason: String) -> Value {
    let failed = vm.std_record(
        error,
        &[
            ("at", Value::Int(i64::try_from(at).unwrap_or(i64::MAX))),
            ("reason", Value::str(reason)),
        ],
    );
    Value::failure(failed, Vec::new())
}

/// Why `fromHex` stopped at `at`, without repeating the text.
fn hex_reason(text: &str, at: usize) -> String {
    let reason = match text.chars().nth(at) {
        // A hex digit where the reader stopped is a digit with no
        // partner: `fromHex` reads whole bytes.
        Some(found) if found.is_ascii_hexdigit() => {
            format!("the digit at {at} has no second digit, so it isn't a whole byte")
        }
        Some(_) => format!(
            "the character at {at} is neither a hex digit nor a space, and only whitespace may separate bytes"
        ),
        None => String::from("it isn't pairs of hex digits"),
    };
    let address = if looks_like_an_address(text) {
        " (this reads like an address, which has its own parser)"
    } else {
        ""
    };
    format!("{reason}{address}")
}

/// Whether the text reads as an address rather than as hex: every digit
/// of `10.0.0.1` is also a hex digit, so a reader that allowed any
/// separator would turn it into bytes. The lint that says the same
/// thing about a literal is `check_lints::hex_separators`.
fn looks_like_an_address(text: &str) -> bool {
    let groups = |separator: char| {
        let parts: Vec<&str> = text.split(separator).collect();
        parts.len() > 1 && parts.iter().all(|p| !p.is_empty())
    };
    groups('.') || groups(':')
}

/// Why a padded encoding (base64, base32) stopped at `at`: `group` is
/// the size of its groups in characters, `max_padding` how many `=` may
/// end it, and `member` whether a character is in its alphabet.
fn padded_reason(
    text: &str,
    at: usize,
    group: &str,
    max_padding: usize,
    member: impl Fn(char) -> bool,
) -> String {
    let length = text.chars().count();
    match text.chars().nth(at) {
        _ if at == length => {
            format!("it is {length} characters, and it comes in groups of {group}, padded with `=`")
        }
        Some('=') => format!(
            "the padding at {at} isn't padding this encoding can end with (at most {max_padding} `=`)"
        ),
        // A character of the alphabet where the reader stopped is the
        // stray-bits case: well formed, but saying more than the
        // padding leaves room for.
        Some(found) if member(found) => format!(
            "the character at {at} carries bits the padding leaves no room for, so it means nothing"
        ),
        Some(_) => format!("the character at {at} isn't in the alphabet"),
        None => String::from("it isn't in this encoding"),
    }
}

/// `bytes.fromHex(hex)`: pairs of hex digits, with ASCII whitespace
/// allowed between bytes and nothing else (Python's `bytes.fromhex`
/// rule). `at` is the character that stopped the reader: one that isn't
/// a hex digit, or a digit left without a pair.
fn from_hex(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = given(vm, args)?;
    let mut out = Vec::new();
    let mut high: Option<(usize, u8)> = None;
    for (at, character) in text.chars().enumerate() {
        if character.is_ascii_whitespace() {
            // Whitespace separates bytes; it never splits a pair.
            if let Some((at, _)) = high {
                return Ok(refused(vm, "InvalidHex", at, hex_reason(&text, at)));
            }
            continue;
        }
        let Some(digit) = character.to_digit(16) else {
            return Ok(refused(vm, "InvalidHex", at, hex_reason(&text, at)));
        };
        let digit = digit as u8;
        match high.take() {
            Some((_, first)) => out.push((first << 4) | digit),
            None => high = Some((at, digit)),
        }
    }
    match high {
        Some((at, _)) => Ok(refused(vm, "InvalidHex", at, hex_reason(&text, at))),
        None => Ok(Value::ok(Value::bytes(out))),
    }
}

/// `data.toHex()`: lowercase, nothing between the bytes.
fn to_hex(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data(vm, args)?;
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        out.push(char::from_digit(u32::from(byte >> 4), 16).expect("a nibble"));
        out.push(char::from_digit(u32::from(byte & 0xf), 16).expect("a nibble"));
    }
    Ok(Value::str(out))
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
/// RFC 4648 §5: `-` and `_` in place of `+` and `/`, safe in a URL and a
/// cookie. Written without padding, as JWTs and most URL uses want.
const URL_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Where a base64 character sits in an alphabet.
fn sextet(alphabet: &[u8; 64], character: char) -> Option<u32> {
    let byte = u8::try_from(u32::from(character)).ok()?;
    alphabet.iter().position(|&c| c == byte).map(|i| i as u32)
}

/// Whether the call passed `urlSafe = true` (the argument after the text
/// or the bytes).
fn url_safe(vm: &Vm<'_>, args: Args) -> bool {
    matches!(vm.arg(args, 1), Value::Bool(true))
}

/// `bytes.fromBase64(text)`: the standard alphabet, padded with `=` to a
/// multiple of four characters, and nothing else — not even a line
/// break, so the strictness is visible rather than guessed at. With
/// `urlSafe`, the URL alphabet and no padding at all.
fn from_base64(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = given(vm, args)?;
    if url_safe(vm, args) {
        return Ok(from_base64_url(vm, &text));
    }
    let characters: Vec<char> = text.chars().collect();
    if characters.len() % 4 != 0 {
        // The length is the problem, not a character in it.
        return Ok(base64_refused(vm, &text, characters.len()));
    }
    // `=` pads the last group, once or twice, and only at the end.
    let padding = characters
        .iter()
        .rev()
        .take_while(|&&c| c == '=')
        .count()
        .min(characters.len());
    if padding > 2 {
        let at = characters.len() - padding;
        return Ok(base64_refused(vm, &text, at));
    }
    let mut out = Vec::new();
    let mut group = 0u32;
    let mut held = 0;
    for (at, &character) in characters[..characters.len() - padding].iter().enumerate() {
        let Some(sextet) = sextet(ALPHABET, character) else {
            return Ok(base64_refused(vm, &text, at));
        };
        group = (group << 6) | sextet;
        held += 1;
        if held == 4 {
            out.extend_from_slice(&[(group >> 16) as u8, (group >> 8) as u8, group as u8]);
            (group, held) = (0, 0);
        }
    }
    // The last group is short by exactly as much as the padding says,
    // and the bits the padding stands for have to be zero: one text,
    // one meaning, so `aGl=` is refused where `aGk=` is read.
    let last = characters.len().saturating_sub(padding + 1);
    match (held, padding) {
        (0, 0) => {}
        (3, 1) if group & 0b11 == 0 => {
            out.extend_from_slice(&[(group >> 10) as u8, (group >> 2) as u8]);
        }
        (2, 2) if group & 0b1111 == 0 => out.push((group >> 4) as u8),
        _ => return Ok(base64_refused(vm, &text, last)),
    }
    Ok(Value::ok(Value::bytes(out)))
}

fn base64_refused(vm: &mut Vm<'_>, text: &str, at: usize) -> Value {
    let member = |c: char| c.is_ascii_alphanumeric() || c == '+' || c == '/';
    let reason = padded_reason(text, at, "four", 2, member);
    refused(vm, "InvalidBase64", at, reason)
}

/// Base64url with no padding: the URL alphabet, and a length that leaves
/// a whole number of bytes (never one character over a group of four).
/// The bits past the last byte must be zero, as for padded base64: one
/// text, one meaning.
fn from_base64_url(vm: &mut Vm<'_>, text: &str) -> Value {
    let characters: Vec<char> = text.chars().collect();
    let refuse =
        |vm: &mut Vm<'_>, at: usize, reason: String| refused(vm, "InvalidBase64", at, reason);
    if let Some(at) = characters
        .iter()
        .position(|&c| sextet(URL_ALPHABET, c).is_none())
    {
        let reason = if characters[at] == '=' {
            "url-safe base64 is written without `=` padding".to_string()
        } else {
            format!(
                "`{}` isn't url-safe base64: it uses `A`-`Z`, `a`-`z`, `0`-`9`, `-` and `_`",
                characters[at]
            )
        };
        return refuse(vm, at, reason);
    }
    if characters.len() % 4 == 1 {
        let reason = "the text is one character too long for a whole number of bytes".to_string();
        return refuse(vm, characters.len() - 1, reason);
    }
    let mut out = Vec::with_capacity(characters.len() * 3 / 4);
    let mut group = 0u32;
    let mut held = 0;
    for &character in &characters {
        group = (group << 6) | sextet(URL_ALPHABET, character).unwrap_or(0);
        held += 1;
        if held == 4 {
            out.extend_from_slice(&[(group >> 16) as u8, (group >> 8) as u8, group as u8]);
            (group, held) = (0, 0);
        }
    }
    let last = characters.len().saturating_sub(1);
    match held {
        0 => {}
        3 if group & 0b11 == 0 => out.extend_from_slice(&[(group >> 10) as u8, (group >> 2) as u8]),
        2 if group & 0b1111 == 0 => out.push((group >> 4) as u8),
        _ => {
            let reason = "the last character has bits set past the last byte".to_string();
            return refuse(vm, last, reason);
        }
    }
    Value::ok(Value::bytes(out))
}

/// `data.toBase64()`: the standard alphabet, padded with `=`. With
/// `urlSafe`, the URL alphabet and no padding.
fn to_base64(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let url = url_safe(vm, args);
    let data = data(vm, args)?;
    let alphabet = if url { URL_ALPHABET } else { ALPHABET };
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let held = group.len();
        let mut bits = 0u32;
        for (i, &byte) in group.iter().enumerate() {
            bits |= u32::from(byte) << (16 - 8 * i);
        }
        for i in 0..=held {
            let sextet = (bits >> (18 - 6 * i)) & 0x3f;
            out.push(char::from(alphabet[sextet as usize]));
        }
        if !url {
            for _ in held..3 {
                out.push('=');
            }
        }
    }
    Ok(Value::str(out))
}

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_refused(vm: &mut Vm<'_>, text: &str, at: usize) -> Value {
    let member = |c: char| c.is_ascii_uppercase() || ('2'..='7').contains(&c);
    let reason = padded_reason(text, at, "eight", 6, member);
    refused(vm, "InvalidBase32", at, reason)
}

/// `bytes.fromBase32(text)` (RFC 4648): `A`-`Z` and `2`-`7`, padded with
/// `=` to a multiple of eight characters, and nothing else. Lowercase is
/// refused, as base64 refuses a line break: one text, one meaning.
fn from_base32(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = given(vm, args)?;
    Ok(match decode_base32(&text) {
        Ok(data) => Value::ok(Value::bytes(data)),
        Err(at) => base32_refused(vm, &text, at),
    })
}

/// Base32 text as bytes, or the character position that stopped the
/// reader. Shared with `Totp.parse`.
pub(crate) fn decode_base32(text: &str) -> Result<Vec<u8>, usize> {
    let characters: Vec<char> = text.chars().collect();
    if characters.len() % 8 != 0 {
        return Err(characters.len());
    }
    let padding = characters.iter().rev().take_while(|&&c| c == '=').count();
    // A last group of 1, 2, 3, 4 or 5 bytes is 2, 4, 5, 7 or 8
    // characters, so only these amounts of padding are possible.
    if !matches!(padding, 0 | 1 | 3 | 4 | 6) {
        return Err(characters.len() - padding);
    }
    let mut out = Vec::new();
    let (mut bits, mut held) = (0u64, 0u32);
    for (at, &character) in characters[..characters.len() - padding].iter().enumerate() {
        let Some(value) = u8::try_from(u32::from(character))
            .ok()
            .and_then(|byte| BASE32.iter().position(|&c| c == byte))
        else {
            return Err(at);
        };
        bits = (bits << 5) | value as u64;
        held += 5;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    // The bits left over must be zero: `MY======` is `f`, and
    // `MZ======` says more than one byte, so it's refused.
    if bits != 0 {
        return Err(characters.len() - padding - 1);
    }
    Ok(out)
}

/// Bytes as base32: uppercase, padded with `=`. Shared with `Totp`.
pub(crate) fn encode_base32(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(5) * 8);
    for group in data.chunks(5) {
        let mut bits = 0u64;
        for (i, &byte) in group.iter().enumerate() {
            bits |= u64::from(byte) << (32 - 8 * i);
        }
        let characters = (group.len() * 8).div_ceil(5);
        for i in 0..characters {
            let value = (bits >> (35 - 5 * i)) & 0x1f;
            out.push(char::from(BASE32[value as usize]));
        }
        for _ in characters..8 {
            out.push('=');
        }
    }
    out
}

/// `data.toBase32()`.
fn to_base32(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(encode_base32(data(vm, args)?)))
}

/// `bytes.generateRandom(length)`: from the cryptographic library's generator,
/// the only one there is.
fn random(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let length = vm.arg(args, 0).as_int();
    let Ok(length) = usize::try_from(length) else {
        return Err(panic(format!(
            "`bytes.generateRandom` can't make a negative number of bytes ({length})"
        )));
    };
    Ok(Value::bytes(crate::crypto::random(length)?))
}
