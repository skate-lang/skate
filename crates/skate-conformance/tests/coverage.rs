//! How much of the language the corpora reach, measured against the
//! generated tables rather than a list someone maintains by hand.
//!
//! Coverage is only meaningful per stage. A form can be parsed by every
//! test and executed by none, which is exactly how four decided
//! features shipped unrunnable, so each stage is measured separately and
//! a gap is a failure unless the allowlist excuses it with a reason.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use skate_conformance::{
    UNRUNNABLE_IR_NODES, list_corpora, list_emitted_ops, list_ir_node_names, list_ir_nodes,
    list_node_kinds,
};

/// What each stage's corpus reaches: node kinds of the grammar, forms of
/// IR node, and instructions emitted.
///
/// Instructions are counted per stage for a reason: an instruction a
/// *feature* case compiles to is one that case also runs, because a
/// feature case is executed as its fourth stage. So emitted-by-features
/// is executed-by-a-test, and the fourth coverage set needs no counter
/// in the interpreter loop. The same holds for an IR node.
#[derive(Default)]
struct Measured {
    kinds: BTreeMap<&'static str, BTreeSet<&'static str>>,
    ir: BTreeMap<&'static str, BTreeSet<&'static str>>,
    ops: BTreeMap<&'static str, BTreeSet<String>>,
}

/// What one project or file reaches.
#[derive(Default)]
struct Reached {
    kinds: BTreeSet<&'static str>,
    ir: BTreeSet<&'static str>,
    ops: BTreeSet<String>,
}

/// One of the checks over a measurement, which panics when it fails.
type Check = fn(&Measured);

/// Measured once, a project per core, for every check below.
fn measure() -> Measured {
    let mut measured = Measured::default();
    let mut projects: Vec<(&'static str, PathBuf)> = Vec::new();
    for (stage, paths) in list_corpora() {
        measured.kinds.entry(stage).or_default();
        measured.ir.entry(stage).or_default();
        measured.ops.entry(stage).or_default();
        projects.extend(paths.into_iter().map(|path| (stage, path)));
    }
    let reached = skate_conformance::run_on_every_core(&projects, |(_, path)| measure_one(path));
    for ((stage, path), reached) in projects.iter().zip(reached) {
        let reached =
            reached.unwrap_or_else(|| panic!("{}: measuring it panicked", path.display()));
        measured
            .kinds
            .entry(stage)
            .or_default()
            .extend(reached.kinds);
        measured.ir.entry(stage).or_default().extend(reached.ir);
        measured.ops.entry(stage).or_default().extend(reached.ops);
    }
    measured
}

/// Every check over one measurement, each reporting its own failure so
/// one gap doesn't hide another.
///
/// One test rather than one per check because a runner that gives each
/// test its own process (cargo-nextest) would measure the corpora once
/// per test: five times the suite's costliest work.
#[test]
fn the_corpora_reach_every_element() {
    let measured = measure();
    let checks: [(&str, Check); 5] = [
        ("every node kind has a feature case", check_node_kinds),
        ("every IR node has a feature case", check_ir_nodes),
        ("every instruction has a feature case", check_instructions),
        ("no exception is stale", check_exceptions),
        ("the coverage matrix", snapshot_matrix),
    ];
    let failed: Vec<&str> = checks
        .iter()
        .filter(|(_, check)| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&measured))).is_err()
        })
        .map(|(name, _)| *name)
        .collect();
    assert!(
        failed.is_empty(),
        "coverage: {} of the checks failed -- {}. Each one's own message is above.",
        failed.len(),
        failed.join(", ")
    );
}

/// The node kinds one project or file reaches, and the IR nodes and
/// instructions it compiles to: none of those for a project that
/// doesn't load or check cleanly.
fn measure_one(path: &Path) -> Reached {
    let mut reached = Reached::default();
    if path.extension().is_some_and(|e| e == "sk8") {
        let text = std::fs::read_to_string(path).unwrap();
        reached.kinds.extend(list_node_kinds(&text));
        return reached;
    }
    let project = skate_semantics::Project::load_case(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let Ok(program) = skate_semantics::Program::load(&project) else {
        return reached;
    };
    for info in program.infos.iter().filter(|info| !info.is_std) {
        reached
            .kinds
            .extend(list_node_kinds(&program.files.get(info.id).text));
    }
    let analysis = skate_semantics::analyze(&program);
    if analysis
        .diagnostics
        .iter()
        .any(|d| d.level == skate_diagnostics::Level::Error)
    {
        return reached;
    }
    reached.ir = list_ir_nodes(&program, &analysis);
    reached.ops = list_emitted_ops(&program, &analysis);
    reached
}

/// One line per exception: `<stage> <element> -- <reason>`.
fn read_allowlist() -> BTreeMap<(String, String), String> {
    let path = skate_conformance::root().join("corpus/features/not-covered.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut allowed = BTreeMap::new();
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
        allowed.insert((stage, element), reason);
    }
    allowed
}

/// The coverage check reads the feature corpus, because a case there is run
/// through all four stages: if it reaches every node kind and keyword, then
/// each is parsed, checked, compiled, and executed. The other corpora exist
/// for their own stage's purpose, so they are reported and never fail this
/// test: requiring every form in the checker's diagnostic corpus too would
/// add work and find nothing.
fn check_node_kinds(measured: &Measured) {
    let names: Vec<String> = skate_syntax::SyntaxKind::NODES
        .iter()
        .chain(skate_syntax::SyntaxKind::KEYWORDS)
        .map(|kind| format!("{kind:?}"))
        .collect();
    let seen = measured.kinds.get("features").expect("the feature corpus");
    let gaps = find_gaps("features", names.iter().map(String::as_str), |name| {
        seen.contains(name)
    });
    assert!(
        gaps.is_empty(),
        "no case in corpus/features reaches these, so nothing proves they \
         run:\n{}\n\nWrite a case, or allow it in \
         corpus/features/not-covered.txt with a reason.",
        gaps.join("\n")
    );
}

/// Checked on the feature corpus for the same reason as the node kinds: a
/// form of IR node a feature case lowers to is one it emits and runs,
/// where one only `corpus/semantic/ok` reaches is emitted and never run.
fn check_ir_nodes(measured: &Measured) {
    let names = list_ir_node_names();
    let mut repeated: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| names.iter().filter(|other| *other == name).count() > 1)
        .collect();
    repeated.dedup();
    assert!(
        repeated.is_empty(),
        "these name more than one form of IR node, so a case reaching \
         either would cover both: {repeated:?}"
    );
    let seen = measured.ir.get("features").expect("the feature corpus");
    let gaps = find_gaps(
        "ir",
        names
            .iter()
            .copied()
            .filter(|name| !UNRUNNABLE_IR_NODES.contains(name)),
        |name| seen.contains(name),
    );
    assert!(
        gaps.is_empty(),
        "no case in corpus/features lowers to these, so nothing proves \
         they're emitted and run:\n{}\n\nWrite a case, or allow it in \
         corpus/features/not-covered.txt with a reason.",
        gaps.join("\n")
    );
}

