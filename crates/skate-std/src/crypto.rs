//! `@skate.crypto`, and `bytes.generateRandom`: the one file that calls the
//! cryptographic library (`aws-lc-rs`), so another backend, such as a
//! validated module, replaces this file and nothing else.
//!
//! Keys are `Resource` values, as a `Database` is: immutable, so a
//! top-level constant can hold one, compared by identity, and never
//! rendered with what they hold.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::digest;
use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::hmac;
use aws_lc_rs::kdf::{KbkdfCtrHmacAlgorithmId, get_kbkdf_ctr_hmac_algorithm, kbkdf_ctr_hmac};
use aws_lc_rs::pbkdf2;
use aws_lc_rs::signature::{KeyPair, ML_DSA_87, ML_DSA_87_SIGNING, ParsedPublicKey, PqdsaKeyPair};
use skate_vm::{Args, Resource, Trap, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.crypto.hash", hash),
    ("@skate.crypto.computeHmac", hmac_native),
    (
        "@skate.crypto.isEqualInConstantTime",
        equal_in_constant_time,
    ),
    ("@skate.crypto.hashPassword", hash_password),
    ("@skate.crypto.verifyPassword", verify_password),
    ("@skate.crypto.EncryptionKey.parse", encryption_key),
    ("@skate.crypto.EncryptionKey.encrypt", encrypt),
    ("@skate.crypto.EncryptionKey.decrypt", decrypt),
    ("@skate.crypto.Totp.generate", totp_generate),
    ("@skate.crypto.Totp.parse", totp_parse),
    ("@skate.crypto.Totp.toBase32", totp_to_base32),
    ("@skate.crypto.Totp.createSetupLink", totp_setup_link),
    ("@skate.crypto.Totp.generateCode", totp_code),
    ("@skate.crypto.Totp.verify", totp_verify),
    ("@skate.crypto.SigningKey.parse", signing_key),
    ("@skate.crypto.VerifyingKey.parse", verifying_key),
    ("@skate.crypto.SigningKey.verifyingKey", verifying_key_of),
    ("@skate.crypto.VerifyingKey.toPem", to_pem),
    ("@skate.crypto.SigningKey.sign", sign),
    ("@skate.crypto.VerifyingKey.verify", verify),
];

/// `length` bytes from the library's generator (an SP 800-90A DRBG).
pub(crate) fn random(length: usize) -> Result<Vec<u8>, Trap> {
    let mut out = vec![0; length];
    aws_lc_rs::rand::fill(&mut out).map_err(|_| panic("the secure random generator failed"))?;
    Ok(out)
}

/// SHA-1 of `data` in lowercase hex: the name Redis gives a script, for
/// `EVALSHA`. Not a hash anything's security rests on.
pub(crate) fn sha1_hex(data: &[u8]) -> String {
    digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, data)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An argument as `bytes`; a key or password taken as a `Secret` is
/// read through it.
fn bytes_arg(vm: &Vm<'_>, args: Args, i: usize) -> Result<Vec<u8>, Trap> {
    match &crate::secret::revealed(vm.arg(args, i)) {
        Value::Bytes(data) => Ok(data.to_vec()),
        _ => Err(panic(
            "a cryptographic function was given something other than `bytes`",
        )),
    }
}

fn text_arg(vm: &Vm<'_>, args: Args, i: usize) -> String {
    crate::secret::revealed(vm.arg(args, i))
        .as_str()
        .to_string()
}

fn failure(vm: &Vm<'_>, error: &str, values: &[(&str, Value)]) -> Value {
    Value::failure(vm.std_record(error, values), Vec::new())
}

// -- Digests and HMACs ------------------------------------------------

/// `hash(data, algorithm)`.
fn hash(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = bytes_arg(vm, args, 0)?;
    let algorithm = match vm.arg(args, 1).as_str() {
        "sha256" => &digest::SHA256,
        "sha512" => &digest::SHA512,
        other => return Err(panic(format!("`hash` has no algorithm `{other}`"))),
    };
    Ok(Value::bytes(
        digest::digest(algorithm, &data).as_ref().to_vec(),
    ))
}

fn hmac_algorithm(name: &str) -> Result<hmac::Algorithm, Trap> {
    Ok(match name {
        "sha1" => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        "sha256" => hmac::HMAC_SHA256,
        "sha512" => hmac::HMAC_SHA512,
        other => return Err(panic(format!("`computeHmac` has no algorithm `{other}`"))),
    })
}

