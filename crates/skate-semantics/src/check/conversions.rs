//! Conversions between built-in types, `TargetType(value)`: numbers
//! (widening gives the type, narrowing a `Result` that fails with
//! `OutOfRange`) and collections (`Map(record)`, `Map(pairs)`,
//! `Set(iterable)`). Conversions involving record types are ordinary
//! named functions.

use super::*;
use crate::types::{FloatKind, IntKind};

/// A number type, by how exactly it holds values.
#[derive(Clone, Copy, PartialEq)]
enum Number {
    Int(IntKind),
    Float(FloatKind),
    Decimal,
}

fn number(kind: &TypeKind) -> Option<Number> {
    match kind {
        TypeKind::Int(k) => Some(Number::Int(*k)),
        TypeKind::Float(k) => Some(Number::Float(*k)),
        TypeKind::Decimal => Some(Number::Decimal),
        _ => None,
    }
}

/// Bits of a whole number a type holds exactly: a float's mantissa, a
/// `decimal`'s 96-bit coefficient.
fn exact_bits(target: Number) -> u32 {
    match target {
        Number::Float(FloatKind::F32) => 24,
        Number::Float(FloatKind::F64) => 53,
        Number::Decimal => 96,
        Number::Int(_) => 128,
    }
}

/// Whether every value of `from` is exactly a value of `to`.
fn widens(from: Number, to: Number) -> bool {
    match (from, to) {
        (Number::Int(a), Number::Int(b)) => {
            let ((a_min, a_max), (b_min, b_max)) = (a.range(), b.range());
            a_min >= b_min && a_max <= b_max
        }
        (Number::Int(a), other) => {
            let (min, max) = a.range();
            let bits = exact_bits(other);
            // The magnitudes a type holds exactly reach 2^bits.
            max <= 1u128 << bits.min(127) && min.unsigned_abs() <= 1u128 << bits.min(127)
        }
        (Number::Float(FloatKind::F32), Number::Float(FloatKind::F64)) => true,
        _ => false,
    }
}

