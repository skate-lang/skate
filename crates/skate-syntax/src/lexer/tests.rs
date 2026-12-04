use std::fmt::Write;

use super::*;

/// One line per token, then one block per error.
fn dump(text: &str) -> String {
    let lexed = LexedStr::new(text);
    let mut out = String::new();
    for (kind, token) in lexed.tokens() {
        writeln!(out, "{kind:?} {token:?}").unwrap();
    }
    for error in lexed.errors() {
        writeln!(
            out,
            "error {} at {:?}: {}",
            error.code, error.range, error.message
        )
        .unwrap();
        for (range, label) in &error.secondary {
            writeln!(out, "  also at {range:?}: {label}").unwrap();
        }
        for fix in &error.fixes {
            let kind = if fix.mechanical {
                "mechanical"
            } else {
                "review"
            };
            for (range, replacement) in &fix.edits {
                writeln!(
                    out,
                    "  fix ({kind}): {} — {range:?} => {replacement:?}",
                    fix.message
                )
                .unwrap();
            }
        }
    }
    out
}

/// Asserts the tokens reproduce the text and are all non-empty.
fn assert_round_trip(text: &str) {
    let lexed = LexedStr::new(text);
    let joined: String = lexed.tokens().map(|(_, token)| token).collect();
    assert_eq!(joined, text, "tokens must reproduce the input");
    for index in 0..lexed.len() {
        assert!(!lexed.range(index).is_empty(), "empty token at {index}");
    }
}

#[test]
fn declaration() {
    insta::assert_snapshot!(dump(
        "export constant area = (self: Circle): float => self.radius * self.radius;"
    ));
}

#[test]
fn punctuation_takes_the_longest_match() {
    insta::assert_snapshot!(dump(
        "?? ?. ? => = == != <= < >= > += -= *= /= %= && || | ... . ! :"
    ));
}

#[test]
fn null_safe_index_is_two_tokens() {
    insta::assert_snapshot!(dump("data?.['user']"));
}

#[test]
fn keywords_and_reserved_words() {
    insta::assert_snapshot!(dump(
        "constant mutable type import export if else for in while match return fail break continue try is extends as null true false class new typeof where"
    ));
}

#[test]
fn keywords_after_dot_are_still_keyword_tokens() {
    // The parser decides they're member names.
    insta::assert_snapshot!(dump("routes.match(request); element.class"));
}

#[test]
fn names_type_variables_and_hooks() {
    insta::assert_snapshot!(dump("userId _private Circle2 $Item @add panic self"));
}

#[test]
fn lone_sigils() {
    insta::assert_snapshot!(dump("$ x @ 1"));
}

/// The non-trivia tokens of `text`, each with its kind and byte range.
fn words(text: &str) -> Vec<(SyntaxKind, Range<usize>)> {
    let lexed = LexedStr::new(text);
    (0..lexed.len())
        .filter(|&index| lexed.kind(index) != WHITESPACE)
        .map(|index| (lexed.kind(index), lexed.range(index)))
        .collect()
}

/// `(code, range)` for each error.
fn errors(text: &str) -> Vec<(&'static str, Range<usize>)> {
    LexedStr::new(text)
        .errors()
        .iter()
        .map(|error| (error.code, error.range.clone()))
        .collect()
}

#[test]
fn names_take_letters_from_any_script() {
    // Each is one name token covering every byte of the name: the
    // Devanagari vowel sign and virama in `नमस्ते` are marks, which a
    // name may hold after its first character, and so is the
    // Arabic-Indic digit in `x٣`.
    for (name, bytes) in [
        ("café", 5),
        ("cafe\u{301}", 6),
        ("Élève", 7),
        ("名前", 6),
        ("नमस्ते", 18),
        ("x٣", 3),
        ("хорошо", 12),
        ("setИмя", 9),
    ] {
        let text = format!("{name} ");
        assert_eq!(words(&text), vec![(IDENT, 0..bytes)], "{name}");
        assert_eq!(errors(&text), vec![], "{name}");
    }
}

#[test]
fn type_variables_and_placeholders_take_the_same_letters() {
    assert_eq!(words("$Élément"), vec![(TYPE_VAR, 0..10)]);
    assert_eq!(errors("$Élément"), vec![]);
    let template = "`{$名前}`";
    assert_eq!(
        words(template),
        vec![
            (TEMPLATE_START, 0..1),
            (PLACEHOLDER, 1..10),
            (TEMPLATE_END, 10..11)
        ]
    );
    assert_eq!(errors(template), vec![]);
}

