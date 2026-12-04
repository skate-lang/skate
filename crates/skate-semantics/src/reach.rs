//! What a program can reach: its own functions, and everything they call,
//! use as a value, or read a top-level constant through, followed to the
//! end. The text forms `skate build` writes show this rather than every
//! function the standard library declares.
//!
//! It errs towards keeping. A call through a requirement keeps every
//! function that provides it, since which one runs is decided by a
//! value's type; a hook called on a type variable keeps every hook of
//! that name; and `Error`'s `message` is always kept, since the runtime
//! calls it to report any failure that stops a run.

use std::collections::VecDeque;

use crate::ir::{Block, Expr, ExprKind, FunctionId, Module, Place, SqlPart, Stmt, TemplatePart};

/// For each function, whether the program can reach it. The roots are
/// the project's own functions, those outside `@skate`, whether or not
/// anything calls them yet.
pub fn reachable(module: &Module) -> Vec<bool> {
    let mut walk = Walk::new(module, None);
    for (i, symbol) in module.symbols.iter().enumerate() {
        if !symbol.starts_with('@') {
            walk.reach(FunctionId(i as u32));
        }
    }
    if let Some(message) = module.error_message {
        walk.requirement(message.0);
    }
    walk.finish();
    walk.reached
}

/// What `roots` reach, following a function only where `follow` says:
/// the walk stops at a function `follow` refuses, which still counts as
/// reached. For one package's capabilities, the roots are its functions,
/// and another package's functions aren't followed.
pub fn reachable_from(
    module: &Module,
    roots: &[FunctionId],
    follow: &dyn Fn(FunctionId) -> bool,
) -> Vec<bool> {
    trace_from(module, roots, follow).reached
}

/// What `roots` reach, as [`reachable_from`] finds it, with the function
/// each was first reached from.
pub struct Trace {
    pub reached: Vec<bool>,
    /// For each function reached, the one whose body reached it: `None`
    /// for a root.
    pub callers: Vec<Option<FunctionId>>,
}

impl Trace {
    /// The functions from a root to `id`, both included. The walk goes
    /// breadth first, so no path from a root is shorter.
    pub fn trace_path(&self, id: FunctionId) -> Vec<FunctionId> {
        let mut path = vec![id];
        let mut at = id;
        while let Some(caller) = self.callers[at.0 as usize] {
            path.push(caller);
            at = caller;
        }
        path.reverse();
        path
    }
}

/// [`reachable_from`], keeping how each function was reached, for a
/// message that shows the calls from a root to what it reached.
pub fn trace_from(
    module: &Module,
    roots: &[FunctionId],
    follow: &dyn Fn(FunctionId) -> bool,
) -> Trace {
    let mut walk = Walk::new(module, Some(follow));
    for &root in roots {
        walk.reach(root);
    }
    walk.finish();
    Trace {
        reached: walk.reached,
        callers: walk.callers,
    }
}

struct Walk<'a> {
    /// Where the walk may go; `None` is everywhere.
    follow: Option<&'a dyn Fn(FunctionId) -> bool>,
    module: &'a Module,
    reached: Vec<bool>,
    /// The function each was first reached from, as [`Trace`] keeps it.
    callers: Vec<Option<FunctionId>>,
    /// The function whose body is being walked.
    current: Option<FunctionId>,
    /// First in, first out, so the walk goes breadth first.
    pending: VecDeque<FunctionId>,
    /// The hooks and requirements already followed.
    hooks: Vec<&'a str>,
    requirements: Vec<u32>,
}

