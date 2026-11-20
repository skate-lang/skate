//! Turns parser events plus the lexed tokens into a rowan tree, putting
//! whitespace and comments back in.
//!
//! Comments are attached to what they describe, so the formatter can keep
//! them together:
//!
//! - A comment just above a declaration, statement, parameter, field,
//!   `match` arm or import item becomes that node's first child (a blank
//!   line in between breaks the link).
//! - A comment after such a node on the same line becomes its last child
//!   (`constant x = 1; // why`).
//!
//! Everything else stays between the tokens around it, inside the node
//! that encloses both.

use rowan::{GreenNode, GreenNodeBuilder};

use crate::SyntaxKind::{self, *};
use crate::lexer::LexedStr;
use crate::parser::Event;
use crate::parser::event::TOMBSTONE;
use crate::tree::SkateLanguage;

/// Kinds that comments attach to.
fn attaches_comments(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        BINDING_DECL
            | TYPE_DECL
            | IMPORT_DECL
            | EXPR_STMT
            | ASSIGN_STMT
            | IF_STMT
            | FOR_STMT
            | WHILE_STMT
            | MATCH_ARM
            | RECORD_TYPE_FIELD
            | RECORD_TYPE_GETTER
            | RECORD_TYPE_SETTER
            | OBJECT_FIELD
            | PARAM
            | IMPORT_ITEM
    )
}

pub(crate) fn build(lexed: &LexedStr<'_>, mut events: Vec<Event>) -> GreenNode {
    let mut builder = Builder {
        lexed,
        pos: 0,
        split: 0,
        inner: GreenNodeBuilder::new(),
        open: Vec::new(),
    };
    let mut chain = Vec::new();
    for index in 0..events.len() {
        match std::mem::replace(&mut events[index], Event::tombstone()) {
            Event::Start {
                kind: TOMBSTONE, ..
            } => {}
            Event::Start {
                kind,
                forward_parent,
            } => {
                // Collect the nodes that start here: this one and every
                // node that must enclose it, outermost last.
                chain.clear();
                chain.push(kind);
                let mut next = forward_parent.map(|distance| index + distance);
                while let Some(parent) = next {
                    match std::mem::replace(&mut events[parent], Event::tombstone()) {
                        Event::Start {
                            kind,
                            forward_parent,
                        } => {
                            if kind != TOMBSTONE {
                                chain.push(kind);
                            }
                            next = forward_parent.map(|distance| parent + distance);
                        }
                        _ => unreachable!("forward parents point at start events"),
                    }
                }
                builder.start(&chain);
            }
            Event::Finish => builder.finish(),
            Event::Token => builder.token(),
            Event::Part { kind, len } => builder.part(kind, len),
        }
    }
    builder.inner.finish()
}

struct Builder<'a> {
    lexed: &'a LexedStr<'a>,
    /// The next lexer token to place in the tree.
    pos: usize,
    /// How much of the token at `pos` its parts have placed already.
    split: usize,
    inner: GreenNodeBuilder<'static>,
    /// Kinds of the open nodes, innermost last.
    open: Vec<SyntaxKind>,
}

impl Builder<'_> {
    fn raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        <SkateLanguage as rowan::Language>::kind_to_raw(kind)
    }

    fn push_token(&mut self) {
        let kind = self.lexed.kind(self.pos);
        self.inner.token(Self::raw(kind), self.lexed.text(self.pos));
        self.pos += 1;
    }

    /// The number of trivia tokens from `pos` up to the next non-trivia
    /// token (or the end).
    fn pending_trivia(&self) -> usize {
        (self.pos..self.lexed.len())
            .take_while(|&index| self.lexed.kind(index).is_trivia())
            .count()
    }

    fn eat_trivia(&mut self, count: usize) {
        for _ in 0..count {
            self.push_token();
        }
    }

    /// Starts the nodes in `chain` (innermost first, outermost last).
    fn start(&mut self, chain: &[SyntaxKind]) {
        let outermost = *chain.last().expect("non-empty chain");
        if self.open.is_empty() {
            // The root: everything, including leading trivia, goes inside.
            for &kind in chain.iter().rev() {
                self.inner.start_node(Self::raw(kind));
                self.open.push(kind);
            }
            return;
        }
        let pending = self.pending_trivia();
        let attached = if attaches_comments(outermost) {
            // A comment on the same line as the code before it (after a
            // comma, say) belongs to that line, not to what's below.
            let same_line = if self.pos > 0 {
                self.trailing_comment()
            } else {
                0
            };
            self.leading_comments(pending, pending - same_line)
        } else {
            0
        };
        self.eat_trivia(pending - attached);
        for (i, &kind) in chain.iter().rev().enumerate() {
            self.inner.start_node(Self::raw(kind));
            self.open.push(kind);
            if i == 0 {
                self.eat_trivia(attached);
            }
        }
    }

    /// How many of the `pending` trivia tokens are a comment block directly
    /// above the next token (with the whitespace between them), looking
    /// back no further than the last `within` of them.
    fn leading_comments(&self, pending: usize, within: usize) -> usize {
        let mut attached = 0;
        for back in 0..within {
            let index = self.pos + pending - 1 - back;
            match self.lexed.kind(index) {
                WHITESPACE if self.lexed.text(index).matches('\n').count() >= 2 => break,
                COMMENT => attached = back + 1,
                _ => {}
            }
        }
        attached
    }

    fn finish(&mut self) {
        let kind = self.open.pop().expect("finish matches a start");
        if self.open.is_empty() {
            // The root: anything left (trailing trivia) goes inside.
            let rest = self.lexed.len() - self.pos;
            self.eat_trivia(rest);
        } else if attaches_comments(kind) {
            self.eat_trivia(self.trailing_comment());
        }
        self.inner.finish_node();
    }

    /// 1 or 2 if the next trivia is `[spaces] comment` on the same line.
    fn trailing_comment(&self) -> usize {
        let at = |offset: usize| {
            let index = self.pos + offset;
            (index < self.lexed.len()).then(|| (self.lexed.kind(index), self.lexed.text(index)))
        };
        match (at(0), at(1)) {
            (Some((COMMENT, _)), _) => 1,
            (Some((WHITESPACE, text)), Some((COMMENT, _))) if !text.contains('\n') => 2,
            _ => 0,
        }
    }

    fn token(&mut self) {
        let pending = self.pending_trivia();
        self.eat_trivia(pending);
        self.push_token();
    }

    /// The next `len` bytes of the next token, as a token of `kind`.
    fn part(&mut self, kind: SyntaxKind, len: usize) {
        if self.split == 0 {
            let pending = self.pending_trivia();
            self.eat_trivia(pending);
        }
        let text = self.lexed.text(self.pos);
        self.inner
            .token(Self::raw(kind), &text[self.split..self.split + len]);
        self.split += len;
        if self.split == text.len() {
            self.split = 0;
            self.pos += 1;
        }
    }
}
