//! The MessageFormat working group's conformance tests (`data/`), as far
//! as a parser can take them: each test's message parses, or fails with
//! the error the test expects. Errors that only formatting finds (an
//! unknown function, a variable with no value) aren't a parser's, and a
//! test expecting only those must parse cleanly.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;
use skate_mf2::parse_message;

/// The errors a parser finds: syntax, and MF2's data model errors.
const STATIC: &[&str] = &[
    "syntax-error",
    "variant-key-mismatch",
    "missing-fallback-variant",
    "missing-selector-annotation",
    "duplicate-declaration",
    "duplicate-option-name",
    "duplicate-variant",
];

/// Every test in one file: `(source, the static errors expected)`.
fn read_tests(name: &str) -> Vec<(String, BTreeSet<String>)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/message-format-wg")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    let default_errors = file["defaultTestProperties"]["expErrors"].clone();
    file["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|test| {
            let source = test["src"]
                .as_str()
                .expect("a test's `src` is text")
                .to_string();
            let errors = match &test["expErrors"] {
                Value::Null => &default_errors,
                errors => errors,
            };
            let expected = errors
                .as_array()
                .map(|errors| {
                    errors
                        .iter()
                        .map(|e| e["type"].as_str().unwrap().to_string())
                        .filter(|kind| STATIC.contains(&kind.as_str()))
                        .collect()
                })
                .unwrap_or_default();
            (source, expected)
        })
        .collect()
}

/// Runs one file's tests, returning a line for each that fails.
fn run(name: &str) -> (usize, Vec<String>) {
    let tests = read_tests(name);
    let mut failures = Vec::new();
    for (source, expected) in &tests {
        let found: BTreeSet<String> = match parse_message(source) {
            Ok(_) => BTreeSet::new(),
            Err(errors) => errors.iter().map(|e| e.kind.name().to_string()).collect(),
        };
        if &found != expected {
            failures.push(format!(
                "{name}: {source:?}: expected {expected:?}, found {found:?}"
            ));
        }
    }
    (tests.len(), failures)
}

/// Each file, and how many tests it holds, so a file that stopped
/// loading its tests can't pass by having none.
const FILES: &[(&str, usize)] = &[
    ("syntax.json", 114),
    ("syntax-errors.json", 133),
    ("data-model-errors.json", 23),
    ("bidi.json", 27),
    ("pattern-selection.json", 0),
    ("fallback.json", 0),
    ("u-options.json", 0),
    ("functions/currency.json", 0),
    ("functions/integer.json", 0),
    ("functions/number.json", 0),
    ("functions/offset.json", 0),
    ("functions/percent.json", 0),
    ("functions/string.json", 0),
];

#[test]
fn every_conformance_test_parses_as_expected() {
    let mut failures = Vec::new();
    for (name, count) in FILES {
        let (ran, failed) = run(name);
        if *count > 0 {
            assert_eq!(ran, *count, "{name} should hold {count} tests");
        } else {
            assert!(ran > 0, "{name} holds no tests");
        }
        failures.extend(failed);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