fn sign_hmac(algorithm: hmac::Algorithm, key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(algorithm, key), data)
        .as_ref()
        .to_vec()
}

/// `computeHmac(key, data, algorithm)`.
fn hmac_native(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = bytes_arg(vm, args, 0)?;
    let data = bytes_arg(vm, args, 1)?;
    let algorithm = hmac_algorithm(vm.arg(args, 2).as_str())?;
    Ok(Value::bytes(sign_hmac(algorithm, &key, &data)))
}

/// `isEqualInConstantTime(left, right)`: the time depends on the lengths
/// alone.
fn equal_in_constant_time(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let left = bytes_arg(vm, args, 0)?;
    let right = bytes_arg(vm, args, 1)?;
    Ok(Value::Bool(verify_slices_are_equal(&left, &right).is_ok()))
}

// -- Passwords --------------------------------------------------------

/// This release's settings: PBKDF2-HMAC-SHA-512 at OWASP's figure, a
/// 128-bit salt (the least FIPS approved mode takes) and 256 bits out.
const ITERATIONS: u32 = 220_000;
const SALT_LENGTH: usize = 16;
const HASH_LENGTH: usize = 32;
const PHC_ID: &str = "pbkdf2-sha512";

/// Base64 without padding, as the PHC string format writes it.
fn phc_base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in data.chunks(3) {
        let mut bits = 0u32;
        for (i, &byte) in group.iter().enumerate() {
            bits |= u32::from(byte) << (16 - 8 * i);
        }
        for i in 0..=group.len() {
            out.push(char::from(
                ALPHABET[((bits >> (18 - 6 * i)) & 0x3f) as usize],
            ));
        }
    }
    out
}

