//! Each case in `corpus/features` goes through every stage: it parses to
//! the tree recorded beside it, checks and lowers, compiles and
//! verifies, and runs to the result the case itself declares.

use skate_conformance::{Case, Expect, cases};

/// Snapshots written beside the case, so one directory holds everything
/// about one feature.
fn snapshot(case: &Case, name: &str, value: &str) {
    insta::with_settings!({
        snapshot_path => case.directory(),
        prepend_module_to_snapshot => false,
        omit_expression => true,
        description => case.feature.clone(),
    }, {
        insta::assert_snapshot!(name, value);
    });
}

#[test]
fn every_case_says_what_it_proves() {
    let ids = skate_conformance::list_documented_ids();
    let cases = cases();
    assert!(!cases.is_empty(), "no cases in corpus/features");
    for case in &cases {
        for describes in &case.describes {
            assert!(
                ids.iter().any(|id| id == describes),
                "{}: `// describes: \"{describes}\"` names no page, section or \
                 standard-library file of docs/{}/.\n\
                 Either the section was renamed or moved (point the case at its id now) or \
                 the feature isn't described there yet (describe it). A page is named by \
                 its path without `.md` (\"language/records\"), a section by the page and \
                 its heading's id (\"language/records#field-defaults\"), and a \
                 standard-library file by its import path and `.sk8` (\"@skate.redis.sk8\").\nIds: {}",
                case.name,
                skate_conformance::read_docs_version(),
                ids.join(", ")
            );
        }
    }
}

/// The corpus's own index: which feature each case covers and what it
/// should produce. Reading this says what the language is tested for.
/// Every case, collecting the failures instead of stopping at the first.
///
/// Each stage used to be a plain `for` loop, so one failing case ended
/// the stage and the next run revealed the next case -- a one-line
/// change to a diagnostic's note moved eight snapshot files and showed
/// four of them. Collecting also means **one pass writes every pending
/// snapshot**, because insta writes `.snap.new` before it panics.
///
/// A case is handled in two steps. `prepare` does the costly part --
/// checking, compiling, running -- for every case at once, one per core.
/// `check` then asserts and snapshots here on the test's own thread, one
/// case after another in name order, so a failure's report (insta's diff
/// is many lines) never interleaves with another's and reads the same
/// from run to run. A panic in `prepare` fails its case the same way;
/// the panic hook prints its message whole.
///
/// `CASE=name` runs only the cases whose name contains `name`, for
/// working on one without the other forty. The filter lives here rather
/// than in `cases()` so that `coverage.rs`, which counts what the whole
/// corpus reaches, can't be narrowed by an environment variable.
fn every_case<T: Send>(stage: &str, prepare: impl Fn(&Case) -> T + Sync, check: impl Fn(&Case, T)) {
    let only = std::env::var("CASE").ok();
    let cases = cases();
    let chosen: Vec<&Case> = cases
        .iter()
        .filter(|case| only.as_ref().is_none_or(|name| case.name.contains(name)))
        .collect();
    assert!(
        !chosen.is_empty(),
        "CASE={} matched none of the {} cases",
        only.unwrap_or_default(),
        cases.len()
    );
    let prepared = skate_conformance::run_on_every_core(&chosen, |case| prepare(case));
    let mut failed: Vec<&str> = Vec::new();
    for (case, prepared) in chosen.into_iter().zip(prepared) {
        let passed = prepared.is_some_and(|value| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(case, value))).is_ok()
        });
        if !passed {
            failed.push(&case.name);
        }
    }
    assert!(
        failed.is_empty(),
        "{stage}: {} of the corpus's cases failed -- {}. Each one's own message is \
         above; this list is here because the stage no longer stops at the first.",
        failed.len(),
        failed.join(", ")
    );
}

#[test]
fn the_corpus_lists_its_features() {
    insta::assert_snapshot!(skate_conformance::summary(&cases()));
}

#[test]
fn cases_parse_to_their_tree() {
    every_case("parsing", skate_conformance::tree, |case, tree| {
        snapshot(case, "tree", &tree);
    });
}

/// What checking a case leaves to compare: the IR only where it should,
/// and did, check cleanly.
struct Checked {
    errors: String,
    codes: Vec<String>,
    ir: Option<String>,
}

#[test]
fn cases_check_and_lower() {
    every_case(
        "checking and lowering",
        |case| {
            let (program, analysis) = skate_conformance::analysed(case);
            let errors = skate_conformance::errors(&program, &analysis);
            let clean = errors.is_empty() && matches!(case.expect, Expect::Value(_));
            Checked {
                codes: skate_conformance::codes(&program, &analysis),
                ir: clean.then(|| skate_conformance::ir(&program, &analysis)),
                errors,
            }
        },
        |case, checked| match &case.expect {
            Expect::Value(_) => {
                let errors = &checked.errors;
                assert!(
                    errors.is_empty(),
                    "{} should check cleanly:\n{errors}",
                    case.name
                );
                snapshot(case, "ir", checked.ir.as_deref().expect("checked cleanly"));
            }
            Expect::Error(code) => {
                // The expected code and nothing else: an error that follows
                // from the first, such as a type error in a tree the parser
                // recovered wrongly, is a defect of its own.
                let codes = &checked.codes;
                assert!(
                    !codes.is_empty() && codes.iter().all(|reported| reported == code),
                    "{} should report {code} and nothing else, got {codes:?}",
                    case.name
                );
                snapshot(case, "diagnostics", &checked.errors);
            }
        },
    );
}

