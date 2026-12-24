//! `is` tests and `match`: patterns checked against the type of the value
//! they test, bindings, exhaustiveness, and their lowering to type tests
//! and `if` chains.

use super::*;
use crate::check_errors::{
    ambiguous_arguments, block_arm_stays, impossible_test, misplaced_binding, non_exhaustive,
    unchecked_arguments, untagged_record_test,
};
use crate::ir::Test;

/// One alternative of a pattern (`'paid' | 'refunded'` has two).
#[derive(Clone, Debug)]
enum Alt {
    /// `else`: everything.
    Else,
    /// A type: a record type (tested by tag), a built-in type, `null`.
    Type(TypeId),
    /// A literal value, by equality.
    Value(TypeId),
    /// `[]`, `[first, second]` or `[first, ...rest]`: an array of this
    /// shape — `fixed` elements, and with `rest` any number after them.
    /// Tested by length, read by index.
    Array {
        array: TypeId,
        fixed: usize,
        rest: bool,
    },
}

/// A pattern checked against the scrutinee's type.
struct Checked {
    alts: Vec<Alt>,
    /// The name it binds, with the type the value has once matched.
    binding: Option<(SyntaxNode, TypeId)>,
    /// Names bound inside an array pattern, in the order written.
    array_names: Vec<ArrayName>,
}

/// A name an array pattern binds: the element at `at`, or, for a rest
/// pattern, the array from `at` on.
struct ArrayName {
    name: SyntaxNode,
    ty: TypeId,
    at: usize,
    rest: bool,
}

/// Which values of a tested type a record shape takes (`shape_fit`).
#[derive(Default)]
struct ShapeFit {
    /// The alternatives whose every value has the shape's fields.
    always: Vec<TypeId>,
    /// Subtypes of an alternative that have them when it doesn't.
    tags: Vec<TypeDeclId>,
    /// A `Json` is among the alternatives, read as `readAs` reads it.
    json: bool,
    /// Some other alternative may have them, depending on what a type
    /// variable stands for: its value is checked when the program runs.
    values: bool,
}

impl ShapeFit {
    fn never(&self) -> bool {
        self.always.is_empty() && self.tags.is_empty() && !self.json && !self.values
    }
}

/// What a `match` must cover: each member of the scrutinee's type, with
/// `boolean` split into `true` and `false`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Member(TypeId),
    Bool(bool),
}

