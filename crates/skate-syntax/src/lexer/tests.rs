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

#[test]
fn non_ascii_names() {
    insta::assert_snapshot!(dump("constant café = 1;"));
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
fn bare_template_with_a_hole() {
    insta::assert_snapshot!(dump("`Hello, {user.name}!`"));
}

#[test]
fn labelled_template_with_hole_and_placeholder() {
    insta::assert_snapshot!(dump(
        "sql`SELECT * FROM users WHERE id = {id} AND created > {$since}`"
    ));
}

#[test]
fn nested_templates_in_holes() {
    insta::assert_snapshot!(dump(
        "html`<ul>{users.map((u) => html`<li>{u.name}</li>`)}</ul>`"
    ));
}

#[test]
fn braces_inside_holes_balance() {
    insta::assert_snapshot!(dump("`{ { a: 1 }.a } and {'}'}`"));
}

#[test]
fn closing_brace_outside_a_hole_is_text() {
    insta::assert_snapshot!(dump("`a } b`"));
}

#[test]
fn template_escapes_and_lone_backslashes() {
    insta::assert_snapshot!(dump(r"`tick \` brace \{ slash \\ newline \n {x}`"));
}

#[test]
fn dollar_before_a_hole_is_text() {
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
fn unterminated_hole() {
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
    // The hole's braces are hole tokens, paired with each other.
    let hole = (0..lexed.len())
        .find(|&i| lexed.kind(i) == HOLE_START)
        .unwrap();
    assert_eq!(lexed.kind(lexed.matching(hole).unwrap()), HOLE_END);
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