fn from_phc_base64(text: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut held = 0;
    let mut out = Vec::new();
    for character in text.chars() {
        let value = match character {
            'A'..='Z' => character as u32 - 'A' as u32,
            'a'..='z' => character as u32 - 'a' as u32 + 26,
            '0'..='9' => character as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | value;
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    (held < 6 && bits == 0).then_some(out)
}

fn pbkdf2(password: &[u8], salt: &[u8], iterations: u32, length: usize) -> Vec<u8> {
    let mut out = vec![0; length];
    let iterations = std::num::NonZeroU32::new(iterations).expect("at least one iteration");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA512,
        iterations,
        salt,
        password,
        &mut out,
    );
    out
}

/// `hashPassword(password)`.
fn hash_password(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let password = text_arg(vm, args, 0);
    let salt = random(SALT_LENGTH)?;
    let hash = pbkdf2(password.as_bytes(), &salt, ITERATIONS, HASH_LENGTH);
    Ok(Value::str(format!(
        "${PHC_ID}$i={ITERATIONS},l={HASH_LENGTH}${}${}",
        phc_base64(&salt),
        phc_base64(&hash)
    )))
}

/// A stored hash, read: its settings, salt and hash.
struct Stored {
    iterations: u32,
    salt: Vec<u8>,
    hash: Vec<u8>,
}

/// Reads a PHC string this release understands, or says why it can't.
fn read_stored(text: &str) -> Result<Stored, String> {
    let parts: Vec<&str> = text.split('$').collect();
    let [empty, id, params, salt, hash] = parts.as_slice() else {
        return Err(String::from(
            "it should have five parts separated by `$`, as `hashPassword` writes",
        ));
    };
    if !empty.is_empty() {
        return Err(String::from("it should start with `$`"));
    }
    if *id != PHC_ID {
        return Err(String::from(
            "its algorithm isn't one this release knows (it reads `pbkdf2-sha512`)",
        ));
    }
    let (mut iterations, mut length) = (None, None);
    for param in params.split(',') {
        match param.split_once('=') {
            Some(("i", value)) => iterations = value.parse::<u32>().ok(),
            Some(("l", value)) => length = value.parse::<usize>().ok(),
            _ => return Err(String::from("its settings aren't `i=…,l=…`")),
        }
    }
    let (Some(iterations), Some(length)) = (iterations, length) else {
        return Err(String::from("its settings aren't `i=…,l=…`"));
    };
    // A stored hash is the server's own data, but a damaged or planted
    // one mustn't be able to stall a request for minutes.
    if !(1_000..=10_000_000).contains(&iterations) {
        return Err(String::from(
            "its iteration count is outside 1,000 to 10,000,000",
        ));
    }
    let (Some(salt), Some(hash)) = (from_phc_base64(salt), from_phc_base64(hash)) else {
        return Err(String::from("its salt or hash isn't base64"));
    };
    if hash.len() != length || salt.len() < SALT_LENGTH || length < 14 {
        return Err(String::from("its salt or hash is the wrong length"));
    }
    Ok(Stored {
        iterations,
        salt,
        hash,
    })
}

/// `verifyPassword(password, stored)`.
fn verify_password(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let password = text_arg(vm, args, 0);
    let Value::Str(stored) = vm.arg(args, 1).clone() else {
        // No such account: the work a real check does, then no.
        pbkdf2(
            password.as_bytes(),
            &[0; SALT_LENGTH],
            ITERATIONS,
            HASH_LENGTH,
        );
        return Ok(Value::ok(Value::str("incorrect")));
    };
    let stored = match read_stored(stored.as_str()) {
        Ok(stored) => stored,
        Err(reason) => {
            return Ok(failure(
                vm,
                "InvalidPasswordHash",
                &[("reason", Value::str(reason))],
            ));
        }
    };
    let computed = pbkdf2(
        password.as_bytes(),
        &stored.salt,
        stored.iterations,
        stored.hash.len(),
    );
    let answer = if verify_slices_are_equal(&computed, &stored.hash).is_err() {
        "incorrect"
    } else if stored.iterations != ITERATIONS
        || stored.hash.len() != HASH_LENGTH
        || stored.salt.len() != SALT_LENGTH
    {
        "outdated"
    } else {
        "correct"
    };
    Ok(Value::ok(Value::str(answer)))
}

// -- Encryption -------------------------------------------------------

/// The first byte of what `encrypt` writes: AES-256-GCM under a key
/// derived for the context, a 12-byte IV from the module, the tag last.
const ENCRYPTED_V1: u8 = 1;
const KEY_LENGTH: usize = 32;
const IV_LENGTH: usize = 12;
const TAG_LENGTH: usize = 16;

static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A key held as a resource: `kind` names it, `settings` holds it in
/// hex. Rendering never shows `settings` for a key.
fn key_resource(kind: &str, material: &[u8]) -> Value {
    let settings = material.iter().map(|b| format!("{b:02x}")).collect();
    Value::Resource(Rc::new(Resource {
        id: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
        kind: kind.to_string(),
        settings,
        ty: None,
    }))
}

fn key_material(vm: &Vm<'_>, args: Args, kind: &str) -> Result<Vec<u8>, Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(panic(format!(
            "a `{kind}` function was given something else"
        )));
    };
    let hex = resource.settings.as_bytes();
    Ok(hex
        .chunks(2)
        .map(|pair| {
            let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
            (digit(pair[0]) << 4) | digit(pair[1])
        })
        .collect())
}

/// Standard base64, padded, as `openssl rand -base64 32` writes it; a
/// line break at the end (a copied key) is forgiven.
fn standard_base64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches(['\n', '\r']);
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let body = text.trim_end_matches('=');
    if text.len() - body.len() > 2 {
        return None;
    }
    from_phc_base64(body)
}

/// `EncryptionKey.parse(text)`. The error never repeats the text.
fn encryption_key(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_arg(vm, args, 0);
    const MAKE: &str = "Make one with `openssl rand -base64 32`.";
    let reason = match standard_base64(&text) {
        Some(key) if key.len() == KEY_LENGTH => {
            return Ok(Value::ok(key_resource("EncryptionKey", &key)));
        }
        Some(key) => format!(
            "this isn't an encryption key: it should be {KEY_LENGTH} bytes in base64, and it's {}. {MAKE}",
            key.len()
        ),
        None => format!("this isn't an encryption key: it should be 32 bytes in base64. {MAKE}"),
    };
    Ok(failure(vm, "InvalidKey", &[("reason", Value::str(reason))]))
}

