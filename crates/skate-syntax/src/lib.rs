//! Lexer, parser and lossless syntax tree for .sk8 files.

pub mod ast;
mod error;
mod kind;
mod lexer;
mod tree;

pub use error::{Fix, SyntaxError};
pub use kind::SyntaxKind;
pub use lexer::LexedStr;
pub use tree::{SkateLanguage, SyntaxElement, SyntaxNode, SyntaxToken, byte_range, trimmed_range};
