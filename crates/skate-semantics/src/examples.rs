//! The ` ```sk8 ` examples in doc comments, checked.
//!
//! An example that doesn't compile teaches the wrong thing, so `skate
//! check` checks each one as the top level of a test file of its own
//! (where a top-level call is allowed), with what the documented file
//! exports in scope: an example uses them as its reader would, without
//! an import line repeating the file it's in. Its errors are reported
//! where they are in the doc comment.
//!
//! Running examples as tests is later.

use std::collections::HashSet;

use skate_diagnostics::{Diagnostic, FileId, Level, Span};
use skate_syntax::SyntaxKind::*;

use crate::docs::{DocText, Example};
use crate::{Analysis, DefKind, FileInfo, Program};

/// One example placed in the program as a file of its own.
struct Placed<'a> {
    /// The file it was added as.
    id: FileId,
    /// The documented file.
    file: FileId,
    doc: &'a DocText,
    example: &'a Example,
    /// The length of the import line put before its code.
    prefix: usize,
}

/// The errors in the ` ```sk8 ` examples of `files`' doc comments, placed
/// in those doc comments. `analysis` is `program`'s, which should have no
/// errors of its own: an example is checked against it.
pub fn check(program: &Program, analysis: &Analysis, files: &[FileId]) -> Vec<Diagnostic> {
    let mut extended = program.clone();
    let mut placed = Vec::new();
    for docs in analysis
        .docs
        .files
        .iter()
        .filter(|f| files.contains(&f.file))
    {
        let texts = docs
            .doc
            .iter()
            .chain(docs.items.iter().filter_map(|i| i.doc.as_ref()));
        for doc in texts {
            for example in doc.examples.iter().filter(|e| e.language == "sk8") {
                let prefix = import_line(program, analysis, docs.file, &docs.module, &example.code);
                let number = placed.len() + 1;
                let display = format!(
                    "{} (example {number}).test.sk8",
                    program.files.get(docs.file).name
                );
                let id = extended
                    .files
                    .add(display, format!("{prefix}{}", example.code));
                extended.infos.push(FileInfo {
                    id,
                    module: format!("{}#example{number}", docs.module),
                    is_std: false,
                    is_test: true,
                    package: None,
                });
                placed.push(Placed {
                    id,
                    file: docs.file,
                    doc,
                    example,
                    prefix: prefix.len(),
                });
            }
        }
    }
    if placed.is_empty() {
        return Vec::new();
    }
    let checked = crate::analyze(&extended);
    let mut found = Vec::new();
    for example in &placed {
        let text = &extended.files.get(example.id).text;
        let syntax = skate_syntax::parse(text).to_diagnostics(example.id);
        let own = checked.diagnostics.iter().filter(|d| {
            d.level == Level::Error && d.primary_span().is_some_and(|s| s.file == example.id)
        });
        for diagnostic in syntax.iter().chain(own) {
            found.push(placed_in_doc(diagnostic, example));
        }
    }
    found
}

/// `import <file> [names];` for the documented file's exports the
/// example names and doesn't declare or import itself; empty when there
/// are none, or when the file can't be imported (a test file).
fn import_line(
    program: &Program,
    analysis: &Analysis,
    file: FileId,
    module: &str,
    code: &str,
) -> String {
    if program.info(file).is_test {
        return String::new();
    }
    let parse = skate_syntax::parse(code);
    let mut used = HashSet::new();
    let mut own = HashSet::new();
    for element in parse.syntax_node().descendants_with_tokens() {
        let Some(token) = element.into_token() else {
            continue;
        };
        if token.kind() != IDENT {
            continue;
        }
        let parent = token.parent().map(|p| p.kind());
        // A name the example declares (`constant total`, a parameter) or
        // imports itself.
        if parent == Some(NAME) || token.parent_ancestors().any(|a| a.kind() == IMPORT_DECL) {
            own.insert(skate_syntax::names::normalized(token.text()).into_owned());
        } else {
            used.insert(skate_syntax::names::normalized(token.text()).into_owned());
        }
    }
    let mut names: Vec<(usize, String)> = analysis
        .defs
        .iter()
        .filter(|def| def.file == file && def.exported)
        .filter(|def| matches!(def.kind, DefKind::Type | DefKind::Function | DefKind::Value))
        .filter(|def| used.contains(&def.name) && !own.contains(&def.name))
        .map(|def| (def.name_range.start, def.name.clone()))
        .collect();
    if names.is_empty() {
        return String::new();
    }
    names.sort();
    let names: Vec<String> = names.into_iter().map(|(_, name)| name).collect();
    format!("import {module} [{}];\n", names.join(", "))
}

