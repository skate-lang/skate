//! Operators on user types, through their operator hooks: `a + b` is a
//! call to the `@add` for the operands' types, `a < b` compares the
//! result of `@compare`, `-a` calls `@negate`.

use super::*;
use crate::hooks::{Head, Operator, either_order, head};

/// An operator hook that applies to some operands.
pub(super) struct Found {
    pub function: FunctionId,
    /// The hook is declared for the operands the other way round.
    pub flipped: bool,
    /// The operand types the hook takes, in written order.
    pub params: Vec<TypeId>,
    pub ret: TypeId,
}

/// The operator hook a binary operator (or compound assignment) uses.
pub(super) fn hook_name(op: SyntaxKind) -> Option<&'static str> {
    Some(match op {
        PLUS | PLUSEQ => "@add",
        MINUS | MINUSEQ => "@subtract",
        STAR | STAREQ => "@multiply",
        SLASH | SLASHEQ => "@divide",
        PERCENT | PERCENTEQ => "@remainder",
        LT | LTEQ | GT | GTEQ => "@compare",
        _ => return None,
    })
}

impl Checker<'_> {
    /// The operator hooks called `name` that apply in the current file:
    /// a type's own everywhere, glue only where it's imported.
    fn visible_operators(&self, name: &str) -> Vec<Operator> {
        let file = self.file();
        let imported = self.analysis.imported_hooks.get(&file);
        self.hooks
            .operators
            .get(name)
            .into_iter()
            .flatten()
            .filter(|op| {
                !op.glue
                    || self.analysis.def(op.def).file == file
                    || imported.is_some_and(|i| i.contains(&op.def))
            })
            .cloned()
            .collect()
    }

    /// The `name` hook for operands of these types, if one applies.
    pub(super) fn operator_hook(&mut self, name: &str, operands: &[TypeId]) -> Option<Found> {
        let candidates = self.visible_operators(name);
        let mut orders = vec![false];
        if operands.len() == 2 && either_order(name) {
            orders.push(true);
        }
        for flipped in orders {
            for op in &candidates {
                let params: Vec<TypeId> = if flipped {
                    op.operands.iter().rev().copied().collect()
                } else {
                    op.operands.clone()
                };
                if flipped && head(&self.sig.types, params[0]) == head(&self.sig.types, params[1]) {
                    continue;
                }
                let mut bound = HashMap::new();
                for (&p, &a) in params.iter().zip(operands) {
                    self.bind(p, a, &mut bound);
                }
                let params: Vec<TypeId> = params
                    .iter()
                    .map(|&p| self.sig.types.substitute(p, &bound))
                    .collect();
                if params
                    .iter()
                    .zip(operands)
                    .all(|(&p, &a)| self.sig.types.fits(a, p))
                {
                    let ret = self.sig.types.substitute(op.ret, &bound);
                    if op.vars.iter().any(|v| self.mentions_param(ret, *v)) {
                        continue;
                    }
                    return Some(Found {
                        function: self.functions[&op.def],
                        flipped,
                        params,
                        ret,
                    });
                }
            }
        }
        None
    }

    /// The type an operand should have, from the hooks for the other
    /// operand's type: `money * 2` makes the `2` whatever the hook takes.
    pub(super) fn hook_partner(
        &mut self,
        name: &str,
        known: TypeId,
        known_left: bool,
    ) -> Option<TypeId> {
        let known_head = head(&self.sig.types, known);
        if !matches!(known_head, Head::Decl(_)) {
            return None;
        }
        let mut partners = Vec::new();
        for op in self.visible_operators(name) {
            let [left, right] = op.operands[..] else {
                continue;
            };
            let mut sides = vec![(left, right)];
            if either_order(name) {
                sides.push((right, left));
            }
            for (l, r) in sides {
                let (mine, other) = if known_left { (l, r) } else { (r, l) };
                if head(&self.sig.types, mine) == known_head
                    && !op.vars.iter().any(|v| self.mentions_param(other, *v))
                    && !partners.contains(&other)
                {
                    partners.push(other);
                }
            }
        }
        match partners[..] {
            [one] => Some(one),
            _ => None,
        }
    }

    /// A call to an operator hook with already-lowered operands, in
    /// written order. A flipped hook gets its arguments swapped after
    /// they're evaluated, so they still run left to right.
    pub(super) fn call_operator(
        &mut self,
        node: &SyntaxNode,
        found: &Found,
        operands: Vec<Expr>,
    ) -> Expr {
        let operands: Vec<Expr> = operands
            .into_iter()
            .zip(&found.params)
            .map(|(value, &param)| self.coerce(value, param, node))
            .collect();
        if !found.flipped {
            return self.make(
                node,
                ExprKind::Call {
                    callee: found.function,
                    args: operands,
                },
                found.ret,
            );
        }
        let mut stmts = Vec::new();
        let mut args = Vec::new();
        for value in operands {
            let local = self.new_local("operand", value.ty, false);
            let read = Expr {
                kind: ExprKind::Local(local),
                ty: value.ty,
                span: value.span,
            };
            stmts.push(Stmt::Let(local, value));
            args.push(read);
        }
        args.reverse();
        let call = self.make(
            node,
            ExprKind::Call {
                callee: found.function,
                args,
            },
            found.ret,
        );
        let span = call.span;
        Expr {
            kind: ExprKind::Block(Block { stmts }, Box::new(call)),
            ty: found.ret,
            span,
        }
    }

    /// `a < b` and friends through `@compare`: the ordering it returns,
    /// compared with the one the operator asks about.
    pub(super) fn compare_through_hook(
        &mut self,
        node: &SyntaxNode,
        op: SyntaxKind,
        found: &Found,
        operands: Vec<Expr>,
    ) -> Expr {
        let ordering = self.call_operator(node, found, operands);
        // A flipped hook answers for the operands the other way round.
        let (less, greater) = if found.flipped {
            ("greater", "less")
        } else {
            ("less", "greater")
        };
        let (prim, wanted) = match op {
            LT => (PrimOp::Equal, less),
            LTEQ => (PrimOp::NotEqual, greater),
            GT => (PrimOp::Equal, greater),
            _ => (PrimOp::NotEqual, less),
        };
        let literal = self
            .sig
            .types
            .intern(TypeKind::Literal(Lit::String(wanted.to_string())));
        let constant = Expr {
            kind: ExprKind::Const(Const::String(wanted.to_string())),
            ty: literal,
            span: ordering.span,
        };
        let boolean = self.sig.types.boolean;
        self.make(
            node,
            ExprKind::PrimOp(prim, vec![ordering, constant]),
            boolean,
        )
    }

    /// An operator on a user type with no hook for its operands.
    pub(super) fn missing_hook(
        &mut self,
        node: &SyntaxNode,
        name: &str,
        symbol: &str,
        operands: &[TypeId],
    ) {
        let file = self.file();
        let shown: Vec<String> = operands
            .iter()
            .map(|&t| self.sig.types.display(t))
            .collect();
        // Glue that would apply if it were imported.
        let glue = self
            .hooks
            .operators
            .get(name)
            .into_iter()
            .flatten()
            .find(|op| {
                op.glue
                    && op.operands.len() == operands.len()
                    && op
                        .operands
                        .iter()
                        .zip(operands)
                        .all(|(&p, &a)| head(&self.sig.types, p) == head(&self.sig.types, a))
            })
            .map(|op| self.analysis.def(op.def).file);
        let glue = glue.map(|f| self.program.info(f).module.clone());
        let owner = operands
            .iter()
            .find(|&&t| matches!(self.sig.types.kind(t), TypeKind::Named(..)))
            .map(|&t| self.sig.types.display(t))
            .unwrap_or_default();
        self.analysis.diagnostics.push(errors::no_operator_hook(
            file,
            trimmed_range(node),
            name,
            symbol,
            &shown,
            &owner,
            glue,
        ));
    }
}
