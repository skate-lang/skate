//! A name is its composed form (NFC): two spellings with one composed
//! form are one name. The feature case is `corpus/features/unicode_names`,
//! and `skate-conformance`'s `normalization` test runs the whole corpus
//! decomposed. These cases live here because they need a decomposed
//! spelling in the source, and every case in the feature corpus is
//! already in the form the formatter writes, which is composed.

use skate_diagnostics::{Level, render_human};
use skate_semantics::{Program, analyze};

/// The codes reported for a one-file program, in order.
fn codes(text: &str) -> (Vec<String>, String) {
    let mut program = Program::new();
    let id = program.add_file("index", "src/index.sk8", text.to_string());
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice && d.labels.iter().any(|l| l.span.file == id))
        .cloned()
        .collect();
    let rendered = render_human(&problems, &program.files, false);
    (problems.into_iter().map(|d| d.code).collect(), rendered)
}

#[test]
fn a_name_declared_composed_is_found_decomposed() {
    // `é` as one character where it's declared, and as `e` and U+0301
    // where it's used, both ways round.
    let (found, rendered) = codes(
        "constant café = 1;\n\
         constant cafe\u{301}Aussi = 2;\n\
         export constant main = (): integer => cafe\u{301} + caféAussi;\n",
    );
    assert_eq!(found, Vec::<String>::new(), "{rendered}");
}

#[test]
fn two_spellings_of_one_name_are_one_name_declared_twice() {
    // One name declared twice (E0203), not two names that look alike:
    // the nearest wrong answers are no error at all (no normalization)
    // and a look-alike error (normalization skipped before comparing).
    let (found, rendered) = codes(
        "constant café = 1;\n\
         constant cafe\u{301} = 2;\n\
         export constant main = (): integer => café;\n",
    );
    assert_eq!(found, ["E0203"], "{rendered}");
    // The message names it composed, whichever spelling it points at.
    assert!(rendered.contains("`café`"), "{rendered}");
    assert!(!rendered.contains("cafe\u{301}`"), "{rendered}");
}

/// The help for a parent given where its child is expected suggests a
/// binding named after the child type, with its first letter lowercase.
/// It cut the type's name at its first byte, which panicked on `Élève`
/// (two bytes) the moment a name could hold one. In a script without
/// case the lowercase name is the type's own, so a plain word stands in.
#[test]
fn a_binding_is_suggested_for_a_type_named_in_any_script() {
    let (found, rendered) = codes(
        "type Personne = { nom: string };\n\
         type Élève extends Personne = { classe: string };\n\
         export constant main = (personne: Personne): Élève => personne;\n",
    );
    assert_eq!(found, ["E0304"], "{rendered}");
    assert!(
        rendered.contains("`if (personne is élève: Élève) { … }`"),
        "{rendered}"
    );
    let (found, rendered) = codes(
        "type 人 = { 名前: string };\n\
         type 学生 extends 人 = { 学年: integer };\n\
         export constant main = (誰: 人): 学生 => 誰;\n",
    );
    assert_eq!(found, ["E0304"], "{rendered}");
    assert!(
        rendered.contains("`if (誰 is value: 学生) { … }`"),
        "{rendered}"
    );
}

/// An unknown name's help guesses a type from a capital and a value
/// from a small letter. A script without case says neither, so it gets
/// both.
#[test]
fn an_unknown_name_without_case_is_offered_both_declarations() {
    let (found, rendered) = codes("export constant main = (): integer => 名前;\n");
    assert_eq!(found, ["E0206"], "{rendered}");
    assert!(
        rendered.contains("(`constant 名前 = …;` or `type 名前 = { … };`)"),
        "{rendered}"
    );
    let (_, rendered) = codes("export constant main = (): integer => élève;\n");
    assert!(rendered.contains("(`constant élève = …;`)"), "{rendered}");
}

#[test]
fn the_kelvin_sign_is_the_letter_k() {
    // U+212A KELVIN SIGN is the one character outside ASCII whose
    // composed form is ASCII: `K`.
    let (found, rendered) = codes(
        "constant \u{212A} = 273;\n\
         export constant main = (): integer => K;\n",
    );
    assert_eq!(found, Vec::<String>::new(), "{rendered}");
    let (found, _) = codes(
        "constant \u{212A} = 273;\n\
         constant K = 0;\n\
         export constant main = (): integer => K;\n",
    );
    assert_eq!(found, ["E0203"]);
}