#[test]
fn a_keyword_is_recognised_however_its_letters_are_written() {
    // No keyword has a letter outside ASCII, so the one way a keyword
    // could be spelled differently is the Kelvin sign, which is `K`
    // composed: a name, like `K`, and not refused.
    assert_eq!(words("\u{212A}"), vec![(IDENT, 0..3)]);
    assert_eq!(errors("\u{212A}"), vec![]);
    assert_eq!(words("constant"), vec![(CONSTANT_KW, 0..8)]);
}

#[test]
fn a_compatibility_letter_is_refused_with_its_plain_spelling() {
    for (name, fixed) in [
        ("ｕｓｅｒ", "user"),
        ("ﬁle", "file"),
        ("𝐱", "x"),
        ("x²", "x2"),
    ] {
        let lexed = LexedStr::new(name);
        let [error] = lexed.errors() else {
            panic!("{name}: one error, got {:#?}", lexed.errors());
        };
        assert_eq!(error.code, "E0019", "{name}");
        assert_eq!(error.range, 0..name.len(), "{name}");
        let [fix] = error.fixes.as_slice() else {
            panic!("{name}: one fix");
        };
        assert!(fix.mechanical, "{name}");
        // Applying the edits, from the last, gives the plain name.
        let mut applied = name.to_string();
        for (range, replacement) in fix.edits.iter().rev() {
            applied.replace_range(range.clone(), replacement);
        }
        assert_eq!(applied, fixed, "{name}");
        assert_eq!(LexedStr::new(&applied).errors(), &[], "{name}");
        // Still one name token, so the rest of the line parses.
        assert_eq!(words(name), vec![(IDENT, 0..name.len())], "{name}");
    }
    assert_eq!(
        LexedStr::new("ｕｓｅｒ").errors()[0].message,
        "the name `ｕｓｅｒ` is written with full-width letters"
    );
    assert_eq!(
        LexedStr::new("ﬁle").errors()[0].message,
        "the name `ﬁle` is written with a ligature"
    );
}

#[test]
fn an_invisible_letter_is_refused_inside_a_name() {
    // A zero-width joiner and a variation selector are `XID_Continue`,
    // but show as nothing: E0018, fixed by removing them.
    for (text, at) in [("a\u{200D}b", 1..4), ("ab\u{FE0F}c", 2..5)] {
        assert_eq!(words(text), vec![(IDENT, 0..text.len())], "{text:?}");
        assert_eq!(errors(text), vec![("E0018", at)], "{text:?}");
    }
    // A Hangul filler is a letter (category Lo) that shows as nothing,
    // so alone it isn't a name.
    assert_eq!(errors("\u{3164}"), vec![("E0018", 0..3)]);
}

#[test]
fn a_name_cannot_start_with_a_mark_or_another_scripts_digit() {
    assert_eq!(errors("\u{301}tat"), vec![("E0011", 0..2)]);
    assert_eq!(
        LexedStr::new("\u{301}tat").errors()[0].message,
        "a name can't start with an accent or other mark on its own (U+0301)"
    );
    // A number in another script's digits: the whole thing is reported.
    assert_eq!(errors("٣٤"), vec![("E0011", 0..4)]);
    assert_eq!(
        LexedStr::new("٣٤").errors()[0].message,
        "numbers are written with the digits 0 to 9, not `٣٤`"
    );
    assert_eq!(errors("٣x"), vec![("E0011", 0..2)]);
}

#[test]
fn a_symbol_that_is_no_emoji_is_not_a_name() {
    // U+2192 RIGHTWARDS ARROW is a symbol, but no emoji.
    assert_eq!(errors("→"), vec![("E0001", 0..3)]);
}

#[test]
fn valid_numbers() {
    insta::assert_snapshot!(dump(
        "0 42 1_000_000 3.14 1_000.50 0.000_001 0x1f 0xFF_FF 0o755 0b1010_0101"
    ));
}

#[test]
fn member_access_on_integer() {
    insta::assert_snapshot!(dump("1.toString()"));
}

#[test]
fn leading_zeros() {
    insta::assert_snapshot!(dump("0755 0789 007.5 00 0_0"));
}

#[test]
fn missing_digits_around_the_point() {
    insta::assert_snapshot!(dump("1. + .5 x.5 f().5 a[0].5"));
}

