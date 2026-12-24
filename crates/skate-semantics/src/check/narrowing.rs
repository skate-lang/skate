//! Narrowing: a passing test narrows a name that can't change.
//!
//! `if (failed is HttpError) { failed.status }` reads `failed` as an
//! `HttpError` inside the block, and `return … if (user == null);` reads
//! `user` as a `User` after it. A test records what it proves about its
//! subject when it's lowered ([`Checker::record_test`]); a condition's
//! facts are gathered from its parts ([`Checker::facts`]) and pushed for
//! the code the condition governs, and a read of the name inside wraps
//! the local in a `Downcast` to the narrower type ([`Checker::narrowed`]).
//!
//! Only names that can't change narrow: a constant or parameter of the
//! function, never a `mutable`. A lambda's captured copy can't be
//! assigned, so a name narrowed where the lambda is written stays so
//! inside it. A `Result`'s failing side doesn't narrow (the emitter
//! would unwrap a value that may have failed).

use std::ops::Range;

use super::*;

/// A narrowed name: where it's declared.
pub(super) type Key = (FileId, usize);

/// What a test proves about a name.
#[derive(Clone, Debug)]
pub(super) struct Narrow {
    pub(super) key: Key,
    pub(super) ty: TypeId,
    /// The test that proved it, for a message about a value it narrowed.
    pub(super) test: Range<usize>,
}

/// What a condition proves when it's true and when it's false.
#[derive(Clone, Debug, Default)]
pub(super) struct Facts {
    pub(super) when_true: Vec<Narrow>,
    pub(super) when_false: Vec<Narrow>,
}

impl Facts {
    fn swapped(self) -> Facts {
        Facts {
            when_true: self.when_false,
            when_false: self.when_true,
        }
    }
}

