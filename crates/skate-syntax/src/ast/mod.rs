//! Typed views over the syntax tree, generated from `skate.ungram`.
//!
//! Each node type wraps a `SyntaxNode` of one kind; accessors return the
//! child nodes and tokens the grammar describes, or `None` when a part is
//! missing (the tree always exists, even for broken code).

#[path = "../generated/ast.rs"]
mod generated;

pub use generated::*;
pub use rowan::ast::{AstChildren, AstNode};
