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
    /// The operator hooks called `name`. A hook is declared in one of its
    /// operand types' files, so every one of them applies everywhere.
    fn operators(&self, name: &str) -> Vec<Operator> {
        self.hooks
            .operators
            .get(name)
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    /// The `name` hook for operands of these types, if one applies.
    pub(super) fn operator_hook(&mut self, name: &str, operands: &[TypeId]) -> Option<Found> {
        let candidates = self.operators(name);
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
        for op in self.operators(name) {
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
        self.compare_ordering(node, op, ordering, found.flipped)
    }

    /// `'less' | 'equal' | 'greater'`, what `@compare` returns.
    pub(super) fn ordering_type(&mut self) -> TypeId {
        self.sig.types.ordering()
    }

    /// The answer to `a < b` and friends from `@compare`'s ordering.
    pub(super) fn compare_ordering(
        &mut self,
        node: &SyntaxNode,
        op: SyntaxKind,
        ordering: Expr,
        flipped: bool,
    ) -> Expr {
        // A flipped hook answers for the operands the other way round.
        let (less, greater) = if flipped {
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
        ));
    }
}

/// Hooks the built-in types provide natively.
fn builtin_has_hook(kind: &TypeKind, hook: &str) -> bool {
    match kind {
        // Whole numbers divide into a `decimal`, not their own type, so
        // a generic `@divide` (which returns its operands' type) isn't
        // theirs.
        TypeKind::Int(_) => hook != "@divide" && !matches!(hook, "@iterate" | "@get" | "@set"),
        TypeKind::Float(_) | TypeKind::Decimal => !matches!(hook, "@iterate" | "@get" | "@set"),
        TypeKind::Text(_) => matches!(hook, "@add" | "@compare" | "@toString"),
        // `bytes` concatenates and is indexed; it has no text form, and
        // comparing bytes in order has no use yet.
        TypeKind::Bytes => matches!(hook, "@add" | "@get"),
        TypeKind::Bool => hook == "@toString",
        TypeKind::Array(_) | TypeKind::Map(..) => matches!(hook, "@iterate" | "@get" | "@set"),
        TypeKind::Set(_) | TypeKind::Iterator(_) => hook == "@iterate",
        _ => false,
    }
}

