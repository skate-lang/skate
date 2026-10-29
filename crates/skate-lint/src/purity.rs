//! L0003: the value of a call to a pure function, thrown away.
//!
//! Skate has no effect marker: a function has an effect when it uses a
//! handle (a value of a `native` type such as `Database` or `Output`),
//! panics, calls a function value it can't see, or calls a function that
//! has an effect. Changing its own `mutable self` doesn't count here: a
//! call that changes a value is never a value thrown away. Purity is a
//! fixpoint over the IR's call graph.

use std::collections::HashSet;

use skate_diagnostics::Diagnostic;
use skate_semantics::ir::{Block, Expr, ExprKind, Function, FunctionId, Module, Place, Stmt};
use skate_semantics::types::{TypeDeclId, TypeId, TypeKind, Types};
use skate_semantics::{Analysis, Program};

use crate::span;

struct Purity<'a> {
    module: &'a Module,
    types: &'a Types,
    pure: Vec<bool>,
}

impl Purity<'_> {
    /// Whether a value of `ty` is, or holds, a handle.
    fn holds_handle(&self, ty: TypeId, seen: &mut HashSet<TypeDeclId>) -> bool {
        match self.types.kind(ty) {
            TypeKind::Named(decl, args) => {
                let declared = self.types.decl(*decl);
                if declared.native {
                    return Some(*decl) != self.types.json_decl;
                }
                if !seen.insert(*decl) {
                    return false;
                }
                args.iter().any(|&a| self.holds_handle(a, seen))
                    || declared
                        .fields
                        .iter()
                        .any(|f| self.holds_handle(f.ty, seen))
            }
            TypeKind::Array(inner) | TypeKind::Set(inner) | TypeKind::Iterator(inner) => {
                self.holds_handle(*inner, seen)
            }
            TypeKind::Tuple(items) | TypeKind::Union(items) => {
                items.iter().any(|&t| self.holds_handle(t, seen))
            }
            TypeKind::Map(a, b) | TypeKind::Result(a, b) => {
                self.holds_handle(*a, seen) || self.holds_handle(*b, seen)
            }
            TypeKind::Record(fields) => fields.iter().any(|f| self.holds_handle(f.ty, seen)),
            _ => false,
        }
    }

    fn handle(&self, ty: TypeId) -> bool {
        self.holds_handle(ty, &mut HashSet::new())
    }

    /// Whether calling `callee` with `args` has an effect: the callee's,
    /// or, for a native that calls functions it's given (`map`), theirs.
    fn call_has_effect(&self, callee: FunctionId, args: &[Expr]) -> bool {
        if !self.pure[callee.0 as usize] {
            return true;
        }
        let function = &self.module.functions[callee.0 as usize];
        function.native
            && args.iter().any(|arg| {
                matches!(self.types.kind(arg.ty), TypeKind::Function(_))
                    && match &arg.kind {
                        ExprKind::MakeClosure { function, .. } | ExprKind::Function(function) => {
                            !self.pure[function.0 as usize]
                        }
                        // A function value we can't see.
                        _ => true,
                    }
            })
    }

    fn expr(&self, e: &Expr) -> bool {
        if self.handle(e.ty) {
            return true;
        }
        let all = |exprs: &[Expr]| exprs.iter().any(|x| self.expr(x));
        match &e.kind {
            ExprKind::Call { callee, args } => self.call_has_effect(*callee, args) || all(args),
            ExprKind::CallMutating {
                callee,
                place,
                args,
            } => self.call_has_effect(*callee, args) || self.place(place) || all(args),
            ExprKind::CallRequired { .. }
            | ExprKind::CallHook { .. }
            | ExprKind::CallValue { .. }
            | ExprKind::Panic(..) => true,
            ExprKind::MakeClosure { captures, .. } => all(captures),
            ExprKind::MakeRecord { fields, .. } => all(fields),
            ExprKind::MakeArray(items)
            | ExprKind::MakeTuple(items)
            | ExprKind::PrimOp(_, items) => all(items),
            ExprKind::GetField(inner, _)
            | ExprKind::Coerce(inner)
            | ExprKind::TypeTest(inner, _)
            | ExprKind::Downcast(inner)
            | ExprKind::MakeOk(inner)
            | ExprKind::MakeFailure(inner, _)
            | ExprKind::IsFailure(inner)
            | ExprKind::UnwrapOk(inner)
            | ExprKind::UnwrapFailure(inner) => self.expr(inner),
            ExprKind::If(a, b, c) => self.expr(a) || self.expr(b) || self.expr(c),
            ExprKind::OrElse(a, b) => self.expr(a) || self.expr(b),
            ExprKind::Block(block, value) => self.block(block) || self.expr(value),
            _ => false,
        }
    }

    fn place(&self, place: &Place) -> bool {
        match place {
            Place::Local(_) => false,
            Place::Field(inner, _) => self.place(inner),
            Place::Index(inner, key) => self.place(inner) || self.expr(key),
        }
    }

    fn block(&self, block: &Block) -> bool {
        block.stmts.iter().any(|stmt| match stmt {
            Stmt::Let(_, e) | Stmt::Expr(e) => self.expr(e),
            Stmt::Assign(place, e) => self.place(place) || self.expr(e),
            Stmt::If(cond, then, otherwise) => {
                self.expr(cond) || self.block(then) || self.block(otherwise)
            }
            Stmt::Loop(body) => self.block(body),
            Stmt::Return(value) => value.as_ref().is_some_and(|e| self.expr(e)),
            Stmt::Break | Stmt::Continue => false,
        })
    }

    /// Whether a function has an effect of its own (before what it calls
    /// is known): a native's come from its parameters.
    fn native_effect(&self, function: &Function, program: &Program) -> bool {
        // Tests record results; that's their point.
        program.info(function.file).module == "@skate.test"
            || function
                .params
                .iter()
                .any(|p| self.handle(function.locals[p.0 as usize].ty))
    }
}