/// The key for one context: SP 800-108 counter-mode KBKDF with
/// HMAC-SHA-512, the context (labelled) as its fixed input.
fn context_key(key: &[u8], context: &str) -> Result<RandomizedNonceKey, Trap> {
    let mut info = b"skate encrypt v1\0".to_vec();
    info.extend_from_slice(context.as_bytes());
    let mut derived = [0u8; KEY_LENGTH];
    let algorithm = get_kbkdf_ctr_hmac_algorithm(KbkdfCtrHmacAlgorithmId::Sha512)
        .ok_or_else(|| panic("the key derivation isn't available"))?;
    kbkdf_ctr_hmac(algorithm, key, &info, &mut derived)
        .map_err(|_| panic("the key derivation failed"))?;
    RandomizedNonceKey::new(&AES_256_GCM, &derived).map_err(|_| panic("the cipher failed"))
}

/// `key.encrypt(data, context)`: `0x01 | IV | ciphertext | tag`.
fn encrypt(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = key_material(vm, args, "EncryptionKey")?;
    let mut data = bytes_arg(vm, args, 1)?;
    let context = text_arg(vm, args, 2);
    let sealer = context_key(&key, &context)?;
    let nonce = sealer
        .seal_in_place_append_tag(Aad::from(context.as_bytes()), &mut data)
        .map_err(|_| panic("encrypting failed"))?;
    let mut out = Vec::with_capacity(1 + IV_LENGTH + data.len());
    out.push(ENCRYPTED_V1);
    out.extend_from_slice(nonce.as_ref());
    out.extend_from_slice(&data);
    Ok(Value::bytes(out))
}

/// `key.decrypt(encrypted, context)`.
fn decrypt(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = key_material(vm, args, "EncryptionKey")?;
    let encrypted = bytes_arg(vm, args, 1)?;
    let context = text_arg(vm, args, 2);
    let refused = |vm: &Vm<'_>| Ok(failure(vm, "InvalidCiphertext", &[]));
    if encrypted.len() < 1 + IV_LENGTH + TAG_LENGTH || encrypted[0] != ENCRYPTED_V1 {
        return refused(vm);
    }
    let Ok(nonce) = Nonce::try_assume_unique_for_key(&encrypted[1..=IV_LENGTH]) else {
        return refused(vm);
    };
    let mut body = encrypted[1 + IV_LENGTH..].to_vec();
    let opener = context_key(&key, &context)?;
    match opener.open_in_place(nonce, Aad::from(context.as_bytes()), &mut body) {
        Ok(plain) => Ok(Value::ok(Value::bytes(plain.to_vec()))),
        Err(_) => refused(vm),
    }
}

// -- TOTP -------------------------------------------------------------

/// RFC 6238's settings, the only ones authenticator apps reliably read.
const TOTP_SECRET_LENGTH: usize = 20;
const TOTP_STEP_SECONDS: i64 = 30;
const TOTP_DIGITS: u32 = 6;

fn totp_secret(vm: &Vm<'_>, args: Args) -> Result<Vec<u8>, Trap> {
    bytes_arg(vm, args, 0)
}

/// `Totp.generate()`.
fn totp_generate(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    Ok(Value::bytes(random(TOTP_SECRET_LENGTH)?))
}

/// `Totp.parse(text)`: base32 of exactly 20 bytes.
fn totp_parse(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_arg(vm, args, 0);
    let reason = match crate::bytes::decode_base32(&text) {
        Ok(secret) if secret.len() == TOTP_SECRET_LENGTH => {
            return Ok(Value::ok(Value::bytes(secret)));
        }
        Ok(secret) => format!(
            "this isn't a TOTP secret: it should be {TOTP_SECRET_LENGTH} bytes, and it's {}",
            secret.len()
        ),
        Err(_) => {
            String::from("this isn't a TOTP secret: it should be base32, as `toBase32` writes it")
        }
    };
    Ok(failure(vm, "InvalidKey", &[("reason", Value::str(reason))]))
}

fn totp_to_base32(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    // As sensitive as the secret it spells: a `Secret<string>`, so it
    // can't reach a page or a log without `.reveal()`.
    Ok(Value::secret(Value::str(crate::bytes::encode_base32(
        &totp_secret(vm, args)?,
    ))))
}

/// Percent-encoding for a label or parameter: RFC 3986's unreserved
/// characters stay, everything else is escaped byte by byte.
fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `secret.createSetupLink(issuer, account)`: the key URI format, leaving out
/// `algorithm`, `digits` and `period`, since only the defaults work.
fn totp_setup_link(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let secret = crate::bytes::encode_base32(&totp_secret(vm, args)?);
    let secret = secret.trim_end_matches('=');
    let issuer = percent_encode(&text_arg(vm, args, 1));
    let account = percent_encode(&text_arg(vm, args, 2));
    Ok(Value::str(format!(
        "otpauth://totp/{issuer}:{account}?secret={secret}&issuer={issuer}"
    )))
}

