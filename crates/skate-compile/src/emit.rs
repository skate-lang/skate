//! One function's instructions, from its IR body.
//!
//! A destination-driven tree walk: `expr_into(expr, d)` leaves the value
//! in register `d`. Locals have fixed registers (parameters, then
//! captures, then the rest); temporaries are allocated above them and
//! released after each statement. A local read straight into another
//! register is a `Move` at its last use and a `Copy` otherwise; a local
//! used as an operand is read in place.

use std::collections::HashSet;

use skate_bytecode::{
    Capture, CmpOp, Constant, Count, DecimalBits, Function, Hint, HookId, Kind, Konst, Location,
    Off, Op, Reg, RequirementId, Site, SlotId, Width,
};
use skate_semantics::ir::{
    self, Block, Const, Expr, ExprKind, FieldRef, LocalId, Place, PrimOp, SpanId, SqlPart, Stmt,
    TemplatePart, Test,
};
use skate_semantics::types::{Lit, TypeDeclId, TypeId, TypeKind};

use crate::liveness::{self, keys, root};
use crate::{Compiler, Substitution, float_width, int_width, tag};

pub(crate) fn function(
    c: &mut Compiler<'_>,
    f: &ir::Function,
    // The name renderings call it by, and the symbol a `native` body is
    // looked up under: `@skate.array.$Item[].length`.
    symbol: &str,
    substitution: &Substitution,
) -> Function {
    let mut regs = vec![u16::MAX; f.locals.len()];
    let mut next = 0u16;
    for &local in f.params.iter().chain(&f.captures) {
        regs[local.0 as usize] = next;
        next += 1;
    }
    for reg in regs.iter_mut().filter(|r| **r == u16::MAX) {
        *reg = next;
        next += 1;
    }
    let mut register_names = vec![String::new(); usize::from(next)];
    for (i, local) in f.locals.iter().enumerate() {
        register_names[usize::from(regs[i])] = local.name.clone();
    }
    let mutable_self = f
        .params
        .first()
        .map(|p| &f.locals[p.0 as usize])
        .is_some_and(|l| l.name == "self" && l.mutable);
    let file = c.file(f.file);
    let signature = c.signature(f, substitution);
    let mut function = Function {
        name: f.name.clone(),
        symbol: symbol.to_string(),
        file,
        params: f.params.len() as u16,
        captures: f.captures.len() as u16,
        frame_size: next,
        signature,
        mutable_self,
        ops: Vec::new(),
        source_map: Vec::new(),
        consts: 0..0,
        sites: 0..0,
        native: None,
        not_compiled: false,
        register_names,
    };
    if f.native {
        // The native's entry carries the signature its declaration has.
        let signature = function.signature.clone();
        function.native = Some(c.native(symbol, |_| signature));
        return function;
    }
    if f.poisoned {
        function.ops.push(Op::Unreachable {});
        function.not_compiled = true;
        return function;
    }
    let last_uses = if c.options.moves {
        liveness::last_uses(f)
    } else {
        HashSet::new()
    };
    let mut emitter = Emitter {
        c,
        f,
        substitution,
        regs,
        next,
        max: next,
        ops: Vec::new(),
        consts: Vec::new(),
        sites: Vec::new(),
        source_map: Vec::new(),
        span: None,
        mapped: None,
        loops: Vec::new(),
        last_uses,
        defers: Vec::new(),
    };
    for (i, &capture) in f.captures.iter().enumerate() {
        let d = emitter.reg(capture);
        emitter.push(Op::GetCapture {
            d,
            c: Capture(i as u16),
        });
    }
    emitter.block(&f.body);
    // A jump out of a block targets the instruction after it, and when
    // that block ends the function there is nothing there to land on:
    // valid code reaches this whenever every arm of a trailing `match`
    // returns, and the jump offset was then out of range, so the VM
    // refused the program as a compiler bug. The terminator is that
    // landing place, dead code when every path has already returned.
    let end = emitter.ops.len();
    let lands_past_the_end = emitter
        .ops
        .iter()
        .enumerate()
        .any(|(at, op)| op.jump_target(at) == Some(end));
    if lands_past_the_end || !emitter.ops.last().is_some_and(Op::ends_block) {
        emitter.push(Op::ReturnNull {});
    }
    let Emitter {
        ops,
        consts,
        sites,
        source_map,
        max,
        c,
        ..
    } = emitter;
    let start = c.code.constants.len() as u32;
    c.code.constants.extend(consts);
    function.consts = start..c.code.constants.len() as u32;
    let start = c.code.sites.len() as u32;
    c.code.sites.extend(sites);
    function.sites = start..c.code.sites.len() as u32;
    function.ops = ops;
    function.source_map = source_map;
    function.frame_size = max;
    function
}

struct Emitter<'c, 'a> {
    c: &'c mut Compiler<'a>,
    f: &'c ir::Function,
    substitution: &'c Substitution,
    regs: Vec<u16>,
    next: u16,
    max: u16,
    ops: Vec<Op>,
    consts: Vec<Constant>,
    sites: Vec<Location>,
    source_map: Vec<(u32, Location)>,
    /// The span of the expression being emitted, and the last one put in
    /// the source map.
    span: Option<SpanId>,
    mapped: Option<SpanId>,
    loops: Vec<LoopLabels>,
    last_uses: HashSet<usize>,
    /// For each block being emitted, its `defer`s so far, in order: each
    /// is emitted inline, newest first, wherever control leaves the
    /// block (its end, `return`, a propagated failure, `break` and
    /// `continue`).
    defers: Vec<Vec<Block>>,
}

struct LoopLabels {
    head: usize,
    breaks: Vec<usize>,
    /// How many blocks enclose the loop: `break` and `continue` run the
    /// `defer`s of the blocks inside it.
    depth: usize,
}