impl Checker<'_> {
    /// The hooks a type variable's constraint requires.
    pub(super) fn bound_hooks(&self, param: TypeParamId) -> Vec<String> {
        let Some(&bound) = self.sig.types.bounds.get(&param) else {
            return Vec::new();
        };
        match self.sig.types.kind(bound) {
            TypeKind::Record(fields) => fields
                .iter()
                .filter(|f| f.is_hook())
                .map(|f| f.name.clone())
                .collect(),
            TypeKind::Named(decl, _) => self.sig.types.decl(*decl).hooks.clone(),
            _ => Vec::new(),
        }
    }

    /// Whether values of `ty` have the hook, as a constraint means it:
    /// operators take two values of the type and give one back.
    fn has_hook(&mut self, ty: TypeId, hook: &str) -> bool {
        match self.sig.types.kind(ty).clone() {
            TypeKind::Param(param) => self.bound_hooks(param).iter().any(|h| h == hook),
            TypeKind::Named(..) => {
                let operands: Vec<TypeId> = match hook {
                    "@negate" => vec![ty],
                    _ if crate::hooks::BINARY.iter().any(|(n, _)| *n == hook) => vec![ty, ty],
                    _ => return self.own_hook(hook, ty).is_some(),
                };
                match self.operator_hook(hook, &operands) {
                    Some(found) if hook == "@compare" => !found.flipped,
                    Some(found) => self.sig.types.fits(found.ret, ty),
                    None => false,
                }
            }
            // A template type's `@toString` is the compiler's to
            // provide -- these are its own types, so there is no file to
            // declare a hook in -- and only a finished one has text to
            // show, which is what `shown_as_text` shows. `Text`'s other
            // hooks are not restricted this way: `+` joins templates
            // whose placeholders are still unfilled.
            TypeKind::Text(params)
            | TypeKind::Sql(params)
            | TypeKind::Html(params)
            | TypeKind::Xml(params)
                if hook == "@toString" =>
            {
                params == self.sig.types.empty_record
            }
            kind => builtin_has_hook(&kind, hook),
        }
    }

    /// What `actual` lacks to satisfy `param`'s bound, if anything.
    /// `def` is the function being called: for a `Data` bound, which
    /// wire format the value crosses depends on it.
    pub(super) fn unsatisfied(
        &mut self,
        param: TypeParamId,
        actual: TypeId,
        def: DefId,
    ) -> Option<String> {
        let bound = *self.sig.types.bounds.get(&param)?;
        if self.sig.types.involves_error(actual) || self.sig.types.involves_error(bound) {
            return None;
        }
        let actual = self.sig.types.widen(actual);
        if matches!(self.sig.types.kind(bound), TypeKind::Data) {
            // A parameter the caller passes a *type* to has a value of
            // that type built for it, unless the call only writes a
            // value out as it; one inferred from a value only reads the
            // value it was given. See `not_data`.
            let constructing = self.builds_type_arg(param, def);
            let boundary = self.boundary(def);
            return self
                .not_data(actual, constructing, boundary)
                .map(|why| format!("isn't plain data: {why}"));
        }
        let missing: Vec<String> = self
            .bound_hooks(param)
            .into_iter()
            .filter(|hook| !self.has_hook(actual, hook))
            .collect();
        if !missing.is_empty() {
            let list: Vec<String> = missing.iter().map(|h| format!("`{h}`")).collect();
            return Some(format!("has no {}", list.join(" or ")));
        }
        let fields_ok = match self.sig.types.kind(bound).clone() {
            TypeKind::Record(fields) => {
                let wanted: Vec<_> = fields.into_iter().filter(|f| !f.is_hook()).collect();
                wanted.is_empty() || {
                    let shape = self.sig.types.intern(TypeKind::Record(wanted));
                    self.sig.types.fits(actual, shape)
                }
            }
            TypeKind::Named(decl, _)
                if self.sig.types.decl(decl).fields.is_empty()
                    && self.sig.types.decl(decl).requirements.is_empty()
                    && !self.sig.types.decl(decl).hooks.is_empty() =>
            {
                // A type that lists only hooks: satisfied structurally. A named
                // type with no hooks either doesn't list hooks, it is an
                // ordinary type that happens to declare nothing, and
                // treating it as one made the constraint a no-op.
                true
            }
            _ => self.sig.types.fits(actual, bound),
        };
        if !fields_ok {
            return Some(format!("doesn't fit `{}`", self.sig.types.display(bound)));
        }
        self.built_from_bound(param, actual, bound, def)
    }

    /// L0021: `==` or `!=` with an anonymous record type on a side. That
    /// type fits a value with more fields, which keeps them, and `==`
    /// compares the run-time type and every field held: two values that
    /// read the same through the type can differ. A named type is
    /// nominal, so what it holds is what it says.
    pub(super) fn lint_record_equality(&mut self, op: &str, sides: [(&SyntaxNode, TypeId); 2]) {
        let anonymous = |checker: &Self, ty: TypeId| {
            checker
                .sig
                .types
                .members(ty)
                .into_iter()
                .find(|&m| matches!(checker.sig.types.kind(m), TypeKind::Record(_)))
        };
        // `x == null` asks whether there's a value, not what it holds.
        let null = self.sig.types.null;
        if sides.iter().any(|&(_, ty)| ty == null) {
            return;
        }
        let Some((at, record)) = sides
            .iter()
            .find_map(|&(side, ty)| anonymous(self, ty).map(|record| (side, record)))
        else {
            return;
        };
        let text = |n: &SyntaxNode| n.text().to_string().trim().to_string();
        let shown = self.sig.types.display(record);
        let fields = self.sig.types.fields(record).unwrap_or_default();
        // The help compares the first field the type lists, by its own
        // value where a side is written as a record.
        let compared = fields.first().map(|field| {
            let side = |n: &SyntaxNode| {
                if n.kind() == OBJECT_EXPR {
                    let value = n
                        .children()
                        .filter(|f| f.kind() == OBJECT_FIELD)
                        .find(|f| object_key(f).is_some_and(|(name, _)| name == field.name))
                        .map(
                            |f| match f.children().filter(|c| is_expr(c.kind())).last() {
                                Some(value)
                                    if f.children_with_tokens().any(|e| e.kind() == COLON) =>
                                {
                                    text(&value)
                                }
                                _ => field.name.clone(),
                            },
                        );
                    if let Some(value) = value {
                        return value;
                    }
                }
                let written = text(n);
                let simple = written
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
                if simple {
                    format!("{written}.{}", field.name)
                } else {
                    format!("({written}).{}", field.name)
                }
            };
            format!("{} {op} {}", side(sides[0].0), side(sides[1].0))
        });
        let file = self.file();
        self.analysis
            .lints
            .push(crate::check_lints::record_equality(
                file,
                trimmed_range(at),
                op,
                &shown,
                compared.as_deref(),
            ));
    }

    /// Whether a call builds a value of the type passed for `param`, as
    /// a decoder does: the type is passed (`$Row: type`) and what comes
    /// back holds a value of it. An encoder is passed a type too, but
    /// only reads the value it's given as one: `Json.encode(Public,
    /// user)` gives back text.
    fn builds_type_arg(&self, param: TypeParamId, def: DefId) -> bool {
        if !self.sig.types.type_args.contains(&param) {
            return false;
        }
        let Some(signature) = self.sig.functions.get(&def) else {
            return true;
        };
        match self.sig.types.kind(signature.ty) {
            TypeKind::Function(function) => self.mentions_param(function.ret, param),
            _ => true,
        }
    }

    /// A native given a *type* builds a value of it from what the constraint
    /// has (`check(value, InvalidBody)` fills `issues` and `truncated`),
    /// since Skate code can't build a `$Failure(…)`. A type with fields
    /// of its own can't be built that way: refused here, where the
    /// alternative is the native panicking when the program runs.
    fn built_from_bound(
        &mut self,
        param: TypeParamId,
        actual: TypeId,
        bound: TypeId,
        def: DefId,
    ) -> Option<String> {
        if !self.sig.types.type_args.contains(&param) {
            return None;
        }
        let native = self
            .functions
            .get(&def)
            .is_some_and(|fid| self.module.functions[fid.0 as usize].native);
        if !native {
            return None;
        }
        let (TypeKind::Named(..), TypeKind::Named(..)) = (
            self.sig.types.kind(bound).clone(),
            self.sig.types.kind(actual).clone(),
        ) else {
            return None;
        };
        let have = self.sig.types.fields(bound).unwrap_or_default();
        let extra: Vec<String> = self
            .sig
            .types
            .fields(actual)
            .unwrap_or_default()
            .into_iter()
            .filter(|f| !f.is_hook() && !have.iter().any(|h| h.name == f.name))
            .map(|f| format!("`{}`", f.name))
            .collect();
        (!extra.is_empty()).then(|| {
            format!(
                "has fields of its own ({}), and only what `{}` has can be filled in",
                extra.join(", "),
                self.sig.types.display(bound)
            )
        })
    }

    /// `a + b` on values of a constrained type variable: the hook of the
    /// type the variable stands for, found when the program runs.
    pub(super) fn generic_operator(
        &mut self,
        node: &SyntaxNode,
        hook: &str,
        operands: Vec<Expr>,
        ty: TypeId,
    ) -> Option<Expr> {
        let first = operands.first()?.ty;
        let TypeKind::Param(param) = *self.sig.types.kind(first) else {
            return None;
        };
        if operands.iter().any(|o| o.ty != first) {
            return None;
        }
        if !self.bound_hooks(param).iter().any(|h| h == hook) {
            return None;
        }
        Some(self.make(
            node,
            ExprKind::CallHook {
                hook: hook.to_string(),
                args: operands,
            },
            ty,
        ))
    }
}

