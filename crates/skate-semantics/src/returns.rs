//! Every path returns: a function whose return type isn't `void` must
//! not be able to reach the end of its body.
//!
//! Nothing checked this, and what followed depended on the shape: a
//! `match` with an arm that fell through gave back `null` from a
//! function declared `integer`, while an `if` with no `else` emitted a
//! jump the VM refused at load. The second half is the emitter's and is
//! fixed there; this is the diagnostic.

use std::ops::Range;

use skate_diagnostics::FileId;

use crate::ir::{Block, Const, Expr, ExprKind, SpanId, Stmt};
use crate::{Analysis, check_errors as errors};

pub(crate) fn check(analysis: &mut Analysis) {
    let never = analysis.types.never;
    let void = analysis.types.void;
    let mut reports: Vec<(FileId, Range<usize>, String)> = Vec::new();
    for function in &analysis.module.functions {
        // A `void` function may end without returning, and so may a
        // `Result<void, …>`: its success carries no value, which is
        // why `ok()` takes none. One that returns `never` can't return
        // at all. A poisoned body has its own error already, and a
        // native has no body here.
        let value = match *analysis.types.kind(function.ret) {
            crate::types::TypeKind::Result(value, _) => value,
            _ => function.ret,
        };
        if function.native
            || function.poisoned
            || value == void
            || value == never
            || function.ret == never
            || diverges(&function.body, never)
        {
            continue;
        }
        let at = function
            .def
            .map(|def| analysis.def(def).name_range.clone())
            .or_else(|| {
                last_span(&function.body)
                    .map(|span| analysis.module.spans[span.0 as usize].1.clone())
            });
        let Some(at) = at else {
            continue;
        };
        reports.push((function.file, at, analysis.types.display(function.ret)));
    }
    for (file, at, ret) in reports {
        analysis
            .diagnostics
            .push(errors::missing_return(file, at, &ret));
    }
}

/// Whether control never reaches the end of the block by falling
/// through: it returns, stops, or leaves an enclosing loop.
pub(crate) fn diverges(block: &Block, never: crate::types::TypeId) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        Stmt::Return(_) => true,
        // Control leaves this block for the loop around it.
        Stmt::Break | Stmt::Continue => true,
        // `panic(…)`, and a call that never returns.
        Stmt::Expr(value) | Stmt::Let(_, value) | Stmt::Assign(_, value) => value.ty == never,
        Stmt::If(condition, then, otherwise) => match literal(condition) {
            // A branch on a literal is the branch taken: `while (true)`
            // lowers to one, and its `break` is in the arm that can't
            // run, so taking it for real would report working code.
            Some(true) => diverges(then, never),
            Some(false) => diverges(otherwise, never),
            None => diverges(then, never) && diverges(otherwise, never),
        },
        // A loop is left by a `break` of its own; without one, control
        // only leaves it by returning or stopping.
        Stmt::Loop(body) => !breaks(body),
    })
}

/// Whether a `break` for this loop can be reached in the block: one
/// inside a nested loop belongs to that loop, not this one.
fn breaks(block: &Block) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        Stmt::Break => true,
        Stmt::If(condition, then, otherwise) => match literal(condition) {
            Some(true) => breaks(then),
            Some(false) => breaks(otherwise),
            None => breaks(then) || breaks(otherwise),
        },
        _ => false,
    })
}

/// A condition that is written as `true` or `false`.
fn literal(condition: &Expr) -> Option<bool> {
    match &condition.kind {
        ExprKind::Const(Const::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// A span from the end of the body, for a lambda with no name to point
/// at.
fn last_span(block: &Block) -> Option<SpanId> {
    block.stmts.iter().rev().find_map(|stmt| match stmt {
        Stmt::Return(value) => value.as_ref().map(|value| value.span),
        Stmt::Expr(value) | Stmt::Let(_, value) | Stmt::Assign(_, value) => Some(value.span),
        Stmt::If(condition, then, otherwise) => last_span(otherwise)
            .or_else(|| last_span(then))
            .or(Some(condition.span)),
        Stmt::Loop(body) => last_span(body),
        Stmt::Break | Stmt::Continue => None,
    })
}