/// `0..3` is a range, which Skate doesn't have, and not `.3` missing
/// its `0`: the fix that added one wrote `0.0.3`. `0..count`, with no
/// number for the lexer to see, is the parser's, and says the same,
/// once: not also "expected a field or function name". The nearest
/// wrong answer, `.5` alone, still gets its `0`.
#[test]
fn a_range_is_not_a_number_missing_a_digit() {
    let parsed =
        crate::parse("constant a = 1..3;\nconstant b = (n: integer) => 0..n;\nconstant c = .5;");
    let errors: Vec<(&str, &str, Vec<String>, usize)> = parsed
        .errors()
        .iter()
        .map(|e| (e.code, e.message.as_str(), e.helps.clone(), e.fixes.len()))
        .collect();
    let help = |low: &str, high: &str| {
        vec![format!(
            "count with a `while` loop: `mutable number = {low}; while (number < {high}) {{ …; number += 1; }}`; for an array's positions, loop over `items.enumerate()`, which gives each item with its index"
        )]
    };
    assert_eq!(
        errors,
        [
            (
                "E0010",
                "Skate has no ranges yet, so `1..3` isn't a run of numbers",
                help("1", "3"),
                0
            ),
            (
                "E0010",
                "Skate has no ranges yet, so `..` isn't a run of numbers",
                help("0", "n"),
                0
            ),
            (
                "E0010",
                "a number needs a digit before the decimal point",
                vec![],
                1
            ),
        ]
    );
}

#[test]
fn misplaced_underscores() {
    insta::assert_snapshot!(dump("1__000 1_ 0x_1f 1_.5"));
}

#[test]
fn bad_prefixes_and_digits() {
    insta::assert_snapshot!(dump("0X1F 0b102 0x 0o8"));
}

#[test]
fn letters_after_numbers() {
    insta::assert_snapshot!(dump("1e3 10u8 3.14f32"));
}

#[test]
fn strings() {
    insta::assert_snapshot!(dump(
        r#"'it\'s' "say \"hi\"" 'tab\tnew\nline\r' 'back\\slash' '\u{e9}\u{1F600}'"#
    ));
}

#[test]
fn bad_escapes() {
    insta::assert_snapshot!(dump(
        r"'\q' '\$x' '\{' '\u{}' '\u{D800}' '\u{1234567}' '\u12'"
    ));
}

#[test]
fn unterminated_strings_stop_at_the_line_end() {
    insta::assert_snapshot!(dump("constant a = 'oops;\nconstant b = 2;"));
}

#[test]
fn an_apostrophe_that_ends_a_string_early() {
    insta::assert_snapshot!(dump("'x';\nf('a', 'don't', 'b');"));
}

#[test]
fn comments() {
    insta::assert_snapshot!(dump("a; // trailing\n// own line\nb;"));
}

#[test]
fn foreign_comments() {
    insta::assert_snapshot!(dump("/* block\n   comment */ x # hash\ny"));
}

#[test]
fn block_comments_alone_on_their_lines() {
    insta::assert_snapshot!(dump(
        "  /**\n   * Doc comment.\n   *\n   * More.\n   */\n  /* one line */\n/**/\nx = /* inline */ 1;\n/* never closed"
    ));
}

#[test]
fn triple_quoted_strings() {
    insta::assert_snapshot!(dump(
        "\"\"\"Two\nlines.\"\"\" '''one''' x = '' + \"\";\n\"\"\"never closed\ny"
    ));
}

/// `#!` as the first two bytes is a comment, with no error; anywhere
/// else, even after one space, it's a `#` comment (E0013).
#[test]
fn shebang_only_on_the_first_line() {
    insta::assert_snapshot!(dump("#!/usr/bin/env skate-run\nx;\n#!again"));
    insta::assert_snapshot!(dump(" #!/usr/bin/env skate-run\nx;"));
}

#[test]
fn unusual_whitespace_and_stray_characters() {
    insta::assert_snapshot!(dump("a\u{a0}b & c ^ d \\ e"));
}

#[test]
fn curly_quotes() {
    insta::assert_snapshot!(dump("“hi” ‘it’s’ «x» ”a\"b” ‘c:\\’ “open\n"));
}

#[test]
fn round_trips_hand_written_inputs() {
    for text in [
        "",
        " ",
        "\n\r\n\t",
        "'",
        "\"",
        "'\\",
        "'\\u{",
        "0x",
        "0.",
        ".",
        "..5",
        "1..2",
        "/*",
        "/* unterminated",
        "$",
        "@",
        "`",
        "é",
        "\u{a0}",
        "😀",
        "“",
        "‘it’s",
        "1_",
        "0_0",
        "constant x = 'a\\'b' + \"c\"; // done",
    ] {
        assert_round_trip(text);
    }
}