impl Checker<'_> {
    /// `name(args)` for a built-in type `name`.
    pub(super) fn conversion(
        &mut self,
        node: &SyntaxNode,
        name: &str,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let [arg] = args else {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                name,
                &[(String::from("value"), String::new())],
                1,
                args.len(),
                None,
            ));
            self.check_args_loosely(args);
            return self.error_expr(node);
        };
        if arg.kind() == NAMED_ARG {
            self.check_args_loosely(args);
            return self.error_expr(node);
        }
        match name {
            "Map" => return self.map_conversion(node, arg, expected),
            "Set" => return self.set_conversion(node, arg, expected),
            _ => {}
        }
        let target = self.builtin_number(name);
        let Some(target) = target else {
            let value = self.infer(arg);
            let found = self.sig.types.display(value.ty);
            if !self.sig.types.involves_error(value.ty) {
                self.analysis.diagnostics.push(errors::no_conversion(
                    file,
                    trimmed_range(node),
                    &found,
                    name,
                ));
            }
            return self.error_expr(node);
        };
        // A literal becomes the target type directly, checked against
        // its range: `u8(200)` is a `u8`.
        if is_number_literal(arg) {
            return self.check(arg, target);
        }
        let value = self.infer(arg);
        let source = self.sig.types.widen(value.ty);
        if self.sig.types.involves_error(source) {
            return self.error_expr(node);
        }
        let (Some(from), Some(to)) = (
            number(self.sig.types.kind(source)),
            number(self.sig.types.kind(target)),
        ) else {
            let found = self.sig.types.display(value.ty);
            self.analysis.diagnostics.push(errors::no_conversion(
                file,
                trimmed_range(node),
                &found,
                name,
            ));
            return self.error_expr(node);
        };
        if source == target {
            let shown = self.sig.types.display(target);
            let text = arg.text().to_string();
            self.analysis.diagnostics.push(errors::already_type(
                file,
                trimmed_range(arg),
                text.trim(),
                &shown,
                trimmed_range(node),
            ));
            return self.error_expr(node);
        }
        let value = Expr {
            ty: source,
            ..value
        };
        let ty = if widens(from, to) {
            target
        } else {
            let error = self.hooks.out_of_range.unwrap_or(self.sig.types.error);
            self.sig.types.intern(TypeKind::Result(target, error))
        };
        self.make(node, ExprKind::PrimOp(PrimOp::Convert, vec![value]), ty)
    }

    fn builtin_number(&mut self, name: &str) -> Option<TypeId> {
        let types = &mut self.sig.types;
        match name {
            "integer" | "s64" => Some(types.integer),
            "float" | "f64" => Some(types.float),
            "f32" => Some(types.intern(TypeKind::Float(FloatKind::F32))),
            "decimal" => Some(types.decimal),
            _ => IntKind::ALL
                .iter()
                .find(|kind| kind.name() == name)
                .map(|&kind| types.intern(TypeKind::Int(kind))),
        }
    }

    /// `Map({ apple: 1.20 })` (string keys from a record's fields) and
    /// `Map([[1, 'one']])` (from `[key, value]` pairs).
    fn map_conversion(
        &mut self,
        node: &SyntaxNode,
        arg: &SyntaxNode,
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let wanted = expected.and_then(|e| match *self.sig.types.kind(e) {
            TypeKind::Map(key, value) => Some((key, value)),
            _ => None,
        });
        if arg.kind() == OBJECT_EXPR
            || !matches!(arg.kind(), ARRAY_EXPR) && self.peek_is_record(arg)
        {
            let value = self.infer(arg);
            let Some(fields) = self.sig.types.fields(value.ty) else {
                return self.error_expr(node);
            };
            let string = self.sig.types.string;
            let item = match wanted {
                Some((_, item)) => {
                    for field in &fields {
                        if !self.sig.types.fits(field.ty, item)
                            && !self.sig.types.involves_error(field.ty)
                        {
                            self.report_mismatch(arg, field.ty, item);
                        }
                    }
                    item
                }
                None => {
                    let mut item = self.sig.types.never;
                    for field in &fields {
                        item = self.join(arg, item, field.ty, Joined::MapValues);
                    }
                    self.sig.types.widen(item)
                }
            };
            let ty = self.sig.types.intern(TypeKind::Map(string, item));
            return self.make(
                node,
                ExprKind::PrimOp(PrimOp::MapFromRecord, vec![value]),
                ty,
            );
        }
        let pairs_expected = wanted.or_else(|| self.first_pair(arg)).map(|(key, value)| {
            let pair = self.sig.types.intern(TypeKind::Tuple(vec![key, value]));
            self.sig.types.array(pair)
        });
        let value = match pairs_expected {
            Some(e) => self.check(arg, e),
            None => self.infer(arg),
        };
        let pair = match *self.sig.types.kind(value.ty) {
            TypeKind::Array(pair) => Some(pair),
            _ => None,
        };
        let entry = pair.and_then(|p| match self.sig.types.kind(p) {
            TypeKind::Tuple(items) if items.len() == 2 => Some((items[0], items[1])),
            _ => None,
        });
        let Some((key, item)) = entry else {
            if !self.sig.types.involves_error(value.ty) {
                let found = self.sig.types.display(value.ty);
                self.analysis.diagnostics.push(errors::no_conversion(
                    file,
                    trimmed_range(node),
                    &found,
                    "Map",
                ));
            }
            return self.error_expr(node);
        };
        if let Some(part) = self.sig.types.incomparable_part(key) {
            let (shown, part) = (self.sig.types.display(key), self.sig.types.display(part));
            self.analysis.diagnostics.push(errors::not_comparable(
                file,
                trimmed_range(arg),
                "==",
                &shown,
                &part,
            ));
            return self.error_expr(node);
        }
        let ty = self.sig.types.intern(TypeKind::Map(key, item));
        self.make(
            node,
            ExprKind::PrimOp(PrimOp::MapFromPairs, vec![value]),
            ty,
        )
    }

    /// The key and value types of `[[key, value], …]` written out, from
    /// its first pair.
    fn first_pair(&mut self, arg: &SyntaxNode) -> Option<(TypeId, TypeId)> {
        if arg.kind() != ARRAY_EXPR {
            return None;
        }
        let first = arg.children().find(|c| is_expr(c.kind()))?;
        if first.kind() != ARRAY_EXPR {
            return None;
        }
        let parts: Vec<SyntaxNode> = first.children().filter(|c| is_expr(c.kind())).collect();
        let [key, value] = parts.as_slice() else {
            return None;
        };
        let key = self.peek_type(key)?;
        let value = self.peek_type(value)?;
        Some((self.sig.types.widen(key), self.sig.types.widen(value)))
    }

    /// Whether `node` is a record value (an object literal or anything
    /// whose type has fields), without keeping its lowering.
    fn peek_is_record(&mut self, node: &SyntaxNode) -> bool {
        self.peek_type(node).is_some_and(|ty| {
            matches!(
                self.sig.types.kind(ty),
                TypeKind::Record(_) | TypeKind::Named(..)
            )
        })
    }

    /// `Set(items)` from any iterable: an array, a `Set`, an `Iterator`,
    /// a `Map`'s entries or a type with `@iterate`.
    fn set_conversion(
        &mut self,
        node: &SyntaxNode,
        arg: &SyntaxNode,
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let wanted = expected.and_then(|e| match *self.sig.types.kind(e) {
            TypeKind::Set(item) => Some(self.sig.types.array(item)),
            _ => None,
        });
        let value = match (wanted, arg.kind()) {
            (Some(e), ARRAY_EXPR) => self.check(arg, e),
            _ => self.infer(arg),
        };
        if self.sig.types.involves_error(value.ty) {
            return self.error_expr(node);
        }
        let Some(iteration) = self.iteration(arg, value.ty) else {
            return self.error_expr(node);
        };
        let item = self.sig.types.widen(iteration.item());
        if let Some(part) = self.sig.types.incomparable_part(item) {
            let (shown, part) = (self.sig.types.display(item), self.sig.types.display(part));
            self.analysis.diagnostics.push(errors::not_comparable(
                file,
                trimmed_range(arg),
                "==",
                &shown,
                &part,
            ));
            return self.error_expr(node);
        }
        let ty = self.sig.types.intern(TypeKind::Set(item));
        let value = match iteration {
            Iteration::Hook(callee, item) => {
                let iterator = self.sig.types.intern(TypeKind::Iterator(item));
                let span = value.span;
                Expr {
                    kind: ExprKind::Call {
                        callee,
                        args: vec![value],
                    },
                    ty: iterator,
                    span,
                }
            }
            _ => value,
        };
        self.make(node, ExprKind::PrimOp(PrimOp::SetFrom, vec![value]), ty)
    }
}
