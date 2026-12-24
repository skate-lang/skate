//! A name is its composed form (NFC), however it was typed: `café` with
//! the single character `é` and with `e` plus a combining accent is one
//! name. The syntax tree keeps the text as written, so every reader of a
//! name in the checker has to compose it, and one that doesn't makes the
//! decomposed spelling a different name in one corner of the language.
//!
//! An audit can't promise there's no such reader, so this runs the
//! whole feature corpus twice: as written (composed, as the formatter
//! leaves it) and with every name decomposed (NFD). Both have to lower
//! to the same IR, compile to the same bytecode and run to the same
//! result; a case the language turns down has to be turned down with
//! the same codes. A case whose names are all ASCII decomposes to
//! itself, so only the ones with a name outside ASCII are run twice:
//! the test is only as good as those, which is why `unicode_names`
//! puts such a name in every position a name can take.
//!
//! An emoji name is compared in its full form the same way: `❤` written
//! without U+FE0F is the name `❤️`. So the copy also writes each emoji
//! in a name without its U+FE0F, and `emoji_names` holds such emoji.

use std::path::{Path, PathBuf};

use skate_conformance::{Case, Expect, list_cases};
use skate_syntax::{LexedStr, SyntaxKind};
use unicode_normalization::UnicodeNormalization;

/// `text` with each name token decomposed, and each emoji in it written
/// without its U+FE0F (`❤` for `❤️`), its short form. Strings, templates
/// and comments keep their text: only names are normalized.
fn decompose_names(text: &str) -> String {
    let lexed = LexedStr::new(text);
    lexed
        .tokens()
        .map(|(kind, token)| match kind {
            SyntaxKind::IDENT
            | SyntaxKind::TYPE_VAR
            | SyntaxKind::PLACEHOLDER
            | SyntaxKind::HOOK_NAME => token.nfd().filter(|&c| c != '\u{FE0F}').collect(),
            _ => token.to_string(),
        })
        .collect()
}

/// A copy of the case's project with its names decomposed, or `None`
/// when that changes nothing. Each test copies into a folder named for
/// it, `test`: nextest runs the tests at once, and two copying one case
/// into one folder would delete each other's files.
fn copy_decomposed(case: &Case, test: &str) -> Option<PathBuf> {
    let from = &case.directory;
    let to = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("decomposed")
        .join(test)
        .join(&case.name);
    let _ = std::fs::remove_dir_all(&to);
    let changed = copy(from, &to);
    if !changed {
        let _ = std::fs::remove_dir_all(&to);
    }
    changed.then_some(to)
}

/// Copies `from` to `to`, decomposing the names in each `.sk8` file.
/// Returns whether any file changed.
fn copy(from: &Path, to: &Path) -> bool {
    std::fs::create_dir_all(to).expect("a directory for the copy");
    let mut changed = false;
    for entry in std::fs::read_dir(from)
        .expect("the case's directory")
        .flatten()
    {
        let path = entry.path();
        // A file or folder name is a name in an import path, so it's
        // decomposed too, as old macOS or git can store one.
        let name = entry.file_name().to_string_lossy().to_string();
        let decomposed: String = name.nfd().collect();
        changed |= decomposed != name;
        let target = to.join(decomposed);
        // A symbolic link is copied as one, leading where it led: a case
        // can hold one whose target is gone, or one into a folder.
        if entry.file_type().is_ok_and(|t| t.is_symlink()) {
            let leads = std::fs::read_link(&path).expect("the link's target");
            std::os::unix::fs::symlink(leads, &target).expect("a copy of the link");
        } else if path.is_dir() {
            // A rejection beside the feature is a case of its own.
            if entry.file_name() != "rejects" {
                changed |= copy(&path, &target);
            }
        } else if path.extension().is_some_and(|e| e == "sk8") {
            let text = std::fs::read_to_string(&path).expect("a source file");
            let decomposed = decompose_names(&text);
            changed |= decomposed != text;
            std::fs::write(&target, decomposed).expect("the decomposed copy");
        } else if path.extension().is_none_or(|e| e != "snap") {
            std::fs::copy(&path, &target).expect("a copy of the case's file");
        }
    }
    changed
}

