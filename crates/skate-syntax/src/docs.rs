//! Doc comments: `///` documents what follows it, `//!` at the top of a
//! file documents the file. Both are ordinary comments to the lexer and
//! the tree; this is where they're told apart and tied to what they
//! document.
//!
//! What a `///` block documents is the item that starts at the first
//! token after it, with no blank line in between:
//!
//! - a top-level declaration (`type`, `constant`, an associated or
//!   `self` function);
//! - a field, getter or setter of a record type that is the declared
//!   type itself (`type User = { … }`);
//! - an alternative of a union that is the declared type itself, written
//!   as a name or a literal (`'circle'`, `Circle`): a `///` before the
//!   `|` documents the alternative after it.
//!
//! Anything else (a statement, an import, a blank line, the end of the
//! file, code on the same line before it) leaves the block documenting
//! nothing, which [`stray_errors`] reports.

use std::ops::Range;

use crate::SyntaxKind::*;
use crate::error::SyntaxError;
use crate::tree::{SyntaxNode, SyntaxToken};

/// Which kind of doc comment a comment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocMarker {
    /// `///`: documents what follows.
    Item,
    /// `//!`: documents the file.
    File,
}

impl DocMarker {
    pub fn text(self) -> &'static str {
        match self {
            DocMarker::Item => "///",
            DocMarker::File => "//!",
        }
    }
}

/// The doc marker a comment token starts with, if any. Four slashes or
/// more (`////`) start an ordinary comment, such as a line of slashes that
/// divides a file.
pub fn doc_marker(token: &SyntaxToken) -> Option<DocMarker> {
    if token.kind() != COMMENT {
        return None;
    }
    let text = token.text();
    if text.starts_with("///") && !text.starts_with("////") {
        Some(DocMarker::Item)
    } else if text.starts_with("//!") {
        Some(DocMarker::File)
    } else {
        None
    }
}

/// A run of doc comment lines with the same marker.
#[derive(Debug, Clone)]
pub struct DocComment {
    pub marker: DocMarker,
    /// The comment tokens, one per line, in order.
    pub lines: Vec<SyntaxToken>,
    pub target: DocTarget,
}

/// What a doc comment documents.
#[derive(Debug, Clone)]
pub enum DocTarget {
    /// The whole file (`//!` before any code).
    File,
    /// An item: a `TYPE_DECL` or `BINDING_DECL` at the top level, a
    /// `RECORD_TYPE_FIELD`, `RECORD_TYPE_GETTER` or `RECORD_TYPE_SETTER`,
    /// or one alternative (a type node) of a declared union.
    Item(SyntaxNode),
    /// Nothing: an error.
    Nothing(Stray),
}

/// Why a doc comment documents nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stray {
    /// A blank line comes between it and the next code.
    BlankLine,
    /// It ends the file, or the block it's in.
    End,
    /// Code comes before it on the same line.
    AfterCode,
    /// What follows can't be documented: a statement, an import, a local
    /// declaration, an inline type's member.
    NotAnItem,
    /// What follows is an alternative written as something other than a
    /// name or a literal, so it has no name to document it by.
    UnnamedAlternative,
    /// A `//!` after the file's first code.
    FileDocLate,
}

impl DocComment {
    /// The range from the first line's marker to the end of the last.
    pub fn range(&self) -> Range<usize> {
        let first = self.lines.first().expect("a doc comment has a line");
        let last = self.lines.last().expect("a doc comment has a line");
        usize::from(first.text_range().start())..usize::from(last.text_range().end())
    }

