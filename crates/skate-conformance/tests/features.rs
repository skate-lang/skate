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
#[test]
fn the_corpus_lists_its_features() {
    insta::assert_snapshot!(skate_conformance::summary(&cases()));
}

#[test]
fn cases_parse_to_their_tree() {
    for case in &cases() {
        snapshot(case, "tree", &skate_conformance::tree(case));
    }
}

#[test]
fn cases_check_and_lower() {
    for case in &cases() {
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
    }
}

#[test]
fn cases_compile_and_verify() {
    for case in &cases() {
        if matches!(case.expect, Expect::Error(_)) {
            continue;
        }
        let (program, analysis) = skate_conformance::analysed(case);
        let bytecode = skate_conformance::bytecode(case, &program, &analysis);
        snapshot(case, "bytecode", &bytecode);
    }
}

/// The formatter reads every syntactic element too, so the corpus holds
/// it to three properties: reformatting doesn't change the tree, it
/// settles in one pass, and a case is already in the form it produces.
/// The third keeps the corpus canonical, so a case can be read as the
/// recommended way to write the feature.
#[test]
fn the_formatter_leaves_every_case_as_it_found_it() {
    for case in &cases() {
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
                continue;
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
    }
}

/// The stage the others exist for: the declared result is compared, never
/// snapshotted, so a case can't quietly bless the wrong answer.
#[test]
fn cases_run_to_their_declared_result() {
    for case in &cases() {
        let Expect::Value(expected) = &case.expect else {
            continue;
        };
        match skate_conformance::run(case) {
            Ok(result) => assert_eq!(
                &result, expected,
                "{} ({}): `main` returned `{result}`, and the case declares `{expected}`",
                case.name, case.feature
            ),
            Err(error) => panic!("{} ({}): {error}", case.name, case.feature),
        }
    }
}
