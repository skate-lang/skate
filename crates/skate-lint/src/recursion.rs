//! L0014: a function that calls itself on every path, so it can never
//! return (Rust's `unconditional_recursion`, Clang's
//! `-Winfinite-recursion`).
//!
//! The lint must have no false positives: a call counts only when every
//! way through the body reaches it before anything could leave. So the
//! lint reports nothing for a function with any path that might return,
//! fail, break out, panic, or stop without the call, even a path that
//! looks wrong. A call in a
//! lambda's body doesn't count (the lambda may never run), nor one after
//! `??` (the left side may give a value), nor one through another
//! function.

use skate_diagnostics::Diagnostic;
use skate_semantics::ir::{Block, Expr, ExprKind, FunctionId, Place, SqlPart, Stmt, TemplatePart};
use skate_semantics::types::{TypeKind, Types};
use skate_semantics::{Analysis, DefKind, Program};

use crate::span;

/// What running some code certainly does, as far as the self-call goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Path {
    /// Every way through it calls the function, before anything leaves.
    Calls,
    /// Some way through it may leave (return, fail, break, continue,
    /// panic) before any call: what follows isn't on every path.
    MayLeave,
    /// It runs to the end without calling and without leaving.
    Through,
}

struct Walk {
    me: FunctionId,
    /// Where the first certain self-call is, for the warning's label.
    at: Option<skate_semantics::ir::SpanId>,
}

impl Walk {
    /// Each of `exprs`, evaluated in order.
    fn sequence<'e>(&mut self, exprs: impl IntoIterator<Item = &'e Expr>) -> Path {
        for e in exprs {
            match self.expr(e) {
                Path::Through => {}
                done => return done,
            }
        }
        Path::Through
    }

    fn call(&mut self, callee: Option<FunctionId>, args: &[Expr], at: &Expr) -> Path {
        match self.sequence(args) {
            Path::Through if callee == Some(self.me) => {
                self.at.get_or_insert(at.span);
                Path::Calls
            }
            path => path,
        }
    }

    fn expr(&mut self, e: &Expr) -> Path {
        match &e.kind {
            ExprKind::Call { callee, args } => self.call(Some(*callee), args, e),
            ExprKind::CallMutating {
                callee,
                place,
                args,
            } => match self.place(place) {
                Path::Through => self.call(Some(*callee), args, e),
                path => path,
            },
            ExprKind::CallRequired { args, .. } | ExprKind::CallHook { args, .. } => {
                self.call(None, args, e)
            }
            ExprKind::CallValue { callee, args } => match self.expr(callee) {
                Path::Through => self.call(None, args, e),
                path => path,
            },
            // A lambda's body runs only if something calls it.
            ExprKind::MakeClosure { captures, .. } => self.sequence(captures),
            ExprKind::MakeRecord { fields, .. } => self.sequence(fields),
            ExprKind::MakeArray(items) | ExprKind::PrimOp(_, items) => self.sequence(items),
            ExprKind::GetField(inner, _)
            | ExprKind::Coerce(inner)
            | ExprKind::TypeTest(inner, _)
            | ExprKind::Downcast(inner)
            | ExprKind::MakeOk(inner)
            | ExprKind::MakeFailure(inner, _)
            | ExprKind::IsFailure(inner)
            | ExprKind::UnwrapOk(inner)
            | ExprKind::UnwrapFailure(inner) => self.expr(inner),
            // `try`: a failure leaves before anything after it.
            ExprKind::Propagate(inner, _) => match self.expr(inner) {
                Path::Through => Path::MayLeave,
                path => path,
            },
            ExprKind::ContinueTrace(a, b) => self.sequence([a.as_ref(), b.as_ref()]),
            ExprKind::If(test, yes, no) => match self.expr(test) {
                Path::Through => self.either(self_expr(yes), self_expr(no)),
                path => path,
            },
            // `a ?? b`: `b` runs only when `a` gives nothing.
            ExprKind::OrElse(first, _) => match self.expr(first) {
                Path::Calls => Path::Calls,
                Path::MayLeave => Path::MayLeave,
                Path::Through => Path::Through,
            },
            ExprKind::Block(block, value) => match self.block(block) {
                Path::Through => self.expr(value),
                path => path,
            },
            ExprKind::Panic(message, cause) => {
                match self.sequence(std::iter::once(message.as_ref()).chain(cause.as_deref())) {
                    Path::Calls => Path::Calls,
                    _ => Path::MayLeave,
                }
            }
            ExprKind::Template(parts) => {
                let values: Vec<&Expr> = parts
                    .iter()
                    .filter_map(|part| match part {
                        TemplatePart::Value(e) => Some(e),
                        _ => None,
                    })
                    .collect();
                self.sequence(values)
            }
            ExprKind::Sql(parts) => {
                let values: Vec<&Expr> = parts
                    .iter()
                    .filter_map(|part| match part {
                        SqlPart::Bind(e) | SqlPart::Fragment(e) => Some(e),
                        _ => None,
                    })
                    .collect();
                self.sequence(values)
            }
            ExprKind::Render(inner, _) | ExprKind::Escape(inner, _) => self.expr(inner),
            // Code that never runs, or didn't check: say nothing of it.
            ExprKind::Unreachable | ExprKind::Error => Path::MayLeave,
            _ => Path::Through,
        }
    }

    /// Two branches, one of which runs.
    fn either(&mut self, yes: Branch<'_>, no: Branch<'_>) -> Path {
        let first = yes.walk(self);
        let second = no.walk(self);
        match (first, second) {
            (Path::Calls, Path::Calls) => Path::Calls,
            (Path::MayLeave, _) | (_, Path::MayLeave) => Path::MayLeave,
            _ => Path::Through,
        }
    }

    fn place(&mut self, place: &Place) -> Path {
        match place {
            Place::Local(_) => Path::Through,
            Place::Field(inner, _) => self.place(inner),
            Place::Index(inner, key) => match self.place(inner) {
                Path::Through => self.expr(key),
                path => path,
            },
        }
    }

    fn block(&mut self, block: &Block) -> Path {
        for stmt in &block.stmts {
            match self.stmt(stmt) {
                Path::Through => {}
                done => return done,
            }
        }
        Path::Through
    }

    fn stmt(&mut self, stmt: &Stmt) -> Path {
        match stmt {
            Stmt::Let(_, e) | Stmt::Expr(e) => self.expr(e),
            Stmt::Assign(place, e) => match self.place(place) {
                Path::Through => self.expr(e),
                path => path,
            },
            Stmt::If(test, yes, no) => match self.expr(test) {
                Path::Through => self.either(Branch::Block(yes), Branch::Block(no)),
                path => path,
            },
            // A loop's body runs at least once; past a `break` or a
            // `continue` in it, the rest of the body is off the path.
            Stmt::Loop(body) => match self.block(body) {
                Path::Calls => Path::Calls,
                _ => Path::MayLeave,
            },
            Stmt::Break | Stmt::Continue => Path::MayLeave,
            Stmt::Return(value) => match value.as_ref().map(|v| self.expr(v)) {
                Some(Path::Calls) => Path::Calls,
                _ => Path::MayLeave,
            },
            // Runs when the block ends, on whatever way out.
            Stmt::Defer(_) => Path::Through,
        }
    }
}

