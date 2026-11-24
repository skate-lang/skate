//! E0234 on a name an exported destructuring declares. Its siblings, an
//! exported constant and type named `sk8` and the names that may be
//! `sk8`, are the feature cases in `corpus/features/sk8_names`; this one
//! lives here because a top-level destructuring can't be compiled yet
//! (E0800), so it can't be a case that runs.

use skate_semantics::{Program, analyze};

/// The codes reported, leaving out E0800, which every top-level
/// destructuring has today.
fn codes(text: &str) -> Vec<String> {
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", text.to_string());
    let mut codes: Vec<String> = analyze(&program)
        .diagnostics
        .into_iter()
        .map(|d| d.code)
        .filter(|code| code != "E0800")
        .collect();
    codes.sort();
    codes.dedup();
    codes
}

/// The nearest wrong answers: the name missed inside a pattern, or every
/// name of an exported pattern refused (`patch` is fine).
#[test]
fn an_exported_pattern_cant_declare_sk8() {
    assert_eq!(
        codes("export constant { sk8, patch } = { sk8: 3, patch: 1 };\n"),
        ["E0234"]
    );
    assert!(codes("export constant { major, patch } = { major: 3, patch: 1 };\n").is_empty());
    assert!(codes("constant { sk8, patch } = { sk8: 3, patch: 1 };\n").is_empty());
}