#[test]
fn round_trips_generated_inputs() {
    // A small deterministic generator, so failures reproduce.
    const PIECES: &[&str] = &[
        "constant", " ", "\n", "x", "_", "1", "0", "0x", "0o", "0b", "9", ".", "_", "e", "'", "\"",
        "\\", "u", "{", "}", "/", "*", "#", "$", "@", "`", "?", "=", ">", "<", "!", "&", "|", "é",
        "\u{a0}", "😀", ";", "(", ")", "“", "”", "’",
    ];
    let mut state: u64 = 0x5eed;
    for _ in 0..2_000 {
        let mut text = String::new();
        for _ in 0..(state % 24) {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            text.push_str(PIECES[(state >> 33) as usize % PIECES.len()]);
        }
        assert_round_trip(&text);
        state = state.wrapping_add(1);
    }
}

#[test]
fn bare_template_with_an_interpolation() {
    insta::assert_snapshot!(dump("`Hello, {user.name}!`"));
}

#[test]
fn labelled_template_with_interpolation_and_placeholder() {
    insta::assert_snapshot!(dump(
        "sql`SELECT * FROM users WHERE id = {id} AND created > {$since}`"
    ));
}

#[test]
fn nested_templates_in_interpolations() {
    insta::assert_snapshot!(dump(
        "html`<ul>{users.map((u) => html`<li>{u.name}</li>`)}</ul>`"
    ));
}

#[test]
fn braces_inside_interpolations_balance() {
    insta::assert_snapshot!(dump("`{ { a: 1 }.a } and {'}'}`"));
}

#[test]
fn closing_brace_outside_an_interpolation_is_text() {
    insta::assert_snapshot!(dump("`a } b`"));
}

#[test]
fn template_escapes_and_lone_backslashes() {
    insta::assert_snapshot!(dump(r"`tick \` brace \{ slash \\ newline \n {x}`"));
}

#[test]
fn dollar_before_an_interpolation_is_text() {
    insta::assert_snapshot!(dump("`Price: ${price}`"));
}

#[test]
fn keywords_never_label_templates() {
    insta::assert_snapshot!(dump("return`hi`;"));
}

#[test]
fn a_label_must_touch_the_backtick() {
    insta::assert_snapshot!(dump("sql `SELECT 1`"));
}

#[test]
fn malformed_placeholders() {
    insta::assert_snapshot!(dump("`{$ name} {$1} {$a.b}`"));
}

#[test]
fn unterminated_template() {
    insta::assert_snapshot!(dump(
        "constant greeting = `Hello, {name}!\nconstant other = 1;\n"
    ));
}

#[test]
fn unterminated_interpolation() {
    insta::assert_snapshot!(dump("constant greeting = `Hello, {name!`;\n"));
}

#[test]
fn unterminated_nested_template_reports_once() {
    insta::assert_snapshot!(dump("html`<ul>{items.map((i) => html`<li>{i}`"));
}

#[test]
fn bracket_matching() {
    let text = "f(a[0], { b: `x{c}` })";
    let lexed = LexedStr::new(text);
    let pairs: Vec<(String, String)> = (0..lexed.len())
        .filter_map(|i| {
            let j = lexed.matching(i)?;
            (i < j).then(|| (lexed.text(i).to_string(), lexed.text(j).to_string()))
        })
        .collect();
    let expected = [("(", ")"), ("[", "]"), ("{", "}"), ("{", "}")];
    assert_eq!(
        pairs,
        expected
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>()
    );
    // The interpolation's braces are interpolation tokens, paired with each
    // other.
    let interpolation = (0..lexed.len())
        .find(|&i| lexed.kind(i) == INTERPOLATION_START)
        .unwrap();
    assert_eq!(
        lexed.kind(lexed.matching(interpolation).unwrap()),
        INTERPOLATION_END
    );
}

#[test]
fn mismatched_brackets_stay_unpaired() {
    let lexed = LexedStr::new("( [ )");
    let open_paren = 0;
    let open_brack = 2;
    let close_paren = 4;
    assert_eq!(lexed.matching(open_paren), Some(close_paren));
    assert_eq!(lexed.matching(open_brack), None);
}

#[test]
fn rendered_error_with_secondary_label() {
    use skate_diagnostics::{Files, render_human};
    let text = "constant greeting = `Hello, {name!`;\n";
    let mut files = Files::new();
    let file = files.add("src/index.sk8", text);
    let diagnostics: Vec<_> = LexedStr::new(text)
        .errors()
        .iter()
        .map(|error| error.to_diagnostic(file))
        .collect();
    insta::assert_snapshot!(render_human(&diagnostics, &files, false));
}

// Hidden characters. Their cases with every stage are in
// `corpus/features/hidden_characters`; these are the variations, built
// here so every character is spelled as an escape a reader can see.