/// One side of an `if`.
enum Branch<'a> {
    Expr(&'a Expr),
    Block(&'a Block),
}

fn self_expr(e: &Expr) -> Branch<'_> {
    Branch::Expr(e)
}

impl Branch<'_> {
    fn walk(&self, walk: &mut Walk) -> Path {
        match self {
            Branch::Expr(e) => walk.expr(e),
            Branch::Block(b) => walk.block(b),
        }
    }
}

/// The fields of what an opaque type holds, for a property of it that
/// reads its own name: the field it was probably meant to read.
fn held_fields(types: &Types, self_type: skate_semantics::types::TypeId) -> Vec<String> {
    let TypeKind::Named(decl, _) = *types.kind(self_type) else {
        return Vec::new();
    };
    let Some(held) = types.decl(decl).opaque else {
        return Vec::new();
    };
    match types.kind(held) {
        TypeKind::Named(record, _) => types
            .decl(*record)
            .fields
            .iter()
            .map(|f| f.name.clone())
            .collect(),
        TypeKind::Record(fields) => fields.iter().map(|f| f.name.clone()).collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn unconditional(program: &Program, analysis: &Analysis) -> Vec<Diagnostic> {
    let module = &analysis.module;
    let types = &analysis.types;
    let mut found = Vec::new();
    for (index, function) in module.functions.iter().enumerate() {
        if function.native || function.poisoned || program.info(function.file).is_std {
            continue;
        }
        let Some(def) = function.def else {
            continue;
        };
        let def = analysis.def(def);
        let mut walk = Walk {
            me: FunctionId(index as u32),
            at: None,
        };
        if walk.block(&function.body) != Path::Calls {
            continue;
        }
        let Some(at) = walk.at else {
            continue;
        };
        let (file, range) = module.span(at).clone();
        let name = &def.name;
        let (what, property) = match &def.kind {
            DefKind::SelfFunction { property: true, .. } => ("property", true),
            DefKind::SelfFunction { .. } => ("self function", false),
            DefKind::Setter { .. } => ("setter", false),
            _ => ("function", false),
        };
        let mut warning = Diagnostic::warning(
            "L0014",
            format!("the {what} `{name}` calls itself on every path, so it can never return"),
        )
        .primary(span(file, range), "calls itself here")
        .secondary(
            span(def.file, def.name_range.clone()),
            format!("the {what} `{name}`"),
        )
        .note(format!(
            "Every path through `{name}` calls `{name}` again before it returns, so the calls nest until they pass the limit on nested calls, and the program stops."
        ));
        let fields = function
            .params
            .first()
            .map(|&p| held_fields(types, function.locals[p.0 as usize].ty))
            .unwrap_or_default();
        warning = if property && !fields.is_empty() {
            let shown = fields
                .iter()
                .map(|f| format!("`self.{f}`"))
                .collect::<Vec<_>>()
                .join(", ");
            warning.help(format!(
                "`self.{name}` here is the property itself: to read what it holds, name the field, such as {shown}"
            ))
        } else {
            warning.help(format!(
                "before the call, add a case that returns without calling `{name}`, such as one for the smallest input; or, if the call was meant to reach something else, call that instead"
            ))
        };
        found.push(warning);
    }
    found
}
