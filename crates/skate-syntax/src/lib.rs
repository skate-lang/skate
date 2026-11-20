//! Lexer, parser and lossless syntax tree for .sk8 files.

pub mod ast;
mod builder;
pub mod docs;
mod error;
mod kind;
mod lexer;
pub mod names;
mod parse;
mod parser;
mod tree;

pub use error::{Fix, SyntaxError};
pub use kind::SyntaxKind;
pub use lexer::LexedStr;
pub use parse::{Parse, parse};
pub use tree::{SkateLanguage, SyntaxElement, SyntaxNode, SyntaxToken, byte_range, trimmed_range};