/// Which functions are pure: an optimistic fixpoint, so functions that
/// call each other are pure unless something in the cycle has an effect.
fn purity<'a>(program: &Program, module: &'a Module, types: &'a Types) -> Purity<'a> {
    let mut state = Purity {
        module,
        types,
        pure: vec![true; module.functions.len()],
    };
    for (i, function) in module.functions.iter().enumerate() {
        if function.native && state.native_effect(function, program) {
            state.pure[i] = false;
        }
    }
    loop {
        let mut changed = false;
        for (i, function) in module.functions.iter().enumerate() {
            if state.pure[i] && !function.native && state.block(&function.body) {
                state.pure[i] = false;
                changed = true;
            }
        }
        if !changed {
            return state;
        }
    }
}

/// Every statement that calls a pure function and drops its value.
fn dropped<'a>(block: &'a Block, out: &mut Vec<&'a Expr>) {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Expr(e) => out.push(e),
            Stmt::If(_, then, otherwise) => {
                dropped(then, out);
                dropped(otherwise, out);
            }
            Stmt::Loop(body) => dropped(body, out),
            _ => {}
        }
    }
}

pub(crate) fn unused_results(program: &Program, analysis: &Analysis) -> Vec<Diagnostic> {
    let module = &analysis.module;
    let types = &analysis.types;
    let state = purity(program, module, types);
    let mut found = Vec::new();
    for function in &module.functions {
        if function.native || function.poisoned || program.info(function.file).is_std {
            continue;
        }
        let mut statements = Vec::new();
        dropped(&function.body, &mut statements);
        for statement in statements {
            let mut e = statement;
            while let ExprKind::Coerce(inner) = &e.kind {
                e = inner;
            }
            let ExprKind::Call { callee, args } = &e.kind else {
                continue;
            };
            let ignorable = matches!(
                types.kind(e.ty),
                TypeKind::Void
                    | TypeKind::Never
                    | TypeKind::Null
                    | TypeKind::Error
                    | TypeKind::Result(..)
            );
            if ignorable
                || state.call_has_effect(*callee, args)
                || args.iter().any(|a| state.expr(a))
            {
                continue;
            }
            let (file, range) = module.span(statement.span).clone();
            let name = module.functions[callee.0 as usize].name.clone();
            let shown = types.display(e.ty);
            found.push(
                Diagnostic::warning("L0003", format!("the `{shown}` from `{name}` is thrown away"))
                    .primary(span(file, range), "its value isn't used")
                    .note(format!("`{name}` has no other effect: it doesn't change anything it's given or use a handle, so a call that drops its value does nothing."))
                    .help("use the value, such as `constant result = …;`, or remove the call"),
            );
        }
    }
    found
}