/// How an arithmetic or comparison operand type is handled.
#[derive(Clone, Copy, PartialEq)]
enum Num {
    S64,
    F64,
    Dec,
    Width(Width),
    Str,
    Bytes,
    Other,
}

impl Emitter<'_, '_> {
    // ---- registers, constants, instructions ----

    fn reg(&self, local: LocalId) -> Reg {
        Reg(self.regs[local.0 as usize])
    }

    fn temps(&mut self, count: u16) -> Reg {
        let first = self.next;
        self.next += count;
        self.max = self.max.max(self.next);
        Reg(first)
    }

    fn temp(&mut self) -> Reg {
        self.temps(1)
    }

    fn push(&mut self, op: Op) -> usize {
        if self.span != self.mapped
            && let Some(span) = self.span
        {
            let location = self.c.location(span, &self.f.name);
            if self
                .source_map
                .last()
                .is_none_or(|(_, last)| *last != location)
            {
                self.source_map.push((self.ops.len() as u32, location));
            }
            self.mapped = self.span;
        }
        self.ops.push(op);
        self.ops.len() - 1
    }

    /// A call, located at the name it's written with (`add` in
    /// `routes.add(…)`) rather than where its expression starts, so
    /// each call in a chain has its own line and column.
    ///
    /// What the call's expression emits after it (moving the result,
    /// writing a `mutable self` back) stays at the name too: those are
    /// part of the call, and a second entry for the expression's start
    /// would only grow the map.
    fn push_call(&mut self, op: Op, call: SpanId) -> usize {
        let Some(name) = self.c.module.call_name(call) else {
            return self.push(op);
        };
        let outer = self.span.replace(name);
        let at = self.push(op);
        self.span = outer;
        self.mapped = outer;
        at
    }

    fn constant(&mut self, constant: Constant) -> Konst {
        if let Some(i) = self.consts.iter().position(|c| *c == constant) {
            return Konst(i as u16);
        }
        self.consts.push(constant);
        Konst(self.consts.len() as u16 - 1)
    }

    fn site(&mut self, span: SpanId) -> Site {
        let location = self.c.location(span, &self.f.name);
        self.sites.push(location);
        Site(self.sites.len() as u16 - 1)
    }

    /// A jump whose target is set later with `patch`.
    fn jump(&mut self, op: Op) -> usize {
        self.push(op)
    }

    fn patch(&mut self, at: usize) {
        let target = self.ops.len();
        self.ops[at].set_jump(Off(target as i32 - at as i32 - 1));
    }

    fn jump_to(&mut self, target: usize) {
        let at = self.ops.len();
        self.push(Op::Jump {
            off: Off(target as i32 - at as i32 - 1),
        });
    }

    // ---- statements ----

    fn block(&mut self, block: &Block) {
        self.defers.push(Vec::new());
        for stmt in &block.stmts {
            let mark = self.next;
            self.stmt(stmt);
            self.next = mark;
        }
        self.end_block(block);
    }

    /// Runs the block's own `defer`s, newest first, unless it ended by
    /// leaving (which ran them already), and forgets them.
    fn end_block(&mut self, block: &Block) {
        let leaves = matches!(
            block.stmts.last(),
            Some(Stmt::Return(_) | Stmt::Break | Stmt::Continue)
        );
        if !leaves {
            let from = self.defers.len().saturating_sub(1);
            self.run_defers(from);
        }
        self.defers.pop();
    }

    /// Emits the pending `defer`s of every block from `from` inwards,
    /// newest first: what leaving them runs.
    fn run_defers(&mut self, from: usize) {
        let pending: Vec<Block> = self.defers[from.min(self.defers.len())..]
            .iter()
            .rev()
            .flat_map(|blocks| blocks.iter().rev().cloned())
            .collect();
        for deferred in &pending {
            let mark = self.next;
            self.block(deferred);
            self.next = mark;
        }
    }

