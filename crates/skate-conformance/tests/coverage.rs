//! How much of the language the corpora reach, measured against the
//! generated tables rather than a list someone maintains by hand.
//!
//! Coverage is only meaningful per stage. A form can be parsed by every
//! test and executed by none, which is exactly how four decided
//! features shipped unrunnable, so each stage is measured separately and
//! a gap is a failure unless the allowlist excuses it with a reason.

use std::collections::{BTreeMap, BTreeSet};

use skate_conformance::{corpora, emitted_ops, node_kinds};

/// Node kinds reached per stage, and instructions emitted per stage.
///
/// Instructions are counted per stage for a reason: an instruction a
/// *feature* case compiles to is one that case also runs, because a
/// feature case is executed as its fourth stage. So emitted-by-features
/// is executed-by-a-test, and the fourth coverage set needs no counter
/// in the interpreter loop.
type Measured = (
    BTreeMap<&'static str, BTreeSet<&'static str>>,
    BTreeMap<&'static str, BTreeSet<String>>,
);

fn measure() -> Measured {
    let mut kinds: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    let mut ops: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    for (stage, paths) in corpora() {
        let seen = kinds.entry(stage).or_default();
        ops.entry(stage).or_default();
        for path in &paths {
            if path.extension().is_some_and(|e| e == "sk8") {
                let text = std::fs::read_to_string(path).unwrap();
                seen.extend(node_kinds(&text));
                continue;
            }
            let Ok(project) = skate_semantics::Project::from_config(path) else {
                continue;
            };
            let Ok(program) = skate_semantics::Program::load(&project) else {
                continue;
            };
            for info in program.infos.iter().filter(|info| !info.is_std) {
                seen.extend(node_kinds(&program.files.get(info.id).text));
            }
            let analysis = skate_semantics::analyze(&program);
            if analysis
                .diagnostics
                .iter()
                .any(|d| d.level == skate_diagnostics::Level::Error)
            {
                continue;
            }
            ops.entry(stage)
                .or_default()
                .extend(emitted_ops(&program, &analysis));
        }
    }
    (kinds, ops)
}

/// One line per waiver: `<stage> <element> -- <reason>`.
fn allowlist() -> BTreeMap<(String, String), String> {
    let path = skate_conformance::root().join("corpus/features/not-covered.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut waived = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (what, reason) = line
            .split_once("--")
            .unwrap_or_else(|| panic!("{path:?}: `{line}` needs `-- <reason>`"));
        let mut parts = what.split_whitespace();
        let stage = parts.next().expect("a stage").to_string();
        let element = parts.next().expect("an element").to_string();
        let reason = reason.trim().to_string();
        assert!(
            !reason.is_empty(),
            "{path:?}: `{line}` needs a reason, not just `--`"
        );
        waived.insert((stage, element), reason);
    }
    waived
}

/// The gate is the feature corpus, because a case there is run through
/// all four stages: if it reaches every node kind, then every kind is
/// parsed, checked, compiled and executed. The other corpora exist for
/// their own stage's purpose and are reported, not gated — demanding
/// that the checker's diagnostic corpus also contain every form would
/// be busywork, and it was never the hole.
#[test]
fn every_node_kind_has_a_feature_case() {
    let (kinds, _) = measure();
    let seen = kinds.get("features").expect("the feature corpus");
    let waived = allowlist();
    let gaps: Vec<String> = skate_syntax::SyntaxKind::NODES
        .iter()
        .map(|kind| format!("{kind:?}"))
        .filter(|name| !seen.contains(name.as_str()))
        .filter(|name| !waived.contains_key(&("features".to_string(), name.clone())))
        .collect();
    assert!(
        gaps.is_empty(),
        "no case in corpus/features reaches these, so nothing proves they \
         run:\n{}\n\nWrite a case, or waive it in \
         corpus/features/not-covered.txt with a reason.",
        gaps.join("\n")
    );
}

#[test]
fn every_instruction_is_emitted() {
    let (_, ops) = measure();
    let all: BTreeSet<&String> = ops.values().flatten().collect();
    let waived = allowlist();
    let gaps: Vec<&str> = skate_bytecode::Op::NAMES
        .iter()
        .copied()
        .filter(|name| !all.contains(&name.to_string()))
        .filter(|name| !waived.contains_key(&("emit".to_string(), (*name).to_string())))
        .collect();
    assert!(
        gaps.is_empty(),
        "the compiler never emits these in any corpus project: {gaps:?}\n\n\
         Write a case, or waive it in corpus/features/not-covered.txt with a reason."
    );
}

/// A waiver that is no longer needed has to go, so the list can only
/// shrink: without this, a gap recorded once would outlive the feature
/// being covered and the suite would stay green while the hole closed
/// invisibly.
#[test]
fn no_waiver_is_stale() {
    let (kinds, ops) = measure();
    let mut stale: Vec<String> = Vec::new();
    for ((stage, element), _) in allowlist() {
        let covered = if stage == "emit" {
            ops.values().any(|seen| seen.contains(&element))
        } else {
            kinds
                .get(stage.as_str())
                .is_some_and(|seen| seen.contains(element.as_str()))
        };
        // Only the gated stages can go stale; the rest are reported.
        if stage != "emit" && stage != "features" {
            continue;
        }
        if covered {
            stale.push(format!("{stage} {element}"));
        }
    }
    assert!(
        stale.is_empty(),
        "these are covered now, so remove them from \
         corpus/features/not-covered.txt:\n{}",
        stale.join("\n")
    );
}

/// The readable answer to "how much of the language is tested": kinds
/// reached per stage, instructions emitted, and what is waived.
#[test]
fn the_coverage_matrix() {
    use std::fmt::Write as _;
    let (kinds, ops) = measure();
    let waived = allowlist();
    let total = skate_syntax::SyntaxKind::NODES.len();
    let mut out = String::new();
    for (stage, seen) in &kinds {
        let reached = skate_syntax::SyntaxKind::NODES
            .iter()
            .filter(|kind| seen.contains(format!("{kind:?}").as_str()))
            .count();
        let _ = writeln!(out, "{stage}: {reached}/{total} node kinds");
    }
    let instructions = skate_bytecode::Op::NAMES.len();
    let all: BTreeSet<&String> = ops.values().flatten().collect();
    let _ = writeln!(
        out,
        "\nevery corpus: {}/{instructions} instructions",
        all.len()
    );
    // What a feature case compiles to, a feature case runs, so this is
    // the number that says how much of the VM a test actually executes.
    let _ = writeln!(
        out,
        "run by a feature case: {}/{instructions} instructions",
        ops.get("features").map_or(0, BTreeSet::len)
    );
    let _ = writeln!(out, "\nwaived ({}):", waived.len());
    for ((stage, element), reason) in &waived {
        let _ = writeln!(out, "  {stage} {element} -- {reason}");
    }
    insta::assert_snapshot!(out);
}
