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
];

/// The bytes a `bytes` argument holds.
fn data(vm: &Vm<'_>, args: Args) -> Result<Vec<u8>, Trap> {
    match vm.arg(args, 0) {
        Value::Bytes(data) => Ok(data.to_vec()),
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

/// A failure of `fromHex` or `fromBase64`: the text as given, and the
/// character position that stopped the reader.
fn refused(vm: &mut Vm<'_>, error: &str, text: &str, at: usize) -> Value {
    let failed = vm.std_record(
        error,
        &[
            ("text", Value::str(text)),
            ("at", Value::Int(i64::try_from(at).unwrap_or(i64::MAX))),
        ],
    );
    Value::failure(failed, Vec::new())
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
                return Ok(refused(vm, "InvalidHex", &text, at));
            }
            continue;
        }
        let Some(digit) = character.to_digit(16) else {
            return Ok(refused(vm, "InvalidHex", &text, at));
        };
        let digit = digit as u8;
        match high.take() {
            Some((_, first)) => out.push((first << 4) | digit),
            None => high = Some((at, digit)),
        }
    }
    match high {
        Some((at, _)) => Ok(refused(vm, "InvalidHex", &text, at)),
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

/// Where a base64 character sits in the standard alphabet.
fn sextet(character: char) -> Option<u32> {
    let byte = u8::try_from(u32::from(character)).ok()?;
    ALPHABET.iter().position(|&c| c == byte).map(|i| i as u32)
}

/// `bytes.fromBase64(text)`: the standard alphabet, padded with `=` to a
/// multiple of four characters, and nothing else — not even a line
/// break, so the strictness is visible rather than guessed at.
fn from_base64(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = given(vm, args)?;
    let characters: Vec<char> = text.chars().collect();
    if characters.len() % 4 != 0 {
        // The length is the problem, not a character in it.
        return Ok(refused(vm, "InvalidBase64", &text, characters.len()));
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
        return Ok(refused(vm, "InvalidBase64", &text, at));
    }
    let mut out = Vec::new();
    let mut group = 0u32;
    let mut held = 0;
    for (at, &character) in characters[..characters.len() - padding].iter().enumerate() {
        let Some(sextet) = sextet(character) else {
            return Ok(refused(vm, "InvalidBase64", &text, at));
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
        _ => return Ok(refused(vm, "InvalidBase64", &text, last)),
    }
    Ok(Value::ok(Value::bytes(out)))
}

/// `data.toBase64()`: the standard alphabet, padded with `=`.
fn to_base64(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data(vm, args)?;
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let held = group.len();
        let mut bits = 0u32;
        for (i, &byte) in group.iter().enumerate() {
            bits |= u32::from(byte) << (16 - 8 * i);
        }
        for i in 0..=held {
            let sextet = (bits >> (18 - 6 * i)) & 0x3f;
            out.push(char::from(ALPHABET[sextet as usize]));
        }
        for _ in held..3 {
            out.push('=');
        }
    }
    Ok(Value::str(out))
}