impl<'a> Walk<'a> {
    fn new(module: &'a Module, follow: Option<&'a dyn Fn(FunctionId) -> bool>) -> Walk<'a> {
        Walk {
            follow,
            module,
            reached: vec![false; module.functions.len()],
            callers: vec![None; module.functions.len()],
            current: None,
            pending: VecDeque::new(),
            hooks: Vec::new(),
            requirements: Vec::new(),
        }
    }

    /// Walks every function reached, and every one they reach.
    fn finish(&mut self) {
        while let Some(id) = self.pending.pop_front() {
            self.current = Some(id);
            let module = self.module;
            self.block(&module.function(id).body);
        }
    }

    fn reach(&mut self, id: FunctionId) {
        if !std::mem::replace(&mut self.reached[id.0 as usize], true) {
            self.callers[id.0 as usize] = self.current;
            if self.follow.is_none_or(|follow| follow(id)) {
                self.pending.push_back(id);
            }
        }
    }

    fn requirement(&mut self, index: u32) {
        if self.requirements.contains(&index) {
            return;
        }
        self.requirements.push(index);
        if let Some(dispatch) = self.module.dispatch.get(index as usize) {
            for &(_, function) in &dispatch.table {
                self.reach(function);
            }
        }
    }

    fn hook(&mut self, name: &'a str) {
        if self.hooks.contains(&name) {
            return;
        }
        self.hooks.push(name);
        for hook in &self.module.operator_hooks {
            if hook.name == name {
                self.reach(hook.function);
            }
        }
    }

    fn block(&mut self, block: &'a Block) {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let(_, value) | Stmt::Expr(value) => self.expr(value),
                Stmt::Assign(place, value) => {
                    self.place(place);
                    self.expr(value);
                }
                Stmt::If(condition, then, otherwise) => {
                    self.expr(condition);
                    self.block(then);
                    self.block(otherwise);
                }
                Stmt::Loop(body) | Stmt::Defer(body) => self.block(body),
                Stmt::Return(value) => {
                    if let Some(value) = value {
                        self.expr(value);
                    }
                }
                Stmt::Break | Stmt::Continue => {}
            }
        }
    }

    fn place(&mut self, place: &'a Place) {
        match place {
            Place::Local(_) => {}
            Place::Field(base, _) => self.place(base),
            Place::Index(base, index) => {
                self.place(base);
                self.expr(index);
            }
        }
    }

    fn exprs(&mut self, exprs: &'a [Expr]) {
        for expr in exprs {
            self.expr(expr);
        }
    }

    /// Every kind is listed, so a new one has to say what it reaches.
    fn expr(&mut self, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::Const(_)
            | ExprKind::Null
            | ExprKind::Local(_)
            | ExprKind::TypeArg(_)
            | ExprKind::EmbeddedFile(_)
            | ExprKind::Unreachable
            | ExprKind::Error => {}
            ExprKind::Global(global) => {
                let init = self.module.globals[global.0 as usize].init;
                self.reach(init);
            }
            ExprKind::Function(function) => self.reach(*function),
            ExprKind::Call { callee, args } => {
                self.reach(*callee);
                self.exprs(args);
            }
            ExprKind::CallMutating {
                callee,
                place,
                args,
            } => {
                self.reach(*callee);
                self.place(place);
                self.exprs(args);
            }
            ExprKind::CallRequired {
                requirement, args, ..
            } => {
                self.requirement(requirement.0);
                self.exprs(args);
            }
            ExprKind::CallHook { hook, args } => {
                self.hook(hook);
                self.exprs(args);
            }
            ExprKind::MakeClosure { function, captures } => {
                self.reach(*function);
                self.exprs(captures);
            }
            ExprKind::CallValue { callee, args } => {
                self.expr(callee);
                self.exprs(args);
            }
            ExprKind::MakeRecord { fields, .. } => self.exprs(fields),
            ExprKind::MakeArray(items) => self.exprs(items),
            ExprKind::PrimOp(_, args) => self.exprs(args),
            ExprKind::GetField(value, _)
            | ExprKind::Coerce(value)
            | ExprKind::TypeTest(value, _)
            | ExprKind::Downcast(value)
            | ExprKind::MakeOk(value)
            | ExprKind::MakeFailure(value, _)
            | ExprKind::IsFailure(value)
            | ExprKind::UnwrapOk(value)
            | ExprKind::UnwrapFailure(value)
            | ExprKind::Propagate(value, _)
            | ExprKind::Escape(value, _) => self.expr(value),
            ExprKind::If(condition, then, otherwise) => {
                self.expr(condition);
                self.expr(then);
                self.expr(otherwise);
            }
            ExprKind::OrElse(value, fallback) | ExprKind::ContinueTrace(value, fallback) => {
                self.expr(value);
                self.expr(fallback);
            }
            ExprKind::Block(block, value) => {
                self.block(block);
                self.expr(value);
            }
            ExprKind::Panic(message, cause) => {
                self.expr(message);
                if let Some(cause) = cause {
                    self.expr(cause);
                }
            }
            ExprKind::Template(parts) => {
                for part in parts {
                    if let TemplatePart::Value(value) = part {
                        self.expr(value);
                    }
                }
            }
            ExprKind::Render(template, fillings) => {
                self.expr(template);
                for filling in fillings {
                    self.expr(&filling.value);
                }
            }
            ExprKind::Sql(parts) => {
                for part in parts {
                    match part {
                        SqlPart::Bind(value)
                        | SqlPart::Fragment(value)
                        | SqlPart::Identifier(value)
                        | SqlPart::Direction(value) => self.expr(value),
                        SqlPart::Text(_) | SqlPart::Placeholder(_) => {}
                    }
                }
            }
        }
    }
}
