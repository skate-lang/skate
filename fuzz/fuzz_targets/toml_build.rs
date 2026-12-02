//! `toml_build` reads strangers' text as TOML, as `Toml.decode` does, and
//! builds the tree the decoder reads. It must agree with the `toml`
//! crate's own reading into a `toml::Table`: the same text is read or
//! refused, and a read one holds the same tables, arrays, strings and
//! booleans, integers in decimal and floats as their text. Dates and
//! times are leaves the decoder reads apart, checked here only for being
//! where the crate has one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_vm::{Json, Value};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let ours = skate_std::toml::parse(text);
    let theirs = text.parse::<toml::Table>();
    match (ours, theirs) {
        (Ok(ours), Ok(theirs)) => assert_table(&ours, &theirs, text),
        (Ok(_), Err(error)) => panic!("read {text:?}, which the crate refuses: {error}"),
        // The tree is refused deeper than any walk over a value goes.
        (Err(_), Ok(theirs)) => assert!(
            deeper_than(&toml::Value::Table(theirs), 127),
            "refused {text:?}, which the crate reads"
        ),
        (Err(_), Err(_)) => {}
    }
});

fn assert_table(ours: &Value, theirs: &toml::Table, text: &str) {
    let Value::Json(json) = ours else {
        panic!("a table that isn't a node: {ours:?}");
    };
    let Json::Object(members) = &***json else {
        panic!("a table read as {json:?} in {text:?}");
    };
    assert_eq!(members.len(), theirs.len(), "{text:?}");
    for (name, value) in members {
        let other = theirs
            .get(name)
            .unwrap_or_else(|| panic!("{name:?} in {text:?}"));
        assert_value(value, other, text);
    }
}

fn assert_value(ours: &Value, theirs: &toml::Value, text: &str) {
    if let toml::Value::Datetime(_) = theirs {
        assert!(matches!(ours, Value::Handle(_)), "{ours:?} in {text:?}");
        return;
    }
    if let toml::Value::Table(table) = theirs {
        return assert_table(ours, table, text);
    }
    let Value::Json(json) = ours else {
        panic!("{ours:?} for {theirs:?} in {text:?}");
    };
    match (&***json, theirs) {
        (Json::String(a), toml::Value::String(b)) => assert_eq!(a, b, "{text:?}"),
        (Json::Bool(a), toml::Value::Boolean(b)) => assert_eq!(a, b, "{text:?}"),
        (Json::Number(digits), toml::Value::Integer(n)) => {
            assert_eq!(digits, &n.to_string(), "{text:?}");
        }
        (Json::Number(digits), toml::Value::Float(f)) => {
            let ours: f64 = match digits.as_str() {
                "inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                "nan" | "-nan" => f64::NAN,
                digits => digits.parse().expect("a float's text"),
            };
            assert!(
                ours == *f || (ours.is_nan() && f.is_nan()),
                "{digits} read as {f} in {text:?}"
            );
        }
        (Json::Array(items), toml::Value::Array(others)) => {
            assert_eq!(items.len(), others.len(), "{text:?}");
            for (a, b) in items.iter().zip(others) {
                assert_value(a, b, text);
            }
        }
        (ours, theirs) => panic!("{ours:?} read as {theirs:?} in {text:?}"),
    }
}

/// Whether arrays and tables nest more than `depth` deep.
fn deeper_than(value: &toml::Value, depth: usize) -> bool {
    let mut pending = vec![(value, 0usize)];
    while let Some((value, level)) = pending.pop() {
        let children: Vec<&toml::Value> = match value {
            toml::Value::Array(items) => items.iter().collect(),
            toml::Value::Table(table) => table.values().collect(),
            _ => continue,
        };
        if level + 1 > depth {
            return true;
        }
        pending.extend(children.into_iter().map(|child| (child, level + 1)));
    }
    false
}
