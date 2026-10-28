//! What the parser produces: a flat list of events describing the tree.

use crate::SyntaxKind;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Event {
    /// Start a node. `kind` is `TOMBSTONE` while the marker is open or
    /// after it was abandoned. `forward_parent` is the distance to the
    /// start event of a node that must enclose this one (see
    /// `CompletedMarker::precede`).
    Start {
        kind: SyntaxKind,
        forward_parent: Option<usize>,
    },
    /// Finish the innermost open node.
    Finish,
    /// The next non-trivia token belongs here.
    Token,
}

/// Kind used for start events whose node isn't (or will never be)
/// created. `EOF` never appears in a tree, so it can't be confused with a
/// real node.
pub(crate) const TOMBSTONE: SyntaxKind = SyntaxKind::EOF;

impl Event {
    pub(crate) fn tombstone() -> Self {
        Event::Start {
            kind: TOMBSTONE,
            forward_parent: None,
        }
    }
}
