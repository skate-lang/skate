//! Conversions between built-in types, `TargetType(value)`: numbers
//! (widening gives the type, narrowing a `Result` that fails with
//! `OutOfRange`) and collections (`Map(record)`, `Set(iterable)`, and
//! `Map()`/`Set()` for an empty one). Conversions involving record
//! types are ordinary named functions.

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
        // `Map()` and `Set()`: an empty collection, typed from where it
        // is used, as `[]` is.
        if args.is_empty() && matches!(name, "Map" | "Set") {
            return self.empty_collection(node, name, expected);
        }
        let [arg] = args else {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new(name, &[("value", "")]),
                args.len(),
                &[],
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
            "bytes" => return self.bytes_conversion(node, arg),
            "string" => return self.text_conversion(node, arg),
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

    /// `bytes(text)`: the text's UTF-8 bytes, which never fails.
    fn bytes_conversion(&mut self, node: &SyntaxNode, arg: &SyntaxNode) -> Expr {
        let string = self.sig.types.string;
        let value = self.infer(arg);
        if self.sig.types.involves_error(value.ty) {
            return self.error_expr(node);
        }
        if !self.sig.types.fits(value.ty, string) {
            let found = self.sig.types.display(value.ty);
            let file = self.file();
            self.analysis.diagnostics.push(errors::no_conversion(
                file,
                trimmed_range(node),
                &found,
                "bytes",
            ));
            return self.error_expr(node);
        }
        let bytes = self.sig.types.bytes;
        self.make(
            node,
            ExprKind::PrimOp(PrimOp::BytesFromText, vec![value]),
            bytes,
        )
    }

    /// `string(data)`: the bytes read as text, which fails when they
    /// aren't UTF-8 -- so it is a narrowing conversion, like `try u8(n)`.
    fn text_conversion(&mut self, node: &SyntaxNode, arg: &SyntaxNode) -> Expr {
        let bytes = self.sig.types.bytes;
        let value = self.infer(arg);
        if self.sig.types.involves_error(value.ty) {
            return self.error_expr(node);
        }
        if value.ty != bytes {
            let found = self.sig.types.display(value.ty);
            let file = self.file();
            self.analysis.diagnostics.push(errors::no_conversion(
                file,
                trimmed_range(node),
                &found,
                "string",
            ));
            return self.error_expr(node);
        }
        let string = self.sig.types.string;
        let error = self.hooks.invalid_utf8.unwrap_or(self.sig.types.error);
        let ty = self.sig.types.intern(TypeKind::Result(string, error));
        self.make(
            node,
            ExprKind::PrimOp(PrimOp::TextFromBytes, vec![value]),
            ty,
        )
    }

    /// `Map()` and `Set()`. An empty collection has nothing to convert,
    /// so its type comes from where it is used; with nothing to go on it
    /// holds `never`, as `[]` is a `never[]`. It lowers to the
    /// conversion of an empty source, which needs no operation of its
    /// own: an empty record has no fields to become entries, and an
    /// empty array no items to become members.
    fn empty_collection(
        &mut self,
        node: &SyntaxNode,
        name: &str,
        expected: Option<TypeId>,
    ) -> Expr {
        let never = self.sig.types.never;
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        if name == "Map" {
            let ty = match expected.map(|e| self.sig.types.kind(e).clone()) {
                Some(TypeKind::Map(key, value)) => self.sig.types.intern(TypeKind::Map(key, value)),
                _ => self.sig.types.intern(TypeKind::Map(never, never)),
            };
            let empty = self.sig.types.empty_record;
            let record = Expr {
                kind: ExprKind::MakeRecord {
                    tag: None,
                    fields: Vec::new(),
                },
                ty: empty,
                span,
            };
            let held = Expr {
                kind: ExprKind::TypeArg(empty),
                ty: empty,
                span,
            };
            return self.make(
                node,
                ExprKind::PrimOp(PrimOp::MapFromRecord, vec![record, held]),
                ty,
            );
        }
        let item = match expected.map(|e| self.sig.types.kind(e).clone()) {
            Some(TypeKind::Set(item)) => item,
            _ => never,
        };
        let ty = self.sig.types.intern(TypeKind::Set(item));
        let items = Expr {
            kind: ExprKind::MakeArray(Vec::new()),
            ty: self.sig.types.array(item),
            span,
        };
        self.make(node, ExprKind::PrimOp(PrimOp::SetFrom, vec![items]), ty)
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

    /// `Headers({ 'content-type': 'application/json' })` and
    /// `Query({ tag: 'new' })`. Both are `native` types, so nothing in
    /// Skate could write one otherwise -- which a test and, later, an
    /// HTTP client both need. A record's fields become the entries, one
    /// value each; repeats go through the message's `addHeader`. A
    /// `Map<string, string>` is taken as well, for entries that are
    /// computed. `None` when `decl` is another native type, which
    /// `construct` then reports as unbuildable.
    pub(super) fn multi_map(
        &mut self,
        node: &SyntaxNode,
        decl: TypeDeclId,
        arg: &SyntaxNode,
        type_name: &str,
    ) -> Option<Expr> {
        let file = self.sig.types.decl(decl).file;
        if !matches!(type_name, "Headers" | "Query")
            || self.program.info(file).module != "@skate.http"
        {
            return None;
        }
        let wanted = format!("{type_name}.from");
        let def = self
            .analysis
            .defs
            .iter()
            .position(|d| d.name == wanted && matches!(d.kind, DefKind::Associated { .. }))
            .map(|i| DefId(i as u32))?;
        let callee = self.functions.get(&def).copied()?;
        let string = self.sig.types.string;
        let entries = self.sig.types.intern(TypeKind::Map(string, string));
        let value = if arg.kind() == OBJECT_EXPR || self.peek_is_record(arg) {
            self.map_conversion(node, arg, Some(entries))
        } else {
            self.check(arg, entries)
        };
        let ty = self.sig.types.intern(TypeKind::Named(decl, Vec::new()));
        Some(self.make(
            node,
            ExprKind::Call {
                callee,
                args: vec![value],
            },
            ty,
        ))
    }

    /// `Map({ apple: 1.20 })`: string keys from a record's fields.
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
                            // At the entry that doesn't fit, not at the
                            // whole record: the record may hold many,
                            // and only one of them is wrong.
                            let at = entry_value(arg, &field.name);
                            self.report_mismatch(at.as_ref().unwrap_or(arg), field.ty, item);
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
            // The record's type goes with it: a value held as a record
            // type may have more fields than the type lists, and the
            // map's entries are the type's, as its value type is.
            let held = self.make(arg, ExprKind::TypeArg(value.ty), value.ty);
            return self.make(
                node,
                ExprKind::PrimOp(PrimOp::MapFromRecord, vec![value, held]),
                ty,
            );
        }
        // A record is the only source: a `Map` with keys of another
        // type is built empty, with `Map()`, and filled with `set`. An
        // array is reported without inferring it, so an array of pairs
        // is answered by this rather than by the mixed-element error its
        // own elements would raise.
        if arg.kind() == ARRAY_EXPR {
            // `peek_type` keeps no diagnostics, so an array of pairs
            // shows as the array it is rather than reporting its own
            // mixed elements.
            let found = match self.peek_type(arg) {
                Some(ty) => self.sig.types.display(ty),
                None => "array".to_string(),
            };
            self.analysis.diagnostics.push(errors::no_conversion(
                file,
                trimmed_range(node),
                &found,
                "Map",
            ));
            return self.error_expr(node);
        }
        let value = self.infer(arg);
        if !self.sig.types.involves_error(value.ty) {
            let found = self.sig.types.display(value.ty);
            self.analysis.diagnostics.push(errors::no_conversion(
                file,
                trimmed_range(node),
                &found,
                "Map",
            ));
        }
        self.error_expr(node)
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
    /// a `Map`'s entries or a type with `@iterate`. A `Map` goes through
    /// its entry iterator, so `set_from` never sees a map.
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
        if let Some(part) = self.sig.types.incomparable_value(item) {
            let (shown, part) = (self.sig.types.display(item), self.sig.types.display(part));
            self.analysis.diagnostics.push(errors::not_comparable(
                file,
                trimmed_range(arg),
                "==",
                &shown,
                &part,
                None,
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
            // A set of a map's entries holds the `{ key, value }`
            // records its iteration builds.
            Iteration::Map(entry) => {
                let iterator = self.sig.types.intern(TypeKind::Iterator(entry));
                let span = value.span;
                Expr {
                    kind: ExprKind::PrimOp(
                        PrimOp::MapEntries,
                        vec![
                            value,
                            Expr {
                                kind: ExprKind::TypeArg(entry),
                                ty: entry,
                                span,
                            },
                        ],
                    ),
                    ty: iterator,
                    span,
                }
            }
            _ => value,
        };
        self.make(node, ExprKind::PrimOp(PrimOp::SetFrom, vec![value]), ty)
    }
}

/// The node holding the value of a record literal's field, for a
/// diagnostic that should point at one entry rather than all of them.
fn entry_value(record: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    record
        .children()
        .filter(|c| c.kind() == OBJECT_FIELD)
        .find(|field| super::object_key(field).is_some_and(|(found, _)| found == name))
        .and_then(|field| field.children().filter(|c| is_expr(c.kind())).last())
}
