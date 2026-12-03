//! `Result` and errors: `ok`, `failure`, `fail`, `try`, `??` and `.catch`
//! on a `Result`, returning bare values, unused results.

use super::*;
use crate::check_errors::{
    bare_value, cannot_fail, errors_not_covered, not_a_result, ok_needs_type, unused_result,
    value_fallback,
};

/// Where a failure in the current function goes.
pub(super) enum Target {
    /// The declared error type of a `Result`-returning function.
    Declared(TypeId),
    /// An unannotated lambda: its errors are collected.
    Collect,
    /// A file's top level, or a function whose return type is unknown.
    Anything,
    /// A function that doesn't return a `Result`.
    Nowhere(TypeId),
}

impl Checker<'_> {
    pub(super) fn error_target(&self) -> Target {
        let Some(frame) = self.frames.last() else {
            return Target::Anything;
        };
        match frame.ret {
            Some(ret) => match self.sig.types.kind(ret) {
                TypeKind::Result(_, error) => Target::Declared(*error),
                TypeKind::Error => Target::Anything,
                _ => Target::Nowhere(ret),
            },
            None if frame.top_level => Target::Anything,
            None => Target::Collect,
        }
    }

    /// The types `scrutinee` can be told apart into: a union's members,
    /// and a `Result`'s success and error types' members.
    pub(super) fn testable(&self, scrutinee: TypeId) -> Vec<TypeId> {
        match self.sig.types.kind(scrutinee) {
            TypeKind::Result(value, error) => {
                let mut members = self.sig.types.order_members(*value);
                members.extend(self.sig.types.order_members(*error));
                members
            }
            _ => self.sig.types.order_members(scrutinee),
        }
    }

    /// `ok(value)`: its error type comes from what's expected.
    pub(super) fn ok_call(
        &mut self,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        // `Result<void, E>` has no value to carry, so success is `ok()`:
        // the wrapped value is a placeholder no Skate code can read,
        // since `void` isn't a value.
        let wants_void = matches!(
            expected.map(|e| self.sig.types.kind(e).clone()),
            Some(TypeKind::Result(value, _)) if self.sig.types.kind(value) == &TypeKind::Void
        );
        if wants_void {
            let ty = expected.expect("a Result was expected");
            if !args.is_empty() {
                let mut given = self.sig.types.error;
                for arg in args {
                    let inferred = self.infer(arg);
                    if given == self.sig.types.error {
                        given = self.sig.types.widen(inferred.ty);
                    }
                }
                let (returns, value) = (self.sig.types.display(ty), self.sig.types.display(given));
                self.analysis.diagnostics.push(errors::ok_takes_no_value(
                    file,
                    trimmed_range(node),
                    &returns,
                    &value,
                ));
                return self.error_expr(node);
            }
            let void = self.sig.types.void;
            let placeholder = self.make(node, ExprKind::Null, void);
            return self.make(node, ExprKind::MakeOk(Box::new(placeholder)), ty);
        }
        let Some(arg) = args.first().filter(|_| args.len() == 1) else {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new("ok", &[("value", "")]),
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        };
        let expected = expected.map(|e| (e, self.sig.types.kind(e).clone()));
        match expected {
            Some((ty, TypeKind::Result(value_ty, _))) => {
                let value = self.check(arg, value_ty);
                self.make(node, ExprKind::MakeOk(Box::new(value)), ty)
            }
            Some((_, TypeKind::Error)) => {
                let _ = self.infer(arg);
                self.error_expr(node)
            }
            // `.catch((error) => ok(fallback))`: recovered, so the
            // handler gives the value itself.
            None if self.recovering == Some(self.frames.len()) => {
                let value = self.infer(arg);
                let ty = self.sig.types.widen(value.ty);
                let span = value.span;
                Expr {
                    kind: value.kind,
                    ty,
                    span,
                }
            }
            _ => {
                let value = self.infer(arg);
                if !self.sig.types.involves_error(value.ty) {
                    let widened = self.sig.types.widen(value.ty);
                    let shown = self.sig.types.display(widened);
                    let binding = enclosing_binding(node);
                    self.analysis.diagnostics.push(ok_needs_type(
                        file,
                        trimmed_range(node),
                        &shown,
                        binding.as_ref().map(|(k, n)| (k.as_str(), n.as_str())),
                    ));
                }
                self.error_expr(node)
            }
        }
    }

    /// `failure(error)`: a failed `Result`, as a value.
    pub(super) fn failure_call(
        &mut self,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let Some(arg) = args.first().filter(|_| args.len() == 1) else {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new("failure", &[("error", "")]),
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        };
        let site = self.span(file, trimmed_range(node));
        if let Some(ty) = expected
            && let TypeKind::Result(_, error) = *self.sig.types.kind(ty)
        {
            let value = self.check(arg, error);
            return self.make(node, ExprKind::MakeFailure(Box::new(value), site), ty);
        }
        let value = self.infer(arg);
        if !self.is_error_type(arg, value.ty) {
            return self.error_expr(node);
        }
        let never = self.sig.types.never;
        let ty = self.sig.types.intern(TypeKind::Result(never, value.ty));
        self.make(node, ExprKind::MakeFailure(Box::new(value), site), ty)
    }

    /// Reports a value used as an error that isn't one.
    fn is_error_type(&mut self, node: &SyntaxNode, ty: TypeId) -> bool {
        if self.sig.types.involves_error(ty) {
            return false;
        }
        if let Some(bad) = self.sig.not_an_error(ty) {
            let file = self.file();
            let shown = self.sig.types.display(bad);
            let named = self.sig.can_extend_error(bad);
            self.analysis.diagnostics.push(errors::not_an_error_type(
                file,
                trimmed_range(node),
                &shown,
                named,
                "SimpleError({ reason: '…' })",
            ));
            return false;
        }
        true
    }

    /// `fail error`: returns a failure from the function.
    pub(super) fn fail_expr(&mut self, node: &SyntaxNode) -> Expr {
        let file = self.file();
        let Some(value_node) = node.children().find(|c| is_expr(c.kind())) else {
            return self.error_expr(node);
        };
        let value = match self.error_target() {
            Target::Declared(error) => self.check(&value_node, error),
            Target::Nowhere(ret) => {
                let _ = self.infer(&value_node);
                let shown = self.sig.types.display(ret);
                let diagnostic = match self.defaulted_name() {
                    Some(name) => crate::check_errors::default_cannot_fail(
                        file,
                        trimmed_range(node),
                        "fail",
                        &name,
                    ),
                    None => {
                        cannot_fail(file, trimmed_range(node), "fail", &shown, self.ret_range())
                    }
                };
                self.analysis.diagnostics.push(diagnostic);
                return self.diverge_error(node);
            }
            Target::Collect => {
                let value = self.infer(&value_node);
                if self.is_error_type(&value_node, value.ty) {
                    let ty = value.ty;
                    self.frame().errors.push(ty);
                }
                value
            }
            Target::Anything => {
                let value = self.infer(&value_node);
                self.is_error_type(&value_node, value.ty);
                value
            }
        };
        let site = self.span(file, trimmed_range(node));
        let ret = self
            .frames
            .last()
            .and_then(|f| f.ret)
            .unwrap_or(self.sig.types.error);
        let failure = Expr {
            kind: ExprKind::MakeFailure(Box::new(value), site),
            ty: ret,
            span: site,
        };
        self.diverge(node, Stmt::Return(Some(failure)))
    }

    fn diverge_error(&mut self, node: &SyntaxNode) -> Expr {
        let mut e = self.error_expr(node);
        e.ty = self.sig.types.never;
        e
    }

    /// The range of the current top-level function's return type, for
    /// fixes that change it.
    fn ret_range(&self) -> Option<Range<usize>> {
        let frame = self.frames.first()?;
        let def = frame.def?;
        let info = self.analysis.def(def);
        let decl = self.decl_at(info.file, info.range.start)?;
        let lambda = decl.children().find(|c| c.kind() == LAMBDA_EXPR)?;
        let ret = lambda.children().find(|c| c.kind() == RET_TYPE)?;
        ret.children()
            .find(|c| c.kind().is_type())
            .map(|t| trimmed_range(&t))
    }

    /// `try value`: the value of a successful `Result`; a failure is
    /// returned from the function.
    pub(super) fn try_expr(&mut self, node: &SyntaxNode, operand: &SyntaxNode) -> Expr {
        let file = self.file();
        let value = self.infer(operand);
        let (value_ty, error) = match *self.sig.types.kind(value.ty) {
            TypeKind::Result(v, e) => (v, e),
            TypeKind::Error => return self.error_expr(node),
            _ => {
                let shown = self.sig.types.display(value.ty);
                let keyword = first_token(node)
                    .map(|t| {
                        let range: Range<usize> = t.text_range().into();
                        range.start..trimmed_range(operand).start
                    })
                    .unwrap_or(trimmed_range(node));
                self.analysis.diagnostics.push(not_a_result(
                    file,
                    trimmed_range(operand),
                    &shown,
                    keyword,
                ));
                return value;
            }
        };
        match self.error_target() {
            Target::Declared(declared) => {
                let missing: Vec<TypeId> = self
                    .sig
                    .types
                    .order_members(error)
                    .into_iter()
                    .filter(|&m| !self.sig.types.fits(m, declared))
                    .collect();
                if !missing.is_empty() && !self.sig.types.involves_error(declared) {
                    self.report_uncovered(node, operand, &missing, declared);
                }
            }
            Target::Nowhere(ret) => {
                let shown = self.sig.types.display(ret);
                let diagnostic = match self.defaulted_name() {
                    Some(name) => crate::check_errors::default_cannot_fail(
                        file,
                        trimmed_range(node),
                        "try",
                        &name,
                    ),
                    None => cannot_fail(file, trimmed_range(node), "try", &shown, self.ret_range()),
                };
                self.analysis.diagnostics.push(diagnostic);
            }
            Target::Collect => self.frame().errors.push(error),
            Target::Anything => {}
        }
        let site = self.span(file, trimmed_range(node));
        let result_ty = value.ty;
        let temp = self.new_local("result", result_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: result_ty,
            span: site,
        };
        let boolean = self.sig.types.boolean;
        let ret = self
            .frames
            .last()
            .and_then(|f| f.ret)
            .unwrap_or(self.sig.types.error);
        let failed = Expr {
            kind: ExprKind::IsFailure(Box::new(local.clone())),
            ty: boolean,
            span: site,
        };
        let propagate = Expr {
            kind: ExprKind::Propagate(Box::new(local.clone()), site),
            ty: ret,
            span: site,
        };
        let unwrap = Expr {
            kind: ExprKind::UnwrapOk(Box::new(local)),
            ty: value_ty,
            span: site,
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![
                        Stmt::Let(temp, value),
                        Stmt::If(
                            failed,
                            Block {
                                stmts: vec![Stmt::Return(Some(propagate))],
                            },
                            Block::default(),
                        ),
                    ],
                },
                Box::new(unwrap),
            ),
            value_ty,
        )
    }

    fn report_uncovered(
        &mut self,
        node: &SyntaxNode,
        operand: &SyntaxNode,
        missing: &[TypeId],
        declared: TypeId,
    ) {
        let file = self.file();
        let names: Vec<String> = missing.iter().map(|&m| self.sig.types.display(m)).collect();
        let declared_text = self.sig.types.display(declared);
        let fix = self.ret_range().and_then(|range| {
            let frame = self.frames.first()?;
            let ret = frame.ret?;
            let TypeKind::Result(value, error) = *self.sig.types.kind(ret) else {
                return None;
            };
            let mut all = self.sig.types.order_members(error);
            all.extend(missing.iter().copied());
            let error_text: Vec<String> = {
                let mut seen = Vec::new();
                for m in all {
                    let shown = self.sig.types.display(m);
                    if !seen.contains(&shown) {
                        seen.push(shown);
                    }
                }
                seen
            };
            let text = format!(
                "Result<{}, {}>",
                self.sig.types.display(value),
                error_text.join(" | ")
            );
            Some((range, text))
        });
        self.analysis.diagnostics.push(errors_not_covered(
            file,
            trimmed_range(node),
            &names,
            &declared_text,
            fix,
            &super::short_text(operand),
        ));
    }

    /// `result ?? return x`: on a `Result`, the right side is control flow.
    pub(super) fn result_or_else(
        &mut self,
        node: &SyntaxNode,
        value: Expr,
        right: &SyntaxNode,
    ) -> Expr {
        let file = self.file();
        let TypeKind::Result(value_ty, error_ty) = *self.sig.types.kind(value.ty) else {
            return self.error_expr(node);
        };
        let mut fallback = self.infer(right);
        let what = match right.kind() {
            FAIL_EXPR => Some("fail"),
            CONTINUE_EXPR => Some("continue"),
            BREAK_EXPR => Some("break"),
            _ => None,
        };
        let errors = self.sig.types.order_members(error_ty);
        if let Some(what) = what
            && errors.len() > 1
            && !self.sig.types.involves_error(error_ty)
        {
            let shown: Vec<String> = errors.iter().map(|&e| self.sig.types.display(e)).collect();
            let at = trimmed_range(node);
            let operator = node
                .children_with_tokens()
                .find(|e| e.kind() == QUESTION2)
                .map_or(at.clone(), |t| t.text_range().start().into()..at.end);
            self.analysis
                .lints
                .push(crate::check_lints::every_failure_alike(
                    file, operator, what, &shown,
                ));
        }
        let never = self.sig.types.never;
        if fallback.ty != never && !self.sig.types.involves_error(fallback.ty) {
            let left = node
                .children()
                .find(|c| is_expr(c.kind()))
                .map(|c| c.text().to_string())
                .unwrap_or_default();
            self.analysis
                .diagnostics
                .push(value_fallback(file, trimmed_range(right), left.trim()));
            return self.error_expr(node);
        }
        let span = self.span(file, trimmed_range(node));
        let result_ty = value.ty;
        let temp = self.new_local("result", result_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: result_ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let failed = Expr {
            kind: ExprKind::IsFailure(Box::new(local.clone())),
            ty: boolean,
            span,
        };
        match &mut fallback.kind {
            // `?? panic(…)` keeps the failure as the panic's cause.
            ExprKind::Panic(_, cause @ None) => *cause = Some(Box::new(local.clone())),
            // `?? fail …` and `?? return <a Result>` continue its trace.
            ExprKind::Block(block, _) => {
                if let [Stmt::Return(Some(returned))] = block.stmts.as_mut_slice()
                    && matches!(self.sig.types.kind(returned.ty), TypeKind::Result(..))
                {
                    continue_trace(returned, &local);
                }
            }
            _ => {}
        }
        let unwrap = Expr {
            kind: ExprKind::UnwrapOk(Box::new(local)),
            ty: value_ty,
            span,
        };
        let choose = Expr {
            kind: ExprKind::If(Box::new(failed), Box::new(fallback), Box::new(unwrap)),
            ty: value_ty,
            span,
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, value)],
                },
                Box::new(choose),
            ),
            value_ty,
        )
    }

    /// `result.catch((error) => …)`: handles a failure, returning a value
    /// of the success type or another `Result`.
    pub(super) fn catch_call(
        &mut self,
        node: &SyntaxNode,
        receiver: Expr,
        args: &[SyntaxNode],
    ) -> Expr {
        let file = self.file();
        let TypeKind::Result(value_ty, error) = *self.sig.types.kind(receiver.ty) else {
            return self.error_expr(node);
        };
        let Some(handler) = args.first().filter(|_| args.len() == 1) else {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new("catch", &[("handler", "(error) => …")])
                    .called_as(super::callee_text(node, "catch")),
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        };
        // The handler's return type is worked out from its body.
        let infer = self.sig.types.intern(TypeKind::Infer(0));
        let expected = self.sig.types.intern(TypeKind::Function(FnType {
            params: vec![FnParam {
                name: "error".into(),
                ty: error,
                has_default: false,
            }],
            ret: infer,
        }));
        let saved = self.recovering.replace(self.frames.len() + 1);
        let handled = self.expr(handler, Some(expected));
        self.recovering = saved;
        let TypeKind::Function(function) = self.sig.types.kind(handled.ty).clone() else {
            return self.error_expr(node);
        };
        let returned = function.ret;
        // A handler returning the success type never fails: the result is
        // the value itself.
        let returned_kind = self.sig.types.kind(returned).clone();
        let ty = match returned_kind {
            TypeKind::Result(v, e) if self.sig.types.fits(v, value_ty) => {
                self.sig.types.intern(TypeKind::Result(value_ty, e))
            }
            TypeKind::Error => self.sig.types.error,
            _ if self.sig.types.fits(returned, value_ty) => value_ty,
            _ => {
                let wanted = self.sig.types.display(value_ty);
                let found = self.sig.types.display(returned);
                self.analysis.diagnostics.push(errors::mismatch(
                    file,
                    trimmed_range(handler),
                    &format!("{wanted}` or `Result<{wanted}, …>"),
                    &found,
                    Some(
                        "`.catch` gives a value in place of the failure, or another `Result`."
                            .into(),
                    ),
                    &errors::Expectation::default(),
                    errors::Shape::Other,
                ));
                return self.error_expr(node);
            }
        };
        let span = self.span(file, trimmed_range(node));
        let result_ty = receiver.ty;
        let temp = self.new_local("result", result_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: result_ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let failed = Expr {
            kind: ExprKind::IsFailure(Box::new(local.clone())),
            ty: boolean,
            span,
        };
        let error_value = Expr {
            kind: ExprKind::UnwrapFailure(Box::new(local.clone())),
            ty: error,
            span,
        };
        let called = Expr {
            kind: ExprKind::CallValue {
                callee: Box::new(handled),
                args: vec![error_value],
            },
            ty: returned,
            span,
        };
        // A handler that fails again continues the handled failure's trace.
        let mut called = called;
        if matches!(returned_kind, TypeKind::Result(..)) {
            continue_trace(&mut called, &local);
        }
        let called = if returned == ty {
            called
        } else {
            Expr {
                kind: ExprKind::Coerce(Box::new(called)),
                ty,
                span,
            }
        };
        let succeeded = if ty == value_ty {
            Expr {
                kind: ExprKind::UnwrapOk(Box::new(local)),
                ty: value_ty,
                span,
            }
        } else {
            Expr {
                kind: ExprKind::Coerce(Box::new(local)),
                ty,
                span,
            }
        };
        let choose = Expr {
            kind: ExprKind::If(Box::new(failed), Box::new(called), Box::new(succeeded)),
            ty,
            span,
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, receiver)],
                },
                Box::new(choose),
            ),
            ty,
        )
    }

    /// A bare value where a `Result` is expected: the fix wraps it in
    /// `ok(…)`. Returns whether it reported.
    pub(super) fn bare_value(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> bool {
        let TypeKind::Result(value_ty, _) = *self.sig.types.kind(expected) else {
            return false;
        };
        if matches!(self.sig.types.kind(found), TypeKind::Result(..))
            || !self.sig.types.fits(found, value_ty)
        {
            return false;
        }
        let file = self.file();
        let text = node.text().to_string();
        let shown = self.sig.types.display(expected);
        self.analysis
            .diagnostics
            .push(bare_value(file, trimmed_range(node), &shown, text.trim()));
        true
    }

    /// An expression statement whose `Result` is dropped.
    pub(super) fn check_unused(&mut self, node: &SyntaxNode, ty: TypeId) {
        if !matches!(self.sig.types.kind(ty), TypeKind::Result(..)) {
            return;
        }
        let file = self.file();
        let text = node.text().to_string();
        let shown = self.sig.types.display(ty);
        self.analysis.diagnostics.push(unused_result(
            file,
            trimmed_range(node),
            &shown,
            text.trim(),
        ));
    }
}

/// Wraps a `Result` made while handling `handled` so a failure keeps the
/// path `handled` travelled.
fn continue_trace(result: &mut Expr, handled: &Expr) {
    let (ty, span) = (result.ty, result.span);
    let value = std::mem::replace(
        result,
        Expr {
            kind: ExprKind::Null,
            ty,
            span,
        },
    );
    *result = Expr {
        kind: ExprKind::ContinueTrace(Box::new(value), Box::new(handled.clone())),
        ty,
        span,
    };
}

/// The declaration whose value holds `node`, as its keyword and name
/// (`constant handled`), not looking past the function it's in.
fn enclosing_binding(node: &SyntaxNode) -> Option<(String, String)> {
    let decl = node
        .ancestors()
        .take_while(|n| n.kind() != LAMBDA_EXPR)
        .find(|n| n.kind() == BINDING_DECL)?;
    let keyword = decl
        .children_with_tokens()
        .find(|e| matches!(e.kind(), CONSTANT_KW | MUTABLE_KW))?;
    let name = decl
        .children()
        .find(|c| c.kind() == IDENT_PAT)
        .and_then(|pattern| pattern.children().find(|c| c.kind() == NAME))?;
    Some((keyword.to_string(), crate::collect::spelled(&name)))
}
