//! `json_parse` reads strangers' text as JSON, as `Json.decode` and a
//! request's `decodeJson` do. Beyond never panicking, it must agree with
//! `serde_json`: what it reads, `serde_json` reads to the same value;
//! what it refuses, `serde_json` refuses too, unless the text breaks one
//! of the two rules it adds (no member named twice, nesting at most 128
//! deep), or holds a number too large for `serde_json`'s `f64`, which
//! is text here, or nests exactly 128 deep, one more than `serde_json`
//! reads.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_vm::{Json, Value};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let ours = skate_std::json::parse(text);
    let theirs = serde_json::from_str::<serde_json::Value>(text);
    match (ours, theirs) {
        (Ok(ours), Ok(theirs)) => assert_same(&ours, &theirs, text),
        (Ok(_), Err(error)) => {
            assert!(
                error.to_string().contains("number out of range")
                    || error.to_string().contains("recursion limit exceeded"),
                "read {text:?}, which serde_json refuses: {error}"
            );
        }
        (Err(_), Ok(theirs)) => {
            assert!(
                has_repeated_name(&theirs, text) || deeper_than(&theirs, 128),
                "refused {text:?}, which serde_json reads"
            );
        }
        (Err(_), Err(_)) => {}
    }
});

fn node(value: &Value) -> &Json {
    match value {
        Value::Json(json) => json,
        other => panic!("not a Json node: {other:?}"),
    }
}

fn assert_same(ours: &Value, theirs: &serde_json::Value, text: &str) {
    match (node(ours), theirs) {
        (Json::Null, serde_json::Value::Null) => {}
        (Json::Bool(a), serde_json::Value::Bool(b)) => assert_eq!(a, b, "{text:?}"),
        (Json::Number(digits), serde_json::Value::Number(number)) => {
            // serde_json's fast float reading may be a unit in the last
            // place out, so the two agree to within two of them.
            let ours: f64 = digits.parse().expect("a number's text is a number");
            let theirs = number.as_f64().expect("serde_json's number");
            assert!(
                (ours - theirs).abs() <= 2.0 * f64::EPSILON * ours.abs().max(theirs.abs()),
                "{digits} read as {theirs} in {text:?}"
            );
        }
        (Json::String(a), serde_json::Value::String(b)) => assert_eq!(a, b, "{text:?}"),
        (Json::Array(a), serde_json::Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{text:?}");
            for (a, b) in a.iter().zip(b) {
                assert_same(a, b, text);
            }
        }
        (Json::Object(a), serde_json::Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{text:?}");
            for (name, value) in a {
                let other = b.get(name).unwrap_or_else(|| panic!("{name:?} in {text:?}"));
                assert_same(value, other, text);
            }
        }
        (ours, theirs) => panic!("{ours:?} read as {theirs:?} in {text:?}"),
    }
}

/// Whether `text` has an object naming a member twice: `serde_json`
/// keeps the last, so its object has fewer members than the text names.
/// Counted crudely, by reading the text again keeping every member.
fn has_repeated_name(_: &serde_json::Value, text: &str) -> bool {
    #[derive(Default)]
    struct Repeats;
    impl<'de> serde::de::Visitor<'de> for Repeats {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("any JSON")
        }
        fn visit_bool<E>(self, _: bool) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_i64<E>(self, _: i64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_u64<E>(self, _: u64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_f64<E>(self, _: f64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_str<E>(self, _: &str) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_unit<E>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
            let mut any = false;
            while let Some(found) = seq.next_element_seed(Repeats::default())? {
                any |= found;
            }
            Ok(any)
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
            let mut names = std::collections::HashSet::new();
            let mut any = false;
            while let Some(name) = map.next_key::<String>()? {
                any |= !names.insert(name);
                any |= map.next_value_seed(Repeats::default())?;
            }
            Ok(any)
        }
    }
    impl<'de> serde::de::DeserializeSeed<'de> for Repeats {
        type Value = bool;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
            d.deserialize_any(self)
        }
    }
    let mut reader = serde_json::Deserializer::from_str(text);
    serde::de::DeserializeSeed::deserialize(Repeats::default(), &mut reader).unwrap_or(false)
}

/// Whether arrays and objects nest more than `depth` deep.
fn deeper_than(value: &serde_json::Value, depth: usize) -> bool {
    let mut pending = vec![(value, 0usize)];
    while let Some((value, level)) = pending.pop() {
        let children: Vec<&serde_json::Value> = match value {
            serde_json::Value::Array(items) => items.iter().collect(),
            serde_json::Value::Object(members) => members.values().collect(),
            _ => continue,
        };
        if level + 1 > depth {
            return true;
        }
        pending.extend(children.into_iter().map(|child| (child, level + 1)));
    }
    false
}