/// Each error's code and range, for hand-written expectations.
fn errors_at(text: &str) -> Vec<(&'static str, Range<usize>)> {
    let lexed = LexedStr::new(text);
    for error in lexed.errors() {
        assert_says_nothing_hidden(error);
    }
    lexed
        .errors()
        .iter()
        .map(|error| (error.code, error.range.clone()))
        .collect()
}

/// A message about a hidden character names it; it never prints it.
fn assert_says_nothing_hidden(error: &SyntaxError) {
    let mut said = vec![&error.message, &error.label];
    said.extend(&error.notes);
    said.extend(&error.helps);
    said.extend(error.fixes.iter().map(|fix| &fix.message));
    for text in said {
        assert!(
            !text.chars().any(|c| hidden(c).is_some()),
            "{}: {text:?} prints a hidden character",
            error.code
        );
    }
}

const DIRECTION_CONTROLS: [char; 9] = [
    '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}',
];

/// Beside a direction control in the code charts, and not one: U+2029
/// is a paragraph separator, U+202F a narrow no-break space, U+2065
/// unassigned and U+206A a deprecated format character. Then the three
/// direction marks, which can't reorder past a string's ends.
const NEAR_DIRECTION_CONTROLS: [char; 7] = [
    '\u{2029}', '\u{202F}', '\u{2065}', '\u{206A}', '\u{200E}', '\u{200F}', '\u{061C}',
];

#[test]
fn direction_controls_are_refused_everywhere() {
    for c in DIRECTION_CONTROLS {
        let at = |prefix: &str| prefix.len()..prefix.len() + c.len_utf8();
        for (text, prefix) in [
            (format!("'a{c}b'"), "'a"),
            (format!("// a{c}b"), "// a"),
            (format!("/// a{c}b"), "/// a"),
            (format!("//! a{c}b"), "//! a"),
            (format!("`a{c}b`"), "`a"),
            (format!("html`<p>{{x}}{c}</p>`"), "html`<p>{x}"),
            (format!("constant x = 1;{c}"), "constant x = 1;"),
            (format!("constant ab{c}cd = 1;"), "constant ab"),
        ] {
            assert_eq!(errors_at(&text), [("E0017", at(prefix))], "{text:?}");
        }
    }
}

#[test]
fn direction_marks_are_text_in_strings_and_comments() {
    for c in NEAR_DIRECTION_CONTROLS {
        for text in [
            format!("'a{c}b'"),
            format!("// a{c}b"),
            format!("/// a{c}b"),
            format!("`a{c}b`"),
        ] {
            assert_eq!(errors_at(&text), [], "{text:?}");
        }
    }
}

#[test]
fn control_characters_are_refused_everywhere() {
    let controls = ('\u{0}'..='\u{1F}')
        .chain(['\u{7F}'])
        .chain('\u{80}'..='\u{9F}')
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'));
    let mut count = 0;
    for c in controls {
        count += 1;
        let at = |prefix: &str| prefix.len()..prefix.len() + c.len_utf8();
        for (text, prefix) in [
            (format!("'a{c}b'"), "'a"),
            (format!("// a{c}b"), "// a"),
            (format!("`a{c}b`"), "`a"),
            (format!("constant x = 1;{c}"), "constant x = 1;"),
        ] {
            assert_eq!(errors_at(&text), [("E0017", at(prefix))], "{text:?}");
        }
    }
    // 29 of C0, DEL, and the 32 of C1.
    assert_eq!(count, 62);
}

#[test]
fn tab_and_line_breaks_are_not_refused() {
    // With the characters either side of the refused ranges: a space
    // after C0, and a no-break space after C1.
    for text in [
        "'a\tb c\u{A0}d'",
        "// a\tb c\u{A0}d\r\n",
        "`a\tb\r\nc\nd\u{A0}`",
        "constant\tx =\r\n1;\n",
    ] {
        assert_eq!(errors_at(text), [], "{text:?}");
    }
}

#[test]
fn invisible_characters_are_refused_in_code() {
    for (text, expected) in [
        // Between tokens.
        ("constant x\u{200B} = 1;", 10..13),
        ("constant x = 1;\u{200D}", 15..18),
        // A direction mark is text in a string, but not in code.
        ("constant x\u{200E} = 1;", 10..13),
        // A byte order mark anywhere but first.
        ("constant x = 1;\u{FEFF}", 15..18),
        // A Hangul filler is a letter that shows as nothing, alone or
        // at the end of a name.
        ("constant \u{3164} = 1;", 9..12),
        ("constant x\u{3164} = 1;", 10..13),
        // A variation selector, after a name it can't decorate.
        ("constant x\u{FE0F} = 1;", 10..13),
        // A tag character, far from the rest.
        ("constant x\u{E0041} = 1;", 10..14),
    ] {
        assert_eq!(errors_at(text), [("E0018", expected)], "{text:?}");
    }
}

