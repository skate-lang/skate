//! E0234 on a name a top-level destructuring declares. Its siblings, a
//! top-level constant and type named `sk8` and the names that may be
//! `sk8`, are the feature cases in `corpus/features/sk8_names`; this one
//! lives here because a top-level destructuring can't be compiled yet
//! (E0800), so it can't be a case that runs.

use skate_diagnostics::Diagnostic;
use skate_semantics::{Program, analyze};

/// The diagnostics reported, leaving out E0800, which every top-level
/// destructuring has today.
fn diagnostics(text: &str) -> Vec<Diagnostic> {
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", text.to_string());
    analyze(&program)
        .diagnostics
        .into_iter()
        .filter(|d| d.code != "E0800")
        .collect()
}

fn codes(text: &str) -> Vec<String> {
    let mut codes: Vec<String> = diagnostics(text).into_iter().map(|d| d.code).collect();
    codes.sort();
    codes.dedup();
    codes
}

/// The nearest wrong answers: the name missed inside a pattern, missed
/// when the pattern isn't exported, or every name of the pattern refused
/// (`patch` is fine).
#[test]
fn a_top_level_pattern_cant_declare_sk8() {
    assert_eq!(
        codes("export constant { sk8, patch } = { sk8: 3, patch: 1 };\n"),
        ["E0234"]
    );
    assert_eq!(
        codes("constant { sk8, patch } = { sk8: 3, patch: 1 };\n"),
        ["E0234"]
    );
    assert_eq!(
        codes("constant { major as sk8, patch } = { major: 3, patch: 1 };\n"),
        ["E0234"]
    );
    assert!(codes("export constant { major, patch } = { major: 3, patch: 1 };\n").is_empty());
    assert!(codes("constant { major, patch } = { major: 3, patch: 1 };\n").is_empty());
}

/// The fix keeps reading the same field: a shorthand `{ sk8 }` becomes
/// `{ sk8 as sk8Version }`, not `{ sk8Version }`, which would read a
/// field the record doesn't have; a name after `as` is simply renamed.
#[test]
fn the_fix_for_a_pattern_keeps_the_field_it_reads() {
    let replacement = |text: &str| -> String {
        let found = diagnostics(text);
        let [diagnostic] = &found[..] else {
            panic!("one diagnostic, not {found:?}");
        };
        let [help] = &diagnostic.help[..] else {
            panic!("one help, not {:?}", diagnostic.help);
        };
        let [edit] = &help.edits[..] else {
            panic!("one edit, not {:?}", help.edits);
        };
        edit.replacement.clone()
    };
    assert_eq!(
        replacement("constant { sk8, patch } = { sk8: 3, patch: 1 };\n"),
        "sk8 as sk8Version"
    );
    assert_eq!(
        replacement("constant { major as sk8, patch } = { major: 3, patch: 1 };\n"),
        "sk8Version"
    );
}