    /// Whether leaving to a loop's head or end would skip a `defer`.
    fn defers_since(&self, depth: usize) -> bool {
        self.defers[depth.min(self.defers.len())..]
            .iter()
            .any(|blocks| !blocks.is_empty())
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let(local, value) | Stmt::Assign(Place::Local(local), value) => {
                let d = self.reg(*local);
                self.expr_into(value, d);
            }
            Stmt::Assign(place, value) => {
                let keys = self.keys(place);
                let v = self.temp();
                self.expr_into(value, v);
                self.store(place, &keys, v);
            }
            Stmt::Expr(value) => {
                let t = self.temp();
                self.expr_into(value, t);
            }
            // `if (done) { break }`, and a `while` loop's test (`break`
            // unless the condition holds): one jump out of the loop.
            Stmt::If(cond, then, otherwise)
                if !self.loops.is_empty()
                    && !self
                        .loops
                        .last()
                        .is_some_and(|l| self.defers_since(l.depth))
                    && ((otherwise.stmts.is_empty()
                        && matches!(then.stmts[..], [Stmt::Break]))
                        || (then.stmts.is_empty()
                            && matches!(otherwise.stmts[..], [Stmt::Break]))) =>
            {
                let r = self.operand(cond);
                let jump = if then.stmts.is_empty() {
                    Op::JumpIfFalse { r, off: Off(0) }
                } else {
                    Op::JumpIfTrue { r, off: Off(0) }
                };
                let at = self.jump(jump);
                if let Some(labels) = self.loops.last_mut() {
                    labels.breaks.push(at);
                }
            }
            Stmt::If(cond, then, otherwise) => {
                let r = self.operand(cond);
                let to_else = self.jump(Op::JumpIfFalse { r, off: Off(0) });
                self.block(then);
                if otherwise.stmts.is_empty() {
                    self.patch(to_else);
                } else {
                    let to_end = self.jump(Op::Jump { off: Off(0) });
                    self.patch(to_else);
                    self.block(otherwise);
                    self.patch(to_end);
                }
            }
            Stmt::Loop(body) => {
                let head = self.ops.len();
                self.loops.push(LoopLabels {
                    head,
                    breaks: Vec::new(),
                    depth: self.defers.len(),
                });
                self.block(body);
                self.jump_to(head);
                let labels = self.loops.pop().expect("pushed above");
                for at in labels.breaks {
                    self.patch(at);
                }
            }
            Stmt::Break => {
                if let Some(depth) = self.loops.last().map(|l| l.depth) {
                    self.run_defers(depth);
                }
                let at = self.jump(Op::Jump { off: Off(0) });
                if let Some(labels) = self.loops.last_mut() {
                    labels.breaks.push(at);
                }
            }
            Stmt::Continue => {
                if let Some(depth) = self.loops.last().map(|l| l.depth) {
                    self.run_defers(depth);
                }
                if let Some(head) = self.loops.last().map(|l| l.head) {
                    self.jump_to(head);
                }
            }
            // The value first, then the `defer`s, then the return: a
            // deferred statement sees the block as it was left.
            Stmt::Return(Some(value)) => {
                let r = self.temp();
                self.expr_into(value, r);
                self.run_defers(0);
                self.push(Op::Return { r });
            }
            Stmt::Return(None) => {
                self.run_defers(0);
                self.push(Op::ReturnNull {});
            }
            // Registered now, emitted where the block is left.
            Stmt::Defer(body) => {
                if let Some(blocks) = self.defers.last_mut() {
                    blocks.push(body.clone());
                }
            }
        }
    }

    /// A place's index keys, evaluated from the root outwards.
    fn keys(&mut self, place: &Place) -> Vec<Reg> {
        keys(place)
            .into_iter()
            .map(|key| self.operand(key))
            .collect()
    }

    /// Writes `v` into a place within a local: take the containers on
    /// the way down (so each is unique), set the innermost part, and put
    /// them back on the way up.
    fn store(&mut self, place: &Place, keys: &[Reg], v: Reg) {
        let mut steps = Vec::new();
        let mut current = place;
        let mut key_index = keys.len();
        loop {
            match current {
                Place::Local(_) => break,
                Place::Field(base, field) => {
                    steps.push(Step::Field(field.clone()));
                    current = base;
                }
                Place::Index(base, _) => {
                    key_index -= 1;
                    steps.push(Step::Index(keys[key_index]));
                    current = base;
                }
            }
        }
        steps.reverse();
        let root = self.reg(root(place));
        if steps.is_empty() {
            self.push(Op::Move { d: root, a: v });
            return;
        }
        let mut containers = vec![root];
        for step in &steps[..steps.len() - 1] {
            let from = *containers.last().expect("the root");
            let d = self.temp();
            let op = match step {
                Step::Field(field) => self.take_field(d, from, field),
                Step::Index(k) => Op::IndexTake { d, a: from, k: *k },
            };
            self.push(op);
            containers.push(d);
        }
        let mut value = v;
        for (step, &container) in steps.iter().zip(&containers).rev() {
            let op = match step {
                Step::Field(field) => self.set_field(container, field, value),
                Step::Index(k) => Op::IndexSet {
                    a: container,
                    k: *k,
                    v: value,
                },
            };
            self.push(op);
            value = container;
        }
    }

    fn take_field(&mut self, d: Reg, a: Reg, field: &FieldRef) -> Op {
        Op::TakeField {
            d,
            a,
            f: self.c.field(&field.name),
            h: hint(field),
        }
    }

    fn set_field(&mut self, a: Reg, field: &FieldRef, v: Reg) -> Op {
        Op::SetField {
            a,
            f: self.c.field(&field.name),
            h: hint(field),
            v,
        }
    }

    // ---- expressions ----

    /// The register holding an expression's value: a local's own
    /// register, or a temporary it's computed into.
    fn operand(&mut self, expr: &Expr) -> Reg {
        if let ExprKind::Local(local) = expr.kind {
            return self.reg(local);
        }
        let t = self.temp();
        self.expr_into(expr, t);
        t
    }

    /// Arguments in a fresh window of at least `min` registers.
    fn window(&mut self, args: &[Expr], min: u16) -> Reg {
        let base = self.temps((args.len() as u16).max(min));
        for (i, arg) in args.iter().enumerate() {
            self.expr_into(arg, Reg(base.0 + i as u16));
        }
        base
    }

    fn result(&mut self, base: Reg, d: Reg) {
        if base != d {
            self.push(Op::Move { d, a: base });
        }
    }

    /// Calls the native `name` with the value in `a` and the type `ty`,
    /// into `d`: a record shape's test (`shape_test`) and read
    /// (`shape_read`), on a value only the running program can look at.
    fn shape_native(&mut self, name: &str, a: Reg, ty: TypeId, d: Reg) {
        let base = self.temps(2);
        self.push(Op::Copy { d: base, a });
        let constant = self.c.constant_type(ty, self.substitution);
        let k = self.constant(constant);
        self.push(Op::LoadConst {
            d: Reg(base.0 + 1),
            k,
        });
        let n = skate_bytecode::NativeId(self.c.builtin_native(name));
        self.push(Op::CallNative {
            base,
            n,
            count: Count(2),
        });
        self.result(base, d);
    }

    /// Whether a value of type `from`, narrowed to `to`, may be a `Json`
    /// that a passed shape test reads as a record: `to` has no `Json` in
    /// it, so a `Json` that passed has to become one. A type variable's
    /// value may be a `Json` too.
    fn reads_json(&self, from: TypeId, to: TypeId) -> bool {
        let json = |ty: TypeId, variables: bool| {
            let types = &self.c.types;
            types.members(ty).iter().any(|&m| match types.kind(m) {
                TypeKind::Named(decl, _) => Some(*decl) == types.json_decl,
                TypeKind::Param(_) => variables,
                _ => false,
            })
        };
        let from = match self.c.types.kind(from) {
            TypeKind::Result(value, _) => *value,
            _ => from,
        };
        let shape = self
            .c
            .types
            .members(to)
            .iter()
            .any(|&m| matches!(self.c.types.kind(m), TypeKind::Record(_)));
        shape && json(from, true) && !json(to, false)
    }

    fn expr_into(&mut self, expr: &Expr, d: Reg) {
        let outer = self.span.replace(expr.span);
        self.expr(expr, d);
        self.span = outer;
    }

    fn expr(&mut self, expr: &Expr, d: Reg) {
        match &expr.kind {
            ExprKind::Const(constant) => self.constant_into(constant, expr.ty, d),
            ExprKind::Null => {
                self.push(Op::LoadNull { d });
            }
            ExprKind::Local(local) => {
                let a = self.reg(*local);
                if a != d {
                    if self.last_uses.contains(&liveness::key(expr)) {
                        self.push(Op::Move { d, a });
                    } else {
                        self.push(Op::Copy { d, a });
                    }
                }
            }
            ExprKind::Global(global) => {
                self.push(Op::LoadGlobal {
                    d,
                    g: skate_bytecode::GlobalId(global.0),
                });
            }
            ExprKind::Function(function) => {
                let f = self.c.callee(*function, Vec::new());
                self.push(Op::MakeClosure { base: d, f });
            }
            ExprKind::MakeRecord { tag: decl, fields } => {
                let t = match decl {
                    Some(decl) => tag(*decl),
                    None => self.c.shape(expr.ty),
                };
                let base = self.window(fields, 1);
                self.push(Op::MakeRecord { d, t, base });
            }
            ExprKind::GetField(value, field) => {
                let a = self.operand(value);
                let f = self.c.field(&field.name);
                self.push(Op::GetField {
                    d,
                    a,
                    f,
                    h: hint(field),
                });
            }
            ExprKind::MakeArray(items) => {
                let base = self.window(items, 1);
                self.push(Op::MakeArray {
                    d,
                    base,
                    count: Count(items.len() as u16),
                });
            }
            ExprKind::Call { callee, args } => {
                let type_args = args
                    .iter()
                    .filter_map(|a| match a.kind {
                        ExprKind::TypeArg(ty) => Some(self.c.type_desc(ty, self.substitution)),
                        _ => None,
                    })
                    .collect();
                let f = self.c.callee(*callee, type_args);
                let base = self.window(args, 1);
                self.push_call(Op::Call { base, f }, expr.span);
                self.result(base, d);
            }
            ExprKind::CallMutating {
                callee,
                place,
                args,
            } => {
                let f = self.c.callee(*callee, Vec::new());
                let base = self.temps((args.len() as u16).max(2));
                // A receiver read from the binding it's written back to
                // moves, so the callee changes it in place. It's read
                // last; reading it has no effect of its own.
                let moved = matches!(place, Place::Local(l)
                    if matches!(args.first().map(|a| &a.kind), Some(ExprKind::Local(r)) if r == l));
                for (i, arg) in args.iter().enumerate().skip(usize::from(moved)) {
                    self.expr_into(arg, Reg(base.0 + i as u16));
                }
                if moved && let Place::Local(local) = place {
                    let a = self.reg(*local);
                    self.push(Op::Move { d: base, a });
                }
                self.push_call(Op::Call { base, f }, expr.span);
                let keys = self.keys(place);
                self.store(place, &keys, Reg(base.0 + 1));
                self.result(base, d);
            }
            ExprKind::CallRequired {
                requirement,
                args,
                place,
            } => {
                // A `mutable self` provider leaves its final `self` beside
                // the result, as `CallMutating`'s callee does.
                let base = self.window(args, if place.is_some() { 2 } else { 1 });
                self.push_call(
                    Op::CallRequired {
                        base,
                        req: RequirementId(requirement.0 as u16),
                        count: Count(args.len() as u16),
                    },
                    expr.span,
                );
                if let Some(place) = place {
                    let keys = self.keys(place);
                    self.store(place, &keys, Reg(base.0 + 1));
                }
                self.result(base, d);
            }
            ExprKind::CallHook { hook, args } => {
                let hook = HookId(self.c.hook(hook));
                let base = self.window(args, 1);
                self.push(Op::CallHook {
                    base,
                    hook,
                    count: Count(args.len() as u16),
                });
                self.result(base, d);
            }
            ExprKind::CallValue { callee, args } => {
                let c = self.temp();
                self.expr_into(callee, c);
                let base = self.window(args, 1);
                self.push_call(
                    Op::CallClosure {
                        c,
                        base,
                        count: Count(args.len() as u16),
                    },
                    expr.span,
                );
                self.result(base, d);
            }
            ExprKind::MakeClosure { function, captures } => {
                let f = self.c.lambda(*function, self.substitution);
                let base = self.temps(1 + captures.len() as u16);
                for (i, capture) in captures.iter().enumerate() {
                    self.expr_into(capture, Reg(base.0 + 1 + i as u16));
                }
                self.push(Op::MakeClosure { base, f });
                self.result(base, d);
            }
            ExprKind::PrimOp(op, args) => self.prim_op(*op, args, expr.ty, d),
            ExprKind::Coerce(value) => self.expr_into(value, d),
            // From a `Result` to one of its sides: unwrap that side.
            ExprKind::Downcast(value) => match self.result_side(value.ty, expr.ty) {
                Some(error_side) => {
                    let a = self.operand(value);
                    if error_side {
                        self.push(Op::UnwrapFailure { d, a });
                    } else {
                        self.push(Op::UnwrapOk { d, a });
                        if self.reads_json(value.ty, expr.ty) {
                            self.shape_native("shape_read", d, expr.ty, d);
                        }
                    }
                }
                None if self.reads_json(value.ty, expr.ty) => {
                    let a = self.operand(value);
                    self.shape_native("shape_read", a, expr.ty, d);
                }
                None => self.expr_into(value, d),
            },
            ExprKind::TypeTest(value, test) if self.test_side(value.ty, test).is_some() => {
                let error_side = self.test_side(value.ty, test) == Some(true);
                let a = self.operand(value);
                // A failure is never a success value, and vice versa.
                let failed = self.temp();
                self.push(Op::IsFailure { d: failed, a });
                let skip = if error_side {
                    Op::JumpIfFalse {
                        r: failed,
                        off: Off(0),
                    }
                } else {
                    Op::JumpIfTrue {
                        r: failed,
                        off: Off(0),
                    }
                };
                self.push(Op::LoadBool { d, value: false });
                let to_end = self.jump(skip);
                let side = self.temp();
                if error_side {
                    self.push(Op::UnwrapFailure { d: side, a });
                } else {
                    self.push(Op::UnwrapOk { d: side, a });
                }
                let op = match test {
                    Test::Shape(ty) => {
                        self.shape_native("shape_test", side, *ty, d);
                        self.patch(to_end);
                        return;
                    }
                    // `Json` is a native type: its values aren't records.
                    Test::Tag(decl) if Some(*decl) == self.c.types.json_decl => Op::IsKind {
                        d,
                        a: side,
                        kind: Kind::Json,
                    },
                    Test::Tag(decl) => Op::IsTag {
                        d,
                        a: side,
                        t: tag(*decl),
                    },
                    Test::Null => Op::IsNull { d, a: side },
                    Test::NotNull => Op::IsNotNull { d, a: side },
                    // The success side of a `Result<void, …>` holds no
                    // value to test: not failing is all `void =>` asks.
                    // (`void` has no kind, and was tested as a function.)
                    Test::Kind(ty) if self.is_void(*ty) => Op::LoadBool { d, value: true },
                    Test::Kind(ty) => Op::IsKind {
                        d,
                        a: side,
                        kind: self.kind(*ty),
                    },
                };
                self.push(op);
                self.patch(to_end);
            }
            ExprKind::If(cond, then, otherwise) => {
                let r = self.operand(cond);
                let to_else = self.jump(Op::JumpIfFalse { r, off: Off(0) });
                self.expr_into(then, d);
                let to_end = self.jump(Op::Jump { off: Off(0) });
                self.patch(to_else);
                self.expr_into(otherwise, d);
                self.patch(to_end);
            }
            ExprKind::OrElse(value, fallback) => {
                self.expr_into(value, d);
                let t = self.temp();
                self.push(Op::IsNull { d: t, a: d });
                let to_end = self.jump(Op::JumpIfFalse { r: t, off: Off(0) });
                self.expr_into(fallback, d);
                self.patch(to_end);
            }
            ExprKind::Block(block, value) => {
                self.defers.push(Vec::new());
                for stmt in &block.stmts {
                    self.stmt(stmt);
                }
                self.expr_into(value, d);
                let from = self.defers.len() - 1;
                self.run_defers(from);
                self.defers.pop();
            }
            ExprKind::Panic(message, None) => {
                let r = self.operand(message);
                self.push(Op::Panic { r });
            }
            ExprKind::Panic(message, Some(cause)) => {
                let r = self.operand(message);
                let c = self.operand(cause);
                self.push(Op::PanicWithCause { r, c });
            }
            ExprKind::TypeTest(value, test) => {
                let a = self.operand(value);
                let op = match test {
                    Test::Shape(ty) => {
                        self.shape_native("shape_test", a, *ty, d);
                        return;
                    }
                    // `Json` is a native type: its values aren't records.
                    Test::Tag(decl) if Some(*decl) == self.c.types.json_decl => Op::IsKind {
                        d,
                        a,
                        kind: Kind::Json,
                    },
                    Test::Tag(decl) => Op::IsTag {
                        d,
                        a,
                        t: tag(*decl),
                    },
                    Test::Null => Op::IsNull { d, a },
                    Test::NotNull => Op::IsNotNull { d, a },
                    Test::Kind(ty) => Op::IsKind {
                        d,
                        a,
                        kind: self.kind(*ty),
                    },
                };
                self.push(op);
            }
            ExprKind::MakeOk(value) => {
                let a = self.operand(value);
                self.push(Op::MakeOk { d, a });
            }
            ExprKind::MakeFailure(value, span) => {
                let a = self.operand(value);
                let site = self.site(*span);
                self.push(Op::MakeFailure { d, a, site });
            }
            ExprKind::IsFailure(value) => {
                let a = self.operand(value);
                self.push(Op::IsFailure { d, a });
            }
            ExprKind::UnwrapOk(value) => {
                let a = self.operand(value);
                self.push(Op::UnwrapOk { d, a });
            }
            ExprKind::UnwrapFailure(value) => {
                let a = self.operand(value);
                self.push(Op::UnwrapFailure { d, a });
            }
            ExprKind::Template(parts) => self.template_into(parts, d),
            ExprKind::Render(template, values) => {
                let t = self.temp();
                self.expr_into(template, t);
                let query = matches!(self.c.types.kind(expr.ty), TypeKind::Sql(_));
                for filling in values {
                    let v = self.operand(&filling.value);
                    // A query's placeholder takes a value, not text, so
                    // what fills it is bound and carries its type.
                    if query {
                        let ty = self.c.type_desc(filling.value.ty, self.substitution);
                        let k = self.constant(Constant::Fill {
                            name: filling.name.clone(),
                            ty,
                        });
                        self.push(Op::SqlFill { t, k, v });
                        continue;
                    }
                    let k = self.constant(Constant::Str(filling.name.clone()));
                    if filling.markup {
                        self.push(Op::TemplateFillMarkup { t, k, v });
                    } else {
                        self.push(Op::TemplateFill { t, k, v });
                    }
                }
                // Every placeholder filled: text or markup. (`fill` may
                // leave some.)
                let finished = match self.c.types.kind(expr.ty) {
                    TypeKind::Text(params) | TypeKind::Html(params) => {
                        *params == self.c.types.empty_record
                    }
                    _ => false,
                };
                if finished {
                    self.push(Op::TemplateFinish { d, a: t });
                } else {
                    self.push(Op::Move { d, a: t });
                }
            }
            ExprKind::Sql(parts) => {
                self.push(Op::SqlNew { d });
                for part in parts {
                    match part {
                        SqlPart::Text(text) => {
                            let k = self.constant(Constant::Str(text.clone()));
                            self.push(Op::SqlText { d, k });
                        }
                        SqlPart::Placeholder(name) => {
                            let k = self.constant(Constant::Str(name.clone()));
                            self.push(Op::SqlSlot { d, k });
                        }
                        SqlPart::Bind(value) => {
                            let a = self.operand(value);
                            let ty = self.c.constant_type(value.ty, self.substitution);
                            let t = self.constant(ty);
                            self.push(Op::SqlBind { d, a, t });
                        }
                        SqlPart::Fragment(value)
                        | SqlPart::Identifier(value)
                        | SqlPart::Direction(value) => {
                            let a = self.operand(value);
                            self.push(match part {
                                SqlPart::Fragment(_) => Op::SqlAppend { d, a },
                                SqlPart::Identifier(_) => Op::SqlIdentifier { d, a },
                                _ => Op::SqlDirection { d, a },
                            });
                        }
                    }
                }
            }
            ExprKind::Escape(value, slot) => {
                let a = self.operand(value);
                let s = SlotId(self.c.slot(slot));
                self.push(Op::Escape { d, a, s });
            }
            ExprKind::ContinueTrace(value, from) => {
                self.expr_into(value, d);
                let from = self.operand(from);
                self.push(Op::ContinueTrace { r: d, from });
            }
            ExprKind::Propagate(value, span) => {
                let r = self.temp();
                self.expr_into(value, r);
                let site = self.site(*span);
                self.push(Op::AppendTrace { r, site });
                self.run_defers(0);
                self.push(Op::Return { r });
            }
            ExprKind::TypeArg(ty) => {
                let constant = self.c.constant_type(*ty, self.substitution);
                let k = self.constant(constant);
                self.push(Op::LoadConst { d, k });
            }
            ExprKind::EmbeddedFile(index) => {
                let k = self.constant(Constant::Embedded(*index));
                self.push(Op::LoadConst { d, k });
            }
            ExprKind::Unreachable | ExprKind::Error => {
                self.push(Op::Unreachable {});
            }
        }
    }

    /// A template built part by part in `d`. A selection's variants are
    /// each built in a temporary, then added to it.
    fn template_into(&mut self, parts: &[TemplatePart], d: Reg) {
        self.push(Op::TemplateNew { d });
        for part in parts {
            match part {
                TemplatePart::Text(text) => {
                    let k = self.constant(Constant::Str(text.clone()));
                    self.push(Op::TemplateText { d, k });
                }
                TemplatePart::Value(value) => {
                    let a = self.operand(value);
                    self.push(Op::TemplateAppend { d, a });
                }
                TemplatePart::Placeholder(name, slot) => {
                    let k = self.constant(Constant::Str(name.clone()));
                    let s = match slot {
                        Some(slot) => SlotId(self.c.slot(slot)),
                        None => SlotId::NONE,
                    };
                    self.push(Op::TemplateSlot { d, k, s });
                }
                TemplatePart::Format {
                    name,
                    slot,
                    locale,
                    number,
                } => {
                    let k = self.constant(Constant::Format {
                        name: name.clone(),
                        locale: locale.clone(),
                        number: *number,
                    });
                    let s = match slot {
                        Some(slot) => SlotId(self.c.slot(slot)),
                        None => SlotId::NONE,
                    };
                    self.push(Op::TemplateFormat { d, k, s });
                }
                TemplatePart::Wrap(name, parts) => {
                    let a = self.temp();
                    self.template_into(parts, a);
                    let k = self.constant(Constant::Str(name.clone()));
                    self.push(Op::TemplateWrap { d, k, a });
                }
                TemplatePart::Select(selection) => {
                    let k = self.constant(Constant::Selection {
                        locale: selection.locale.clone(),
                        selectors: selection.selectors.clone(),
                    });
                    self.push(Op::TemplateSelect { d, k });
                    let a = self.temp();
                    for variant in &selection.variants {
                        self.template_into(&variant.parts, a);
                        let k = self.constant(Constant::Keys(variant.keys.clone()));
                        self.push(Op::TemplateVariant { d, k, a });
                    }
                }
            }
        }
    }

    fn constant_into(&mut self, constant: &Const, ty: TypeId, d: Reg) {
        let num = self.num(ty);
        match constant {
            Const::Bool(value) => {
                self.push(Op::LoadBool { d, value: *value });
            }
            Const::String(text) => {
                let k = self.constant(Constant::Str(text.clone()));
                self.push(Op::LoadConst { d, k });
            }
            Const::Int {
                negative,
                magnitude,
            } => {
                let value = if *negative {
                    -(*magnitude as i128)
                } else {
                    *magnitude as i128
                };
                let constant = match num {
                    Num::F64 | Num::Width(Width::F32 | Width::F64) => Constant::Float(value as f64),
                    Num::Dec | Num::Width(Width::Decimal) => {
                        let text = value.to_string();
                        Constant::Decimal(DecimalBits::parse(&text).expect("checked range"))
                    }
                    _ => match i32::try_from(value) {
                        Ok(small) => {
                            self.push(Op::LoadInt { d, value: small });
                            return;
                        }
                        Err(_) => match i64::try_from(value) {
                            Ok(v) => Constant::Int(v),
                            // A `u64` past `i64::MAX`, as bits.
                            Err(_) => Constant::Int(value as u64 as i64),
                        },
                    },
                };
                let k = self.constant(constant);
                self.push(Op::LoadConst { d, k });
            }
            Const::Fraction(text) => {
                let constant = match num {
                    Num::F64 | Num::Width(Width::F32 | Width::F64) => {
                        Constant::Float(text.parse().unwrap_or(f64::NAN))
                    }
                    _ => Constant::Decimal(DecimalBits::parse(text).expect("checked range")),
                };
                let k = self.constant(constant);
                self.push(Op::LoadConst { d, k });
            }
        }
    }

    fn prim_op(&mut self, op: PrimOp, args: &[Expr], ty: TypeId, d: Reg) {
        match op {
            PrimOp::And | PrimOp::Or => {
                self.expr_into(&args[0], d);
                let jump = if op == PrimOp::And {
                    Op::JumpIfFalse { r: d, off: Off(0) }
                } else {
                    Op::JumpIfTrue { r: d, off: Off(0) }
                };
                let to_end = self.jump(jump);
                self.expr_into(&args[1], d);
                self.patch(to_end);
                return;
            }
            PrimOp::Iterate
            | PrimOp::IteratorDone
            | PrimOp::IteratorNext
            | PrimOp::MapFromRecord
            | PrimOp::MapEntries
            | PrimOp::BytesFromText
            | PrimOp::TextFromBytes
            | PrimOp::SetFrom
            | PrimOp::TemplateJoin
            | PrimOp::SqlJoin => {
                let name = match op {
                    PrimOp::Iterate => "iterate",
                    PrimOp::IteratorDone => "iterator_done",
                    PrimOp::IteratorNext => "iterator_next",
                    PrimOp::MapFromRecord => "map_from_record",
                    PrimOp::BytesFromText => "bytes_from_text",
                    PrimOp::TextFromBytes => "text_from_bytes",
                    PrimOp::MapEntries => "map_entries",
                    PrimOp::TemplateJoin => "template_join",
                    PrimOp::SqlJoin => "sql_join",
                    _ => "set_from",
                };
                let n = skate_bytecode::NativeId(self.c.builtin_native(name));
                let base = self.window(args, 1);
                self.push(Op::CallNative {
                    base,
                    n,
                    count: Count(args.len() as u16),
                });
                self.result(base, d);
                return;
            }
            _ => {}
        }
        let operands: Vec<Reg> = args.iter().map(|a| self.operand(a)).collect();
        let num = args.first().map_or(Num::Other, |a| self.num(a.ty));
        let (a, b) = (operands[0], operands.get(1).copied().unwrap_or(operands[0]));
        let op = match op {
            PrimOp::Add
            | PrimOp::Subtract
            | PrimOp::Multiply
            | PrimOp::Divide
            | PrimOp::Remainder => arithmetic(op, num, d, a, b),
            PrimOp::ToText => Op::ToText {
                d,
                a,
                w: self.width(args[0].ty).unwrap_or(Width::S64),
            },
            PrimOp::Negate => match num {
                Num::S64 => Op::NegS64 { d, a },
                Num::F64 => Op::NegF64 { d, a },
                Num::Dec => Op::NegDec { d, a },
                Num::Width(w) => Op::NegW { d, a, w },
                _ => Op::Unreachable {},
            },
            PrimOp::Less | PrimOp::LessEqual | PrimOp::Greater | PrimOp::GreaterEqual => {
                let cmp = match op {
                    PrimOp::Less => CmpOp::Lt,
                    PrimOp::LessEqual => CmpOp::Le,
                    PrimOp::Greater => CmpOp::Gt,
                    _ => CmpOp::Ge,
                };
                compare(cmp, num, d, a, b)
            }
            PrimOp::Equal => Op::Eq { d, a, b },
            PrimOp::NotEqual => Op::Ne { d, a, b },
            PrimOp::Length => Op::ArrayLen { d, a },
            PrimOp::Element => Op::ArrayElement { d, a, i: b },
            PrimOp::Get => Op::IndexGet { d, a, k: b },
            PrimOp::Convert => {
                let target = match self.c.types.kind(ty) {
                    TypeKind::Result(value, _) => *value,
                    _ => ty,
                };
                match (self.width(args[0].ty), self.width(target)) {
                    (Some(from), Some(to)) => Op::Convert { d, a, from, to },
                    _ => Op::Unreachable {},
                }
            }
            _ => Op::Unreachable {},
        };
        self.push(op);
    }

    // ---- types ----

    fn num(&self, ty: TypeId) -> Num {
        let types = &self.c.types;
        let kind = match types.kind(ty) {
            TypeKind::Union(members) => members
                .iter()
                .map(|&m| types.kind(m))
                .find(|k| !matches!(k, TypeKind::Null))
                .unwrap_or(&TypeKind::Null),
            kind => kind,
        };
        match kind {
            TypeKind::Int(skate_semantics::types::IntKind::S64) => Num::S64,
            TypeKind::Int(k) => Num::Width(int_width(*k)),
            TypeKind::Float(skate_semantics::types::FloatKind::F64) => Num::F64,
            TypeKind::Float(k) => Num::Width(float_width(*k)),
            TypeKind::Decimal => Num::Dec,
            TypeKind::Literal(Lit::Int { .. }) => Num::S64,
            TypeKind::Text(_) | TypeKind::Html(_) | TypeKind::Literal(Lit::String(_)) => Num::Str,
            TypeKind::Bytes => Num::Bytes,
            _ => Num::Other,
        }
    }

    /// For a value of a `Result` type: whether `target` is its error
    /// side (`Some(true)`) or its success side (`Some(false)`).
    fn result_side(&mut self, result: TypeId, target: TypeId) -> Option<bool> {
        let TypeKind::Result(_, error) = *self.c.types.kind(result) else {
            return None;
        };
        // Either direction: an arm may narrow to one member of the error
        // union (`error: DecodeError`) or widen to a requirement every
        // member implements (`error: Error`). And by family, as
        // `test_side` decides the test: `r is HttpError` on
        // `Result<Post, NotFound | Broken>` is about the error side when
        // any member is an `HttpError`, though neither type fits the
        // other. The two must agree, or a passed test unwraps the side
        // it didn't test.
        let on_error = self.c.types.fits(target, error)
            || self.c.types.fits(error, target)
            || self.c.types.members(target).iter().any(|&t| {
                let TypeKind::Named(tested, _) = *self.c.types.kind(t) else {
                    return false;
                };
                self.related_to_error(error, tested)
            });
        Some(on_error && !self.c.types.is_error(target))
    }

    /// Whether a member of the error union `error` is the named type
    /// `decl`, extends it, or is extended by it.
    fn related_to_error(&self, error: TypeId, decl: TypeDeclId) -> bool {
        self.c.types.members(error).iter().any(|&m| {
            matches!(self.c.types.kind(m), TypeKind::Named(d, _)
                if *d == decl
                    || self.c.types.decl(*d).ancestors.contains(&decl)
                    || self.c.types.decl(decl).ancestors.contains(d))
        })
    }

    /// For a type test on a value of a `Result` type: which side it
    /// tests.
    fn test_side(&mut self, result: TypeId, test: &Test) -> Option<bool> {
        let TypeKind::Result(_, error) = *self.c.types.kind(result) else {
            return None;
        };
        Some(match test {
            Test::Tag(decl) => self.related_to_error(error, *decl),
            _ => false,
        })
    }

    fn width(&self, ty: TypeId) -> Option<Width> {
        match self.num(ty) {
            Num::S64 => Some(Width::S64),
            Num::F64 => Some(Width::F64),
            Num::Dec => Some(Width::Decimal),
            Num::Width(w) => Some(w),
            _ => None,
        }
    }

    fn is_void(&self, ty: TypeId) -> bool {
        matches!(self.c.types.kind(ty), TypeKind::Void)
    }

    fn kind(&self, ty: TypeId) -> Kind {
        match self.c.types.kind(ty) {
            TypeKind::Bool | TypeKind::Literal(Lit::Bool(_)) => Kind::Bool,
            TypeKind::Int(_) | TypeKind::Literal(Lit::Int { .. }) => Kind::Int,
            TypeKind::Float(_) => Kind::Float,
            TypeKind::Decimal => Kind::Decimal,
            TypeKind::Text(_) | TypeKind::Literal(Lit::String(_)) => Kind::String,
            TypeKind::Array(_) => Kind::Array,
            TypeKind::Map(..) => Kind::Map,
            TypeKind::Set(_) => Kind::Set,
            TypeKind::Bytes => Kind::Bytes,
            _ => Kind::Function,
        }
    }
}