/// The code for a time step (RFC 4226's HOTP over the step).
fn totp_at_step(secret: &[u8], step: i64) -> String {
    let mac = sign_hmac(
        hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        secret,
        &step.to_be_bytes(),
    );
    let offset = usize::from(mac[mac.len() - 1] & 0x0f);
    let binary = (u32::from(mac[offset]) & 0x7f) << 24
        | u32::from(mac[offset + 1]) << 16
        | u32::from(mac[offset + 2]) << 8
        | u32::from(mac[offset + 3]);
    let code = binary % 10u32.pow(TOTP_DIGITS);
    format!("{code:0width$}", width = TOTP_DIGITS as usize)
}

/// The step an instant (in microseconds since the epoch) falls in.
fn step_at(micros: i64) -> i64 {
    micros.div_euclid(1_000_000).div_euclid(TOTP_STEP_SECONDS)
}

/// `secret.generateCode(at)`.
fn totp_code(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let secret = totp_secret(vm, args)?;
    let step = step_at(vm.arg(args, 1).as_int());
    Ok(Value::str(totp_at_step(&secret, step)))
}

/// `secret.verify(code, after, drift, at)`: every candidate step is
/// computed and compared in constant time, with no early exit.
fn totp_verify(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let secret = totp_secret(vm, args)?;
    let given = text_arg(vm, args, 1);
    let after = match vm.arg(args, 2) {
        Value::Int(step) => Some(*step),
        _ => None,
    };
    let drift = vm.arg(args, 3).as_int();
    if !(0..=10).contains(&drift) {
        return Err(panic(format!(
            "`verify`'s drift is {drift}: it counts steps either side of now, from 0 to 10"
        )));
    }
    let now = step_at(vm.arg(args, 4).as_int());
    let well_formed =
        given.len() == TOTP_DIGITS as usize && given.bytes().all(|b| b.is_ascii_digit());
    let mut matched = None;
    for step in now - drift..=now + drift {
        let expected = totp_at_step(&secret, step);
        let equal = verify_slices_are_equal(expected.as_bytes(), given.as_bytes()).is_ok();
        if equal && matched.is_none() {
            matched = Some(step);
        }
    }
    Ok(match matched {
        Some(step) if well_formed && after.is_none_or(|after| step > after) => Value::Int(step),
        _ => Value::Null,
    })
}

// -- Signatures -------------------------------------------------------

/// The `-----BEGIN …-----` label of each kind of key.
const PRIVATE_LABEL: &str = "PRIVATE KEY";
const PUBLIC_LABEL: &str = "PUBLIC KEY";

/// DER as PEM, 64 characters a line.
fn pem(label: &str, der: &[u8]) -> String {
    let body = phc_base64(der);
    let padded = format!("{body}{}", "=".repeat((4 - body.len() % 4) % 4));
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in padded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).expect("base64 is ASCII"));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// The DER inside PEM text with this label, or why there isn't any.
fn from_pem(text: &str, label: &str) -> Result<Vec<u8>, String> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let (Some(start), Some(stop)) = (text.find(&begin), text.find(&end)) else {
        return Err(format!(
            "it should be PEM text between `{begin}` and `{end}`"
        ));
    };
    if stop < start {
        return Err(format!(
            "it should be PEM text between `{begin}` and `{end}`"
        ));
    }
    let body: String = text[start + begin.len()..stop]
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    standard_base64(&body).ok_or_else(|| String::from("the text between its lines isn't base64"))
}

fn key_problem(vm: &Vm<'_>, what: &str, reason: &str) -> Value {
    failure(
        vm,
        "InvalidKey",
        &[("reason", Value::str(format!("this isn't {what}: {reason}")))],
    )
}

/// `SigningKey.parse(pem)`: a PKCS #8 private key for ML-DSA-87.
fn signing_key(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_arg(vm, args, 0);
    const WHAT: &str = "a signing key";
    let der = match from_pem(&text, PRIVATE_LABEL) {
        Ok(der) => der,
        Err(reason) => return Ok(key_problem(vm, WHAT, &reason)),
    };
    if PqdsaKeyPair::from_pkcs8(&ML_DSA_87_SIGNING, &der).is_err() {
        return Ok(key_problem(
            vm,
            WHAT,
            "it isn't an ML-DSA-87 private key (make one with `skate keys signing`)",
        ));
    }
    Ok(Value::ok(key_resource("SigningKey", &der)))
}

