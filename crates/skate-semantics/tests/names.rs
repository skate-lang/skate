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

/// The lint codes reported for a one-file program, in order.
fn lints(text: &str) -> (Vec<String>, String) {
    let mut program = Program::new();
    let id = program.add_file("index", "src/index.sk8", text.to_string());
    let analysis = analyze(&program);
    let found: Vec<_> = analysis
        .lints
        .iter()
        .filter(|d| d.labels.iter().any(|l| l.span.file == id))
        .cloned()
        .collect();
    let rendered = render_human(&found, &program.files, false);
    (found.into_iter().map(|d| d.code).collect(), rendered)
}

/// Each row of the look-alike witnesses tells the right answer from the
/// nearest wrong one. The feature cases are in
/// `corpus/features/lookalike_names`.
#[test]
fn two_declared_names_that_look_the_same_are_an_error() {
    // Cyrillic `а` in the second: E0228, naming the letter and the
    // other declaration.
    let (found, rendered) = codes(
        "constant paypal = 1;\n\
         constant p\u{430}ypal = 2;\n\
         export constant main = (): integer => paypal + p\u{430}ypal;\n",
    );
    assert_eq!(found, ["E0228"], "{rendered}");
    assert!(
        rendered.contains("`pаypal` and `paypal` look the same but are different names"),
        "{rendered}"
    );
    assert!(
        rendered.contains("`а` here is Cyrillic (U+0430)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("`paypal`, in Latin letters"),
        "{rendered}"
    );
    // Wholly Cyrillic, so no one name mixes scripts: a mixed-script
    // test alone would miss it.
    let (found, rendered) = codes(
        "constant scope = 1;\n\
         constant \u{455}\u{441}\u{43E}\u{440}\u{435} = 2;\n\
         export constant main = (): integer => scope;\n",
    );
    assert_eq!(found, ["E0228"], "{rendered}");
    // `ß` and capital `ẞ` look alike; `ss` doesn't look like `ß`, so
    // case folding isn't the mechanism.
    let (found, _) =
        codes("constant ß = 1;\nconstant ẞ = 2;\nexport constant main = (): integer => ß + ẞ;\n");
    assert_eq!(found, ["E0228"]);
    let (found, _) =
        codes("constant ß = 1;\nconstant ss = 2;\nexport constant main = (): integer => ß + ss;\n");
    assert_eq!(found, Vec::<String>::new());
    // Both ASCII: `l1` and `ll` share a skeleton, and are exempt.
    let (found, _) = codes(
        "constant l1 = 1;\nconstant ll = 2;\nexport constant main = (): integer => l1 + ll;\n",
    );
    assert_eq!(found, Vec::<String>::new());
    // Any two declarations count, not only top-level ones: a field and
    // a parameter.
    let (found, _) = codes(
        "type Account = { admin: boolean };\n\
         export constant main = (\u{430}dmin: Account): boolean => \u{430}dmin.admin;\n",
    );
    assert_eq!(found, ["E0228"]);
}

#[test]
fn a_look_alike_of_a_standard_library_name_is_an_error() {
    // `Rеsponse` with a Cyrillic `е` beside `@skate.http`'s `Response`.
    let (found, rendered) = codes(
        "type R\u{435}sponse = { status: integer };\n\
         export constant main = (): integer => R\u{435}sponse({ status: 200 }).status;\n",
    );
    assert_eq!(found, ["E0228"], "{rendered}");
    assert!(
        rendered.contains("`Response`, in Latin letters"),
        "{rendered}"
    );
}

#[test]
fn one_name_mixing_latin_with_look_alike_letters_is_a_warning() {
    // Alone, with no Latin twin: a warning, not an error.
    let source =
        "constant \u{430}dmin = true;\nexport constant main = (): boolean => \u{430}dmin;\n";
    let (found, rendered) = codes(source);
    assert_eq!(found, Vec::<String>::new(), "{rendered}");
    let (found, rendered) = lints(source);
    assert_eq!(found, ["L0019"], "{rendered}");
    assert!(
        rendered.contains("`аdmin` mixes a Cyrillic letter into a Latin name"),
        "{rendered}"
    );
    assert!(
        rendered.contains("type it with Latin letters, here and where it's used: `admin`"),
        "{rendered}"
    );
    // Wholly Russian: its skeleton is all Latin, and it's just Russian.
    // Mixed, but `И`, `м` and `я` look like no Latin letter.
    for honest in ["хорошо", "setИмя"] {
        let source =
            format!("constant {honest} = 1;\nexport constant main = (): integer => {honest};\n");
        assert_eq!(lints(&source).0, Vec::<String>::new(), "{honest}");
        assert_eq!(codes(&source).0, Vec::<String>::new(), "{honest}");
    }
}

/// An unknown name or a field the type lacks, whose spelling matches a
/// declared one by look or by composition, says so: the alternative is
/// an hour spent staring at two names that look identical.
#[test]
fn an_unknown_name_that_looks_like_a_declared_one_says_so() {
    let (found, rendered) = codes(
        "constant \u{430}dmin = true;\n\
         export constant main = (): boolean => admin;\n",
    );
    assert_eq!(found, ["E0206"], "{rendered}");
    assert!(
        rendered.contains("this is `аdmin`: `а` here is Cyrillic (U+0430)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("The two look the same but are different names."),
        "{rendered}"
    );
    // Merely similar isn't a look-alike: the usual "did you mean".
    let (_, rendered) = codes(
        "constant admins = true;\n\
         export constant main = (): boolean => admin;\n",
    );
    assert!(!rendered.contains("look the same"), "{rendered}");
}

#[test]
fn a_quoted_key_that_composes_differently_from_a_field_says_so() {
    let (found, rendered) = codes(
        "type Menu = { café: float };\n\
         export constant main = (): Menu => { 'cafe\u{301}': 3.5 };\n",
    );
    assert_eq!(found, ["E0306"], "{rendered}");
    assert!(
        rendered.contains("this key spells `é` as `e` plus a separate mark (U+0065 U+0301)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("drop the quotes, so the key is a name: `café`"),
        "{rendered}"
    );
    // And a key whose letters only look like the field's.
    let (found, rendered) = codes(
        "type Account = { admin: boolean };\n\
         export constant main = (): Account => { '\u{430}dmin': true };\n",
    );
    assert_eq!(found, ["E0306"], "{rendered}");
    assert!(
        rendered.contains(
            "`Account` has a field `admin`, which looks the same: `а` here is Cyrillic (U+0430)."
        ),
        "{rendered}"
    );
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

// Emoji names. The feature case is `corpus/features/emoji_names`; these
// need an emoji written without its U+FE0F, which the formatter adds,
// or a program for each of two names that can't share one.

#[test]
fn a_heart_with_and_without_its_selector_is_one_name_declared_twice() {
    // `❤` alone is text; with U+FE0F it's the emoji. As names they're
    // one, so declaring both is E0203, not two names (no normalization)
    // nor a look-alike pair (normalized after comparing).
    let (found, rendered) = codes(
        "constant \u{2764} = 1;\n\
         constant \u{2764}\u{FE0F} = 2;\n\
         export constant main = (): integer => \u{2764};\n",
    );
    assert_eq!(found, ["E0203"], "{rendered}");
    // Declared without it and used with it, and the other way round.
    let (found, rendered) = codes(
        "constant \u{2764} = 1;\n\
         constant \u{263A}\u{FE0F} = 2;\n\
         export constant main = (): integer => \u{2764}\u{FE0F} + \u{263A};\n",
    );
    assert_eq!(found, Vec::<String>::new(), "{rendered}");
}

#[test]
fn each_thumb_is_fine_alone_and_refused_beside_the_other() {
    for thumb in ["👍", "👍🏽"] {
        let (found, rendered) = codes(&format!(
            "constant {thumb} = 1;\nexport constant main = (): integer => {thumb};\n"
        ));
        assert_eq!(found, Vec::<String>::new(), "{thumb}: {rendered}");
    }
    let (found, rendered) = codes(
        "constant 👍 = 1;\n\
         constant 👍🏽 = 2;\n\
         export constant main = (): integer => 👍 + 👍🏽;\n",
    );
    assert_eq!(found, ["E0228"], "{rendered}");
    assert!(
        rendered.contains("`👍🏽` and `👍` differ only in skin tone"),
        "{rendered}"
    );
    // Two skin tones are a pair too, and so is a field beside a binding.
    let (found, rendered) = codes(
        "type Votes = { 👍🏻: integer };\n\
         constant 👍🏿 = 2;\n\
         export constant main = (): integer => 👍🏿;\n",
    );
    assert_eq!(found, ["E0228"], "{rendered}");
}

#[test]
fn an_unknown_emoji_that_differs_in_skin_tone_says_so() {
    let (found, rendered) = codes(
        "constant 👍 = 1;\n\
         export constant main = (): integer => 👍🏽;\n",
    );
    assert_eq!(found, ["E0206"], "{rendered}");
    assert!(rendered.contains("this is `👍`"), "{rendered}");
}