#[test]
fn invisible_characters_are_text_in_strings_and_comments() {
    for text in [
        "'a\u{200B}b\u{200D}c\u{FEFF}d\u{3164}'",
        "// a\u{200B}b\u{200D}c\u{FEFF}d",
        "`a\u{200B}b\u{FE0F}`",
    ] {
        assert_eq!(errors_at(text), [], "{text:?}");
    }
}

#[test]
fn an_invisible_character_inside_a_name_keeps_it_one_token() {
    let text = "constant tot\u{200B}al = 1;";
    let lexed = LexedStr::new(text);
    let tokens: Vec<_> = lexed.tokens().collect();
    assert_eq!(tokens[2], (IDENT, "tot\u{200B}al"));
    let [error] = lexed.errors() else {
        panic!("one error: {:#?}", lexed.errors());
    };
    assert_eq!(error.code, "E0018");
    assert_eq!(error.range, 12..15);
    assert_eq!(
        error.message,
        "the name `total` has an invisible character inside it (U+200B ZERO WIDTH SPACE)"
    );
    assert_eq!(error.label, "between `tot` and `al`");
    let [fix] = error.fixes.as_slice() else {
        panic!("one fix");
    };
    assert_eq!(fix.message, "remove it, leaving `total`");
    assert_eq!(fix.edits, [(12..15, String::new())]);
    assert!(fix.mechanical);

    // A keyword with one inside is still the keyword, so nothing after
    // it fails too.
    let text = "cons\u{200C}tant x = 1;";
    assert_eq!(LexedStr::new(text).kind(0), CONSTANT_KW);
    assert_eq!(errors_at(text), [("E0018", 4..7)]);
    // A direction control inside a name is E0017, with the same fix.
    assert_eq!(errors_at("constant ab\u{202E}cd = 1;"), [("E0017", 11..14)]);
}

#[test]
fn a_leading_byte_order_mark_is_skipped() {
    let text = "\u{FEFF}constant x = 1;";
    let lexed = LexedStr::new(text);
    assert_eq!(lexed.errors(), []);
    assert_eq!(lexed.kind(0), WHITESPACE);
    assert_eq!(lexed.text(0), "\u{FEFF}");
    assert_eq!(lexed.kind(1), CONSTANT_KW);
    // A second one is refused.
    assert_eq!(
        errors_at("\u{FEFF}\u{FEFF}constant x = 1;"),
        [("E0018", 3..6)]
    );
}

#[test]
fn hidden_character_messages_name_the_character() {
    let error = |text: &str| LexedStr::new(text).errors()[0].clone();

    let string = error("constant role = 'user\u{202E}';");
    assert_eq!(
        string.message,
        "this string contains a hidden character that reorders the line on screen (U+202E RIGHT-TO-LEFT OVERRIDE)"
    );
    assert_eq!(
        string.label,
        "U+202E: invisible, and changes the order of the text after it"
    );
    let fixes: Vec<_> = string
        .fixes
        .iter()
        .map(|fix| {
            (
                fix.message.as_str(),
                fix.edits[0].1.as_str(),
                fix.mechanical,
            )
        })
        .collect();
    assert_eq!(
        fixes,
        [
            ("remove it", "", false),
            (
                "or, if the text needs it, write it as an escape: `'user\\u{202E}'`",
                "\\u{202E}",
                false
            ),
        ]
    );

    let template = error("constant row = `<td>\u{2067}{name}</td>`;");
    assert_eq!(
        template.message,
        "this template contains a hidden character that reorders the line on screen (U+2067 RIGHT-TO-LEFT ISOLATE)"
    );
    assert_eq!(
        template.fixes[1].message,
        "or, if the text needs it, write it in an interpolation as a string: `{'\\u{2067}'}`"
    );
    assert_eq!(template.fixes[1].edits[0].1, "{'\\u{2067}'}");

    let comment = error("// ok \u{1B}[2K");
    assert_eq!(
        comment.message,
        "this comment contains a control character (U+001B ESCAPE)"
    );
    assert_eq!(
        comment.label,
        "U+001B: a terminal acts on it instead of showing it"
    );
    assert_eq!(comment.fixes[0].message, "remove it");
    assert!(comment.fixes[0].mechanical);

    let doc = error("/// Admins only\u{2066}");
    assert!(
        doc.message.starts_with("this doc comment contains"),
        "{}",
        doc.message
    );

    let code = error("constant x = 1;\u{85}");
    assert_eq!(
        code.message,
        "there's a control character here (U+0085 NEXT LINE)"
    );
    // A next line is whitespace, so it becomes a space.
    assert_eq!(code.fixes[0].edits[0].1, " ");

    let between = error("constant x\u{200B} = 1;");
    assert_eq!(
        between.message,
        "there's an invisible character here (U+200B ZERO WIDTH SPACE)"
    );
    // An unassigned code point has no name to give.
    let unassigned = error("constant x\u{2065} = 1;");
    assert_eq!(
        unassigned.message,
        "there's an invisible character here (U+2065)"
    );
}

