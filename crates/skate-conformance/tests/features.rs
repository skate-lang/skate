//! Each case in `corpus/features` goes through every stage: it parses to
//! the tree recorded beside it, checks and lowers, compiles and
//! verifies, and runs to the result the case itself declares.

use skate_conformance::{Case, Expect, list_cases};

/// Snapshots written beside the case, so one directory holds everything
/// about one feature.
fn snapshot(case: &Case, name: &str, value: &str) {
    insta::with_settings!({
        snapshot_path => &case.directory,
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
    let cases = list_cases();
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

/// The cases a test goes through: every one, or with `CASE=name` only
/// those whose name contains `name`, for working on one without the
/// other forty. The filter lives here rather than in `list_cases()` so
/// that `coverage.rs`, which counts what the whole corpus reaches, can't
/// be narrowed by an environment variable.
fn choose_cases(cases: &[Case]) -> Vec<&Case> {
    let only = std::env::var("CASE").ok();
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
    chosen
}

/// Every case, collecting the failures instead of stopping at the first.
///
/// Each stage used to be a plain `for` loop, so one failing case ended
/// the stage and the next run revealed the next case -- a one-line
/// change to a diagnostic's note moved eight snapshot files and showed
/// four of them. Collecting also means **one pass writes every pending
/// snapshot**, because insta writes `.snap.new` before it panics.
///
/// A case is handled in two steps. Preparing it does the costly part --
/// checking, compiling, running -- for every case at once, one per core
/// (`skate_conformance::run_on_every_core`). `check` then asserts and
/// snapshots here on the test's own thread, one case after another in
/// name order, so a failure's report (insta's diff is many lines) never
/// interleaves with another's and reads the same from run to run. A
/// case whose preparation panicked, given as `None`, fails the same way;
/// the panic hook prints its message whole. The names of the cases that
/// failed, in order.
fn check_cases<'c, T>(
    chosen: &[&'c Case],
    prepared: Vec<Option<T>>,
    check: impl Fn(&Case, T),
) -> Vec<&'c str> {
    let mut failed: Vec<&str> = Vec::new();
    for (case, prepared) in chosen.iter().zip(prepared) {
        let passed = prepared.is_some_and(|value| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(case, value))).is_ok()
        });
        if !passed {
            failed.push(&case.name);
        }
    }
    failed
}

