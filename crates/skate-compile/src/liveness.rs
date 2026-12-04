//! Last uses: which reads of a local are the last before it's written
//! again or the function ends, on every path. The emitter moves the value
//! out there instead of copying it, so a value changed in a loop
//! (`items[i] = v`, `total = add(total, x)`) stays unique and is changed
//! in place rather than copied each time.
//!
//! A backwards pass over the structured body. A loop is analysed to a
//! fixed point first (a local read anywhere in it is live across the
//! whole loop unless written before the read), then once more to mark.
//! Reads are identified by their node's address, which is stable while
//! the function is compiled.

use std::collections::{BTreeSet, HashSet};

use crate::emit::find_builtin_native;

use skate_semantics::ir::{
    Block, Expr, ExprKind, Function, LocalId, Place, PrimOp, SqlPart, Stmt, TemplatePart,
};

type Live = BTreeSet<LocalId>;

/// The reads of locals that are last uses.
pub(crate) fn last_uses(function: &Function) -> HashSet<usize> {
    // A deferred statement runs at a block's exits, after what looks
    // like a local's last use, so a local it reads is never moved out:
    // a first pass finds them.
    let mut finding = Pass {
        marks: HashSet::new(),
        loops: Vec::new(),
        marking: false,
        deferred: Live::new(),
    };
    finding.block(&function.body, Live::new());
    let mut pass = Pass {
        marks: HashSet::new(),
        loops: Vec::new(),
        marking: true,
        deferred: finding.deferred,
    };
    pass.block(&function.body, Live::new());
    pass.marks
}

struct Pass {
    marks: HashSet<usize>,
    /// For each enclosing loop: what's live at its head (where `continue`
    /// goes) and after it (where `break` goes).
    loops: Vec<(Live, Live)>,
    marking: bool,
    /// Locals a deferred statement reads: never moved out.
    deferred: Live,
}

pub(crate) fn key(expr: &Expr) -> usize {
    expr as *const Expr as usize
}

impl Pass {
    fn block(&mut self, block: &Block, after: Live) -> Live {
        let mut live = after;
        for stmt in block.stmts.iter().rev() {
            live = self.stmt(stmt, live);
        }
        live
    }

    fn stmt(&mut self, stmt: &Stmt, after: Live) -> Live {
        match stmt {
            Stmt::Let(local, value) => {
                let mut live = after;
                live.remove(local);
                self.expr(value, live)
            }
            Stmt::Assign(Place::Local(local), value) => {
                let mut live = after;
                live.remove(local);
                self.expr(value, live)
            }
            Stmt::Assign(place, value) => {
                // The keys are evaluated, then the value, then the store
                // reads the keys and the root. The root stays live: its
                // other parts are kept.
                let mut live = after;
                live.insert(root(place));
                let keys = keys(place);
                let live = self.read_in_place(&keys, live);
                let live = self.expr(value, live);
                self.evaluate_operands(&keys, live)
            }
            Stmt::Expr(value) => self.expr(value, after),
            Stmt::If(cond, then, otherwise) => {
                let mut live = self.block(then, after.clone());
                live.extend(self.block(otherwise, after));
                self.expr(cond, live)
            }
            Stmt::Loop(body) => self.loop_body(body, after),
            Stmt::Break => self
                .loops
                .last()
                .map(|(_, after)| after.clone())
                .unwrap_or_default(),
            Stmt::Continue => self
                .loops
                .last()
                .map(|(head, _)| head.clone())
                .unwrap_or_default(),
            Stmt::Return(Some(value)) => self.expr(value, Live::new()),
            Stmt::Return(None) => Live::new(),
            // Its reads happen at the block's exits; the locals it reads
            // are kept from moves altogether (`deferred`).
            Stmt::Defer(body) => {
                let marking = self.marking;
                self.marking = false;
                let read = self.block(body, Live::new());
                self.marking = marking;
                self.deferred.extend(read);
                after
            }
        }
    }

    fn loop_body(&mut self, body: &Block, after: Live) -> Live {
        let marking = self.marking;
        self.marking = false;
        let mut head = Live::new();
        loop {
            self.loops.push((head.clone(), after.clone()));
            let mut next = self.block(body, head.clone());
            self.loops.pop();
            next.extend(head.iter().copied());
            if next == head {
                break;
            }
            head = next;
        }
        self.marking = marking;
        self.loops.push((head.clone(), after));
        let live = self.block(body, head.clone());
        self.loops.pop();
        live.union(&head).copied().collect()
    }

    /// `left`, then maybe `right`.
    fn conditional(&mut self, left: &Expr, right: &Expr, after: Live) -> Live {
        let mut live = self.expr(right, after.clone());
        live.extend(after);
        self.expr(left, live)
    }

    /// Operands the emitter gives one instruction (`Emitter::operand`):
    /// each evaluated in order, except that a local is read in place, by
    /// the instruction, after every other operand is evaluated. A read
    /// there is never moved, but it keeps a read evaluated before it, in
    /// `xs[f(xs)]`, from being taken for the last.
    fn operands(&mut self, exprs: &[&Expr], after: Live) -> Live {
        let live = self.read_in_place(exprs, after);
        self.evaluate_operands(exprs, live)
    }