#[test]
fn printable_escapes_what_cant_be_seen() {
    // After a backslash in a string: a zero-width space, a byte order
    // mark and a soft hyphen, none of them control characters, and one
    // that is.
    for (c, shown) in [
        ('\u{200B}', "\\u{200B}"),
        ('\u{FEFF}', "\\u{FEFF}"),
        ('\u{AD}', "\\u{AD}"),
        ('\u{1B}', "\\u{1B}"),
    ] {
        assert_eq!(printable(c), shown);
        let text = format!("'\\{c}'");
        let lexed = LexedStr::new(&text);
        let unknown = lexed
            .errors()
            .iter()
            .find(|error| error.code == "E0003")
            .expect("an unknown escape");
        assert_eq!(
            unknown.message,
            format!("unknown escape sequence `\\{shown}`")
        );
    }
    // Visible characters stay themselves, and a tab keeps its escape.
    assert_eq!(printable('é'), "é");
    assert_eq!(printable('\t'), "\\t");
    // A name outside ASCII with an invisible character inside is quoted
    // without it.
    let lexed = LexedStr::new("constant caf\u{200B}é = 1;");
    let codes: Vec<_> = lexed.errors().iter().map(|error| error.code).collect();
    assert_eq!(codes, ["E0018"]);
    for error in lexed.errors() {
        assert_says_nothing_hidden(error);
    }
}

// Emoji names. Their cases with every stage are in
// `corpus/features/emoji_names`; these are the variations, with each
// invisible joiner and selector spelled as an escape.

