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
    let headings = skate_conformance::documented_headings();
    let cases = cases();
    assert!(!cases.is_empty(), "no cases in corpus/features");
    for case in &cases {
        for describes in &case.describes {
            assert!(
                headings.iter().any(|heading| heading == describes),
                "{}: `// describes: \"{describes}\"` names no heading in docs/language.md.\n\
                 Either the heading was renamed (point the case at the new one) or the \
                 feature isn't described there yet (describe it).\nHeadings: {}",
                case.name,
                headings.join(", ")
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
/// `CASE=name` runs only the cases whose name contains `name`, for
/// working on one without the other forty. The filter lives here rather
/// than in `cases()` so that `coverage.rs`, which counts what the whole
/// corpus reaches, can't be narrowed by an environment variable.
fn every_case(stage: &str, each: impl Fn(&Case) + std::panic::RefUnwindSafe) {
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
    let mut failed: Vec<&str> = Vec::new();
    for case in chosen {
        if std::panic::catch_unwind(|| each(case)).is_err() {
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
    every_case("parsing", |case| {
        snapshot(case, "tree", &skate_conformance::tree(case));
    });
}

#[test]
fn cases_check_and_lower() {
    every_case("checking and lowering", |case| {
        let (program, analysis) = skate_conformance::analysed(case);
        match &case.expect {
            Expect::Value(_) => {
                let errors = skate_conformance::errors(&program, &analysis);
                assert!(
                    errors.is_empty(),
                    "{} should check cleanly:\n{errors}",
                    case.name
                );
                snapshot(case, "ir", &skate_conformance::ir(&program, &analysis));
            }
            Expect::Error(code) => {
                let codes = skate_conformance::codes(&program, &analysis);
                assert!(
                    codes.iter().any(|reported| reported == code),
                    "{} should report {code}, got {codes:?}",
                    case.name
                );
                snapshot(
                    case,
                    "diagnostics",
                    &skate_conformance::errors(&program, &analysis),
                );
            }
        }
    });
}

#[test]
fn cases_compile_and_verify() {
    every_case("compiling", |case| {
        if matches!(case.expect, Expect::Error(_)) {
            return;
        }
        let (program, analysis) = skate_conformance::analysed(case);
        let bytecode = skate_conformance::bytecode(case, &program, &analysis);
        snapshot(case, "bytecode", &bytecode);
    });
}

/// The formatter reads every syntactic element too, so the corpus holds
/// it to three properties: reformatting doesn't change the tree, it
/// settles in one pass, and a case is already in the form it produces.
/// The third keeps the corpus canonical, so a case can be read as the
/// recommended way to write the feature.
#[test]
fn the_formatter_leaves_every_case_as_it_found_it() {
    every_case("formatting", |case| {
        let source = std::fs::read_to_string(&case.source).expect("the case's source");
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
             Run `skate fmt {}`, so the case reads as the recommended \
             way to write the feature.",
            case.name,
            case.directory().display()
        );
    });
}

/// The stage the others exist for: the declared result is compared, never
/// snapshotted, so a case can't quietly bless the wrong answer.
#[test]
fn cases_run_to_their_declared_result() {
    every_case("running", |case| {
        let Expect::Value(expected) = &case.expect else {
            return;
        };
        match skate_conformance::run(case) {
            Ok(result) => assert_eq!(
                &result, expected,
                "{} ({}): `main` returned `{result}`, and the case declares `{expected}`",
                case.name, case.feature
            ),
            Err(error) => panic!("{} ({}): {error}", case.name, case.feature),
        }
    });
}
