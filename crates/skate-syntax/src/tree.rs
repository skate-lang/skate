//! The concrete syntax tree: rowan's lossless tree specialised to Skate.
//!
//! Everything that touches rowan directly lives here and in the builder,
//! so the tree library can be swapped without touching the rest.

use std::ops::Range;

use crate::SyntaxKind;

/// Marks rowan trees as Skate trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkateLanguage {}

impl rowan::Language for SkateLanguage {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::from_raw(raw.0)
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        rowan::SyntaxKind(kind as u16)
    }
}

pub type SyntaxNode = rowan::SyntaxNode<SkateLanguage>;
pub type SyntaxToken = rowan::SyntaxToken<SkateLanguage>;
pub type SyntaxElement = rowan::SyntaxElement<SkateLanguage>;

/// A byte range as used by diagnostics.
pub fn byte_range(range: rowan::TextRange) -> Range<usize> {
    usize::from(range.start())..usize::from(range.end())
}

/// The range of a node without leading or trailing whitespace and
/// comments: where diagnostics should point.
pub fn trimmed_range(node: &SyntaxNode) -> Range<usize> {
    let mut tokens = node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia());
    let Some(first) = tokens.next() else {
        return byte_range(node.text_range());
    };
    let last = tokens.last().unwrap_or_else(|| first.clone());
    usize::from(first.text_range().start())..usize::from(last.text_range().end())
}
