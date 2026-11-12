//! Indexing and iteration: `x[k]` (lenient: the value or `null`),
//! `x.lookup(k)` (precise: a `Result`), `x[k] = v`, and `for` over user
//! types. Arrays and maps do it natively; a record type through its
//! `@get`, `@set` and `@iterate` hooks; records and tuples take a literal
//! key, resolved here.

use super::*;
use crate::ir::Test;

/// How values of a type are read by key.
pub(super) struct Access {
    pub key: TypeId,
    pub value: TypeId,
    pub error: TypeId,
    /// The `@get` hook, or `None` for an array or a map (`Get`).
    pub hook: Option<FunctionId>,
}

/// A non-operator hook of a value's type, with the type's arguments
/// substituted.
pub(super) struct OwnHook {
    pub function: FunctionId,
    pub params: Vec<TypeId>,
    pub ret: TypeId,
}

impl Checker<'_> {
    /// The `name` hook of `receiver`'s record type, or of a type it
    /// extends.
    pub(super) fn own_hook(&mut self, name: &str, receiver: TypeId) -> Option<OwnHook> {
        let TypeKind::Named(decl, _) = *self.sig.types.kind(receiver) else {
            return None;
        };
        let def = self
            .sig
            .types
            .decl(decl)
            .ancestors
            .iter()
            .find_map(|a| self.hooks.own.get(&(name.to_string(), *a)).copied())?;
        let ty = self.sig.functions.get(&def)?.ty;
        let TypeKind::Function(function) = self.sig.types.kind(ty).clone() else {
            return None;
        };
        let mut bound = HashMap::new();
        if let Some(first) = function.params.first() {
            self.bind(first.ty, receiver, &mut bound);
        }
        let params = function
            .params
            .iter()
            .map(|p| self.sig.types.substitute(p.ty, &bound))
            .collect();
        let ret = self.sig.types.substitute(function.ret, &bound);
        Some(OwnHook {
            function: self.functions[&def],
            params,
            ret,
        })
    }

    /// How a value of `ty` is read by key, if it can be.
    pub(super) fn access(&mut self, ty: TypeId) -> Option<Access> {
        let error = self.sig.types.error;
        match self.sig.types.kind(ty).clone() {
            TypeKind::Array(item) => Some(Access {
                key: self.sig.types.integer,
                value: item,
                error: self.hooks.index_out_of_range.unwrap_or(error),
                hook: None,
            }),
            TypeKind::Map(key, value) => Some(Access {
                key,
                value,
                error: self.hooks.missing_key.unwrap_or(error),
                hook: None,
            }),
            // `bytes` is indexed like an array of `u8`.
            TypeKind::Bytes => Some(Access {
                key: self.sig.types.integer,
                value: self.sig.types.intern(TypeKind::Int(IntKind::U8)),
                error: self.hooks.index_out_of_range.unwrap_or(error),
                hook: None,
            }),
            TypeKind::Named(..) => {
                let hook = self.own_hook("@get", ty)?;
                let TypeKind::Result(value, error) = *self.sig.types.kind(hook.ret) else {
                    return None;
                };
                Some(Access {
                    key: hook.params.get(1).copied().unwrap_or(error),
                    value,
                    error,
                    hook: Some(hook.function),
                })
            }
            _ => None,
        }
    }

    /// The `Result` of reading `key` from `base`.
    fn get(&mut self, node: &SyntaxNode, access: &Access, base: Expr, key: Expr) -> Expr {
        let ty = self
            .sig
            .types
            .intern(TypeKind::Result(access.value, access.error));
        let kind = match access.hook {
            Some(callee) => ExprKind::Call {
                callee,
                args: vec![base, key],
            },
            None => ExprKind::PrimOp(PrimOp::Get, vec![base, key]),
        };
        self.make(node, kind, ty)
    }

    /// `x[k]` and `x?.[k]`.
    pub(super) fn index(&mut self, node: &SyntaxNode) -> Expr {
        let mut parts = node.children().filter(|c| is_expr(c.kind()));
        let (Some(base), Some(key)) = (parts.next(), parts.next()) else {
            return self.error_expr(node);
        };
        let value = self.infer(&base);
        let mut base_ty = value.ty;
        if self.sig.types.involves_error(base_ty) {
            let _ = self.infer(&key);
            return self.error_expr(node);
        }
        let null_safe = node
            .children_with_tokens()
            .any(|e| e.kind() == QUESTION_DOT);
        let null = self.sig.types.null;
        let members = self.sig.types.members(base_ty);
        let nullable = null_safe && members.contains(&null);
        if nullable {
            base_ty = self
                .sig
                .types
                .union(members.into_iter().filter(|&m| m != null));
        }
        if !nullable {
            return self.read_index(node, value, base_ty, &key);
        }
        // `a?.[k]`: `null` when `a` is, else `a[k]`.
        let span = value.span;
        let nullable_ty = value.ty;
        let temp = self.new_local("value", nullable_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: nullable_ty,
            span,
        };
        let present = Expr {
            kind: ExprKind::Downcast(Box::new(local.clone())),
            ty: base_ty,
            span,
        };
        let read = self.read_index(node, present, base_ty, &key);
        let ty = self.sig.types.nullable(read.ty);
        let boolean = self.sig.types.boolean;
        let is_null = Expr {
            kind: ExprKind::TypeTest(Box::new(local), Test::Null),
            ty: boolean,
            span,
        };
        let none = Expr {
            kind: ExprKind::Coerce(Box::new(Expr {
                kind: ExprKind::Null,
                ty: null,
                span,
            })),
            ty,
            span,
        };
        let read = self.widen_to(read, ty);
        let choose = Expr {
            kind: ExprKind::If(Box::new(is_null), Box::new(none), Box::new(read)),
            ty,
            span,
        };
        let kind = ExprKind::Block(
            Block {
                stmts: vec![Stmt::Let(temp, value)],
            },
            Box::new(choose),
        );
        self.make(node, kind, ty)
    }

    fn widen_to(&self, value: Expr, ty: TypeId) -> Expr {
        if value.ty == ty {
            return value;
        }
        let span = value.span;
        Expr {
            kind: ExprKind::Coerce(Box::new(value)),
            ty,
            span,
        }
    }

    /// `base[key]` on a present value of type `base_ty`.
    fn read_index(
        &mut self,
        node: &SyntaxNode,
        base: Expr,
        base_ty: TypeId,
        key: &SyntaxNode,
    ) -> Expr {
        if self.is_json(base_ty) {
            return self.json_lookup(node, base, base_ty, key);
        }
        if let Some(field) = self.literal_field(base_ty, key) {
            let (field, ty) = match field {
                Some(found) => found,
                None => return self.error_expr(node),
            };
            return self.make(node, ExprKind::GetField(Box::new(base), field), ty);
        }
        let Some(access) = self.access(base_ty) else {
            let _ = self.infer(key);
            self.not_indexable(node, base_ty, "[ ]");
            return self.error_expr(node);
        };
        let key_text = key.text().to_string();
        let key = self.check(key, access.key);
        let null = self.sig.types.null;
        if self.sig.types.members(access.value).contains(&null) {
            let file = self.file();
            let base_text = node
                .children()
                .find(|c| is_expr(c.kind()))
                .map(|c| c.text().to_string())
                .unwrap_or_default();
            let element = self.sig.types.display(access.value);
            self.analysis.lints.push(crate::check_lints::nullable_index(
                file,
                trimmed_range(node),
                &element,
                base_text.trim(),
                key_text.trim(),
            ));
        }
        let result = self.get(node, &access, base, key);
        self.lenient(node, result, access.value)
    }

    /// `json['key']` and `json[0]`: a call of `@skate.json`'s own `get` or
    /// `at`, which give `Json | null`. Not an `@get` hook, which takes
    /// one type of key.
    fn json_lookup(
        &mut self,
        node: &SyntaxNode,
        base: Expr,
        base_ty: TypeId,
        key: &SyntaxNode,
    ) -> Expr {
        let key_value = self.infer(key);
        if self.sig.types.involves_error(key_value.ty) {
            return self.error_expr(node);
        }
        let string = self.sig.types.string;
        let integer = self.sig.types.integer;
        let name = if self.sig.types.fits(key_value.ty, string) {
            "get"
        } else if self.sig.types.fits(key_value.ty, integer) {
            "at"
        } else {
            let file = self.file();
            let base_text = node
                .children()
                .find(|c| is_expr(c.kind()))
                .map(|c| c.text().to_string())
                .unwrap_or_default();
            let found = self.sig.types.display(key_value.ty);
            self.analysis.diagnostics.push(errors::json_key(
                file,
                trimmed_range(key),
                base_text.trim(),
                &found,
            ));
            return self.error_expr(node);
        };
        let Some(def) = self.find_any_self_function(base_ty, name) else {
            return self.error_expr(node);
        };
        let callee = self.functions[&def];
        let TypeKind::Function(function) = self.sig.types.kind(self.sig.functions[&def].ty).clone()
        else {
            return self.error_expr(node);
        };
        self.make(
            node,
            ExprKind::Call {
                callee,
                args: vec![base, key_value],
            },
            function.ret,
        )
    }

    /// A `Result` from `@get` as a value or `null`.
    fn lenient(&mut self, node: &SyntaxNode, result: Expr, value: TypeId) -> Expr {
        let ty = self.sig.types.nullable(value);
        let span = result.span;
        let result_ty = result.ty;
        let temp = self.new_local("entry", result_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: result_ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let null = self.sig.types.null;
        let failed = Expr {
            kind: ExprKind::IsFailure(Box::new(local.clone())),
            ty: boolean,
            span,
        };
        let none = self.widen_to(
            Expr {
                kind: ExprKind::Null,
                ty: null,
                span,
            },
            ty,
        );
        let found = self.widen_to(
            Expr {
                kind: ExprKind::UnwrapOk(Box::new(local)),
                ty: value,
                span,
            },
            ty,
        );
        let choose = Expr {
            kind: ExprKind::If(Box::new(failed), Box::new(none), Box::new(found)),
            ty,
            span,
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, result)],
                },
                Box::new(choose),
            ),
            ty,
        )
    }

    /// A `Result` from `@get` as its value, panicking on a failure: the
    /// current value for `x[k] += v`.
    fn strict(&mut self, node: &SyntaxNode, result: Expr, value: TypeId) -> Expr {
        let span = result.span;
        let result_ty = result.ty;
        let temp = self.new_local("entry", result_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: result_ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let (string, never) = (self.sig.types.string, self.sig.types.never);
        let failed = Expr {
            kind: ExprKind::IsFailure(Box::new(local.clone())),
            ty: boolean,
            span,
        };
        let message = Expr {
            kind: ExprKind::Const(Const::String("no entry to update at this key".to_string())),
            ty: string,
            span,
        };
        let panic = Expr {
            kind: ExprKind::Panic(Box::new(message), None),
            ty: never,
            span,
        };
        let found = Expr {
            kind: ExprKind::UnwrapOk(Box::new(local)),
            ty: value,
            span,
        };
        let choose = Expr {
            kind: ExprKind::If(Box::new(failed), Box::new(panic), Box::new(found)),
            ty: value,
            span,
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, result)],
                },
                Box::new(choose),
            ),
            value,
        )
    }

    /// A record's field named by a literal key: `None` when the type
    /// isn't a record; `Some(None)` when it is, but the key is wrong
    /// (reported).
    fn literal_field(
        &mut self,
        base_ty: TypeId,
        key: &SyntaxNode,
    ) -> Option<Option<(FieldRef, TypeId)>> {
        let file = self.file();
        let key_text = (key.kind() == LITERAL).then(|| key.text().to_string());
        match self.sig.types.kind(base_ty).clone() {
            TypeKind::Record(_) | TypeKind::Named(..) => {
                // A record type with `@get` is indexed through it.
                if self.own_hook("@get", base_ty).is_some() {
                    return None;
                }
                let fields = self.sig.types.fields(base_ty)?;
                let name = key_text.as_deref().and_then(string_value);
                // A record type without `@get` and a key that isn't a
                // field name: what's missing is the hook.
                if name.is_none() && matches!(self.sig.types.kind(base_ty), TypeKind::Named(..)) {
                    return None;
                }
                let Some(name) = name else {
                    let _ = self.infer(key);
                    let shown = self.sig.types.display(base_ty);
                    self.analysis.diagnostics.push(errors::dynamic_key(
                        file,
                        trimmed_range(key),
                        &shown,
                        "a record's fields are fixed, so `['name']` takes the field's name written out, and a key chosen while the program runs could name a field that doesn't exist",
                    ));
                    return Some(None);
                };
                match fields.iter().position(|f| f.name == name) {
                    Some(index) => {
                        let ty = fields[index].ty;
                        Some(Some((
                            FieldRef {
                                index: index as u32,
                                name,
                            },
                            ty,
                        )))
                    }
                    None => {
                        let known: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
                        let shown = self.sig.types.display(base_ty);
                        // The name inside the literal's quotes.
                        let at = trimmed_range(key);
                        self.analysis.diagnostics.push(errors::unknown_member(
                            file,
                            at.start + 1..at.end - 1,
                            &shown,
                            &name,
                            &known,
                            errors::Lookup::Field,
                        ));
                        Some(None)
                    }
                }
            }
            _ => None,
        }
    }

    pub(super) fn not_indexable(&mut self, node: &SyntaxNode, ty: TypeId, how: &str) {
        if self.sig.types.involves_error(ty) {
            return;
        }
        let file = self.file();
        let shown = self.sig.types.display(ty);
        let named = matches!(self.sig.types.kind(ty), TypeKind::Named(..));
        // `T | null` where a `T` has keys: `?.[` reads it.
        let null = self.sig.types.null;
        let members = self.sig.types.members(ty);
        let rest = self
            .sig
            .types
            .union(members.iter().copied().filter(|&m| m != null));
        let bracket = node
            .children_with_tokens()
            .find(|e| e.kind() == L_BRACK)
            .map(|e| usize::from(e.text_range().start()));
        let null_safe = match bracket {
            Some(at) if how == "[ ]" && members.contains(&null) && self.access(rest).is_some() => {
                Some(at)
            }
            _ => None,
        };
        self.analysis.diagnostics.push(errors::not_indexable(
            file,
            trimmed_range(node),
            &shown,
            how,
            named,
            null_safe,
        ));
    }

    /// `x.lookup(k)`: the `Result` of reading the key. `None` when the
    /// receiver's type has no keys, so the call is an ordinary one.
    pub(super) fn lookup_call(
        &mut self,
        node: &SyntaxNode,
        receiver: Expr,
        args: &[SyntaxNode],
    ) -> Option<Expr> {
        let access = self.access(receiver.ty)?;
        let file = self.file();
        let [key] = args else {
            let key = self.sig.types.display(access.key);
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new("lookup", &[("key", &key)])
                    .called_as(super::callee_text(node, "lookup")),
                args.len(),
                &[],
            ));
            self.check_args_loosely(args);
            return Some(self.error_expr(node));
        };
        let key = self.check(key, access.key);
        Some(self.get(node, &access, receiver, key))
    }

    /// `x[k] = v` and `x[k] += v`.
    pub(super) fn index_assign(
        &mut self,
        stmt: &SyntaxNode,
        target: &SyntaxNode,
        value: &SyntaxNode,
        op: Option<SyntaxKind>,
        out: &mut Vec<Stmt>,
    ) {
        let mut parts = target.children().filter(|c| is_expr(c.kind()));
        let (Some(base), Some(key)) = (parts.next(), parts.next()) else {
            return;
        };
        let place = self.place(&base);
        let Some((place, base_ty)) = self.whole_member(&base, place) else {
            let _ = self.infer(&key);
            let _ = self.infer(value);
            self.poison();
            return;
        };
        if self.sig.types.involves_error(base_ty) {
            let _ = self.infer(&key);
            let _ = self.infer(value);
            self.poison();
            return;
        }
        // A record or tuple field by literal key is an ordinary place.
        if let Some(field) = self.literal_field(base_ty, &key) {
            let Some((field, ty)) = field else {
                let _ = self.infer(value);
                self.poison();
                return;
            };
            let place = Place::Field(Box::new(place), field);
            let current = (op.is_some()).then(|| self.infer(target));
            let lowered = self.assigned_value(stmt, value, op, current, ty);
            out.push(Stmt::Assign(place, lowered));
            return;
        }
        // `bytes` is read by key and never written: it has `@get`'s
        // behaviour without `@set`'s.
        if matches!(self.sig.types.kind(base_ty), TypeKind::Bytes) {
            let _ = self.infer(&key);
            let _ = self.infer(value);
            self.not_indexable(target, base_ty, "[ ] =");
            self.poison();
            return;
        }
        let Some(access) = self.access(base_ty) else {
            let _ = self.infer(&key);
            let _ = self.infer(value);
            self.not_indexable(target, base_ty, "[ ] =");
            self.poison();
            return;
        };
        let key_value = self.check(&key, access.key);
        let current = op.map(|_| {
            let base_value = self.infer(&base);
            let result = self.get(target, &access, base_value, key_value.clone());
            self.strict(target, result, access.value)
        });
        let set = match access.hook {
            None => None,
            Some(_) => match self.own_hook("@set", base_ty) {
                Some(set) => Some(set),
                None => {
                    let _ = self.infer(value);
                    self.not_indexable(target, base_ty, "[ ] =");
                    self.poison();
                    return;
                }
            },
        };
        let value_ty = set
            .as_ref()
            .and_then(|s| s.params.get(2).copied())
            .unwrap_or(access.value);
        let lowered = self.assigned_value(stmt, value, op, current, value_ty);
        match set {
            None => out.push(Stmt::Assign(
                Place::Index(Box::new(place), Box::new(key_value)),
                lowered,
            )),
            Some(set) => {
                let receiver = self.infer(&base);
                let key_value = self.coerce(key_value, set.params[1], &key);
                let void = self.sig.types.void;
                let call = self.make(
                    stmt,
                    ExprKind::CallMutating {
                        callee: set.function,
                        place,
                        args: vec![receiver, key_value, lowered],
                    },
                    void,
                );
                out.push(Stmt::Expr(call));
            }
        }
    }

    /// The value written by `=`, or combined with the current one by
    /// `+=` and friends.
    fn assigned_value(
        &mut self,
        stmt: &SyntaxNode,
        value: &SyntaxNode,
        op: Option<SyntaxKind>,
        current: Option<Expr>,
        ty: TypeId,
    ) -> Expr {
        match (op, current) {
            (Some(op), Some(current)) => {
                let combined = self.arithmetic(stmt, op, current, value, Some(ty));
                self.coerce(combined, ty, value)
            }
            _ => self.check(value, ty),
        }
    }

    /// `for` over a record type with an `@iterate` hook: the hook's
    /// `Iterator`.
    pub(super) fn iterate_hook(&mut self, ty: TypeId) -> Option<(FunctionId, TypeId)> {
        let hook = self.own_hook("@iterate", ty)?;
        match *self.sig.types.kind(hook.ret) {
            TypeKind::Iterator(item) => Some((hook.function, item)),
            _ => None,
        }
    }
}