impl Checker<'_> {
    /// The alternatives a value of type `scrutinee` can be told apart by.
    fn items(&mut self, scrutinee: TypeId) -> Vec<Item> {
        let mut items = Vec::new();
        for member in self.testable(scrutinee) {
            if member == self.sig.types.boolean {
                items.push(Item::Bool(true));
                items.push(Item::Bool(false));
            } else if let TypeKind::Literal(Lit::Bool(value)) = self.sig.types.kind(member) {
                items.push(Item::Bool(*value));
            } else {
                items.push(Item::Member(member));
            }
        }
        items
    }

    /// The type a pattern names, read against the scrutinee: a generic
    /// record type written without arguments takes them from the matching
    /// member (`Page` on `Page<User> | NotFound`).
    fn pattern_type(&mut self, node: &SyntaxNode, scrutinee: TypeId) -> TypeId {
        let file = self.file();
        match node.kind() {
            PATH_TYPE => {
                let Some(name) = node.children().find(|c| c.kind() == NAME_REF) else {
                    return self.sig.types.error;
                };
                let decl = match self
                    .analysis
                    .resolution(file, name_range(&name).start)
                    .cloned()
                {
                    Some(Resolution::Def(def)) => {
                        let def = self.analysis.def(def).clone();
                        self.sig
                            .entry(self.analysis, (def.file, def.name_range.start))
                    }
                    Some(Resolution::Local { file: f, range }) => {
                        self.sig.entry(self.analysis, (f, range.start))
                    }
                    _ => None,
                };
                if let Some(TypeEntry::Decl(decl)) = decl
                    && !self.sig.types.decl(decl).params.is_empty()
                {
                    let type_name = self.sig.types.decl(decl).name.clone();
                    if node.children().any(|c| c.kind() == GENERIC_ARG_LIST) {
                        self.analysis.diagnostics.push(unchecked_arguments(
                            file,
                            trimmed_range(node),
                            &type_name,
                        ));
                        return self.sig.types.error;
                    }
                    let members: Vec<TypeId> = self.testable(scrutinee).into_iter().filter(|&m| {
                        matches!(self.sig.types.kind(m), TypeKind::Named(d, _) if self.sig.types.decl(*d).ancestors.contains(&decl))
                    }).collect();
                    // `Page` on `Page<User> | Page<Order>`: the test can't
                    // tell them apart, so neither set of arguments can be
                    // assumed.
                    if members.len() > 1 {
                        let shown: Vec<String> =
                            members.iter().map(|&m| self.sig.types.display(m)).collect();
                        self.analysis.diagnostics.push(ambiguous_arguments(
                            file,
                            trimmed_range(node),
                            &type_name,
                            &shown,
                        ));
                        return self.sig.types.error;
                    }
                    let member = members.first().copied();
                    return match member {
                        Some(m) => match self.sig.types.kind(m).clone() {
                            TypeKind::Named(d, args) if d == decl => {
                                self.sig.types.intern(TypeKind::Named(decl, args))
                            }
                            // A subtype of the generic type: its arguments
                            // aren't known from here.
                            _ => {
                                self.analysis.diagnostics.push(unchecked_arguments(
                                    file,
                                    trimmed_range(node),
                                    &type_name,
                                ));
                                self.sig.types.error
                            }
                        },
                        None => {
                            self.report_impossible(node, scrutinee, &type_name);
                            self.sig.types.error
                        }
                    };
                }
                self.lower_type(node)
            }
            PAREN_TYPE => match node.children().find(|c| c.kind().is_type()) {
                Some(inner) => self.pattern_type(&inner, scrutinee),
                None => self.sig.types.error,
            },
            UNION_TYPE => {
                let members: Vec<TypeId> = node
                    .children()
                    .filter(|c| c.kind().is_type())
                    .map(|m| self.pattern_type(&m, scrutinee))
                    .collect();
                self.sig.types.union(members)
            }
            _ => self.lower_type(node),
        }
    }

    fn report_impossible(&mut self, node: &SyntaxNode, scrutinee: TypeId, pattern: &str) {
        let file = self.file();
        let found = self.sig.types.display(scrutinee);
        self.analysis
            .diagnostics
            .push(impossible_test(file, trimmed_range(node), pattern, &found));
    }

    /// Whether a value of type `scrutinee` can ever match `pattern`: some
    /// member fits it, or it fits some member (a subtype test).
    fn related(&mut self, pattern: TypeId, scrutinee: TypeId) -> bool {
        let members = self.testable(scrutinee);
        let types = &mut self.sig.types;
        if types.involves_error(pattern) || types.involves_error(scrutinee) {
            return true;
        }
        types.members(pattern).into_iter().all(|p| {
            members.iter().any(|&m| {
                // A literal matches an equal literal, or its primitive
                // type; `'z'` never matches `'a' | 'b'`.
                let literal = |t: TypeId| matches!(types.kind(t), TypeKind::Literal(_));
                if literal(p) && literal(m) {
                    return p == m;
                }
                let (wp, wm) = (types.widen(p), types.widen(m));
                types.fits(m, p) || types.fits(p, m) || wp == wm || types.share_subtype(p, m)
            })
        })
    }

    /// Checks a pattern (an arm's, or the right side of `is`) against the
    /// scrutinee's type.
    fn check_pattern(&mut self, node: &SyntaxNode, scrutinee: TypeId) -> Checked {
        let mut checked = Checked {
            alts: Vec::new(),
            binding: None,
            array_names: Vec::new(),
        };
        match node.kind() {
            ELSE_PAT => checked.alts.push(Alt::Else),
            LITERAL_PAT => {
                let ty = crate::signatures::literal_type(&mut self.sig.types, node);
                self.literal_alts(node, ty, scrutinee, &mut checked.alts);
            }
            BINDING_PAT => {
                let Some(name) = node.children().find(|c| c.kind() == NAME) else {
                    return checked;
                };
                let ty = node
                    .children()
                    .find(|c| c.kind().is_type())
                    .map(|t| self.type_alts(&t, scrutinee, &mut checked.alts))
                    .unwrap_or(self.sig.types.error);
                checked.binding = Some((name, ty));
            }
            TYPE_PAT => {
                if let Some(ty) = node.children().find(|c| c.kind().is_type()) {
                    self.type_alts(&ty, scrutinee, &mut checked.alts);
                }
            }
            ARRAY_PAT => {
                let item = match self.sig.types.members(scrutinee).into_iter().find_map(|m| {
                    match self.sig.types.kind(m) {
                        TypeKind::Array(item) => Some(*item),
                        _ => None,
                    }
                }) {
                    Some(item) => item,
                    None => {
                        if !self.sig.types.involves_error(scrutinee) {
                            self.report_impossible(node, scrutinee, "an array");
                        }
                        self.sig.types.error
                    }
                };
                let parts: Vec<SyntaxNode> = node.children().collect();
                let array = self.sig.types.array(item);
                let mut fixed = 0;
                let mut rest = false;
                for (i, part) in parts.iter().enumerate() {
                    let name = part.children().find(|c| c.kind() == NAME);
                    match part.kind() {
                        // The rest of the array: whatever is left after
                        // the elements before it, so it comes last.
                        REST_PAT if i + 1 == parts.len() => {
                            rest = true;
                            if let Some(name) = name {
                                checked.array_names.push(ArrayName {
                                    name,
                                    ty: array,
                                    at: fixed,
                                    rest: true,
                                });
                            }
                        }
                        REST_PAT => self.unsupported(
                            part,
                            "a rest pattern before the elements after it",
                            "the compiler can only collect the rest at the end",
                            Some(format!(
                                "move it last: `[{}, ...{}]`",
                                parts[i + 1..]
                                    .iter()
                                    .map(|p| p.text().to_string())
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                name.as_ref().map(name_text).unwrap_or_default()
                            )),
                        ),
                        IDENT_PAT => {
                            if let Some(name) = name {
                                checked.array_names.push(ArrayName {
                                    name,
                                    ty: item,
                                    at: fixed,
                                    rest: false,
                                });
                            }
                            fixed += 1;
                        }
                        // What the parser couldn't read: reported there.
                        ERROR => self.poison(),
                        // `[{ id }, ...rest]`: a pattern of its own in
                        // an element's place.
                        _ => {
                            self.unsupported(
                                part,
                                "a pattern inside an array pattern",
                                "the compiler can only bind a name to an element yet",
                                Some(
                                    "bind the element to a name and match on it inside the arm"
                                        .to_string(),
                                ),
                            );
                            fixed += 1;
                        }
                    }
                }
                checked.alts.push(Alt::Array { array, fixed, rest });
            }
            // A bare type written where a pattern is expected (`x is
            // string`).
            kind if kind.is_type() => {
                self.type_alts(node, scrutinee, &mut checked.alts);
            }
            _ => {}
        }
        checked
    }

    /// The alternatives of a type pattern; returns the type a binding of
    /// it has.
    fn type_alts(&mut self, node: &SyntaxNode, scrutinee: TypeId, alts: &mut Vec<Alt>) -> TypeId {
        let ty = self.pattern_type(node, scrutinee);
        if self.sig.types.is_error(ty) {
            alts.push(Alt::Type(ty));
            return ty;
        }
        // Each alternative must be possible on its own. A record type
        // written inline is a structural test, weighed by `shape_fit`
        // instead: one that can never hold is a warning, not an error.
        let impossible = self
            .sig
            .types
            .members(ty)
            .into_iter()
            .find(|&m| !self.is_shape(m) && !self.related(m, scrutinee));
        if let Some(member) = impossible {
            let pattern = self.sig.types.display(member);
            self.report_impossible(node, scrutinee, &pattern);
            alts.push(Alt::Type(self.sig.types.error));
            return self.sig.types.error;
        }
        let shapes: Vec<TypeId> = self
            .sig
            .types
            .members(ty)
            .into_iter()
            .filter(|&m| self.is_shape(m))
            .collect();
        if !self.sig.types.involves_error(scrutinee) {
            for &shape in &shapes {
                if self.sig.types.fits(scrutinee, shape) {
                    continue;
                }
                let fit = self.shape_fit(shape, scrutinee);
                if let Some(diagnostic) = self.unanswerable(node, shape, scrutinee, &fit) {
                    self.analysis.diagnostics.push(diagnostic);
                    alts.push(Alt::Type(self.sig.types.error));
                    return self.sig.types.error;
                }
                if fit.never() {
                    let lint = self.never_fits(node, shape, scrutinee, shapes.len() == 1);
                    self.analysis.lints.push(lint);
                }
            }
        }
        for member in self.sig.types.members(ty) {
            if matches!(self.sig.types.kind(member), TypeKind::Literal(_)) {
                alts.push(Alt::Value(member));
            } else {
                alts.push(Alt::Type(member));
            }
        }
        ty
    }

    /// Whether a pattern's alternative is a record type written inline,
    /// which is tested structurally (`{ radius: integer }`).
    pub(super) fn is_shape(&self, ty: TypeId) -> bool {
        matches!(self.sig.types.kind(ty), TypeKind::Record(fields) if !fields.iter().all(Field::is_hook))
    }

    /// Which values of `scrutinee` have the fields of `shape`, each with
    /// a value of its field's type. Named types are decided here, from
    /// their declarations, and told apart by their tags when the program
    /// runs; a `Json` or a type variable could be anything, so its value
    /// is checked field by field then.
    fn shape_fit(&mut self, shape: TypeId, scrutinee: TypeId) -> ShapeFit {
        let mut fit = ShapeFit::default();
        let json = self.sig.types.json_decl;
        for member in self.testable(scrutinee) {
            if member == self.sig.types.null {
                continue;
            }
            if self.sig.types.fits(member, shape) {
                fit.always.push(member);
                continue;
            }
            match self.sig.types.kind(member).clone() {
                TypeKind::Named(decl, _) if Some(decl) == json => fit.json = true,
                TypeKind::Param(_) => fit.values = true,
                TypeKind::Named(decl, _)
                    if self.sig.types.decl(decl).opaque.is_none()
                        && !self.sig.types.decl(decl).native =>
                {
                    // Its fields hold a type variable's values, which
                    // only the running program knows.
                    if self.could_fit(member, shape) {
                        fit.values = true;
                        continue;
                    }
                    // A subtype may have the fields its parent doesn't:
                    // a `Circle` that is a `Shape`.
                    let subtypes: Vec<(TypeDeclId, Vec<TypeParamId>)> = self
                        .sig
                        .types
                        .decls()
                        .filter(|(id, sub)| *id != decl && sub.ancestors.contains(&decl))
                        .map(|(id, sub)| (id, sub.params.clone()))
                        .collect();
                    for (sub, params) in subtypes {
                        let args: Vec<TypeId> = params
                            .iter()
                            .map(|&p| self.sig.types.intern(TypeKind::Param(p)))
                            .collect();
                        let generic = !args.is_empty();
                        let ty = self.sig.types.intern(TypeKind::Named(sub, args));
                        if !generic && self.sig.types.fits(ty, shape) {
                            fit.tags.push(sub);
                        } else if generic && self.could_fit(ty, shape) {
                            fit.values = true;
                        }
                    }
                }
                _ => {}
            }
        }
        fit
    }

    /// Whether a named type's fields could hold what `shape` asks for,
    /// depending on what its type variables stand for: each field it
    /// names is there, with a type that fits or that involves one.
    fn could_fit(&mut self, ty: TypeId, shape: TypeId) -> bool {
        let (Some(have), Some(wanted)) = (self.sig.types.fields(ty), self.sig.types.fields(shape))
        else {
            return false;
        };
        let mut open = false;
        for w in &wanted {
            let Some(h) = have.iter().find(|h| h.name == w.name) else {
                return false;
            };
            if self.sig.types.fits(h.ty, w.ty) {
                continue;
            }
            if self.sig.types.params_in(h.ty).is_empty()
                && !(self.is_shape(w.ty) && self.could_fit(h.ty, w.ty))
            {
                return false;
            }
            open = true;
        }
        open
    }

    /// The error for a test that can't be answered when the program
    /// runs, if it can't: a `Json` is read as `readAs` reads it, which
    /// needs plain data, and any other value is checked by what it is,
    /// which can't show an opaque type, a function or type arguments.
    fn unanswerable(
        &mut self,
        node: &SyntaxNode,
        shape: TypeId,
        scrutinee: TypeId,
        fit: &ShapeFit,
    ) -> Option<skate_diagnostics::Diagnostic> {
        let problem = if fit.json {
            self.not_data(shape, true, super::type_args::Boundary::Json)
                .map(|problem| (true, problem))
        } else {
            None
        };
        let (json, problem) = match problem {
            Some(found) => found,
            None if fit.values => (false, self.unchecked_part(shape, "")?),
            None => return None,
        };
        let file = self.file();
        let record = self.sig.types.display(shape);
        let found = self.sig.types.display(scrutinee);
        Some(untagged_record_test(
            file,
            trimmed_range(node),
            &record,
            &found,
            &problem,
            json,
        ))
    }

    /// The part of a shape whose values don't show their type when the
    /// program runs, described for a message.
    fn unchecked_part(&mut self, ty: TypeId, path: &str) -> Option<String> {
        let at = |what: String| {
            if path.is_empty() {
                what
            } else {
                format!("`{path}` is {what}")
            }
        };
        let types = &self.sig.types;
        match types.kind(ty).clone() {
            TypeKind::Error
            | TypeKind::Never
            | TypeKind::Null
            | TypeKind::Bool
            | TypeKind::Int(_)
            | TypeKind::Float(_)
            | TypeKind::Decimal
            | TypeKind::Bytes
            | TypeKind::Literal(_) => None,
            TypeKind::Text(params) if params == types.empty_record => None,
            TypeKind::Array(item) | TypeKind::Set(item) => {
                self.unchecked_part(item, &format!("{path}[]"))
            }
            TypeKind::Map(_, value) => self.unchecked_part(value, &format!("{path}[]")),
            TypeKind::Union(members) => members
                .iter()
                .find_map(|&member| self.unchecked_part(member, path)),
            TypeKind::Record(fields) => fields.iter().find_map(|field| {
                let inner = if path.is_empty() {
                    field.name.clone()
                } else {
                    format!("{path}.{}", field.name)
                };
                self.unchecked_part(field.ty, &inner)
            }),
            TypeKind::Named(decl, _) if Some(decl) == types.json_decl => None,
            TypeKind::Named(id, args) => {
                let shown = types.display(ty);
                let decl = types.decl(id);
                if decl.opaque.is_some() {
                    Some(at(format!(
                        "a `{shown}`, which a running program sees only as the value inside it"
                    )))
                } else if decl.native || Some(id) == types.secret_decl {
                    Some(at(format!("a `{shown}`, which isn't a record")))
                } else if !args.is_empty() {
                    Some(at(format!(
                        "a `{shown}`, whose type arguments a value doesn't carry"
                    )))
                } else {
                    None
                }
            }
            _ => {
                let shown = types.display(ty);
                Some(at(format!(
                    "a `{shown}`, which a value can't be checked against"
                )))
            }
        }
    }

    /// L0022: a shape no value of `scrutinee` can have. `whole` says the
    /// shape is the whole pattern, so the test is always false.
    fn never_fits(
        &mut self,
        node: &SyntaxNode,
        shape: TypeId,
        scrutinee: TypeId,
        whole: bool,
    ) -> skate_diagnostics::Diagnostic {
        let file = self.file();
        let record = self.sig.types.display(shape);
        let found = self.sig.types.display(scrutinee);
        let wanted = self.sig.types.fields(shape).unwrap_or_default();
        // The nearest miss: an alternative with every field the shape
        // names, one of them of another type.
        let mut miss = None;
        for member in self.testable(scrutinee) {
            let Some(have) = self.sig.types.fields(member) else {
                continue;
            };
            let paired: Option<Vec<(Field, Field)>> = wanted
                .iter()
                .map(|w| {
                    have.iter()
                        .find(|h| h.name == w.name)
                        .map(|h| (w.clone(), h.clone()))
                })
                .collect();
            let Some(paired) = paired else {
                continue;
            };
            let wrong = paired
                .iter()
                .find(|(w, h)| !self.sig.types.fits(h.ty, w.ty))
                .cloned();
            if let Some((w, h)) = wrong {
                let reason = format!(
                    "`{}` has `{}`, but as `{}`, not `{}`",
                    self.sig.types.display(member),
                    w.name,
                    self.sig.types.display(h.ty),
                    self.sig.types.display(w.ty),
                );
                let fixed: Vec<String> = paired
                    .iter()
                    .map(|(w, h)| format!("{}: {}", w.name, self.sig.types.display(h.ty)))
                    .collect();
                miss = Some((reason, format!("{{ {} }}", fixed.join(", "))));
                break;
            }
        }
        let names: Vec<String> = wanted.iter().map(|f| format!("`{}`", f.name)).collect();
        let (reason, suggestion) = match miss {
            Some((reason, suggestion)) => (reason, Some(suggestion)),
            None => (
                format!(
                    "no alternative of `{found}` has {} {}",
                    if names.len() == 1 {
                        "a field"
                    } else {
                        "the fields"
                    },
                    names.join(", ")
                ),
                None,
            ),
        };
        crate::check_lints::never_fits(
            file,
            trimmed_range(node),
            &record,
            &found,
            &reason,
            suggestion.as_deref(),
            whole,
        )
    }

    fn literal_alts(
        &mut self,
        node: &SyntaxNode,
        ty: TypeId,
        scrutinee: TypeId,
        alts: &mut Vec<Alt>,
    ) {
        if ty == self.sig.types.null {
            if !self.related(ty, scrutinee) {
                self.report_impossible(node, scrutinee, "null");
            }
            alts.push(Alt::Type(ty));
            return;
        }
        if !self.related(ty, scrutinee) {
            let pattern = self.sig.types.display(ty);
            self.report_impossible(node, scrutinee, &pattern);
        }
        alts.push(Alt::Value(ty));
    }

    /// Which items an alternative covers completely.
    fn covers(&mut self, alt: &Alt, item: Item) -> bool {
        match (alt, item) {
            (Alt::Else, _) => true,
            (Alt::Type(ty), Item::Member(m)) => self.sig.types.fits(m, *ty),
            (Alt::Type(ty), Item::Bool(_)) => *ty == self.sig.types.boolean,
            (Alt::Value(v), Item::Member(m)) => *v == m,
            (Alt::Value(v), Item::Bool(b)) => {
                matches!(self.sig.types.kind(*v), TypeKind::Literal(Lit::Bool(x)) if *x == b)
            }
            // `[...all]` is every array; any other shape leaves some
            // length over, and the arms are weighed up together.
            (
                Alt::Array {
                    fixed: 0,
                    rest: true,
                    ..
                },
                Item::Member(m),
            ) => matches!(self.sig.types.kind(m), TypeKind::Array(_)),
            (Alt::Array { .. }, _) => false,
        }
    }

    /// Whether an alternative can match none of the values still
    /// unmatched: it neither covers nor narrows any item left.
    fn reaches_nothing(&mut self, alt: &Alt, items: &[Item]) -> bool {
        let boolean = self.sig.types.boolean;
        // A shape reaches an item it might fit.
        if let Alt::Type(shape) = alt
            && self.is_shape(*shape)
        {
            return items.iter().all(|&item| match item {
                Item::Member(m) => self.shape_fit(*shape, m).never(),
                Item::Bool(_) => true,
            });
        }
        items.iter().all(|&item| match (alt, item) {
            (Alt::Else, _) => false,
            (Alt::Array { .. }, _) => false,
            (Alt::Type(ty) | Alt::Value(ty), Item::Bool(b)) => {
                !(*ty == boolean
                    || matches!(self.sig.types.kind(*ty), TypeKind::Literal(Lit::Bool(x)) if *x == b))
            }
            (Alt::Type(ty) | Alt::Value(ty), Item::Member(m)) => {
                !(*ty == m
                    || self.sig.types.fits(m, *ty)
                    || self.sig.types.fits(*ty, m)
                    || self.sig.types.share_subtype(*ty, m))
            }
        })
    }

    /// The runtime test for one alternative against the value in `local`.
    fn alt_test(&mut self, alt: &Alt, local: LocalId, scrutinee: TypeId, span: SpanId) -> Expr {
        let boolean = self.sig.types.boolean;
        let value = Expr {
            kind: ExprKind::Local(local),
            ty: scrutinee,
            span,
        };
        let kind = match alt {
            Alt::Else => ExprKind::Const(Const::Bool(true)),
            Alt::Type(ty) if self.sig.types.is_error(*ty) => {
                self.poison();
                ExprKind::Error
            }
            Alt::Type(ty) if self.sig.types.fits(scrutinee, *ty) => {
                ExprKind::Const(Const::Bool(true))
            }
            Alt::Type(ty) if *ty == self.sig.types.null => {
                ExprKind::TypeTest(Box::new(value), Test::Null)
            }
            Alt::Type(shape) if self.is_shape(*shape) => {
                return self.shape_test(*shape, value, scrutinee, span);
            }
            Alt::Type(ty) => match self.sig.types.kind(*ty).clone() {
                // An opaque type has no tag: a value *is* what it
                // holds, so a tag test could never be true. The one
                // union it can be in is `T | null` (E0320 refuses the
                // rest), where "is a `T`" is "isn't null".
                TypeKind::Named(decl, _) if self.sig.types.decl(decl).opaque.is_some() => {
                    ExprKind::TypeTest(Box::new(value), Test::NotNull)
                }
                TypeKind::Named(decl, _) => ExprKind::TypeTest(Box::new(value), Test::Tag(decl)),
                TypeKind::Error => {
                    self.poison();
                    ExprKind::Error
                }
                _ => ExprKind::TypeTest(Box::new(value), Test::Kind(*ty)),
            },
            Alt::Value(ty) => {
                let constant = match self.sig.types.kind(*ty).clone() {
                    TypeKind::Literal(Lit::String(text)) => Const::String(text),
                    TypeKind::Literal(Lit::Int {
                        negative,
                        magnitude,
                    }) => Const::Int {
                        negative,
                        magnitude,
                    },
                    TypeKind::Literal(Lit::Bool(b)) => Const::Bool(b),
                    _ => {
                        self.poison();
                        return Expr {
                            kind: ExprKind::Error,
                            ty: boolean,
                            span,
                        };
                    }
                };
                ExprKind::PrimOp(
                    PrimOp::Equal,
                    vec![
                        value,
                        Expr {
                            kind: ExprKind::Const(constant),
                            ty: *ty,
                            span,
                        },
                    ],
                )
            }
            // An array's shape is its length: exactly as many elements
            // as the pattern writes out, or at least that many when it
            // ends in `...rest`.
            Alt::Array { array, fixed, rest } => {
                let array = *array;
                if self.sig.types.involves_error(array) {
                    self.poison();
                    return Expr {
                        kind: ExprKind::Error,
                        ty: boolean,
                        span,
                    };
                }
                let items = self.narrowed(value.clone(), scrutinee, array, span);
                let length = Expr {
                    kind: ExprKind::PrimOp(PrimOp::Length, vec![items]),
                    ty: self.sig.types.integer,
                    span,
                };
                let count = Expr {
                    kind: ExprKind::Const(Const::Int {
                        negative: false,
                        magnitude: *fixed as u128,
                    }),
                    ty: self.sig.types.integer,
                    span,
                };
                let op = if *rest {
                    PrimOp::GreaterEqual
                } else {
                    PrimOp::Equal
                };
                let shape = Expr {
                    kind: ExprKind::PrimOp(op, vec![length, count]),
                    ty: boolean,
                    span,
                };
                // A value that may not be an array at all is asked that
                // first: `xs.length` makes no sense for a `null`.
                if self.sig.types.fits(scrutinee, array) {
                    shape.kind
                } else {
                    let is_array = Expr {
                        kind: ExprKind::TypeTest(Box::new(value), Test::Kind(array)),
                        ty: boolean,
                        span,
                    };
                    ExprKind::PrimOp(PrimOp::And, vec![is_array, shape])
                }
            }
        };
        Expr {
            kind,
            ty: boolean,
            span,
        }
    }

    /// The runtime test for a record shape: a tag test for each named
    /// type that has its fields, and a check of the value itself where
    /// a `Json` or a type variable may have them (`shape_fit`).
    fn shape_test(&mut self, shape: TypeId, value: Expr, scrutinee: TypeId, span: SpanId) -> Expr {
        let boolean = self.sig.types.boolean;
        let fit = self.shape_fit(shape, scrutinee);
        let mut tests: Vec<Test> = Vec::new();
        for member in fit.always {
            tests.push(match self.sig.types.kind(member).clone() {
                // Opaque, or a record with no name beside `null` (E0320
                // refuses any other union of one): no tag to look for,
                // so "is one" is "isn't null".
                TypeKind::Named(decl, _) if self.sig.types.decl(decl).opaque.is_some() => {
                    Test::NotNull
                }
                TypeKind::Named(decl, _) => Test::Tag(decl),
                TypeKind::Record(_) => Test::NotNull,
                _ => Test::Kind(member),
            });
        }
        tests.extend(fit.tags.into_iter().map(Test::Tag));
        if fit.json || fit.values {
            tests.push(Test::Shape(shape));
        }
        let mut tests = tests.into_iter().map(|test| Expr {
            kind: ExprKind::TypeTest(Box::new(value.clone()), test),
            ty: boolean,
            span,
        });
        let Some(first) = tests.next() else {
            return Expr {
                kind: ExprKind::Const(Const::Bool(false)),
                ty: boolean,
                span,
            };
        };
        tests.fold(first, |all, next| Expr {
            kind: ExprKind::PrimOp(PrimOp::Or, vec![all, next]),
            ty: boolean,
            span,
        })
    }

    /// A tested value as the type a passed test gives it: itself when
    /// that is already its type, else an explicit `Downcast`.
    fn narrowed(&mut self, value: Expr, from: TypeId, to: TypeId, span: SpanId) -> Expr {
        if from == to || self.sig.types.is_error(to) {
            return value;
        }
        Expr {
            kind: ExprKind::Downcast(Box::new(value)),
            ty: to,
            span,
        }
    }

    /// The test for a whole pattern: its alternatives joined with `||`.
    fn pattern_test(
        &mut self,
        checked: &Checked,
        local: LocalId,
        scrutinee: TypeId,
        span: SpanId,
    ) -> Expr {
        let mut tests: Vec<Expr> = checked
            .alts
            .iter()
            .map(|alt| self.alt_test(alt, local, scrutinee, span))
            .collect();
        let boolean = self.sig.types.boolean;
        let mut test = tests.pop().unwrap_or(Expr {
            kind: ExprKind::Const(Const::Bool(false)),
            ty: boolean,
            span,
        });
        while let Some(previous) = tests.pop() {
            test = Expr {
                kind: ExprKind::PrimOp(PrimOp::Or, vec![previous, test]),
                ty: boolean,
                span,
            };
        }
        test
    }

    /// Declares a pattern's bindings, returning the statements that give
    /// them their values (after the test passed).
    fn bind_pattern(
        &mut self,
        checked: &Checked,
        local: LocalId,
        scrutinee: TypeId,
        span: SpanId,
    ) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        if let Some((name, ty)) = &checked.binding {
            let ty = *ty;
            let id = self.new_local(&name_text(name), ty, false);
            self.bind_name(name, id);
            let value = Expr {
                kind: ExprKind::Local(local),
                ty: scrutinee,
                span,
            };
            let value = if ty == scrutinee || self.sig.types.is_error(ty) {
                value
            } else {
                Expr {
                    kind: ExprKind::Downcast(Box::new(value)),
                    ty,
                    span,
                }
            };
            stmts.push(Stmt::Let(id, value));
        }
        if checked.array_names.is_empty() {
            return stmts;
        }
        let array = checked.alts.iter().find_map(|alt| match alt {
            Alt::Array { array, .. } => Some(*array),
            _ => None,
        });
        let Some(array) = array.filter(|&a| !self.sig.types.involves_error(a)) else {
            // The pattern was reported; its names have no value.
            for name in &checked.array_names {
                let id = self.new_local(&name_text(&name.name), name.ty, false);
                self.bind_name(&name.name, id);
            }
            self.poison();
            return stmts;
        };
        // The array once, then its elements by position: the test has
        // passed, so every position the pattern names is there.
        let integer = self.sig.types.integer;
        let value = Expr {
            kind: ExprKind::Local(local),
            ty: scrutinee,
            span,
        };
        let items = self.narrowed(value, scrutinee, array, span);
        let matched = self.new_local("items", array, false);
        stmts.push(Stmt::Let(matched, items));
        let whole = |ty: TypeId| Expr {
            kind: ExprKind::Local(matched),
            ty,
            span,
        };
        let count = |at: usize| Expr {
            kind: ExprKind::Const(Const::Int {
                negative: false,
                magnitude: at as u128,
            }),
            ty: integer,
            span,
        };
        let slice = self
            .find_self_function(array, "slice")
            .and_then(|def| self.functions.get(&def).copied());
        for name in &checked.array_names {
            let id = self.new_local(&name_text(&name.name), name.ty, false);
            self.bind_name(&name.name, id);
            let value = if name.rest {
                // `...rest` is the array from its position on, which is
                // what `slice` gives.
                let Some(slice) = slice else {
                    // `slice` is the standard library's, always there.
                    self.poison();
                    continue;
                };
                let length = Expr {
                    kind: ExprKind::PrimOp(PrimOp::Length, vec![whole(array)]),
                    ty: integer,
                    span,
                };
                Expr {
                    kind: ExprKind::Call {
                        callee: slice,
                        args: vec![whole(array), count(name.at), length],
                    },
                    ty: array,
                    span,
                }
            } else {
                Expr {
                    kind: ExprKind::PrimOp(PrimOp::Element, vec![whole(array), count(name.at)]),
                    ty: name.ty,
                    span,
                }
            };
            stmts.push(Stmt::Let(id, value));
        }
        stmts
    }

    /// `x is Type` and `x is name: Type`: a boolean test; a binding is
    /// given its value as part of the test, so the rest of an `&&` chain
    /// and the governed block see it.
    pub(super) fn is_test(&mut self, node: &SyntaxNode) -> Expr {
        let Some(value_node) = node.children().find(|c| is_expr(c.kind())) else {
            return self.error_expr(node);
        };
        let value = self.infer(&value_node);
        let scrutinee = value.ty;
        let Some(pattern) = node
            .children()
            .filter(|c| c.kind() == BINDING_PAT || c.kind().is_type())
            .last()
        else {
            return self.error_expr(node);
        };
        let reported = self.analysis.diagnostics.len();
        let checked = self.check_pattern(&pattern, scrutinee);
        if self.analysis.diagnostics.len() > reported {
            // `x is null` on a name a test already narrowed.
            self.point_to_narrowing(&value_node);
        }
        if checked.binding.is_some() {
            self.check_binding_place(node);
        }
        // What the test proves about its subject, when that's a name.
        let tested = match &checked.binding {
            Some((_, ty)) => Some(*ty),
            None => {
                let types: Vec<TypeId> = checked
                    .alts
                    .iter()
                    .filter_map(|alt| match alt {
                        Alt::Type(ty) | Alt::Value(ty) => Some(*ty),
                        _ => None,
                    })
                    .collect();
                (!types.is_empty()).then(|| self.sig.types.union(types))
            }
        };
        if let Some(pattern_ty) = tested {
            self.record_test(node, &value_node, scrutinee, pattern_ty, false);
        }
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        let temp = self.new_local("tested", scrutinee, false);
        let test = self.pattern_test(&checked, temp, scrutinee, span);
        let binds = self.bind_pattern(&checked, temp, scrutinee, span);
        let boolean = self.sig.types.boolean;
        let test = if binds.is_empty() {
            test
        } else {
            let truth = Expr {
                kind: ExprKind::Const(Const::Bool(true)),
                ty: boolean,
                span,
            };
            Expr {
                kind: ExprKind::PrimOp(
                    PrimOp::And,
                    vec![
                        test,
                        Expr {
                            kind: ExprKind::Block(Block { stmts: binds }, Box::new(truth)),
                            ty: boolean,
                            span,
                        },
                    ],
                ),
                ty: boolean,
                span,
            }
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, value)],
                },
                Box::new(test),
            ),
            boolean,
        )
    }

    /// A binding under `||` in a condition might have no value. (The
    /// parser already rejects bindings outside conditions and under
    /// `== false`.)
    fn check_binding_place(&mut self, node: &SyntaxNode) {
        let mut current = node.clone();
        let mut under_or = false;
        while let Some(parent) = current.parent() {
            match parent.kind() {
                PAREN_EXPR => current = parent,
                BIN_EXPR => match operator_token(&parent).map(|t| t.kind()) {
                    Some(AMP2) => current = parent,
                    Some(PIPE2) => {
                        under_or = true;
                        current = parent;
                    }
                    _ => return,
                },
                CONDITION if under_or => break,
                _ => return,
            }
        }
        if !under_or {
            return;
        }
        let file = self.file();
        let binding = node
            .children()
            .find(|c| c.kind() == BINDING_PAT)
            .map(|b| trimmed_range(&b))
            .unwrap_or_else(|| trimmed_range(node));
        self.analysis.diagnostics.push(misplaced_binding(
            file,
            binding,
            "Under `||`, the other side can make the condition true when this test fails, so the name might have no value",
        ));
    }

    /// `match (x) { … }`: as an expression, or as a statement when
    /// `out` is given (its arms may then be blocks).
    pub(super) fn match_expr(
        &mut self,
        node: &SyntaxNode,
        expected: Option<TypeId>,
        out: Option<&mut Vec<Stmt>>,
    ) -> Expr {
        let Some(scrutinee_node) = node.children().find(|c| is_expr(c.kind())) else {
            return self.error_expr(node);
        };
        let value = self.infer(&scrutinee_node);
        let scrutinee = value.ty;
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        let temp = self.new_local("matched", scrutinee, false);
        let statement = out.is_some();
        // A name as the subject narrows in each arm.
        let subject = self.narrowable(&scrutinee_node);
        // Per arm: whether it always leaves, and what it narrowed the
        // subject to (`None`: nothing, so all of it).
        let mut outcomes: Vec<(bool, Option<TypeId>)> = Vec::new();
        let mut arms: Vec<(Expr, Vec<Stmt>, Option<Expr>, Block)> = Vec::new();
        let mut items = self.items(scrutinee);
        // The array shapes the arms cover: the exact lengths, and the
        // shortest `...rest` arm, which covers every length from there
        // on.
        let mut exact: Vec<usize> = Vec::new();
        let mut from: Option<usize> = None;
        let mut arm_types = Vec::new();
        let mut has_else = false;
        for arm in node.children().filter(|c| c.kind() == MATCH_ARM) {
            let Some(pattern) = arm.children().find(|c| is_pattern(c.kind())) else {
                continue;
            };
            let reported = self.analysis.diagnostics.len();
            let checked = self.check_pattern(&pattern, scrutinee);
            if self.analysis.diagnostics.len() > reported {
                // An arm a narrowed subject can't match: say which test.
                self.point_to_narrowing(&scrutinee_node);
            }
            let before = items.clone();
            let dead = !checked.alts.is_empty()
                && !self.sig.types.involves_error(scrutinee)
                && checked
                    .alts
                    .iter()
                    .all(|alt| self.reaches_nothing(alt, &items));
            if dead {
                self.analysis
                    .lints
                    .push(crate::check_lints::unreachable_arm(
                        file,
                        trimmed_range(&arm),
                        arm_removal(&arm),
                        pattern.text().to_string().trim(),
                        has_else,
                    ));
            }
            for alt in &checked.alts {
                match alt {
                    Alt::Else => has_else = true,
                    Alt::Array { fixed, rest, .. } => {
                        if *rest {
                            from = Some(from.map_or(*fixed, |first: usize| first.min(*fixed)));
                        } else {
                            exact.push(*fixed);
                        }
                    }
                    _ => {}
                }
                let alt = alt.clone();
                let mut remaining = Vec::new();
                for item in items {
                    if !self.covers(&alt, item) {
                        remaining.push(item);
                    }
                }
                items = remaining;
            }
            let test = self.pattern_test(&checked, temp, scrutinee, span);
            let binds = self.bind_pattern(&checked, temp, scrutinee, span);
            let facts = match subject {
                Some(key) => self.arm_narrowing(key, &checked, &before, scrutinee, &pattern),
                None => Vec::new(),
            };
            let narrowed_to = facts.first().map(|narrow| narrow.ty);
            let body = arm.children().filter(|c| is_expr(c.kind())).last();
            let (value, block) = self.with_facts(facts, |checker| {
                checker.arm_body(body, statement, expected, &arm, &mut arm_types)
            });
            let never = self.sig.types.never;
            let leaves = match &value {
                Some(value) => value.ty == never,
                None => crate::returns::diverges(&block, never),
            };
            outcomes.push((leaves, narrowed_to));
            arms.push((test, binds, value, block));
        }
        // Past the `match`, the subject is what the arms that don't
        // leave matched: `B => { return …; }` takes `B` away.
        if let Some(key) = subject
            && outcomes.iter().any(|(leaves, _)| *leaves)
            && !matches!(self.sig.types.kind(scrutinee), TypeKind::Result(..))
        {
            let staying: Option<Vec<TypeId>> = outcomes
                .iter()
                .filter(|(leaves, _)| !leaves)
                .map(|(_, ty)| *ty)
                .collect();
            if let Some(staying) = staying.filter(|types| !types.is_empty()) {
                let ty = self.sig.types.union(staying);
                if ty != scrutinee {
                    let test = trimmed_range(node);
                    self.record_after(node, vec![super::narrowing::Narrow { key, ty, test }]);
                }
            }
        }
        self.finish_match(
            node, items, has_else, from, exact, scrutinee, statement, out, arms, arm_types, temp,
            value, span, expected, file,
        )
    }

    /// What an arm proves about the subject `key`: the type it matched,
    /// or for `else` what the arms before it left.
    fn arm_narrowing(
        &mut self,
        key: super::narrowing::Key,
        checked: &Checked,
        before: &[Item],
        scrutinee: TypeId,
        pattern: &SyntaxNode,
    ) -> Vec<super::narrowing::Narrow> {
        if self.sig.types.involves_error(scrutinee) {
            return Vec::new();
        }
        let test = trimmed_range(pattern);
        let ty = if checked.alts.iter().any(|alt| matches!(alt, Alt::Else)) {
            // What's left of a `Result` isn't narrowed (see `narrowing`).
            if matches!(self.sig.types.kind(scrutinee), TypeKind::Result(..)) {
                return Vec::new();
            }
            let mut left = Vec::new();
            let bools: Vec<bool> = before
                .iter()
                .filter_map(|item| match item {
                    Item::Bool(b) => Some(*b),
                    Item::Member(_) => None,
                })
                .collect();
            for item in before {
                if let Item::Member(member) = item {
                    left.push(*member);
                }
            }
            // `boolean` was split into `true` and `false`: both left is
            // `boolean` again, one is that literal.
            match bools.as_slice() {
                [] => {}
                [only] => left.push(self.sig.types.intern(TypeKind::Literal(Lit::Bool(*only)))),
                _ => left.push(self.sig.types.boolean),
            }
            if left.is_empty() {
                return Vec::new();
            }
            let ty = self.sig.types.union(left);
            (ty != scrutinee).then_some(ty)
        } else {
            let types: Vec<TypeId> = checked
                .alts
                .iter()
                .filter_map(|alt| match alt {
                    Alt::Type(ty) | Alt::Value(ty) => Some(*ty),
                    // `[first, ...rest]` on a nullable array: an array.
                    Alt::Array { array, .. } => Some(*array),
                    Alt::Else => None,
                })
                .collect();
            if types.is_empty() {
                return Vec::new();
            }
            let pattern_ty = self.sig.types.union(types);
            // A reported pattern: the subject is the error type in the
            // arm, so its uses aren't reported again.
            if self.sig.types.involves_error(pattern_ty) {
                Some(self.sig.types.error)
            } else {
                self.passed(scrutinee, pattern_ty)
            }
        };
        ty.map(|ty| super::narrowing::Narrow { key, ty, test })
            .into_iter()
            .collect()
    }

    /// An arm's body: a block or a statement in a `match` statement, a
    /// value in a `match` expression.
    fn arm_body(
        &mut self,
        body: Option<SyntaxNode>,
        statement: bool,
        expected: Option<TypeId>,
        arm: &SyntaxNode,
        arm_types: &mut Vec<(SyntaxNode, TypeId)>,
    ) -> (Option<Expr>, Block) {
        match body {
            Some(body) if statement && body.kind() == BLOCK_EXPR => (None, self.block(&body)),
            Some(body) if statement => {
                let stmt = self.statement_expr(&body);
                (None, Block { stmts: vec![stmt] })
            }
            // A block in a `match` expression gives no value, so it must
            // leave: log on the way out, then `return`.
            Some(body) if body.kind() == BLOCK_EXPR => {
                let block = self.block(&body);
                let never = self.sig.types.never;
                if !crate::returns::diverges(&block, never) {
                    let file = self.file();
                    self.analysis
                        .diagnostics
                        .push(block_arm_stays(file, trimmed_range(&body)));
                    return (Some(self.error_expr(&body)), Block::default());
                }
                let file = self.file();
                let span = self.span(file, trimmed_range(&body));
                arm_types.push((body.clone(), never));
                let left = Expr {
                    kind: ExprKind::Block(
                        block,
                        Box::new(Expr {
                            kind: ExprKind::Unreachable,
                            ty: never,
                            span,
                        }),
                    ),
                    ty: never,
                    span,
                };
                (Some(left), Block::default())
            }
            Some(body) => {
                let value = match expected {
                    Some(e) => self.check(&body, e),
                    None => self.infer(&body),
                };
                arm_types.push((body.clone(), value.ty));
                (Some(value), Block::default())
            }
            None => (Some(self.error_expr(arm)), Block::default()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_match(
        &mut self,
        node: &SyntaxNode,
        mut items: Vec<Item>,
        has_else: bool,
        from: Option<usize>,
        exact: Vec<usize>,
        scrutinee: TypeId,
        statement: bool,
        out: Option<&mut Vec<Stmt>>,
        arms: Vec<(Expr, Vec<Stmt>, Option<Expr>, Block)>,
        arm_types: Vec<(SyntaxNode, TypeId)>,
        temp: LocalId,
        value: Expr,
        span: SpanId,
        expected: Option<TypeId>,
        file: FileId,
    ) -> Expr {
        // Every array is covered when the shapes leave no length out:
        // `[]` with `[first, ...rest]`, or `[]`, `[one]` and
        // `[first, second, ...rest]`.
        if from.is_some_and(|from| (0..from).all(|length| exact.contains(&length))) {
            let types = &self.sig.types;
            items.retain(|item| !matches!(item, Item::Member(m) if matches!(types.kind(*m), TypeKind::Array(_))));
        }
        if !has_else && !items.is_empty() && !self.sig.types.involves_error(scrutinee) {
            self.report_missing(node, &items);
        }
        if statement {
            let mut otherwise = Block::default();
            for (test, binds, _, mut block) in arms.into_iter().rev() {
                let mut stmts = binds;
                stmts.append(&mut block.stmts);
                otherwise = Block {
                    stmts: vec![Stmt::If(test, Block { stmts }, otherwise)],
                };
            }
            let mut stmts = vec![Stmt::Let(temp, value)];
            stmts.append(&mut otherwise.stmts);
            if let Some(out) = out {
                out.append(&mut stmts);
            }
            let void = self.sig.types.void;
            return Expr {
                kind: ExprKind::Null,
                ty: void,
                span,
            };
        }
        // The expression's type: the expected one, or the arms' joined.
        let never = self.sig.types.never;
        let ty = match expected {
            Some(e) => e,
            None => {
                let mut ty: Option<TypeId> = None;
                for (body, arm_ty) in arm_types {
                    if arm_ty == never {
                        continue;
                    }
                    ty = Some(match ty {
                        None => arm_ty,
                        Some(previous) => self.join(&body, previous, arm_ty, Joined::Branches),
                    });
                }
                ty.unwrap_or(never)
            }
        };
        let mut result = Expr {
            kind: ExprKind::Unreachable,
            ty,
            span,
        };
        for (test, binds, value, _) in arms.into_iter().rev() {
            let value = value.unwrap_or(Expr {
                kind: ExprKind::Error,
                ty,
                span,
            });
            let value = if binds.is_empty() {
                value
            } else {
                Expr {
                    kind: ExprKind::Block(Block { stmts: binds }, Box::new(value)),
                    ty,
                    span,
                }
            };
            result = Expr {
                kind: ExprKind::If(Box::new(test), Box::new(value), Box::new(result)),
                ty,
                span,
            };
        }
        let expr = Expr {
            kind: ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, value)],
                },
                Box::new(result),
            ),
            ty,
            span,
        };
        self.expr_types.push((file, trimmed_range(node), ty));
        expr
    }

    fn report_missing(&mut self, node: &SyntaxNode, items: &[Item]) {
        let file = self.file();
        // What's missing, for the message, and the arms that add it: a
        // type with too many values to list (`string`) needs `else`.
        let mut patterns: Vec<String> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut needs_else = false;
        for item in items {
            match item {
                Item::Bool(b) => {
                    patterns.push(b.to_string());
                    names.push(format!("`{b}`"));
                }
                Item::Member(m) => match self.sig.types.kind(*m) {
                    TypeKind::Named(..) | TypeKind::Literal(_) | TypeKind::Null => {
                        let text = self.sig.types.display(*m);
                        names.push(format!("`{text}`"));
                        patterns.push(text);
                    }
                    _ => {
                        needs_else = true;
                        names.push(format!("every `{}`", self.sig.types.display(*m)));
                    }
                },
            }
        }
        if needs_else {
            patterns.push("else".to_string());
        }
        let text = node
            .ancestors()
            .last()
            .map(|r| r.text().to_string())
            .unwrap_or_default();
        let line_start = |at: usize| text[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let close = node
            .children_with_tokens()
            .filter(|e| e.kind() == R_CURLY)
            .last()
            .map(|e| usize::from(e.text_range().start()));
        let indent = node
            .children()
            .find(|c| c.kind() == MATCH_ARM)
            .map(|arm| {
                let start = usize::from(arm.text_range().start());
                text[line_start(start)..start].to_string()
            })
            .unwrap_or_else(|| "    ".to_string());
        // On a line of its own, the closing brace gets the new arms on the
        // lines before it; otherwise they go just before it.
        let insert = close.map(|close| {
            let start = line_start(close);
            if text[start..close].trim().is_empty() {
                let arms: String = patterns
                    .iter()
                    .map(|p| format!("{indent}{p} => …,\n"))
                    .collect();
                (start, arms)
            } else {
                let arms: String = patterns.iter().map(|p| format!("{p} => …, ")).collect();
                (close, arms)
            }
        });
        let found = node
            .children()
            .find(|c| is_expr(c.kind()))
            .map(|c| c.text().to_string().trim().to_string())
            .unwrap_or_default();
        // `match (x)`, not the whole body.
        let head_end = node
            .children_with_tokens()
            .find(|e| e.kind() == R_PAREN)
            .map(|e| usize::from(e.text_range().end()))
            .unwrap_or(trimmed_range(node).end);
        let head = trimmed_range(node).start..head_end;
        self.analysis
            .diagnostics
            .push(non_exhaustive(file, head, &found, &names, insert));
    }
}

fn is_pattern(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        LITERAL_PAT | TYPE_PAT | BINDING_PAT | ARRAY_PAT | ELSE_PAT | IDENT_PAT
    )
}

/// What removing a `match` arm takes: the arm and the comma after it,
/// and the whole line when the arm is alone on it.
fn arm_removal(arm: &SyntaxNode) -> Range<usize> {
    let mut range = trimmed_range(arm);
    let mut next = arm.next_sibling_or_token();
    while let Some(element) = next {
        match element.kind() {
            WHITESPACE if !element.to_string().contains('\n') => {}
            COMMA => range.end = element.text_range().end().into(),
            _ => break,
        }
        next = element.next_sibling_or_token();
    }
    let root = arm.ancestors().last().expect("a root");
    let text = root.text().to_string();
    let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let rest = &text[range.end..];
    let line_end = rest.find('\n').map(|i| range.end + i + 1);
    if let Some(line_end) = line_end
        && text[line_start..range.start].trim().is_empty()
        && text[range.end..line_end].trim().is_empty()
    {
        range = line_start..line_end;
    }
    range
}