    /// The locals among `exprs`, read by the instruction they're given to.
    fn read_in_place(&mut self, exprs: &[&Expr], after: Live) -> Live {
        let locals: Vec<&Expr> = exprs.iter().copied().filter(|e| is_local(e)).collect();
        self.exprs_rev(&locals, after)
    }

    /// The operands among `exprs` that aren't locals, evaluated in order.
    fn evaluate_operands(&mut self, exprs: &[&Expr], after: Live) -> Live {
        let others: Vec<&Expr> = exprs.iter().copied().filter(|e| !is_local(e)).collect();
        self.exprs_rev(&others, after)
    }

    fn exprs_rev(&mut self, exprs: &[&Expr], after: Live) -> Live {
        let mut live = after;
        for expr in exprs.iter().rev() {
            live = self.expr(expr, live);
        }
        live
    }

    fn expr(&mut self, expr: &Expr, after: Live) -> Live {
        match &expr.kind {
            ExprKind::Local(local) => {
                let mut live = after;
                if !live.contains(local) && self.marking && !self.deferred.contains(local) {
                    self.marks.insert(key(expr));
                }
                live.insert(*local);
                live
            }
            // Only one branch runs.
            ExprKind::If(cond, then, otherwise) => {
                let mut live = self.expr(then, after.clone());
                live.extend(self.expr(otherwise, after));
                self.expr(cond, live)
            }
            // The right side may not run.
            ExprKind::OrElse(left, right) => self.conditional(left, right, after),
            ExprKind::PrimOp(PrimOp::And | PrimOp::Or, args) if args.len() == 2 => {
                self.conditional(&args[0], &args[1], after)
            }
            ExprKind::Block(block, value) => {
                let live = self.expr(value, after);
                self.block(block, live)
            }
            // Control leaves the function.
            ExprKind::Propagate(value, _) | ExprKind::Panic(value, None) => {
                self.expr(value, Live::new())
            }
            ExprKind::Panic(message, Some(cause)) => {
                self.operands(&[&**message, &**cause], Live::new())
            }
            ExprKind::CallMutating { place, args, .. }
            | ExprKind::CallRequired {
                place: Some(place),
                args,
                ..
            } => {
                // The final `self` is written back to the place, after
                // the call: its keys are evaluated then, and read with
                // the root by the store.
                let mut live = after;
                live.insert(root(place));
                let keys = keys(place);
                let live = self.operands(&keys, live);
                let args: Vec<&Expr> = args.iter().collect();
                self.exprs_rev(&args, live)
            }
            ExprKind::PrimOp(op, args) if find_builtin_native(*op).is_none() => {
                let args: Vec<&Expr> = args.iter().collect();
                self.operands(&args, after)
            }
            _ => {
                let children = children(expr);
                self.exprs_rev(&children, after)
            }
        }
    }
}

/// Whether `expr` reads a local, which `Emitter::operand` reads in place.
fn is_local(expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::Local(_))
}

/// The local a place writes into.
pub(crate) fn root(place: &Place) -> LocalId {
    match place {
        Place::Local(local) => *local,
        Place::Field(base, _) | Place::Index(base, _) => root(base),
    }
}

/// A place's index expressions, from the root outwards.
pub(crate) fn keys(place: &Place) -> Vec<&Expr> {
    match place {
        Place::Local(_) => Vec::new(),
        Place::Field(base, _) => keys(base),
        Place::Index(base, key) => {
            let mut keys = keys(base);
            keys.push(key);
            keys
        }
    }
}

/// An expression's operands, in the order they're evaluated.
pub(crate) fn children(expr: &Expr) -> Vec<&Expr> {
    match &expr.kind {
        ExprKind::MakeRecord { fields, .. } => fields.iter().collect(),
        ExprKind::MakeArray(items) => items.iter().collect(),
        ExprKind::Call { args, .. }
        | ExprKind::CallRequired { args, .. }
        | ExprKind::CallHook { args, .. }
        | ExprKind::CallMutating { args, .. }
        | ExprKind::PrimOp(_, args) => args.iter().collect(),
        ExprKind::CallValue { callee, args } => {
            let mut all = vec![&**callee];
            all.extend(args.iter());
            all
        }
        ExprKind::MakeClosure { captures, .. } => captures.iter().collect(),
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
        | ExprKind::Escape(value, _)
        | ExprKind::Panic(value, None) => vec![&**value],
        ExprKind::Panic(message, Some(cause)) => vec![&**message, &**cause],
        ExprKind::If(a, b, c) => vec![&**a, &**b, &**c],
        ExprKind::OrElse(a, b) | ExprKind::ContinueTrace(a, b) => vec![&**a, &**b],
        ExprKind::Template(parts) => parts
            .iter()
            .filter_map(|part| match part {
                TemplatePart::Value(value) => Some(value),
                _ => None,
            })
            .collect(),
        ExprKind::Sql(parts) => parts
            .iter()
            .filter_map(|part| match part {
                SqlPart::Bind(value)
                | SqlPart::Fragment(value)
                | SqlPart::Identifier(value)
                | SqlPart::Direction(value) => Some(value),
                _ => None,
            })
            .collect(),
        ExprKind::Render(template, values) => {
            let mut all = vec![&**template];
            all.extend(values.iter().map(|filling| &filling.value));
            all
        }
        ExprKind::Block(_, value) => vec![&**value],
        _ => Vec::new(),
    }
}