/// `VerifyingKey.parse(pem)`: an ML-DSA-87 public key (SPKI).
fn verifying_key(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = text_arg(vm, args, 0);
    const WHAT: &str = "a verifying key";
    let der = match from_pem(&text, PUBLIC_LABEL) {
        Ok(der) => der,
        Err(reason) => return Ok(key_problem(vm, WHAT, &reason)),
    };
    match ParsedPublicKey::new(&ML_DSA_87, &der) {
        Ok(parsed) => Ok(Value::ok(key_resource("VerifyingKey", parsed.as_ref()))),
        Err(_) => Ok(key_problem(vm, WHAT, "it isn't an ML-DSA-87 public key")),
    }
}

fn key_pair(vm: &Vm<'_>, args: Args) -> Result<PqdsaKeyPair, Trap> {
    let der = key_material(vm, args, "SigningKey")?;
    PqdsaKeyPair::from_pkcs8(&ML_DSA_87_SIGNING, &der)
        .map_err(|_| panic("a signing key that was parsed no longer reads"))
}

fn public_der(pair: &PqdsaKeyPair) -> Result<Vec<u8>, Trap> {
    let der = pair
        .public_key()
        .as_der()
        .map_err(|_| panic("the public key couldn't be written"))?;
    Ok(der.as_ref().to_vec())
}

/// `signingKey.verifyingKey`.
fn verifying_key_of(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pair = key_pair(vm, args)?;
    Ok(key_resource("VerifyingKey", &public_der(&pair)?))
}

/// `verifyingKey.toPem()`.
fn to_pem(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let der = key_material(vm, args, "VerifyingKey")?;
    Ok(Value::str(pem(PUBLIC_LABEL, &der)))
}

/// `signingKey.sign(data)`: ML-DSA-87, pure, hedged. Two signatures of
/// the same data differ.
fn sign(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pair = key_pair(vm, args)?;
    let data = bytes_arg(vm, args, 1)?;
    let mut signature = vec![0; ML_DSA_87_SIGNING.signature_len()];
    let length = pair
        .sign(&data, &mut signature)
        .map_err(|_| panic("signing failed"))?;
    signature.truncate(length);
    Ok(Value::bytes(signature))
}

/// `verifyingKey.verify(data, signature)`.
fn verify(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let der = key_material(vm, args, "VerifyingKey")?;
    let data = bytes_arg(vm, args, 1)?;
    let signature = bytes_arg(vm, args, 2)?;
    let key = ParsedPublicKey::new(&ML_DSA_87, &der)
        .map_err(|_| panic("a verifying key that was parsed no longer reads"))?;
    match key.verify_sig(&data, &signature) {
        Ok(()) => Ok(Value::ok(Value::Null)),
        Err(_) => Ok(failure(
            vm,
            "InvalidSignature",
            &[(
                "reason",
                Value::str("it isn't this key's signature of these bytes"),
            )],
        )),
    }
}

/// A new ML-DSA-87 key pair, as PEM: the private key, then the public.
/// For `skate keys signing`.
pub fn new_signing_key() -> Result<(String, String), String> {
    let pair = PqdsaKeyPair::generate(&ML_DSA_87_SIGNING)
        .map_err(|_| String::from("the key couldn't be generated"))?;
    let private = pair
        .private_key()
        .as_der()
        .map_err(|_| String::from("the private key couldn't be written"))?;
    let public =
        public_der(&pair).map_err(|_| String::from("the public key couldn't be written"))?;
    Ok((
        pem(PRIVATE_LABEL, private.as_ref()),
        pem(PUBLIC_LABEL, &public),
    ))
}

/// A new encryption key, as `EncryptionKey.parse` reads it: 32 random
/// bytes in base64. For `skate keys encryption`.
pub fn new_encryption_key() -> Result<String, String> {
    let key = random(KEY_LENGTH).map_err(|_| String::from("the generator failed"))?;
    let body = phc_base64(&key);
    Ok(format!("{body}{}", "=".repeat((4 - body.len() % 4) % 4)))
}