/// A diagnostic in an example's file, moved to where its code is in the
/// doc comment. Its fixes become advice: an edit written for the example
/// alone would lose the comment markers.
fn placed_in_doc(diagnostic: &Diagnostic, example: &Placed<'_>) -> Diagnostic {
    let place = |offset: usize| -> usize {
        let code = offset.saturating_sub(example.prefix);
        example
            .doc
            .source_offset(example.example.markdown_offset(code))
    };
    let mut moved = diagnostic.clone();
    for label in &mut moved.labels {
        if label.span.file == example.id {
            label.span = Span {
                file: example.file,
                start: place(label.span.start),
                end: place(label.span.end).max(place(label.span.start)),
            };
        }
    }
    for help in &mut moved.help {
        help.edits.clear();
    }
    moved.notes.push(
        "This is in a ```sk8 example in a doc comment. `skate check` checks each one as code at the top level of a test file, with what this file exports in scope.".to_string(),
    );
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The errors `check` finds in `text`'s examples, each as its code
    /// and the source text its primary label covers.
    fn errors(text: &str) -> Vec<(String, String)> {
        let mut program = Program::new();
        let file = program.add_file("lib.money", "src/lib/money.sk8", text.to_string());
        let analysis = crate::analyze(&program);
        let own: Vec<&str> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| d.message.as_str())
            .collect();
        assert!(own.is_empty(), "{own:#?}");
        check(&program, &analysis, &[file])
            .iter()
            .map(|d| {
                let span = d.primary_span().expect("a place");
                assert_eq!(span.file, file, "placed in the documented file");
                (d.code.clone(), text[span.start..span.end].to_string())
            })
            .collect()
    }

    const MONEY: &str = "export type Money = { cents: integer };
export constant add = (a: Money, b: Money): Money => Money({ cents: a.cents + b.cents });
";

    /// (`docs/0.3/language/doc-comments.md`.) An example uses the file's exports
    /// without importing them, may declare its own names and make a
    /// top-level call, and a block in another language isn't read as
    /// Skate. The nearest wrong answers:
    /// no import of the exports (E0325 on `add` and `Money`), checking
    /// the ```text block (a syntax error), refusing a top-level call
    /// (E0207).
    #[test]
    fn a_good_example_checks_clean() {
        let text = format!(
            "{MONEY}
/// Adds.
///
/// ```sk8
/// import @skate.test [assert];
///
/// constant one = Money({{ cents: 1 }});
/// constant two = add(one, one);
/// assert(two.cents == 2);
/// ```
///
/// ```text
/// this isn't Skate {{
/// ```
export constant twice = (a: Money): Money => add(a, a);
"
        );
        assert_eq!(errors(&text), []);
    }

    /// Each error is placed on the code it's about in the comment, on
    /// the right line: the second line of the second example. The
    /// nearest wrong answers: an offset into the example file (lands in
    /// `MONEY`), into the Markdown (off by the `/// ` markers), or into
    /// the first example.
    #[test]
    fn an_error_is_placed_in_the_comment() {
        let text = format!(
            "{MONEY}
/// ```sk8
/// constant one = Money({{ cents: 1 }});
/// ```
///
/// Then:
///
/// ```sk8
/// constant one = Money({{ cents: 1 }});
/// constant two = subtract(one, one);
/// ```
export constant twice = (a: Money): Money => add(a, a);
"
        );
        let found = errors(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].1, "subtract");
        let at = text.find("subtract").expect("in the text");
        let line = text[..at].matches('\n').count() + 1;
        assert_eq!(line, 12, "the second example's second line");
    }

    /// Every example in the standard library's doc comments checks, so
    /// documenting it can't teach code that doesn't compile.
    #[test]
    fn standard_library_examples_check() {
        let program = Program::new();
        let analysis = crate::analyze(&program);
        let std: Vec<FileId> = program.infos.iter().map(|info| info.id).collect();
        let found: Vec<String> = check(&program, &analysis, &std)
            .iter()
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect();
        assert!(found.is_empty(), "{found:#?}");
    }

    /// A syntax error in an example is reported too, in the comment.
    #[test]
    fn a_syntax_error_is_placed_in_the_comment() {
        let text = format!(
            "{MONEY}
/// ```sk8
/// constant one = ;
/// ```
export constant twice = (a: Money): Money => add(a, a);
"
        );
        let found = errors(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].0.starts_with("E01"), "{found:?}");
    }
}