#[test]
fn cases_compile_and_verify() {
    every_case(
        "compiling",
        |case| {
            if matches!(case.expect, Expect::Error(_)) {
                return None;
            }
            let (program, analysis) = skate_conformance::analysed(case);
            Some(skate_conformance::bytecode(case, &program, &analysis))
        },
        |case, bytecode| {
            if let Some(bytecode) = bytecode {
                snapshot(case, "bytecode", &bytecode);
            }
        },
    );
}

/// Every function has a symbol of its own, in both renderings.
///
/// A `FunctionId` could not name two functions; a symbol built from a
/// file and a name can -- a `self` function is declared once per type,
/// so `label` belongs to as many types as want it, and a lambda is
/// named after the function around it. Two functions under one name
/// would read as one call site in a snapshot, which is worse than the
/// opaque id the symbol replaced: the reader can no longer tell the
/// right answer from the nearest wrong one. `skate_semantics::symbols`
/// numbers a repeat rather than letting it through, and this is what
/// holds it to that over the whole corpus.
#[test]
fn every_function_has_a_symbol_of_its_own() {
    every_case(
        "symbols",
        |case| {
            if matches!(case.expect, Expect::Error(_)) {
                return None;
            }
            let (program, analysis) = skate_conformance::analysed(case);
            let code =
                skate_compile::compile(&program, &analysis, &skate_compile::Options::default());
            Some((
                analysis.module.symbols.clone(),
                code.functions.iter().map(|f| f.symbol.clone()).collect(),
            ))
        },
        |case, symbols: Option<(Vec<String>, Vec<String>)>| {
            if let Some((ir, bytecode)) = symbols {
                shared(&case.name, "the IR", ir.into_iter());
                shared(&case.name, "the bytecode", bytecode.into_iter());
            }
        },
    );
}

/// Panics naming the repeats, if any symbol is used twice.
fn shared(case: &str, rendering: &str, symbols: impl Iterator<Item = String>) {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for symbol in symbols {
        *counts.entry(symbol).or_default() += 1;
    }
    let repeated: Vec<String> = counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(symbol, count)| format!("{symbol} ({count} functions)"))
        .collect();
    assert!(
        repeated.is_empty(),
        "{case}: {rendering} calls more than one function by the same name, \
         so a reader can't tell them apart:\n{}",
        repeated.join("\n")
    );
}

/// The formatter reads every syntactic element too, so the corpus holds
/// it to three properties: reformatting doesn't change the tree, it
/// settles in one pass, and a case is already in the form it produces.
/// The third keeps the corpus canonical, so a case can be read as the
/// recommended way to write the feature.
#[test]
fn the_formatter_leaves_every_case_as_it_found_it() {
    every_case(
        "formatting",
        |case| std::fs::read_to_string(&case.source).expect("the case's source"),
        |case, source| {
            let formatted = match skate_format::format(&source) {
                Ok(formatted) => formatted,
                // Code the parser turns down isn't formatted: the caller
                // reports the errors instead.
                Err(errors) => {
                    assert!(
                        case.rejects_at_parse(),
                        "{}: the formatter refused a case that should parse: {errors:#?}",
                        case.name
                    );
                    return;
                }
            };
            assert_eq!(
                skate_format::meaning(&formatted),
                skate_format::meaning(&source),
                "{}: formatting changed what the case means",
                case.name
            );
            assert_eq!(
                skate_format::format(&formatted).expect("formatted code parses"),
                formatted,
                "{}: formatting isn't settled after one pass",
                case.name
            );
            assert_eq!(
                formatted,
                source,
                "{}: the case isn't in the form the formatter produces.\n\
                 Run `skate check --write {}`, so the case reads as the recommended \
                 way to write the feature.",
                case.name,
                case.directory().display()
            );
        },
    );
}

/// The stage the others exist for: the declared result is compared, never
/// snapshotted, so a case can't quietly bless the wrong answer.
#[test]
fn cases_run_to_their_declared_result() {
    every_case(
        "running",
        |case| match &case.expect {
            Expect::Value(_) => Some(skate_conformance::run(case)),
            Expect::Error(_) => None,
        },
        |case, ran| {
            let (Expect::Value(expected), Some(ran)) = (&case.expect, ran) else {
                return;
            };
            match ran {
                Ok(result) => assert_eq!(
                    &result, expected,
                    "{} ({}): `main` returned `{result}`, and the case declares `{expected}`",
                    case.name, case.feature
                ),
                Err(error) => panic!("{} ({}): {error}", case.name, case.feature),
            }
        },
    );
}