impl Checker<'_> {
    /// An operator on a type variable whose constraint lacks its hook.
    pub(super) fn unconstrained_operator(
        &mut self,
        node: &SyntaxNode,
        hook: &str,
        symbol: &str,
        left: TypeId,
        right: TypeId,
    ) {
        let types = &self.sig.types;
        if types.involves_error(left) || types.involves_error(right) {
            return;
        }
        let var = [left, right]
            .into_iter()
            .find(|&t| matches!(types.kind(t), TypeKind::Param(_)))
            .unwrap_or(left);
        let (l, r, v) = (
            types.display(left),
            types.display(right),
            types.display(var),
        );
        let file = self.file();
        self.analysis
            .diagnostics
            .push(errors::unconstrained_operator(
                file,
                trimmed_range(node),
                hook,
                symbol,
                &l,
                &r,
                &v,
                left == right,
            ));
    }
}

impl Checker<'_> {
    /// The operator hooks a `CallHook` can reach: those whose operands
    /// are all one record type.
    pub(super) fn fill_operator_hooks(&mut self) {
        let mut table = Vec::new();
        for (name, operators) in &self.hooks.operators {
            for op in operators {
                let decls: Vec<_> = op
                    .operands
                    .iter()
                    .map(|&t| match self.sig.types.kind(t) {
                        TypeKind::Named(decl, _) => Some(*decl),
                        _ => None,
                    })
                    .collect();
                if let Some(Some(decl)) = decls.first()
                    && decls.iter().all(|d| *d == Some(*decl))
                    && let Some(&function) = self.functions.get(&op.def)
                {
                    table.push(crate::ir::OperatorHook {
                        name: name.clone(),
                        decl: *decl,
                        function,
                    });
                }
            }
        }
        table.sort_by(|a, b| (&a.name, a.decl).cmp(&(&b.name, b.decl)));
        self.module.operator_hooks = table;
    }
}