/// The disassembly without the `; line:column` after each instruction.
/// A column counts characters, so a name with a separate accent moves
/// everything after it on the line; nothing else may differ.
fn strip_columns(disassembled: &str) -> String {
    disassembled
        .lines()
        .map(|line| match line.rsplit_once("; ") {
            Some((code, place))
                if place
                    .split_once(':')
                    .is_some_and(|(l, c)| [l, c].iter().all(|n| n.parse::<u32>().is_ok())) =>
            {
                code.trim_end()
            }
            _ => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn make_decomposed_case(case: &Case, directory: PathBuf) -> Case {
    Case {
        name: format!("{} (names decomposed)", case.name),
        source: directory.join("src/index.sk8"),
        directory,
        feature: case.feature.clone(),
        describes: case.describes.clone(),
        expect: case.expect.clone(),
    }
}

#[test]
fn decomposed_names_mean_what_composed_ones_do() {
    let mut compared = Vec::new();
    for case in list_cases() {
        let Some(folder) = copy_decomposed(&case, "decomposed_names_mean_what_composed_ones_do")
        else {
            continue;
        };
        let other = make_decomposed_case(&case, folder);
        let (program, analysis) = skate_conformance::analyse_case(&case);
        let (other_program, other_analysis) = skate_conformance::analyse_case(&other);
        match &case.expect {
            Expect::Value(_) | Expect::Refused(_) => {
                let errors = skate_conformance::render_errors(&other_program, &other_analysis);
                assert!(
                    errors.is_empty(),
                    "{}: checks cleanly composed, and not decomposed:\n{errors}",
                    case.name
                );
                assert_eq!(
                    skate_conformance::render_ir(&other_program, &other_analysis),
                    skate_conformance::render_ir(&program, &analysis),
                    "{}: the IR differs when the names are decomposed",
                    case.name
                );
                assert_eq!(
                    strip_columns(&skate_conformance::render_bytecode(
                        &other,
                        &other_program,
                        &other_analysis
                    )),
                    strip_columns(&skate_conformance::render_bytecode(
                        &case, &program, &analysis
                    )),
                    "{}: the bytecode differs when the names are decomposed",
                    case.name
                );
                assert_eq!(
                    skate_conformance::run(&other),
                    skate_conformance::run(&case),
                    "{}: runs differently when the names are decomposed",
                    case.name
                );
                let lints = |program, analysis| -> Vec<(String, String)> {
                    skate_lint::lint(program, analysis)
                        .into_iter()
                        .map(|d| (d.code, d.message))
                        .collect()
                };
                assert_eq!(
                    lints(&other_program, &other_analysis),
                    lints(&program, &analysis),
                    "{}: the lints differ when the names are decomposed",
                    case.name
                );
            }
            Expect::Error(_) => assert_eq!(
                skate_conformance::list_codes(&other_program, &other_analysis),
                skate_conformance::list_codes(&program, &analysis),
                "{}: reports different codes when the names are decomposed",
                case.name
            ),
        }
        compared.push(case.name);
    }
    // The case written for this, at least: without one the test would
    // pass by comparing nothing.
    assert!(
        compared.iter().any(|name| name == "unicode_names"),
        "no case has a name outside ASCII to decompose; compared {compared:?}"
    );
    // And one with an emoji written with U+FE0F, which the copy leaves out.
    assert!(
        compared.iter().any(|name| name == "emoji_names"),
        "no case has an emoji with U+FE0F to write short; compared {compared:?}"
    );
}

/// The formatter writes names composed, so formatting a case with its
/// names decomposed gives back the case as it is: each case is already
/// in the formatter's form.
#[test]
fn the_formatter_composes_every_name() {
    let mut formatted = 0;
    for case in list_cases() {
        let mut stack = vec![case.directory.join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "sk8") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("a source file");
                let decomposed = decompose_names(&text);
                if decomposed == text {
                    continue;
                }
                let Ok(result) = skate_format::format(&decomposed) else {
                    // A case the parser turns down isn't formatted.
                    continue;
                };
                assert_eq!(
                    result,
                    text,
                    "{}: formatting the decomposed file doesn't give back the composed one",
                    path.display()
                );
                formatted += 1;
            }
        }
    }
    assert!(formatted > 0, "no file had a name to decompose");
}

/// The name in the bytecode is the composed one, byte for byte, whichever
/// way the source spelled it.
#[test]
fn the_bytecode_holds_the_composed_name() {
    let case = list_cases()
        .into_iter()
        .find(|case| case.name == "unicode_names")
        .expect("the unicode_names case");
    let folder = copy_decomposed(&case, "the_bytecode_holds_the_composed_name")
        .expect("the case has names to decompose");
    let source = std::fs::read_to_string(folder.join("src/index.sk8")).unwrap();
    // `e` then U+0301 COMBINING ACUTE ACCENT, as the copy spells it.
    assert!(source.contains("cafe\u{301}"), "the copy is decomposed");
    let other = make_decomposed_case(&case, folder);
    let (program, analysis) = skate_conformance::analyse_case(&other);
    let disassembled = skate_conformance::render_bytecode(&other, &program, &analysis);
    let composed = std::str::from_utf8(&[0x63, 0x61, 0x66, 0xc3, 0xa9]).unwrap();
    assert!(
        disassembled.contains(composed),
        "the bytecode should name `café` as 63 61 66 c3 a9:\n{disassembled}"
    );
    assert!(!disassembled.contains("cafe\u{301}"));
}

/// An emoji written without its U+FE0F is the emoji with it, so the
/// bytecode holds the full form, byte for byte.
#[test]
fn the_bytecode_holds_the_full_emoji() {
    let case = list_cases()
        .into_iter()
        .find(|case| case.name == "emoji_names")
        .expect("the emoji_names case");
    let folder = copy_decomposed(&case, "the_bytecode_holds_the_full_emoji")
        .expect("the case has an emoji to write short");
    let source = std::fs::read_to_string(folder.join("src/index.sk8")).unwrap();
    // The heart, U+2764, with no U+FE0F after it, as the copy spells it.
    assert!(source.contains("constant \u{2764} = "), "the copy is short");
    let other = make_decomposed_case(&case, folder);
    let (program, analysis) = skate_conformance::analyse_case(&other);
    let disassembled = skate_conformance::render_bytecode(&other, &program, &analysis);
    // U+2764 is e2 9d a4, and U+FE0F ef b8 8f.
    let full = std::str::from_utf8(&[0xe2, 0x9d, 0xa4, 0xef, 0xb8, 0x8f]).unwrap();
    assert!(
        disassembled.contains(full),
        "the bytecode should name the heart as e2 9d a4 ef b8 8f:\n{disassembled}"
    );
    assert!(
        disassembled.match_indices('\u{2764}').all(|(at, _)| {
            // A string constant prints it escaped.
            let after = &disassembled[at + 3..];
            after.starts_with('\u{FE0F}') || after.starts_with("\\u{fe0f}")
        }),
        "every heart in the bytecode has its U+FE0F"
    );
}