impl Checker<'_> {
    /// The declaration of the name `node` reads, if it's one that can
    /// narrow: a local constant or parameter, through parentheses.
    pub(super) fn narrowable(&mut self, node: &SyntaxNode) -> Option<Key> {
        let node = strip_parens(node);
        if node.kind() != NAME_REF {
            return None;
        }
        let file = self.file();
        match self
            .analysis
            .resolution(file, name_range(&node).start)
            .cloned()?
        {
            Resolution::Local { range, .. } => {
                let (id, _, _) = self.local(range.start)?;
                let frame = self.frames.last()?;
                (!frame.locals[id.0 as usize].mutable).then_some((file, range.start))
            }
            // A top-level constant: there is no top-level `mutable`.
            Resolution::Def(def) => {
                let def = self.analysis.def(def);
                (def.kind == DefKind::Value).then_some((def.file, def.name_range.start))
            }
            Resolution::Builtin => None,
        }
    }

    /// Records what the test at `node` proves about `subject`, whose type
    /// where it's tested is `current`: true, it's a `pattern`; false, it's
    /// what's left, when that is a type.
    pub(super) fn record_test(
        &mut self,
        node: &SyntaxNode,
        subject: &SyntaxNode,
        current: TypeId,
        pattern: TypeId,
        negated: bool,
    ) {
        let Some(key) = self.narrowable(subject) else {
            return;
        };
        if self.sig.types.involves_error(current) {
            return;
        }
        let test = trimmed_range(node);
        // A pattern that was reported: where it passed, the name is the
        // error type, so what it's used for isn't reported again.
        if self.sig.types.involves_error(pattern) {
            let error = self.sig.types.error;
            let facts = Facts {
                when_true: vec![Narrow {
                    key,
                    ty: error,
                    test,
                }],
                when_false: Vec::new(),
            };
            let file = self.file();
            let at = trimmed_range(node);
            self.tests.insert((file, at.start, at.end), facts);
            return;
        }
        let mut facts = Facts::default();
        if let TypeKind::Result(..) = self.sig.types.kind(current) {
            // As a binding reads it: the success or an error, unwrapped.
            facts.when_true.push(Narrow {
                key,
                ty: pattern,
                test,
            });
        } else {
            let members = self.testable(current);
            let (hits, rest): (Vec<TypeId>, Vec<TypeId>) = members
                .iter()
                .partition(|&&member| self.sig.types.fits(member, pattern));
            if let Some(ty) = self.passed(current, pattern) {
                facts.when_true.push(Narrow {
                    key,
                    ty,
                    test: test.clone(),
                });
            }
            // What's left is a type only when the test split a union. When
            // it took every alternative, nothing is left: `never`, which a
            // read ignores, so an earlier fact can't stand in for it.
            if !hits.is_empty() {
                let ty = if rest.is_empty() {
                    self.sig.types.never
                } else {
                    self.sig.types.union(rest)
                };
                facts.when_false.push(Narrow { key, ty, test });
            }
        }
        let facts = if negated { facts.swapped() } else { facts };
        let file = self.file();
        let at = trimmed_range(node);
        self.tests.insert((file, at.start, at.end), facts);
    }

    /// What a value of type `current` is once it passed a test for
    /// `pattern`: the members that fit, or the pattern itself when it
    /// extends the value's type (`failed is HttpError` on an `Error`);
    /// `None` when that tells nothing new.
    pub(super) fn passed(&mut self, current: TypeId, pattern: TypeId) -> Option<TypeId> {
        if let TypeKind::Result(..) = self.sig.types.kind(current) {
            return (pattern != current).then_some(pattern);
        }
        // A record type written inline narrows to itself: the value has
        // its fields, whichever alternative it is (`Circle`, or a `Json`
        // read as one). Other alternatives of the pattern add the members
        // they fit.
        let shapes: Vec<TypeId> = self
            .sig
            .types
            .members(pattern)
            .into_iter()
            .filter(|&m| self.is_shape(m))
            .collect();
        if !shapes.is_empty() && !self.sig.types.fits(current, pattern) {
            let others: Vec<TypeId> = self
                .sig
                .types
                .members(pattern)
                .into_iter()
                .filter(|m| !shapes.contains(m))
                .collect();
            let mut narrowed = shapes.clone();
            for member in self.testable(current) {
                let named = others.iter().any(|&o| self.sig.types.fits(member, o));
                let shaped = shapes.iter().any(|&s| self.sig.types.fits(member, s));
                if named && !shaped {
                    narrowed.push(member);
                }
            }
            let ty = self.sig.types.union(narrowed);
            return (ty != current).then_some(ty);
        }
        let hits: Vec<TypeId> = self
            .testable(current)
            .into_iter()
            .filter(|&member| self.sig.types.fits(member, pattern))
            .collect();
        // A type extending the value's narrows it (`failed is HttpError`
        // on an `Error`); a literal doesn't narrow `integer` or `string`
        // to itself, which would make `n` after `1 =>` the type `1`.
        let literal = self
            .sig
            .types
            .members(pattern)
            .iter()
            .all(|&m| matches!(self.sig.types.kind(m), TypeKind::Literal(_)));
        let ty = if !hits.is_empty() {
            self.sig.types.union(hits)
        } else if literal {
            // `1 =>` on `integer | null`: the members the literal is one
            // of (`integer`), never the literal itself.
            let holding: Vec<TypeId> = self
                .testable(current)
                .into_iter()
                .filter(|&member| self.sig.types.fits(pattern, member))
                .collect();
            if holding.is_empty() {
                return None;
            }
            self.sig.types.union(holding)
        } else if self.sig.types.fits(pattern, current) {
            pattern
        } else {
            return None;
        };
        (ty != current).then_some(ty)
    }

    /// What the condition `node` proves: its recorded tests, through
    /// parentheses, `&&`, `||` and a comparison with `false` or `true`.
    pub(super) fn facts(&self, node: &SyntaxNode) -> Facts {
        let node = strip_parens(node);
        let file = self.file();
        let at = trimmed_range(&node);
        if let Some(facts) = self.tests.get(&(file, at.start, at.end)) {
            return facts.clone();
        }
        if node.kind() != BIN_EXPR {
            return Facts::default();
        }
        let operands: Vec<SyntaxNode> = node.children().filter(|c| is_expr(c.kind())).collect();
        let [left, right] = operands.as_slice() else {
            return Facts::default();
        };
        match operator_token(&node).map(|t| t.kind()) {
            // Both held; the right was checked with the left's facts, so
            // its come later and are the narrower.
            Some(AMP2) => {
                let mut when_true = self.facts(left).when_true;
                when_true.extend(self.facts(right).when_true);
                Facts {
                    when_true,
                    when_false: Vec::new(),
                }
            }
            Some(PIPE2) => {
                let mut when_false = self.facts(left).when_false;
                when_false.extend(self.facts(right).when_false);
                Facts {
                    when_true: Vec::new(),
                    when_false,
                }
            }
            // `(c) == false` is `c` failing; `(c) == true` is `c`.
            Some(op @ (EQ2 | NEQ)) => {
                let (test, literal) = match (bool_literal(left), bool_literal(right)) {
                    (None, Some(b)) => (left, b),
                    (Some(b), None) => (right, b),
                    _ => return Facts::default(),
                };
                let facts = self.facts(test);
                if literal == (op == EQ2) {
                    facts
                } else {
                    facts.swapped()
                }
            }
            _ => Facts::default(),
        }
    }

    /// Runs `body` with `facts` holding, and forgets them after.
    pub(super) fn with_facts<T>(
        &mut self,
        facts: Vec<Narrow>,
        body: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.narrowed.push(
            facts
                .into_iter()
                .map(|narrow| (narrow.key, narrow))
                .collect(),
        );
        let result = body(self);
        self.narrowed.pop();
        result
    }

    /// Makes `facts` hold for the rest of the enclosing block: after an
    /// early exit, the test that would have left is known to have failed.
    pub(super) fn hold_for_rest(&mut self, facts: Vec<Narrow>) {
        if let Some(scope) = self.narrowed.last_mut() {
            for narrow in facts {
                scope.insert(narrow.key, narrow);
            }
        }
    }

    /// Records what `node` proves for the code after it, if it ran to
    /// its end.
    pub(super) fn record_after(&mut self, node: &SyntaxNode, facts: Vec<Narrow>) {
        if facts.is_empty() {
            return;
        }
        let file = self.file();
        let at = trimmed_range(node);
        self.afters.insert((file, at.start, at.end), facts);
    }

    /// Holds for the rest of the block what a statement's whole value
    /// proved. Only a whole value: one nested in a branch or an operand
    /// might not have run.
    pub(super) fn hold_after(&mut self, value: &SyntaxNode) {
        let value = strip_parens(value);
        let file = self.file();
        let at = trimmed_range(&value);
        if let Some(facts) = self.afters.get(&(file, at.start, at.end)).cloned() {
            self.hold_for_rest(facts);
        }
    }

    /// What the name declared at `key` is narrowed to here, if anything.
    /// Narrowed to `never` is code no value reaches, where the name keeps
    /// its declared type rather than making every use an error.
    pub(super) fn narrowing_of(&self, key: Key) -> Option<&Narrow> {
        let never = self.sig.types.never;
        self.narrowed
            .iter()
            .rev()
            .find_map(|scope| scope.get(&key))
            .filter(|narrow| narrow.ty != never)
    }

    /// A read of a local, narrowed when a test governs it.
    pub(super) fn read_local(
        &mut self,
        node: &SyntaxNode,
        id: LocalId,
        ty: TypeId,
        decl: usize,
    ) -> Expr {
        let key = (self.file(), decl);
        let narrowed = self
            .narrowing_of(key)
            .map(|narrow| narrow.ty)
            .filter(|&narrow| narrow != ty)
            .filter(|_| {
                self.frames
                    .last()
                    .is_some_and(|f| !f.locals[id.0 as usize].mutable)
            });
        let Some(narrow) = narrowed else {
            return self.make(node, ExprKind::Local(id), ty);
        };
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        let local = Expr {
            kind: ExprKind::Local(id),
            ty,
            span,
        };
        self.make(node, ExprKind::Downcast(Box::new(local)), narrow)
    }

    /// A read of a top-level constant, narrowed when a test governs it.
    pub(super) fn read_global(
        &mut self,
        node: &SyntaxNode,
        id: GlobalId,
        ty: TypeId,
        def: DefId,
    ) -> Expr {
        let declared = self.analysis.def(def);
        let key = (declared.file, declared.name_range.start);
        let Some(narrow) = self.narrowing_of(key).map(|n| n.ty).filter(|&n| n != ty) else {
            return self.make(node, ExprKind::Global(id), ty);
        };
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        let global = Expr {
            kind: ExprKind::Global(id),
            ty,
            span,
        };
        self.make(node, ExprKind::Downcast(Box::new(global)), narrow)
    }

    /// Where the name `operand` was narrowed, if a test narrowed it here.
    pub(super) fn narrowed_by(&mut self, operand: &SyntaxNode) -> Option<Range<usize>> {
        let key = self.narrowable(operand)?;
        self.narrowing_of(key).map(|narrow| narrow.test.clone())
    }

    /// Adds "narrowed by this test" to the diagnostic just reported, when
    /// `operand` is a name a test narrowed: the reader didn't write the
    /// type the message names. For a test the narrowing made pointless (a
    /// second `x == null`), the help says to remove it, not to compare
    /// other types.
    pub(super) fn point_to_narrowing(&mut self, operand: &SyntaxNode) {
        let Some(key) = self.narrowable(operand) else {
            return;
        };
        let Some(narrow) = self.narrowing_of(key).cloned() else {
            return;
        };
        let file = self.file();
        let name = crate::collect::spelled(&strip_parens(operand));
        let shown = self.sig.types.display(narrow.ty);
        let Some(mut last) = self.analysis.diagnostics.pop() else {
            return;
        };
        let null = self.sig.types.null;
        let can_be_null = self.sig.types.members(narrow.ty).contains(&null);
        let note = match last.code.as_str() {
            "E0317" | "E0311" | "E0338" if !can_be_null => {
                format!("After that test, `{name}` is `{shown}` here, so it can't be `null`.")
            }
            "E0507" => {
                format!("After that test, `{name}` is `{shown}` here, so this test can't pass.")
            }
            _ => format!("After that test, `{name}` is `{shown}` here."),
        };
        match last.code.as_str() {
            "E0311" => {
                last.help.clear();
                last = last.help("remove this test: it always gives the same answer");
            }
            "E0507" => {
                last.help.clear();
                last = last.help("remove this test or arm: it can't pass here");
            }
            _ => {}
        }
        self.analysis.diagnostics.push(
            last.secondary(
                span(file, narrow.test),
                format!("`{name}` was narrowed by this test"),
            )
            .note(note),
        );
    }
}

fn strip_parens(node: &SyntaxNode) -> SyntaxNode {
    let mut node = node.clone();
    while node.kind() == PAREN_EXPR {
        match node.children().find(|c| is_expr(c.kind())) {
            Some(inner) => node = inner,
            None => break,
        }
    }
    node
}

fn bool_literal(node: &SyntaxNode) -> Option<bool> {
    let node = strip_parens(node);
    if node.kind() != LITERAL {
        return None;
    }
    match node.text().to_string().trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn span(file: FileId, range: Range<usize>) -> skate_diagnostics::Span {
    skate_diagnostics::Span {
        file,
        start: range.start,
        end: range.end,
    }
}