/// Fails naming each stage whose cases failed, and which: the list is
/// here because a stage no longer stops at its first failure.
fn assert_stages_passed(stages: &[(&str, Vec<&str>)]) {
    let failed: Vec<String> = stages
        .iter()
        .filter(|(_, failed)| !failed.is_empty())
        .map(|(stage, failed)| {
            format!(
                "{stage}: {} of the corpus's cases failed -- {}",
                failed.len(),
                failed.join(", ")
            )
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{}\nEach one's own message is above.",
        failed.join("\n")
    );
}

/// One stage over every case: `prepare` on every core, then `check`.
fn check_every_case<T: Send>(
    stage: &str,
    prepare: impl Fn(&Case) -> T + Sync,
    check: impl Fn(&Case, T),
) {
    let cases = list_cases();
    let chosen = choose_cases(&cases);
    let prepared = skate_conformance::run_on_every_core(&chosen, |case| prepare(case));
    assert_stages_passed(&[(stage, check_cases(&chosen, prepared, check))]);
}

#[test]
fn the_corpus_lists_its_features() {
    insta::assert_snapshot!(skate_conformance::summarise_cases(&list_cases()));
}

#[test]
fn cases_parse_to_their_tree() {
    check_every_case("parsing", skate_conformance::parse_tree, |case, tree| {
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

/// The function symbols of the IR, and of the bytecode.
type Symbols = (Vec<String>, Vec<String>);

/// A stage's part of [`Prepared`] whose preparation panicked: the panic
/// hook has printed why.
struct Panicked;

/// What the stages after parsing compare, all from one analysis of the
/// case: checking a case means checking the whole standard library with
/// it, the costliest work here, and each stage used to do it again. The
/// stages after checking are each prepared on their own, so a panic in
/// one fails that stage's case and leaves the others to report what
/// they found. They're `None` for a case the checker turns down, which
/// is neither compiled nor run.
struct Prepared {
    checked: Checked,
    /// The bytecode, verified.
    bytecode: Result<Option<String>, Panicked>,
    symbols: Result<Option<Symbols>, Panicked>,
    /// `main`'s result, or why it has none.
    ran: Result<Ran, Panicked>,
    /// The same, compiled without moving a value at its last use.
    unmoved: Result<Ran, Panicked>,
}

/// How running a case ended: `main`'s result, or why it has none.
type Ran = Option<Result<String, String>>;

/// Checks, compiles and runs one case.
fn prepare_case(case: &Case) -> Prepared {
    let (program, analysis) = skate_conformance::analyse_case(case);
    let errors = skate_conformance::render_errors(&program, &analysis);
    let clean = errors.is_empty() && !matches!(case.expect, Expect::Error(_));
    let checked = Checked {
        codes: skate_conformance::list_codes(&program, &analysis),
        ir: clean.then(|| skate_conformance::render_ir(&program, &analysis)),
        errors,
    };
    if matches!(case.expect, Expect::Error(_)) {
        return Prepared {
            checked,
            bytecode: Ok(None),
            symbols: Ok(None),
            ran: Ok(None),
            unmoved: Ok(None),
        };
    }
    fn catch<T>(stage: impl FnOnce() -> T) -> Result<Option<T>, Panicked> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(stage))
            .map(Some)
            .map_err(|_| Panicked)
    }
    let code =
        catch(|| skate_compile::compile(&program, &analysis, &skate_compile::Options::default()));
    let (bytecode, symbols) = match code {
        Ok(Some(code)) => (
            catch(|| skate_conformance::render_code(case, &program, &code)),
            catch(|| {
                (
                    analysis.module.symbols.clone(),
                    code.functions.iter().map(|f| f.symbol.clone()).collect(),
                )
            }),
        ),
        _ => (Err(Panicked), Err(Panicked)),
    };
    let unmoved = catch(|| {
        let options = skate_compile::Options { moves: false };
        let (program, analysis) = (program.clone(), analysis.clone());
        skate_conformance::run_analysed(&case.directory, program, analysis, &options)
    });
    let ran = catch(|| {
        let options = skate_compile::Options::default();
        skate_conformance::run_analysed(&case.directory, program, analysis, &options)
    });
    Prepared {
        checked,
        bytecode,
        symbols,
        ran,
        unmoved,
    }
}

/// Every case through the stages after parsing, each analysed once:
/// checking and lowering, compiling and verifying, each function's
/// symbol, and running to the declared result. Each stage's failures
/// are reported as their own. One test rather than one per stage,
/// because a runner that gives each test its own process
/// (cargo-nextest) would analyse every case once per stage.
#[test]
fn cases_check_compile_and_run() {
    let cases = list_cases();
    let chosen = choose_cases(&cases);
    let prepared = skate_conformance::run_on_every_core(&chosen, |case| prepare_case(case));
    let mut checked = Vec::new();
    let mut bytecode = Vec::new();
    let mut symbols = Vec::new();
    let mut ran = Vec::new();
    let mut moved = Vec::new();
    for prepared in prepared {
        match prepared {
            Some(prepared) => {
                checked.push(Some(prepared.checked));
                bytecode.push(prepared.bytecode.ok());
                symbols.push(prepared.symbols.ok());
                let on = prepared.ran.ok();
                moved.push(on.clone().zip(prepared.unmoved.ok()));
                ran.push(on);
            }
            None => {
                checked.push(None);
                bytecode.push(None);
                symbols.push(None);
                ran.push(None);
                moved.push(None);
            }
        }
    }
    assert_stages_passed(&[
        (
            "checking and lowering",
            check_cases(&chosen, checked, check_lowered),
        ),
        (
            "compiling",
            check_cases(&chosen, bytecode, |case, bytecode: Option<String>| {
                if let Some(bytecode) = bytecode {
                    snapshot(case, "bytecode", &bytecode);
                }
            }),
        ),
        (
            "symbols",
            check_cases(&chosen, symbols, |case, symbols| {
                if let Some((ir, bytecode)) = symbols {
                    refuse_shared_symbols(&case.name, "the IR", ir.into_iter());
                    refuse_shared_symbols(&case.name, "the bytecode", bytecode.into_iter());
                }
            }),
        ),
        ("running", check_cases(&chosen, ran, check_result)),
        ("moving", check_cases(&chosen, moved, check_moves)),
    ]);
}

/// Stage 2: a case that should run checks cleanly and lowers to the IR
/// recorded beside it; one about code the language turns down reports
/// the code it expects.
fn check_lowered(case: &Case, checked: Checked) {
    match &case.expect {
        Expect::Value(_) | Expect::Refused(_) => {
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
    }
}

/// Every function has a symbol of its own, in both renderings: panics
/// naming the repeats, if any symbol is used twice.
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
fn refuse_shared_symbols(case: &str, rendering: &str, symbols: impl Iterator<Item = String>) {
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

/// The stage the others exist for: the declared result is compared, never
/// snapshotted, so a case can't quietly bless the wrong answer.
fn check_result(case: &Case, ran: Ran) {
    if let (Expect::Refused(code), Some(ran)) = (&case.expect, &ran) {
        return check_refusal(case, code, ran);
    }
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
}

/// Moving a value at its last use instead of copying it is an
/// optimisation, so a case ends the same way with it turned off: what
/// it returned, printed, or the trap or refusal that stopped it. The
/// running stage holds the moving build to the case's expectation;
/// this holds the copying build, which the benchmarks and anyone
/// ruling moves out of a bug compile, to the moving one.
///
/// It can't find a value moved too early on its own: both builds have
/// to differ in what `main` gives, and then the running stage fails
/// too. What finds those is a witness whose wrong answer differs from
/// the right one (`reads_after_calls`).
fn check_moves(case: &Case, (moved, copied): (Ran, Ran)) {
    assert_eq!(
        moved, copied,
        "{} ({}): `main` ends one way when values move at their last use (left) and \
         another when they're copied (right). The one that differs from the case's \
         `// expect:` is wrong: a move where a later read still needs the value is \
         `liveness.rs` in skate-compile",
        case.name, case.feature
    );
}

/// A case the load refuses: `main` never ran, and what stopped the load
/// is one or more diagnostics of the expected code and no other, said
/// with the source as the checker's are. Their rendering is snapshotted
/// beside the case as `refusal.snap`, the code compared by hand.
fn check_refusal(case: &Case, code: &str, ran: &Result<String, String>) {
    let refusal = match ran {
        Ok(result) => panic!(
            "{} ({}): `main` returned `{result}`, and the case declares that loading it is refused with {code}",
            case.name, case.feature
        ),
        Err(refusal) => refusal,
    };
    let codes: Vec<&str> = refusal
        .lines()
        .filter_map(|line| line.strip_prefix("error["))
        .filter_map(|rest| rest.split(']').next())
        .collect();
    assert!(
        !codes.is_empty() && codes.iter().all(|reported| reported == &code),
        "{} ({}): loading should be refused with {code} and nothing else, got {codes:?}:\n{refusal}",
        case.name,
        case.feature
    );
    snapshot(case, "refusal", refusal);
}

/// The formatter reads every syntactic element too, so the corpus holds
/// it to three properties: reformatting doesn't change the tree, it
/// settles in one pass, and a case is already in the form it produces.
/// The third keeps the corpus canonical, so a case can be read as the
/// recommended way to write the feature.
#[test]
fn the_formatter_leaves_every_case_as_it_found_it() {
    check_every_case(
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
                case.directory.display()
            );
        },
    );
}

/// A case leaves out `skate.toml` unless it's about the file's settings,
/// and runs at every stage as if the file named only this Skate's
/// version: `loop_control` has none, parses, checks to the IR beside it,
/// compiles and runs to the value it declares, written here by hand.
#[test]
fn a_case_without_a_skate_toml_runs_at_every_stage() {
    let case = list_cases()
        .into_iter()
        .find(|case| case.name == "loop_control")
        .expect("corpus/features/loop_control");
    assert!(
        !case.directory.join("skate.toml").exists(),
        "loop_control is the witness for a case without a skate.toml"
    );
    assert!(!skate_conformance::parse_tree(&case).is_empty());
    let (program, analysis) = skate_conformance::analyse_case(&case);
    assert_eq!(skate_conformance::render_errors(&program, &analysis), "");
    assert!(!skate_conformance::render_ir(&program, &analysis).is_empty());
    assert!(!skate_conformance::render_bytecode(&case, &program, &analysis).is_empty());
    assert_eq!(
        skate_conformance::run(&case).as_deref(),
        Ok("{ firstEven: 4, skipped: 3, tries: 3 }")
    );
}