/// One step of a place below its root.
enum Step {
    Field(FieldRef),
    Index(Reg),
}

fn hint(field: &FieldRef) -> Hint {
    Hint(u8::try_from(field.index).unwrap_or(u8::MAX))
}

fn arithmetic(op: PrimOp, num: Num, d: Reg, a: Reg, b: Reg) -> Op {
    match (op, num) {
        (PrimOp::Add, Num::Str) => Op::ConcatStr { d, a, b },
        (PrimOp::Add, Num::Bytes) => Op::ConcatBytes { d, a, b },
        (PrimOp::Add, Num::S64) => Op::AddS64 { d, a, b },
        (PrimOp::Subtract, Num::S64) => Op::SubS64 { d, a, b },
        (PrimOp::Multiply, Num::S64) => Op::MulS64 { d, a, b },
        (PrimOp::Divide, Num::S64) => Op::DivS64 { d, a, b },
        (PrimOp::Remainder, Num::S64) => Op::RemS64 { d, a, b },
        (PrimOp::Add, Num::F64) => Op::AddF64 { d, a, b },
        (PrimOp::Subtract, Num::F64) => Op::SubF64 { d, a, b },
        (PrimOp::Multiply, Num::F64) => Op::MulF64 { d, a, b },
        (PrimOp::Divide, Num::F64) => Op::DivF64 { d, a, b },
        (PrimOp::Remainder, Num::F64) => Op::RemF64 { d, a, b },
        (PrimOp::Add, Num::Dec) => Op::AddDec { d, a, b },
        (PrimOp::Subtract, Num::Dec) => Op::SubDec { d, a, b },
        (PrimOp::Multiply, Num::Dec) => Op::MulDec { d, a, b },
        (PrimOp::Divide, Num::Dec) => Op::DivDec { d, a, b },
        (PrimOp::Remainder, Num::Dec) => Op::RemDec { d, a, b },
        (PrimOp::Add, Num::Width(w)) => Op::AddW { d, a, b, w },
        (PrimOp::Subtract, Num::Width(w)) => Op::SubW { d, a, b, w },
        (PrimOp::Multiply, Num::Width(w)) => Op::MulW { d, a, b, w },
        (PrimOp::Divide, Num::Width(w)) => Op::DivW { d, a, b, w },
        (PrimOp::Remainder, Num::Width(w)) => Op::RemW { d, a, b, w },
        _ => Op::Unreachable {},
    }
}

fn compare(op: CmpOp, num: Num, d: Reg, a: Reg, b: Reg) -> Op {
    match num {
        Num::S64 => Op::CmpS64 { d, a, b, op },
        Num::F64 => Op::CmpF64 { d, a, b, op },
        Num::Dec => Op::CmpDec { d, a, b, op },
        Num::Str => Op::CmpStr { d, a, b, op },
        Num::Width(w) => match op {
            CmpOp::Lt => Op::LtW { d, a, b, w },
            CmpOp::Le => Op::LeW { d, a, b, w },
            CmpOp::Gt => Op::GtW { d, a, b, w },
            CmpOp::Ge => Op::GeW { d, a, b, w },
        },
        Num::Bytes | Num::Other => Op::Unreachable {},
    }
}