/// The one name token in `constant <name> = 1;`, and the errors.
/// A name's token, and each error's code and range within the name.
type NameAndErrors = ((SyntaxKind, String), Vec<(&'static str, Range<usize>)>);

fn emoji_name(name: &str) -> NameAndErrors {
    let text = format!("constant {name} = 1;");
    let lexed = LexedStr::new(&text);
    let tokens: Vec<(SyntaxKind, String)> = lexed
        .tokens()
        .filter(|(kind, _)| *kind != WHITESPACE)
        .map(|(kind, token)| (kind, token.to_string()))
        .collect();
    assert_eq!(tokens.len(), 5, "{name:?} isn't one token: {tokens:?}");
    let errors = lexed
        .errors()
        .iter()
        .map(|error| (error.code, error.range.start - 9..error.range.end - 9))
        .collect();
    (tokens[1].clone(), errors)
}

#[test]
fn an_emoji_name_is_one_token() {
    for name in [
        "🚀",
        // Man, ZWJ, woman, ZWJ, girl: one listed emoji.
        "👨\u{200D}👩\u{200D}👧",
        // Thumbs up with a medium skin tone.
        "👍🏽",
        // Two flags, which split into France and Germany.
        "🇫🇷🇩🇪",
        // A heart with U+FE0F, and without it.
        "❤\u{FE0F}",
        "❤",
        // `ℹ` with U+FE0F is an emoji; without it, it's a letter.
        "ℹ\u{FE0F}",
        // England's flag: a black flag, five tag letters and a cancel tag.
        "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
    ] {
        assert_eq!(emoji_name(name), ((IDENT, name.to_string()), vec![]));
    }
    // Unicode's recommended emoji, every one, lex as one name: the
    // table's entries are the names `emoji_at` reads, and here they're
    // read by the lexer from source.
    for &full in crate::names::EMOJI_FOR_TESTS {
        assert_eq!(emoji_name(full), ((IDENT, full.to_string()), vec![]));
    }
}

#[test]
fn letters_and_emoji_in_one_name_are_refused() {
    for (name, range) in [
        ("deploy🚀", 0..10),
        ("🚀deploy", 0..10),
        ("price➖discount", 0..16),
        ("v2🚀", 0..6),
        ("🚀_1", 0..6),
    ] {
        assert_eq!(
            emoji_name(name),
            ((IDENT, name.to_string()), vec![("E0026", range)]),
            "{name}"
        );
    }
    let lexed = LexedStr::new("constant deploy🚀 = 1;");
    let [error] = lexed.errors() else {
        panic!("one error");
    };
    assert_eq!(
        error.message,
        "`deploy🚀` joins letters and an emoji in one name"
    );
    assert_eq!(error.label, "letters, then an emoji");
    assert_eq!(error.helps, ["choose one: `deploy` or `🚀`"]);
    let lexed = LexedStr::new("constant price➖discount = 1;");
    assert_eq!(lexed.errors()[0].label, "letters either side of an emoji");
    assert_eq!(
        lexed.errors()[0].helps,
        ["choose one: `price_discount` or `➖`"]
    );
}

#[test]
fn a_piece_of_an_emoji_is_refused() {
    // A skin tone alone, after an emoji that takes none, and a flag
    // letter alone or left over after a flag.
    assert_eq!(
        emoji_name("🏽"),
        ((IDENT, "🏽".to_string()), vec![("E0027", 0..4)])
    );
    assert_eq!(
        emoji_name("🚀🏽"),
        ((IDENT, "🚀🏽".to_string()), vec![("E0027", 4..8)])
    );
    assert_eq!(
        emoji_name("🇫"),
        ((IDENT, "🇫".to_string()), vec![("E0027", 0..4)])
    );
    assert_eq!(
        emoji_name("🇫🇷🇩"),
        ((IDENT, "🇫🇷🇩".to_string()), vec![("E0027", 8..12)])
    );
    // A cat and a rocket joined: not a listed emoji.
    let joined = "🐱\u{200D}🚀";
    assert_eq!(
        emoji_name(joined),
        ((IDENT, joined.to_string()), vec![("E0027", 0..11)])
    );
    let lexed = LexedStr::new("constant 🐱\u{200D}🚀 = 1;");
    let [error] = lexed.errors() else {
        panic!("one error");
    };
    let [fix] = error.fixes.as_slice() else {
        panic!("one fix");
    };
    assert_eq!(
        error.message,
        "`🐱` and `🚀` joined by U+200D ZERO WIDTH JOINER aren't one of Unicode's recommended emoji"
    );
    assert_eq!(fix.message, "remove the joiner, leaving `🐱🚀`");
    assert_eq!(fix.edits, [(13..16, String::new())]);

    let lexed = LexedStr::new("constant 🚀🏽 = 1;");
    assert_eq!(
        lexed.errors()[0].message,
        "`🚀` doesn't take a skin tone, so `🏽` after it is on its own"
    );
    assert_eq!(
        lexed.errors()[0].fixes[0].message,
        "remove it, leaving `🚀`"
    );
}

#[test]
fn a_keycap_is_refused_as_a_name() {
    for (keycap, label, help) in [
        (
            "1\u{FE0F}\u{20E3}",
            "a digit, then U+FE0F and U+20E3",
            "use a word, such as `one`, or another emoji",
        ),
        (
            "1\u{20E3}",
            "a digit, then U+20E3",
            "use a word, such as `one`, or another emoji",
        ),
        (
            "#\u{FE0F}\u{20E3}",
            "`#`, then U+FE0F and U+20E3",
            "use a word, such as `hash`, or another emoji",
        ),
        (
            "*\u{FE0F}\u{20E3}",
            "`*`, then U+FE0F and U+20E3",
            "use a word, such as `star`, or another emoji",
        ),
    ] {
        let text = format!("constant {keycap} = 1;");
        let lexed = LexedStr::new(&text);
        assert_eq!(lexed.kind(2), IDENT, "{keycap:?}");
        assert_eq!(lexed.text(2), keycap);
        let [error] = lexed.errors() else {
            panic!("{keycap:?}: one error: {:#?}", lexed.errors());
        };
        assert_eq!(error.code, "E0027");
        assert_eq!(error.range, 9..9 + keycap.len());
        assert_eq!(error.label, label);
        assert_eq!(error.helps, [help]);
    }
    // A digit, `#` and `*` without U+20E3 are what they always were.
    assert_eq!(LexedStr::new("1").kind(0), INT_NUMBER);
    assert_eq!(LexedStr::new("# a").kind(0), COMMENT);
}

#[test]
fn an_emoji_type_variable() {
    let lexed = LexedStr::new("$🧺");
    assert_eq!(lexed.tokens().collect::<Vec<_>>(), [(TYPE_VAR, "$🧺")]);
    assert_eq!(lexed.errors(), []);
}