/// Checked on the feature corpus too: an instruction a feature case emits
/// is one it runs, where one only another corpus emits is never run.
fn check_instructions(measured: &Measured) {
    let seen = measured.ops.get("features").expect("the feature corpus");
    let gaps = find_gaps("emit", skate_bytecode::Op::NAMES.iter().copied(), |name| {
        seen.contains(name)
    });
    assert!(
        gaps.is_empty(),
        "no case in corpus/features compiles to these, so nothing proves \
         they run: {gaps:?}\n\n\
         Write a case, or allow it in corpus/features/not-covered.txt with a reason."
    );
}

/// The names `covered` refuses and the allowlist doesn't allow for
/// `stage`.
fn find_gaps<'a>(
    stage: &str,
    names: impl Iterator<Item = &'a str>,
    covered: impl Fn(&str) -> bool,
) -> Vec<String> {
    let allowed = read_allowlist();
    names
        .filter(|name| !covered(name))
        .filter(|name| !allowed.contains_key(&(stage.to_string(), (*name).to_string())))
        .map(str::to_string)
        .collect()
}

/// An exception that is no longer needed has to go. Without this check, a
/// exception would stay in the list after a case covers its feature, and
/// nothing would show that the gap is closed.
fn check_exceptions(measured: &Measured) {
    let features = "features";
    let mut stale: Vec<String> = Vec::new();
    for ((stage, element), _) in read_allowlist() {
        let covered = match stage.as_str() {
            "features" => measured.kinds[features].contains(element.as_str()),
            "ir" => measured.ir[features].contains(element.as_str()),
            "emit" => measured.ops[features].contains(&element),
            _ => panic!(
                "corpus/features/not-covered.txt: `{stage} {element}` names no \
                 checked stage: `features`, `ir` or `emit`"
            ),
        };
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
/// and IR nodes reached per stage, instructions emitted, and what is
/// allowed.
fn snapshot_matrix(measured: &Measured) {
    use std::fmt::Write as _;
    let allowed = read_allowlist();
    let total = skate_syntax::SyntaxKind::NODES.len();
    let mut out = String::new();
    for (stage, seen) in &measured.kinds {
        let reached = skate_syntax::SyntaxKind::NODES
            .iter()
            .filter(|kind| seen.contains(format!("{kind:?}").as_str()))
            .count();
        let _ = writeln!(out, "{stage}: {reached}/{total} node kinds");
    }
    let keywords = skate_syntax::SyntaxKind::KEYWORDS.len();
    let _ = writeln!(out);
    for (stage, seen) in &measured.kinds {
        let reached = skate_syntax::SyntaxKind::KEYWORDS
            .iter()
            .filter(|kind| seen.contains(format!("{kind:?}").as_str()))
            .count();
        let _ = writeln!(out, "{stage}: {reached}/{keywords} keywords");
    }
    let forms: Vec<&str> = list_ir_node_names()
        .into_iter()
        .filter(|name| !UNRUNNABLE_IR_NODES.contains(name))
        .collect();
    let _ = writeln!(out);
    // A file of the parse corpus is never lowered: only the stages of
    // projects have IR to count.
    for (stage, seen) in measured.ir.iter().filter(|(_, seen)| !seen.is_empty()) {
        let reached = forms.iter().filter(|name| seen.contains(*name)).count();
        let _ = writeln!(out, "{stage}: {reached}/{} IR nodes", forms.len());
    }
    let instructions = skate_bytecode::Op::NAMES.len();
    let all: BTreeSet<&String> = measured.ops.values().flatten().collect();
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
        measured.ops.get("features").map_or(0, BTreeSet::len)
    );
    let _ = writeln!(out, "\nallowed ({}):", allowed.len());
    for ((stage, element), reason) in &allowed {
        let _ = writeln!(out, "  {stage} {element} -- {reason}");
    }
    // Named, so the snapshot keeps the file it had as a test of its own.
    insta::assert_snapshot!("the_coverage_matrix", out);
}
