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

use crate::ir::{Block, Const, Expr, ExprKind, Place, SpanId, SqlPart, Stmt, TemplatePart};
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
        // Registered here, run as the block ends: it never leaves.
        Stmt::Defer(_) => false,
    })
}

/// Whether a `break` for this loop can be reached in the block: one
/// inside a nested loop belongs to that loop, not this one. A `break`
/// can also sit inside an expression (`items[0] ?? break`, a `match`
/// arm, a ternary branch), so expressions are looked into as well.
fn breaks(block: &Block) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        Stmt::Break => true,
        Stmt::If(condition, then, otherwise) => match literal(condition) {
            Some(true) => breaks(then),
            Some(false) => breaks(otherwise),
            None => expr_breaks(condition) || breaks(then) || breaks(otherwise),
        },
        Stmt::Return(value) => value.as_ref().is_some_and(expr_breaks),
        Stmt::Expr(value) | Stmt::Let(_, value) => expr_breaks(value),
        Stmt::Assign(place, value) => place_breaks(place) || expr_breaks(value),
        // A `defer` can't `break` (E0521).
        Stmt::Loop(_) | Stmt::Continue | Stmt::Defer(_) => false,
    })
}

/// Whether a `break` for the enclosing loop is inside the expression.
/// Every kind is listed, so a new one has to say whether it can hold
/// one. A closure's body is another function, which a `break` can't
/// leave.
fn expr_breaks(expr: &Expr) -> bool {
    let any = |exprs: &[Expr]| exprs.iter().any(expr_breaks);
    match &expr.kind {
        ExprKind::Const(_)
        | ExprKind::Null
        | ExprKind::Local(_)
        | ExprKind::Global(_)
        | ExprKind::Function(_)
        | ExprKind::TypeArg(_)
        | ExprKind::EmbeddedFile(_)
        | ExprKind::Unreachable
        | ExprKind::Error => false,
        ExprKind::MakeRecord { fields, .. } => any(fields),
        ExprKind::MakeArray(items) => any(items),
        ExprKind::Call { args, .. }
        | ExprKind::CallRequired { args, .. }
        | ExprKind::CallHook { args, .. } => any(args),
        ExprKind::CallMutating { place, args, .. } => place_breaks(place) || any(args),
        ExprKind::CallValue { callee, args } => expr_breaks(callee) || any(args),
        ExprKind::MakeClosure { captures, .. } => any(captures),
        ExprKind::PrimOp(_, args) => any(args),
        ExprKind::GetField(value, _)
        | ExprKind::Coerce(value)
        | ExprKind::TypeTest(value, _)
        | ExprKind::Downcast(value)
        | ExprKind::MakeOk(value)
        | ExprKind::MakeFailure(value, _)
        | ExprKind::IsFailure(value)
        | ExprKind::UnwrapOk(value)
        | ExprKind::UnwrapFailure(value)
        | ExprKind::Propagate(value, _) => expr_breaks(value),
        ExprKind::If(condition, then, otherwise) => {
            expr_breaks(condition) || expr_breaks(then) || expr_breaks(otherwise)
        }
        ExprKind::OrElse(value, fallback) | ExprKind::ContinueTrace(value, fallback) => {
            expr_breaks(value) || expr_breaks(fallback)
        }
        ExprKind::Block(block, value) => breaks(block) || expr_breaks(value),
        ExprKind::Panic(message, cause) => {
            expr_breaks(message) || cause.as_deref().is_some_and(expr_breaks)
        }
        ExprKind::Template(parts) => parts.iter().any(|part| match part {
            TemplatePart::Value(value) => expr_breaks(value),
            TemplatePart::Text(_)
            | TemplatePart::Placeholder(..)
            | TemplatePart::Select(_)
            | TemplatePart::Format { .. }
            | TemplatePart::Wrap(..) => false,
        }),
        ExprKind::Render(template, fillings) => {
            expr_breaks(template) || fillings.iter().any(|filling| expr_breaks(&filling.value))
        }
        ExprKind::Sql(parts) => parts.iter().any(|part| match part {
            SqlPart::Bind(value)
            | SqlPart::Fragment(value)
            | SqlPart::Identifier(value)
            | SqlPart::Direction(value) => expr_breaks(value),
            SqlPart::Text(_) | SqlPart::Placeholder(_) => false,
        }),
        ExprKind::Escape(value, _) => expr_breaks(value),
    }
}

fn place_breaks(place: &Place) -> bool {
    match place {
        Place::Local(_) => false,
        Place::Field(base, _) => place_breaks(base),
        Place::Index(base, index) => place_breaks(base) || expr_breaks(index),
    }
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
        Stmt::Loop(body) | Stmt::Defer(body) => last_span(body),
        Stmt::Break | Stmt::Continue => None,
    })
}