    /// The Markdown text: each line without its marker and the one space
    /// after it, joined with line breaks.
    pub fn text(&self) -> String {
        self.content()
            .into_iter()
            .map(|(line, _)| line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Each line's Markdown text with the source offset it starts at:
    /// what maps a position in [`DocComment::text`] back to the file.
    pub fn content(&self) -> Vec<(String, usize)> {
        self.lines
            .iter()
            .map(|token| {
                let text = token.text().trim_end_matches('\r');
                let mut skip = 3;
                if text[skip..].starts_with(' ') {
                    skip += 1;
                }
                (
                    text[skip..].to_string(),
                    usize::from(token.text_range().start()) + skip,
                )
            })
            .collect()
    }

    /// The offset in the source of offset `at` in [`DocComment::text`].
    pub fn source_offset(&self, at: usize) -> usize {
        let mut line_start = 0;
        let content = self.content();
        for (i, (line, source)) in content.iter().enumerate() {
            let line_end = line_start + line.len();
            if at <= line_end || i + 1 == content.len() {
                return source + (at - line_start).min(line.len());
            }
            line_start = line_end + 1;
        }
        0
    }
}

/// Every doc comment in a file, in order, with what it documents.
pub fn doc_comments(root: &SyntaxNode) -> Vec<DocComment> {
    let tokens: Vec<SyntaxToken> = root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .collect();
    let mut found = Vec::new();
    let mut i = 0;
    let mut seen_code = false;
    while i < tokens.len() {
        let Some(marker) = doc_marker(&tokens[i]) else {
            seen_code |= !tokens[i].kind().is_trivia();
            i += 1;
            continue;
        };
        let after_code = seen_code && !newline_before(&tokens, i);
        // The block: this line and the ones right below it with the same
        // marker (ordinary comments in between are skipped over).
        let mut lines = vec![tokens[i].clone()];
        let mut j = i + 1;
        let mut end = i + 1;
        while j < tokens.len() {
            match tokens[j].kind() {
                WHITESPACE if blank(&tokens[j]) => break,
                WHITESPACE => j += 1,
                COMMENT => match doc_marker(&tokens[j]) {
                    Some(next) if next == marker => {
                        lines.push(tokens[j].clone());
                        j += 1;
                        end = j;
                    }
                    Some(_) => break,
                    None => j += 1,
                },
                _ => break,
            }
        }
        let target = match marker {
            DocMarker::File if seen_code => DocTarget::Nothing(Stray::FileDocLate),
            DocMarker::File => DocTarget::File,
            DocMarker::Item if after_code => DocTarget::Nothing(Stray::AfterCode),
            DocMarker::Item => item_after(&tokens, end),
        };
        found.push(DocComment {
            marker,
            lines,
            target,
        });
        i = end;
    }
    found
}

/// Whether a line break comes between the previous significant token and
/// `tokens[at]`.
fn newline_before(tokens: &[SyntaxToken], at: usize) -> bool {
    tokens[..at]
        .iter()
        .rev()
        .take_while(|token| token.kind().is_trivia())
        .any(|token| token.kind() == WHITESPACE && token.text().contains('\n'))
}

fn blank(token: &SyntaxToken) -> bool {
    token.text().matches('\n').count() >= 2
}

/// What the item starting at the first code after `tokens[from..]` is.
fn item_after(tokens: &[SyntaxToken], from: usize) -> DocTarget {
    let mut next = None;
    for token in &tokens[from..] {
        match token.kind() {
            WHITESPACE if blank(token) => return DocTarget::Nothing(Stray::BlankLine),
            kind if kind.is_trivia() => {}
            _ => {
                next = Some(token.clone());
                break;
            }
        }
    }
    let Some(next) = next else {
        return DocTarget::Nothing(Stray::End);
    };
    if matches!(next.kind(), R_CURLY | R_BRACK | R_PAREN) {
        return DocTarget::Nothing(Stray::End);
    }
    // `/// …` then `| Square`: the alternative after the bar.
    if next.kind() == PIPE {
        let union = next.parent().expect("a token has a parent");
        let alternative =
            std::iter::successors(next.next_sibling_or_token(), |e| e.next_sibling_or_token())
                .find_map(|element| element.into_node());
        return match alternative {
            Some(node) if declared_union(&union) => alternative_target(node),
            _ => DocTarget::Nothing(Stray::NotAnItem),
        };
    }
    // Otherwise the innermost documentable node that starts at the token.
    let mut node = next.parent();
    while let Some(current) = node {
        if first_code(&current).as_ref() != Some(&next) {
            break;
        }
        if let Some(parent) = current.parent()
            && parent.kind() == UNION_TYPE
            && declared_union(&parent)
        {
            return alternative_target(current);
        }
        if documentable(&current) {
            return DocTarget::Item(current);
        }
        node = current.parent();
    }
    DocTarget::Nothing(Stray::NotAnItem)
}

fn alternative_target(node: SyntaxNode) -> DocTarget {
    if matches!(node.kind(), PATH_TYPE | LITERAL_TYPE) {
        DocTarget::Item(node)
    } else {
        DocTarget::Nothing(Stray::UnnamedAlternative)
    }
}

/// The first token of a node that isn't whitespace or a comment.
fn first_code(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| !token.kind().is_trivia())
}

/// Whether a doc comment can document this node.
fn documentable(node: &SyntaxNode) -> bool {
    match node.kind() {
        TYPE_DECL | BINDING_DECL => node.parent().is_some_and(|p| p.kind() == SOURCE_FILE),
        RECORD_TYPE_FIELD | RECORD_TYPE_GETTER | RECORD_TYPE_SETTER => node
            .parent()
            .is_some_and(|record| record.kind() == RECORD_TYPE && declared_type(&record)),
        _ => false,
    }
}

/// Whether a type node is the type a top-level `type` declaration
/// declares (not one nested inside it).
fn declared_type(node: &SyntaxNode) -> bool {
    node.parent().is_some_and(|decl| {
        decl.kind() == TYPE_DECL
            && decl.parent().is_some_and(|p| p.kind() == SOURCE_FILE)
            && decl
                .children()
                .filter(|child| !matches!(child.kind(), NAME | GENERIC_PARAM_LIST | EXTENDS_CLAUSE))
                .last()
                .as_ref()
                == Some(node)
    })
}

fn declared_union(node: &SyntaxNode) -> bool {
    node.kind() == UNION_TYPE && declared_type(node)
}

/// E0171 for each doc comment that documents nothing, with the fix that
/// turns its lines into ordinary comments.
pub fn stray_errors(docs: &[DocComment]) -> Vec<SyntaxError> {
    docs.iter()
        .filter_map(|doc| match doc.target {
            DocTarget::Nothing(why) => Some(stray_error(doc, why)),
            _ => None,
        })
        .collect()
}

fn stray_error(doc: &DocComment, why: Stray) -> SyntaxError {
    let marker = doc.marker.text();
    let (message, label, note) = match why {
        Stray::BlankLine => (
            format!(
                "this `{marker}` comment documents nothing: a blank line separates it from the code below"
            ),
            "followed by a blank line",
            "A `///` comment documents the declaration directly below it, so no blank line can come between them.",
        ),
        Stray::End => (
            format!("this `{marker}` comment documents nothing: no declaration follows it"),
            "nothing follows",
            "A `///` comment documents the declaration directly below it, so it can't be the last thing in a file or a block.",
        ),
        Stray::AfterCode => (
            format!("this `{marker}` comment documents nothing: it's on the same line as code"),
            "after code on this line",
            "A `///` comment documents the declaration on the line below it, so it goes on its own line.",
        ),
        Stray::NotAnItem => (
            format!(
                "this `{marker}` comment documents nothing: what follows it can't have documentation"
            ),
            "documents nothing",
            "A `///` comment documents a top-level declaration, a member of a declared record type, or an alternative of a declared union. Statements, imports, and local declarations can't be documented.",
        ),
        Stray::UnnamedAlternative => (
            format!(
                "this `{marker}` comment documents nothing: the alternative below it has no name"
            ),
            "the alternative isn't a name or a literal",
            "A `///` comment can document a union alternative written as a name (`Circle`) or a literal (`'circle'`), because that name or literal is how its documentation is found. Declare this alternative as a type of its own, and document that type instead.",
        ),
        Stray::FileDocLate => (
            format!(
                "this `{marker}` comment documents nothing: it comes after the file's first code"
            ),
            "after the file's first code",
            "A `//!` comment documents the whole file, so it goes at the very top, before any import or declaration.",
        ),
    };
    let edits = doc
        .lines
        .iter()
        .map(|token| {
            let start = usize::from(token.text_range().start());
            (start..start + 3, "//".to_string())
        })
        .collect();
    let mut error = SyntaxError::new("E0171", message, doc.range(), label).note(note);
    error.fixes.push(crate::Fix {
        message: "make it an ordinary comment, which documents nothing".to_string(),
        edits,
        mechanical: true,
    });
    // Or, when only a blank line is in the way, it may be meant for the
    // code below: said in words, since a removed blank line renders as
    // nothing a reader could see.
    if why == Stray::BlankLine {
        error =
            error.help("if it describes the declaration below, remove the blank line between them");
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each doc comment's text and what it documents, as `KIND name`.
    fn targets(text: &str) -> Vec<(String, String)> {
        const KEYWORDS: [&str; 7] = [
            "export", "type", "constant", "getter", "setter", "private", "",
        ];
        let parse = crate::parse(text);
        doc_comments(&parse.syntax_node())
            .into_iter()
            .map(|doc| {
                let target = match &doc.target {
                    DocTarget::File => "file".to_string(),
                    DocTarget::Item(node) => {
                        let code = &text[crate::trimmed_range(node)];
                        let name = code
                            .split([' ', ':', '=', ';'])
                            .find(|word| !KEYWORDS.contains(word))
                            .unwrap_or("");
                        format!("{:?} {name}", node.kind())
                    }
                    DocTarget::Nothing(why) => format!("nothing: {why:?}"),
                };
                (doc.text(), target)
            })
            .collect()
    }

    #[test]
    fn each_doc_comment_documents_what_starts_below_it() {
        let text = "//! The file.
//! Second line.
/// A point.
export type Point = {
    /// Across.
    x: float,
    /// Hidden.
    private y: float,
    /// Computed.
    getter sum: float = (self) => self.x,
    /// Gated.
    setter x = (x) => x,
};
/// A kind.
type Kind =
    /// First.
    'a'
    /// Second.
    | Point;
///   Indented text keeps all but one space.
///
constant Point.origin = Point({ x: 0.0, y: 0.0 });
";
        let expected = [
            ("The file.\nSecond line.", "file"),
            ("A point.", "TYPE_DECL Point"),
            ("Across.", "RECORD_TYPE_FIELD x"),
            ("Hidden.", "RECORD_TYPE_FIELD y"),
            ("Computed.", "RECORD_TYPE_GETTER sum"),
            ("Gated.", "RECORD_TYPE_SETTER x"),
            ("A kind.", "TYPE_DECL Kind"),
            ("First.", "LITERAL_TYPE 'a'"),
            ("Second.", "PATH_TYPE Point"),
            (
                "  Indented text keeps all but one space.\n",
                "BINDING_DECL Point.origin",
            ),
        ];
        let found = targets(text);
        let found: Vec<(&str, &str)> = found
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(found, expected);
        assert!(crate::parse(text).errors().is_empty());
    }

    /// The marker is exactly three characters: `////` is a comment.
    #[test]
    fn four_slashes_are_an_ordinary_comment() {
        assert!(targets("//// rule\nconstant a = 1;\n").is_empty());
    }

    /// `//!` after an ordinary comment at the top still documents the
    /// file: only code makes it late.
    #[test]
    fn a_file_doc_may_follow_ordinary_comments() {
        assert_eq!(
            targets("// licence\n\n//! The file.\n\nconstant a = 1;\n"),
            [("The file.".to_string(), "file".to_string())]
        );
    }

    /// Offsets in the text map back to the line they came from.
    #[test]
    fn text_offsets_map_back_to_the_source() {
        let text = "/// ab\n///cd\nconstant a = 1;\n";
        let parse = crate::parse(text);
        let doc = &doc_comments(&parse.syntax_node())[0];
        assert_eq!(doc.text(), "ab\ncd");
        // `b` is the second character of the first line, `d` of the second.
        assert_eq!(&text[doc.source_offset(1)..doc.source_offset(1) + 1], "b");
        assert_eq!(&text[doc.source_offset(4)..doc.source_offset(4) + 1], "d");
    }
}
