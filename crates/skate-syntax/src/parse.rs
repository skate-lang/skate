//! The entry point: text in, syntax tree and errors out.

use std::fmt::Write;

use rowan::GreenNode;
use skate_diagnostics::{Diagnostic, FileId};

use crate::ast::{AstNode, SourceFile};
use crate::error::SyntaxError;
use crate::lexer::LexedStr;
use crate::parser::{Parser, grammar};
use crate::tree::SyntaxNode;

/// The result of parsing one file: a tree that always exists (even for
/// broken code) and the syntax errors found.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    errors: Vec<SyntaxError>,
}

/// Parses a whole `.sk8` file.
pub fn parse(text: &str) -> Parse {
    let lexed = LexedStr::new(text);
    let mut parser = Parser::new(&lexed);
    grammar::source_file(&mut parser);
    let (events, parse_errors) = parser.finish();
    let green = crate::builder::build(&lexed, events);

    // Lexer errors first; a parse error at the same position as a lexer
    // error is a consequence of it, so it's dropped.
    let mut errors: Vec<SyntaxError> = lexed.errors().to_vec();
    for error in parse_errors {
        if !errors
            .iter()
            .any(|existing| existing.range.start == error.range.start)
        {
            errors.push(error);
        }
    }
    let root = SyntaxNode::new_root(green.clone());
    errors.extend(crate::docs::stray_errors(&crate::docs::doc_comments(&root)));
    errors.sort_by_key(|error| error.range.start);

    let parse = Parse { green, errors };
    debug_assert_eq!(
        parse.syntax_node().to_string(),
        text,
        "the tree must reproduce the source exactly"
    );
    parse
}

impl Parse {
    pub fn syntax_node(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    pub fn tree(&self) -> SourceFile {
        SourceFile::cast(self.syntax_node()).expect("the root is always a source file")
    }

    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }

    pub fn to_diagnostics(&self, file: FileId) -> Vec<Diagnostic> {
        self.errors
            .iter()
            .map(|error| error.to_diagnostic(file))
            .collect()
    }

    /// An indented dump of the tree, one node or token per line, for tests
    /// and debugging: `KIND@start..end` and token text.
    pub fn debug_tree(&self) -> String {
        self.dump(true)
    }

    /// The same dump **without the byte ranges**, which is what a
    /// snapshot of a tree wants.
    ///
    /// A range makes every line below an edit differ: 23 changed lines
    /// of source once moved 3,476 lines of one tree snapshot, and
    /// 75-91% of the snapshot churn in a week of feature commits was
    /// this and nothing else -- which makes "read every snapshot you
    /// accept" impossible to actually do. Nothing is lost: that the
    /// tree reproduces its source exactly is asserted inside `parse`
    /// in debug builds and by the parser's garbage test, and span
    /// *positions* are pinned where they are the thing under test --
    /// in a diagnostic's labels, and in the parser corpus's error
    /// half, which keeps using `debug_tree`.
    pub fn debug_tree_without_ranges(&self) -> String {
        self.dump(false)
    }

    fn dump(&self, ranges: bool) -> String {
        let mut out = String::new();
        let mut depth = 0;
        for event in self.syntax_node().preorder_with_tokens() {
            match event {
                rowan::WalkEvent::Enter(element) => {
                    let indent = "  ".repeat(depth);
                    let range = element.text_range();
                    match element {
                        rowan::NodeOrToken::Node(node) => {
                            let at = if ranges {
                                format!("@{range:?}")
                            } else {
                                String::new()
                            };
                            writeln!(out, "{indent}{:?}{at}", node.kind()).unwrap();
                            depth += 1;
                        }
                        rowan::NodeOrToken::Token(token) => {
                            let at = if ranges {
                                format!("@{range:?}")
                            } else {
                                String::new()
                            };
                            writeln!(out, "{indent}{:?}{at} {:?}", token.kind(), token.text())
                                .unwrap();
                        }
                    }
                }
                rowan::WalkEvent::Leave(rowan::NodeOrToken::Node(_)) => depth -= 1,
                rowan::WalkEvent::Leave(_) => {}
            }
        }
        out
    }
}
