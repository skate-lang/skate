//! `x.f(…)` and `Type.f(…)`: `self` functions, associated functions and
//! constants, requirements of abstract types and their dispatch.

use super::templates::Language;
use super::*;
use crate::builtins::{Collection, foreign_member};
use crate::check_errors::{
    Lookup, abstract_construction, generic_self_twice, getter_return_type, getter_self_type,
    getter_without_self, not_exported, not_on_a_place, property_called, property_changes_self,
    property_fails, property_on_record, property_parameters, redefined_self_function,
    requirement_kind, requirement_mismatch, requirement_mutability, unknown_member,
    variable_member,
};
use crate::ir::{Dispatch, RequirementId};
use crate::types::TypeDeclId;

/// A parameter as the union-call check compares it: a named argument
/// picks its parameter by name, so the name is part of the shape.
#[derive(PartialEq)]
struct Param {
    name: String,
    ty: TypeId,
    has_default: bool,
}

impl Checker<'_> {
    /// The `self` parameter's type of a `self` function.
    fn self_param(&self, def: DefId) -> Option<TypeId> {
        let ty = self.sig.functions.get(&def)?.ty;
        match self.sig.types.kind(ty) {
            TypeKind::Function(f) => f.params.first().map(|p| p.ty),
            _ => None,
        }
    }

    /// The record type a `self` function belongs to, when its `self` is
    /// one.
    fn self_decl(&self, def: DefId) -> Option<TypeDeclId> {
        match self.sig.types.kind(self.self_param(def)?) {
            TypeKind::Named(decl, _) => Some(*decl),
            _ => None,
        }
    }

    fn self_functions_named(&self, name: &str) -> Vec<DefId> {
        self.analysis
            .defs_named(name)
            .filter(|(_, d)| matches!(d.kind, DefKind::SelfFunction { .. }))
            .map(|(id, _)| id)
            .collect()
    }

    /// The `self` function `name` that provides it for values of record
    /// type `decl`: one declared on the type or a type it extends.
    pub(super) fn provider(&self, decl: TypeDeclId, name: &str) -> Option<DefId> {
        let ancestors = &self.sig.types.decl(decl).ancestors;
        // The nearest declaration wins: the type's own, then its parents'.
        ancestors.iter().find_map(|ancestor| {
            self.self_functions_named(name)
                .into_iter()
                .find(|&f| self.self_decl(f) == Some(*ancestor))
        })
    }

    /// The record type a `self` function is declared on: its `self`'s
    /// type, or the bound of `self: $E extends Entity`, which takes the
    /// name on `Entity` and on everything that extends it.
    fn owner_decl(&self, def: DefId) -> Option<TypeDeclId> {
        let param = self.self_param(def)?;
        let declared = match *self.sig.types.kind(param) {
            TypeKind::Param(variable) => *self.sig.types.bounds.get(&variable)?,
            _ => param,
        };
        match self.sig.types.kind(declared) {
            TypeKind::Named(decl, _) => Some(*decl),
            _ => None,
        }
    }

    /// Whether a record type is abstract: it has a requirement that no
    /// `self` function provides. Returns the missing requirements.
    pub(super) fn missing_requirements(&self, decl: TypeDeclId) -> Vec<String> {
        self.sig
            .types
            .decl(decl)
            .requirements
            .iter()
            .filter(|r| self.provider(decl, &r.name).is_none())
            .filter(|r| !(r.getter && self.field_index(decl, &r.name).is_some()))
            .map(|r| r.name.clone())
            .collect()
    }

    /// Reports constructing a value of an abstract type; returns whether
    /// it is one.
    pub(super) fn check_concrete(&mut self, node: &SyntaxNode, ty: TypeId) -> bool {
        let TypeKind::Named(decl, _) = *self.sig.types.kind(ty) else {
            return true;
        };
        let missing = self.missing_requirements(decl);
        if missing.is_empty() {
            return true;
        }
        let file = self.file();
        let name = self.sig.types.decl(decl).name.clone();
        self.analysis.diagnostics.push(abstract_construction(
            file,
            trimmed_range(node),
            &name,
            &missing,
        ));
        false
    }

    /// The `self` function `name` callable on a value of type `receiver`.
    ///
    /// The standard library's unexported `self` functions are its own
    /// workings, such as the lookups `json['key']` is lowered to, so a
    /// program never finds them: `payload.get('key')` is a member
    /// `Json` doesn't have, not one it hides.
    pub(super) fn find_self_function(&mut self, receiver: TypeId, name: &str) -> Option<DefId> {
        let found = self.find_any_self_function(receiver, name)?;
        let def = self.analysis.def(found);
        let private_std =
            !def.exported && def.file != self.file() && self.program.info(def.file).is_std;
        (!private_std).then_some(found)
    }

    /// [`Self::find_self_function`], including the standard library's
    /// own: for the checker to call what it lowers to.
    pub(super) fn find_any_self_function(&mut self, receiver: TypeId, name: &str) -> Option<DefId> {
        // `$E extends Entity` has everything an `Entity` has.
        let declared = match *self.sig.types.kind(receiver) {
            TypeKind::Param(param) => self.sig.types.bounds.get(&param).copied(),
            _ => Some(receiver),
        };
        if let Some(TypeKind::Named(decl, _)) = declared.map(|ty| self.sig.types.kind(ty).clone())
            && let Some(found) = self.provider(decl, name)
        {
            return Some(found);
        }
        // A `self` function on a built-in or structural type: matched by
        // type, binding its type variables.
        for candidate in self.self_functions_named(name) {
            let Some(param) = self.self_param(candidate) else {
                continue;
            };
            if matches!(self.sig.types.kind(param), TypeKind::Named(..)) {
                continue;
            }
            let vars = self.sig.functions[&candidate].vars.clone();
            let mut bound = HashMap::new();
            if !vars.is_empty() {
                let actual = self.sig.types.widen(receiver);
                self.bind(param, actual, &mut bound);
            }
            let wanted = self.sig.types.substitute(param, &bound);
            if self.sig.types.fits(receiver, wanted) {
                return Some(candidate);
            }
        }
        None
    }

    /// E0325: a member a value doesn't have, with what it does have.
    pub(super) fn unknown_member_error(
        &mut self,
        name_node: &SyntaxNode,
        receiver: TypeId,
        name: &str,
    ) {
        self.member_error(name_node, receiver, name, false);
    }

    /// E0325 for a pattern's field: only fields can be taken apart.
    pub(super) fn unknown_field_error(
        &mut self,
        name_node: &SyntaxNode,
        receiver: TypeId,
        name: &str,
    ) {
        self.member_error(name_node, receiver, name, true);
    }

    fn member_error(
        &mut self,
        name_node: &SyntaxNode,
        receiver: TypeId,
        name: &str,
        fields_only: bool,
    ) {
        let file = self.file();
        // A type variable whose constraint was refused (E0425) has no
        // members, and saying so is a cascade from the one mistake: the
        // body was written against the constraint the author meant.
        if let TypeKind::Param(param) | TypeKind::TypeArg(param) = *self.sig.types.kind(receiver)
            && self
                .sig
                .types
                .bounds
                .get(&param)
                .is_some_and(|&bound| self.sig.types.involves_error(bound))
        {
            return;
        }
        if let TypeKind::Param(variable) = *self.sig.types.kind(receiver) {
            let bound = self.sig.types.bounds.get(&variable).copied();
            let bound = bound.map(|bound| self.sig.types.display(bound));
            let mut known: Vec<String> = self
                .sig
                .types
                .fields(receiver)
                .unwrap_or_default()
                .iter()
                .map(|f| f.name.clone())
                .collect();
            if !fields_only {
                known.extend(self.self_functions_of(receiver));
            }
            let shown = self.sig.types.display(receiver);
            self.analysis.diagnostics.push(variable_member(
                file,
                name_range(name_node),
                &shown,
                name,
                bound.as_deref(),
                &known,
            ));
            return;
        }
        // A name a test narrowed to `null`: nothing can be read from it,
        // and the test that made it so is the thing to see.
        if receiver == self.sig.types.null
            && let Some(base) = name_node
                .parent()
                .filter(|field| field.kind() == FIELD_EXPR)
                .and_then(|field| field.children().find(|c| is_expr(c.kind())))
            && self.narrowed_by(&base).is_some()
        {
            let text = base.text().to_string();
            self.analysis.diagnostics.push(errors::always_null(
                file,
                name_range(name_node),
                text.trim(),
                name,
            ));
            self.point_to_narrowing(&base);
            return;
        }
        // `greeting.toUpperCase()` on a `string | null`: the member is
        // there once the value isn't `null`, so that's what to say, not
        // that `string | null` lacks it.
        if let Some(base) = name_node
            .parent()
            .filter(|field| field.kind() == FIELD_EXPR)
            .filter(|field| {
                !field
                    .children_with_tokens()
                    .any(|e| e.kind() == QUESTION_DOT)
            })
            .and_then(|field| field.children().find(|c| is_expr(c.kind())))
        {
            let null = self.sig.types.null;
            let members = self.sig.types.members(receiver);
            if members.len() > 1 && members.contains(&null) {
                let present = self
                    .sig
                    .types
                    .union(members.into_iter().filter(|&m| m != null));
                let has = self
                    .sig
                    .types
                    .fields(present)
                    .is_some_and(|fields| fields.iter().any(|f| f.name == name))
                    || (!fields_only && self.find_self_function(present, name).is_some());
                if !has {
                    // Nothing here has it, `null` or not: say so of the
                    // type without `null`, whose members can be listed.
                    self.member_error(name_node, present, name, fields_only);
                    return;
                }
                {
                    let shown = self.present_if_tested(&base, receiver);
                    let text = base.text().to_string();
                    self.analysis.diagnostics.push(errors::maybe_null(
                        file,
                        trimmed_range(&base),
                        text.trim(),
                        name_range(name_node),
                        shown.as_deref(),
                    ));
                    return;
                }
            }
        }
        if !fields_only {
            // `value?.name` reads the member of what isn't `null`.
            let null = self.sig.types.null;
            let null_safe = name_node.parent().is_some_and(|field| {
                field
                    .children_with_tokens()
                    .any(|e| e.kind() == QUESTION_DOT)
            });
            let members = self.sig.types.members(receiver);
            let present = if null_safe {
                self.sig
                    .types
                    .union(members.into_iter().filter(|&m| m != null))
            } else {
                receiver
            };
            if self.is_json(present) {
                self.json_member_error(name_node, name, null_safe);
                return;
            }
        }
        let fields = self.sig.types.fields(receiver);
        let built_in = fields.is_none();
        let mut known: Vec<String> = fields
            .unwrap_or_default()
            .iter()
            .map(|f| f.name.clone())
            .collect();
        if !fields_only {
            // What a type requires is what every value of it has:
            // `Error`'s `message`.
            if let TypeKind::Named(decl, _) = *self.sig.types.kind(receiver) {
                for requirement in &self.sig.types.decl(decl).requirements {
                    if !known.contains(&requirement.name) {
                        known.push(requirement.name.clone());
                    }
                }
            }
            // A requirement and the `self` function meeting it are one
            // member.
            for function in self.self_functions_of(receiver) {
                if !known.contains(&function) {
                    known.push(function);
                }
            }
        }
        let type_name = self.sig.types.display(receiver);
        // A field of what an opaque type holds, from another file: say
        // why it can't be seen rather than that it isn't there.
        if !fields_only
            && !known.iter().any(|k| k == name)
            && let TypeKind::Named(decl, _) = *self.sig.types.kind(receiver)
            && let Some(representation) = self.sig.types.decl(decl).opaque
            && self
                .sig
                .types
                .fields(representation)
                .is_some_and(|fields| fields.iter().any(|f| f.name == name))
        {
            self.analysis
                .diagnostics
                .push(errors::opaque_field_elsewhere(
                    file,
                    name_range(name_node),
                    &type_name,
                    &self.sig.types.decl(decl).name,
                    name,
                    &known,
                ));
            return;
        }
        // `failed.status` on an `Error`: the member is on a type that
        // extends it, which the value has to be checked for first.
        if !fields_only
            && !known.iter().any(|k| k == name)
            && let TypeKind::Named(decl, _) = *self.sig.types.kind(receiver)
            && let Some((subtypes, is_function)) = self.subtype_with(decl, name)
        {
            // A name a test can narrow; anything else needs a `match`.
            let tested = name_node
                .parent()
                .and_then(|field| field.children().find(|c| is_expr(c.kind())))
                .filter(|value| self.narrowable(value).is_some())
                .map(|value| value.text().to_string().trim().to_string());
            self.analysis.diagnostics.push(errors::member_of_subtype(
                file,
                name_range(name_node),
                &type_name,
                name,
                &known,
                (&subtypes, is_function),
                tested.as_deref(),
            ));
            return;
        }
        // A type of the standard library's can't be changed, so it's
        // treated as a built-in one: only the help differs.
        let declared_in = match self.sig.types.kind(receiver) {
            TypeKind::Named(decl, _) => Some(self.sig.types.decl(*decl).file),
            _ => None,
        };
        let std = declared_in.is_some_and(|f| self.program.info(f).is_std);
        // `items.count(test)` counts the items a test keeps, which is
        // `filter(test).length`, not `length`.
        if !fields_only
            && name == "count"
            && self.collection(receiver) == Some(Collection::Array)
            && let Some((call, base, argument)) = counted_with(name_node)
        {
            // A lambda's type isn't recorded by a loose check.
            let at = trimmed_range(&argument);
            let function = argument.kind() == LAMBDA_EXPR
                || self
                    .expr_types
                    .iter()
                    .rev()
                    .find(|(f, range, _)| *f == file && *range == at)
                    .is_some_and(|(_, _, ty)| {
                        matches!(self.sig.types.kind(*ty), TypeKind::Function(_))
                    });
            let text = |node: &SyntaxNode| node.text().to_string().trim().to_string();
            self.analysis
                .diagnostics
                .push(crate::check_errors::count_with_argument(
                    file,
                    name_range(name_node),
                    &type_name,
                    (trimmed_range(&call), &text(&base)),
                    (&text(&argument), function),
                ));
            return;
        }
        let lookup = if fields_only {
            Lookup::Field
        } else if let Some((building, made)) = self.finished_with(receiver, name) {
            Lookup::Unfinished { building, made }
        } else if matches!(self.sig.types.kind(receiver), TypeKind::Record(_)) {
            Lookup::Anonymous
        } else if let Some(new) = (built_in || std)
            .then(|| self.renamed_member(receiver, name))
            .flatten()
        {
            Lookup::Renamed(new)
        } else if built_in || std {
            Lookup::BuiltIn(
                self.collection(receiver)
                    .and_then(|c| foreign_member(c, name)),
            )
        } else {
            Lookup::Record
        };
        self.analysis.diagnostics.push(unknown_member(
            file,
            name_range(name_node),
            &type_name,
            name,
            &known,
            lookup,
        ));
    }

    /// The name of a value's type, still being built, and of the type it
    /// ends in, when that one has `name` and this one doesn't: `Routes`
    /// and `Router`, whose `dispatch` a `Routes` has once its `finish()`
    /// makes one.
    fn finished_with(&mut self, receiver: TypeId, name: &str) -> Option<(String, String)> {
        let TypeKind::Named(building, _) = *self.sig.types.kind(receiver) else {
            return None;
        };
        let finish = self.find_self_function(receiver, "finish")?;
        let TypeKind::Function(function) = self.sig.types.kind(self.sig.functions[&finish].ty)
        else {
            return None;
        };
        if function.params.len() != 1 {
            return None;
        }
        let made = function.ret;
        let TypeKind::Named(decl, _) = *self.sig.types.kind(made) else {
            return None;
        };
        self.find_self_function(made, name)?;
        let types = &self.sig.types;
        Some((
            types.decl(building).name.clone(),
            types.decl(decl).name.clone(),
        ))
    }

    /// The types extending `decl` that have a member called `name`, and
    /// whether the first's is a function. The nearest win (`HttpError`
    /// over the errors extending it, which inherit its `status`), in
    /// order of name, so the message doesn't depend on declaration order.
    fn subtype_with(&self, decl: TypeDeclId, name: &str) -> Option<(Vec<String>, bool)> {
        let mut found: Vec<(usize, String, bool)> = self
            .sig
            .types
            .decls()
            .filter(|(_, d)| d.ancestors.contains(&decl))
            .filter_map(|(_, d)| {
                let depth = d.ancestors.len();
                if d.fields.iter().any(|f| f.name == name) {
                    return Some((depth, d.name.clone(), false));
                }
                // A required getter is read like a field.
                d.requirements
                    .iter()
                    .find(|r| r.name == name)
                    .map(|requirement| (depth, d.name.clone(), !requirement.getter))
            })
            .collect();
        found.sort();
        let (depth, _, is_function) = found.first()?.clone();
        let nearest = found
            .into_iter()
            .filter(|(d, _, _)| *d == depth)
            .map(|(_, subtype, _)| subtype)
            .collect();
        Some((nearest, is_function))
    }

    /// What a member of a built-in or standard-library type called
    /// `name` was renamed to, if it was: looked up by the type's name
    /// as declared, without its type arguments.
    fn renamed_member(&self, receiver: TypeId, name: &str) -> Option<&'static str> {
        let owner = match self.sig.types.kind(receiver) {
            TypeKind::Named(decl, _) => self.sig.types.decl(*decl).name.clone(),
            _ => self.sig.types.display(receiver),
        };
        crate::builtins::renamed(&owner, name)
    }

    /// The type `value` (of type `ty`) has without `null`, if a test of it
    /// would narrow it: it's a constant or parameter.
    fn present_if_tested(&mut self, value: &SyntaxNode, ty: TypeId) -> Option<String> {
        self.narrowable(value)?;
        let null = self.sig.types.null;
        let members = self.sig.types.members(ty);
        let present = self
            .sig
            .types
            .union(members.into_iter().filter(|&m| m != null));
        Some(self.sig.types.display(present))
    }

    /// E0325 on a `Json`, whose members are looked up with brackets:
    /// `payload.user`, or a function it had before brackets,
    /// `payload.get('user')` and `payload.asString()`, or by an old name,
    /// `payload.as(string)`.
    fn json_member_error(&mut self, name_node: &SyntaxNode, name: &str, null_safe: bool) {
        let file = self.file();
        let Some(field) = name_node.parent().filter(|p| p.kind() == FIELD_EXPR) else {
            return;
        };
        let base = field
            .children()
            .find(|c| is_expr(c.kind()))
            .map(|c| c.text().to_string())
            .unwrap_or_default();
        let base = base.trim();
        let call = field.parent().filter(|p| p.kind() == CALL_EXPR);
        let args: Vec<String> = call
            .iter()
            .flat_map(|call| call.children().filter(|c| c.kind() == ARG_LIST))
            .flat_map(|list| list.children().filter(|c| is_expr(c.kind())))
            .map(|arg| arg.text().to_string().trim().to_string())
            .collect();
        let (dot, bracket) = if null_safe { ("?.", "?.[") } else { (".", "[") };
        let fix = match (name, call.is_some(), args.as_slice()) {
            ("get" | "at", true, [key]) => Some((call.clone(), format!("{base}{bracket}{key}]"))),
            ("as", true, _) => Some((Some(name_node.clone()), "readAs".to_string())),
            ("asString", true, []) => Some((call.clone(), format!("{base}{dot}readAs(string)"))),
            ("asDecimal", true, []) => Some((call.clone(), format!("{base}{dot}readAs(decimal)"))),
            ("asBoolean", true, []) => Some((call.clone(), format!("{base}{dot}readAs(boolean)"))),
            ("asArray", true, []) => Some((call.clone(), format!("{base}{dot}readAs(Json[])"))),
            ("asMap", ..) => None,
            (_, false, _) => Some((Some(field.clone()), format!("{base}{bracket}'{name}']"))),
            _ => None,
        };
        let fix = fix.and_then(|(node, text)| node.map(|n| (trimmed_range(&n), text)));
        self.analysis.diagnostics.push(errors::json_member(
            file,
            name_range(name_node),
            base,
            name,
            call.is_some(),
            fix,
        ));
    }

    /// Whether a value is a template of any language: text, a query, a
    /// page, or XML, with or without unfilled placeholders.
    fn is_template(&self, ty: TypeId) -> bool {
        ty == self.sig.types.string
            || matches!(
                self.sig.types.kind(ty),
                TypeKind::Text(_) | TypeKind::Html(_) | TypeKind::Xml(_) | TypeKind::Sql(_)
            )
    }

    /// Whether a value is the standard library's `Json`.
    pub(super) fn is_json(&self, ty: TypeId) -> bool {
        match self.sig.types.kind(ty) {
            TypeKind::Named(decl, _) => {
                let decl = self.sig.types.decl(*decl);
                decl.name == "Json" && self.program.info(decl.file).is_std
            }
            _ => false,
        }
    }

    /// Which built-in collection a value is, for member habits.
    fn collection(&self, ty: TypeId) -> Option<Collection> {
        if ty == self.sig.types.string {
            return Some(Collection::Text);
        }
        match self.sig.types.kind(ty) {
            TypeKind::Array(_) => Some(Collection::Array),
            TypeKind::Map(..) => Some(Collection::Map),
            TypeKind::Set(_) => Some(Collection::Set),
            TypeKind::Iterator(_) => Some(Collection::Iterator),
            _ => None,
        }
    }

    /// `value.name` for a property: a call of its `self` function, or
    /// `null` when `value?.name` reads it from `null`.
    pub(super) fn property_read(
        &mut self,
        node: &SyntaxNode,
        base: &SyntaxNode,
        value: Expr,
        def: DefId,
        nullable: bool,
        present_ty: TypeId,
    ) -> Expr {
        let base = base.clone();
        self.null_safe(
            node,
            value,
            nullable,
            present_ty,
            move |checker, present| {
                checker.call_with(node, def, Some((present, base, None)), &[], None)
            },
        )
    }

    /// The requirement `name` a value of `ty` has through an abstract
    /// type, or a variable bounded by one.
    pub(super) fn required_member(
        &self,
        ty: TypeId,
        name: &str,
    ) -> Option<(TypeDeclId, crate::types::Requirement)> {
        let declared = match *self.sig.types.kind(ty) {
            TypeKind::Param(param) => self.sig.types.bounds.get(&param).copied()?,
            _ => ty,
        };
        let TypeKind::Named(decl, _) = *self.sig.types.kind(declared) else {
            return None;
        };
        let requirement = self
            .sig
            .types
            .decl(decl)
            .requirements
            .iter()
            .find(|r| r.name == name)
            .cloned()?;
        Some((decl, requirement))
    }

    /// `failed.message` through `Error`: the getter of whichever type
    /// the value is.
    pub(super) fn required_read(
        &mut self,
        node: &SyntaxNode,
        value: Expr,
        decl: TypeDeclId,
        requirement: crate::types::Requirement,
        nullable: bool,
        present_ty: TypeId,
    ) -> Expr {
        let mut map = HashMap::new();
        map.insert(requirement.self_param, present_ty);
        let ty = self.sig.types.substitute(requirement.ty, &map);
        let ret = match self.sig.types.kind(ty) {
            TypeKind::Function(function) => function.ret,
            _ => self.sig.types.error,
        };
        let requirement_id = self.requirement_id(decl, &requirement.name);
        self.null_safe(
            node,
            value,
            nullable,
            present_ty,
            move |checker, present| {
                checker.make(
                    node,
                    ExprKind::CallRequired {
                        requirement: requirement_id,
                        args: vec![present],
                        place: None,
                    },
                    ret,
                )
            },
        )
    }

    /// `value.name` where `value` is of a union: each member's field or
    /// property of that name, which every member must have.
    pub(super) fn union_read(
        &mut self,
        node: &SyntaxNode,
        base: &SyntaxNode,
        name_node: &SyntaxNode,
        value: Expr,
        nullable: bool,
        union_ty: TypeId,
    ) -> Expr {
        let name = name_text(name_node);
        let members = self.sig.types.members(union_ty);
        let mut reads = Vec::new();
        let mut missing = Vec::new();
        for &member in &members {
            let field =
                self.sig.types.fields(member).and_then(|fields| {
                    fields.into_iter().enumerate().find(|(_, f)| f.name == name)
                });
            match field {
                Some((index, field)) => {
                    reads.push((member, MemberRead::Field(index as u32, field.ty)))
                }
                None => match self.find_self_function(member, &name) {
                    Some(def) if self.is_property(def) => {
                        reads.push((member, MemberRead::Property(def)))
                    }
                    _ => missing.push(member),
                },
            }
        }
        let file = self.file();
        let null = self.sig.types.null;
        if missing == [null] {
            let present = self.present_if_tested(base, union_ty);
            let base_text = base.text().to_string();
            self.analysis.diagnostics.push(errors::maybe_null(
                file,
                trimmed_range(base),
                base_text.trim(),
                name_range(name_node),
                present.as_deref(),
            ));
            return self.error_expr(node);
        }
        // `post.titel` on a `Post | null`: no alternative has it, so it's a
        // misspelling, not a `null` to handle; it's reported of the type
        // without `null`, with its members and a "did you mean".
        if reads.is_empty() && members.contains(&null) {
            let present = self
                .sig
                .types
                .union(members.iter().copied().filter(|&m| m != null));
            self.member_error(name_node, present, &name, false);
            return self.error_expr(node);
        }
        if !missing.is_empty() {
            let union = self.sig.types.display(union_ty);
            let lacking: Vec<String> = missing.iter().map(|&m| self.sig.types.display(m)).collect();
            self.analysis.diagnostics.push(errors::not_on_every_member(
                file,
                name_range(name_node),
                &name,
                &union,
                &lacking,
                false,
            ));
            return self.error_expr(node);
        }
        let read_ty = {
            let mut types = Vec::new();
            for (_, read) in &reads {
                types.push(match read {
                    MemberRead::Field(_, ty) => *ty,
                    MemberRead::Property(def) => self.property_type(*def),
                });
            }
            self.sig.types.union(types)
        };
        // The members' types for it must make a union of their own
        // (`integer | string` can't be one).
        if let Some((a, b)) = crate::signatures::union_problem(&self.sig.types, read_ty) {
            let (a, b) = (self.sig.types.display(a), self.sig.types.display(b));
            let union = self.sig.types.display(union_ty);
            self.analysis.diagnostics.push(errors::member_types_differ(
                file,
                name_range(name_node),
                &name,
                &union,
                (&a, &b),
                false,
            ));
            return self.error_expr(node);
        }
        let base = base.clone();
        self.null_safe(node, value, nullable, union_ty, move |checker, present| {
            checker.member_reads(node, &base, present, &name, &reads, read_ty)
        })
    }

    /// `shape.label()` on `Circle | Square`: a `self` function every
    /// alternative provides, dispatched on the value's type exactly as a
    /// property is. `None` when this isn't that, so the caller carries on
    /// to its own error.
    ///
    /// The return type is the union of the alternatives' returns, which
    /// is the rule a field and a property already follow, so E0339
    /// refuses the mixes that aren't unions Skate has. The *parameters*
    /// must be identical, because an argument has to satisfy every
    /// alternative at once: the permissive rule is their intersection,
    /// which cannot be reported well.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn union_call(
        &mut self,
        node: &SyntaxNode,
        base: &SyntaxNode,
        name_node: &SyntaxNode,
        receiver: Expr,
        args: &[SyntaxNode],
        union_ty: TypeId,
        expected: Option<TypeId>,
    ) -> Expr {
        let name = name_text(name_node);
        let members = self.sig.types.members(union_ty);
        let mut providers: Vec<(TypeId, DefId)> = Vec::new();
        let mut missing: Vec<TypeId> = Vec::new();
        for &member in &members {
            match self.find_self_function(member, &name) {
                Some(def) => providers.push((member, def)),
                None => missing.push(member),
            }
        }
        let file = self.file();
        if !missing.is_empty() {
            let null = self.sig.types.null;
            if missing == [null] {
                let present = self.present_if_tested(base, union_ty);
                let base_text = base.text().to_string();
                self.analysis.diagnostics.push(errors::maybe_null(
                    file,
                    trimmed_range(base),
                    base_text.trim(),
                    name_range(name_node),
                    present.as_deref(),
                ));
            } else {
                let union = self.sig.types.display(union_ty);
                let lacking: Vec<String> =
                    missing.iter().map(|&m| self.sig.types.display(m)).collect();
                self.analysis.diagnostics.push(errors::not_on_every_member(
                    file,
                    name_range(name_node),
                    &name,
                    &union,
                    &lacking,
                    true,
                ));
            }
            self.check_args_loosely(args);
            return self.error_expr(node);
        }
        // A property is read without `()`, whichever alternative it is
        // on.
        if providers.iter().any(|&(_, def)| self.is_property(def)) {
            let call = trimmed_range(node);
            self.analysis.diagnostics.push(property_called(
                file,
                name_range(name_node).start..call.end,
                &name,
                name_range(name_node).end..call.end,
            ));
            self.check_args_loosely(args);
            return self.error_expr(node);
        }
        for &(member, def) in &providers {
            if self.sig.functions[&def].mutable_self {
                let (union, member) = (
                    self.sig.types.display(union_ty),
                    self.sig.types.display(member),
                );
                self.analysis
                    .diagnostics
                    .push(errors::mutating_through_union(
                        file,
                        name_range(name_node),
                        &name,
                        &union,
                        &member,
                    ));
                self.check_args_loosely(args);
                return self.error_expr(node);
            }
            self.check_visible(name_node, def);
        }
        // Every alternative's parameters must agree: names too, since a
        // named argument picks a parameter by name. Each alternative's
        // own type variables are renamed to the first's by position, so
        // two declarations of `(items: $T[])` count as the same shape
        // although their `$T`s are different variables.
        let canonical = self.sig.functions[&providers[0].1].vars.clone();
        let shapes: Vec<(TypeId, Vec<Param>)> = providers
            .iter()
            .map(|&(member, def)| {
                let vars = self.sig.functions[&def].vars.clone();
                let rename: HashMap<TypeParamId, TypeId> = vars
                    .iter()
                    .zip(&canonical)
                    .map(|(&from, &to)| (from, self.sig.types.intern(TypeKind::Param(to))))
                    .collect();
                let params = match self.function_type(def) {
                    Some(f) => f
                        .params
                        .iter()
                        .skip(1)
                        .map(|p| Param {
                            name: p.name.clone(),
                            ty: self.sig.types.substitute(p.ty, &rename),
                            has_default: p.has_default,
                        })
                        .collect(),
                    None => Vec::new(),
                };
                (member, params)
            })
            .collect();
        if let Some((member, params)) = shapes.iter().find(|(_, p)| *p != shapes[0].1) {
            let (first, other) = (
                self.sig.types.display(shapes[0].0),
                self.sig.types.display(*member),
            );
            let shown = |params: &[Param], types: &mut crate::types::Types| {
                let list: Vec<String> = params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, types.display(p.ty)))
                    .collect();
                format!("({})", list.join(", "))
            };
            let other_params = shown(params, &mut self.sig.types);
            let first_params = shown(&shapes[0].1, &mut self.sig.types);
            self.analysis.diagnostics.push(errors::member_params_differ(
                file,
                name_range(name_node),
                &name,
                (&first, &first_params),
                (&other, &other_params),
            ));
            self.check_args_loosely(args);
            return self.error_expr(node);
        }
        // When every alternative uses the same declaration -- one
        // inherited from a common parent -- there is nothing to dispatch
        // on: the call is the one it would be without the union.
        if let [(_, first), rest @ ..] = providers.as_slice()
            && rest.iter().all(|&(_, def)| def == *first)
        {
            return self.call_with(
                node,
                *first,
                Some((receiver, base.clone(), None)),
                args,
                expected,
            );
        }
        // One call per alternative, on the value narrowed to it. The
        // arguments are checked by each, which is why the parameters had
        // to agree: only the first alternative's diagnostics are kept,
        // since the rest would repeat them word for word.
        let span = receiver.span;
        let temp = self.new_local("value", union_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: union_ty,
            span,
        };
        let mut calls: Vec<(TypeId, Expr)> = Vec::new();
        for (i, &(member, def)) in providers.iter().enumerate() {
            let narrowed = Expr {
                kind: ExprKind::Downcast(Box::new(local.clone())),
                ty: member,
                span,
            };
            let diagnostics = self.analysis.diagnostics.len();
            let hover = self.expr_types.len();
            let call = self.call_with(
                node,
                def,
                Some((narrowed, base.clone(), None)),
                args,
                expected,
            );
            if i > 0 {
                self.analysis.diagnostics.truncate(diagnostics);
                self.expr_types.truncate(hover);
            }
            calls.push((member, call));
        }
        let ty = {
            let types: Vec<TypeId> = calls.iter().map(|(_, call)| call.ty).collect();
            self.sig.types.union(types)
        };
        if self.sig.types.involves_error(ty) {
            return self.error_expr(node);
        }
        // The returns must make a union of their own: `integer | string`
        // can't be one.
        if let Some((a, b)) = crate::signatures::union_problem(&self.sig.types, ty) {
            let (a, b) = (self.sig.types.display(a), self.sig.types.display(b));
            let union = self.sig.types.display(union_ty);
            self.analysis.diagnostics.push(errors::member_types_differ(
                file,
                name_range(name_node),
                &name,
                &union,
                (&a, &b),
                true,
            ));
            return self.error_expr(node);
        }
        let boolean = self.sig.types.boolean;
        let mut chain: Option<Expr> = None;
        for (member, call) in calls.into_iter().rev() {
            let call = if call.ty == ty {
                call
            } else {
                Expr {
                    kind: ExprKind::Coerce(Box::new(call)),
                    ty,
                    span,
                }
            };
            // Every alternative is a named record type: `union_dispatch`
            // said so, which is what makes the tag test possible.
            let TypeKind::Named(decl, _) = *self.sig.types.kind(member) else {
                return self.error_expr(node);
            };
            chain = Some(match chain {
                // The last alternative is whatever is left, so it needs
                // no test.
                None => call,
                Some(rest) => Expr {
                    kind: ExprKind::If(
                        Box::new(Expr {
                            kind: ExprKind::TypeTest(
                                Box::new(local.clone()),
                                crate::ir::Test::Tag(decl),
                            ),
                            ty: boolean,
                            span,
                        }),
                        Box::new(call),
                        Box::new(rest),
                    ),
                    ty,
                    span,
                },
            });
        }
        let Some(chain) = chain else {
            return self.error_expr(node);
        };
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, receiver)],
                },
                Box::new(chain),
            ),
            ty,
        )
    }

    /// Whether `name` on a value of the union `ty` is a `self` function
    /// dispatched over its alternatives: at least one provides it, and
    /// every alternative is a named record type, so the value carries a
    /// tag to dispatch on. (`null` is allowed, and reported as the
    /// `null` it is.) A union of literals is not one of these, and its
    /// provider -- a `self` function on the primitive -- is found before
    /// this.
    fn union_dispatch(&mut self, ty: TypeId, name: &str) -> bool {
        let members = self.sig.types.members(ty);
        if members.len() < 2 {
            return false;
        }
        let null = self.sig.types.null;
        members
            .iter()
            .all(|&m| m == null || matches!(self.sig.types.kind(m), TypeKind::Named(..)))
            && members
                .iter()
                .any(|&m| self.find_self_function(m, name).is_some())
    }

    /// Reads `name` from a value of a union, member by member: one field
    /// read when every member has a field (found by name at run time),
    /// otherwise a test of the value's type for each member.
    fn member_reads(
        &mut self,
        node: &SyntaxNode,
        base: &SyntaxNode,
        value: Expr,
        name: &str,
        reads: &[(TypeId, MemberRead)],
        ty: TypeId,
    ) -> Expr {
        let span = value.span;
        if let Some(MemberRead::Field(index, _)) = reads.first().map(|(_, r)| r)
            && reads
                .iter()
                .all(|(_, r)| matches!(r, MemberRead::Field(..)))
        {
            let get = Expr {
                kind: ExprKind::GetField(
                    Box::new(value),
                    FieldRef {
                        index: *index,
                        name: name.to_string(),
                    },
                ),
                ty,
                span,
            };
            return self.make(node, get.kind, ty);
        }
        let temp = self.new_local("value", value.ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: value.ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let mut chain: Option<Expr> = None;
        for (member, read) in reads.iter().rev() {
            let present = Expr {
                kind: ExprKind::Downcast(Box::new(local.clone())),
                ty: *member,
                span,
            };
            let read = match read {
                MemberRead::Field(index, field_ty) => Expr {
                    kind: ExprKind::GetField(
                        Box::new(present),
                        FieldRef {
                            index: *index,
                            name: name.to_string(),
                        },
                    ),
                    ty: *field_ty,
                    span,
                },
                MemberRead::Property(def) => {
                    self.call_with(node, *def, Some((present, base.clone(), None)), &[], None)
                }
            };
            let read = if read.ty == ty {
                read
            } else {
                Expr {
                    kind: ExprKind::Coerce(Box::new(read)),
                    ty,
                    span,
                }
            };
            chain = Some(match (chain, self.sig.types.kind(*member).clone()) {
                (Some(rest), TypeKind::Named(decl, _)) => Expr {
                    kind: ExprKind::If(
                        Box::new(Expr {
                            kind: ExprKind::TypeTest(
                                Box::new(local.clone()),
                                crate::ir::Test::Tag(decl),
                            ),
                            ty: boolean,
                            span,
                        }),
                        Box::new(read),
                        Box::new(rest),
                    ),
                    ty,
                    span,
                },
                // The last member needs no test; one that isn't a record
                // type can only be last, being the only one with fields
                // left to read.
                _ => read,
            });
        }
        let chain = chain.unwrap_or_else(|| self.error_expr(node));
        self.make(
            node,
            ExprKind::Block(
                Block {
                    stmts: vec![Stmt::Let(temp, value)],
                },
                Box::new(chain),
            ),
            ty,
        )
    }

    /// What a property gives.
    fn property_type(&self, def: DefId) -> TypeId {
        match self.sig.types.kind(self.sig.functions[&def].ty) {
            TypeKind::Function(f) => f.ret,
            _ => self.sig.types.error,
        }
    }

    /// A read from `value`, or `null` when `value?.…` reads from `null`.
    pub(super) fn null_safe(
        &mut self,
        node: &SyntaxNode,
        value: Expr,
        nullable: bool,
        present_ty: TypeId,
        read: impl FnOnce(&mut Self, Expr) -> Expr,
    ) -> Expr {
        if !nullable {
            return read(self, value);
        }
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
            ty: present_ty,
            span,
        };
        let read = read(self, present);
        let ty = self.sig.types.nullable(read.ty);
        let (boolean, null) = (self.sig.types.boolean, self.sig.types.null);
        let is_null = Expr {
            kind: ExprKind::TypeTest(Box::new(local), crate::ir::Test::Null),
            ty: boolean,
            span,
        };
        let read = if read.ty == ty {
            read
        } else {
            Expr {
                kind: ExprKind::Coerce(Box::new(read)),
                ty,
                span,
            }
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
        let choose = Expr {
            kind: ExprKind::If(Box::new(is_null), Box::new(none), Box::new(read)),
            ty,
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
            ty,
        )
    }

    /// The names of the `self` functions callable on a value of this
    /// type, for a message: sorted, each once.
    fn self_functions_of(&mut self, receiver: TypeId) -> Vec<String> {
        let mut names: Vec<String> = self
            .analysis
            .defs
            .iter()
            .filter(|d| matches!(d.kind, DefKind::SelfFunction { .. }))
            .map(|d| d.name.clone())
            .collect();
        names.sort();
        names.dedup();
        let mut known = Vec::new();
        for name in names {
            if let Some(found) = self.find_self_function(receiver, &name)
                && self.self_constraints_met(found, receiver)
            {
                known.push(name);
            }
        }
        known
    }

    /// Whether a generic `self` function's constraints are met by a
    /// value of type `receiver`.
    ///
    /// `find_self_function` matches a `self` function on a built-in or
    /// structural type *by type*, which binds its variables to the
    /// receiver -- so `self: $M extends Message` binds `$M` to whatever
    /// asked, and fitting is then trivially true. The call applies the
    /// constraint (E0416) and is refused correctly; a list of what a
    /// value *has* must apply it too, or it advertises `setHeader` on an
    /// integer and sends the reader to an error.
    fn self_constraints_met(&mut self, candidate: DefId, receiver: TypeId) -> bool {
        if self.sig.functions[&candidate].vars.is_empty() {
            return true;
        }
        let Some(param) = self.self_param(candidate) else {
            return true;
        };
        let actual = self.sig.types.widen(receiver);
        let mut bound = HashMap::new();
        self.bind(param, actual, &mut bound);
        let bindings: Vec<(TypeParamId, TypeId)> = bound.into_iter().collect();
        for (var, got) in bindings {
            if self.unsatisfied(var, got, candidate).is_some() {
                return false;
            }
        }
        true
    }

    /// `base.name(args)` or `Type.name(args)`.
    pub(super) fn member_call(
        &mut self,
        node: &SyntaxNode,
        callee: &SyntaxNode,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let Some(base) = callee.children().next() else {
            return self.error_expr(node);
        };
        let Some(name_node) = callee
            .children()
            .filter(|c| c.kind() == NAME_REF)
            .last()
            .filter(|n| *n != base)
        else {
            return self.error_expr(node);
        };
        let name = name_text(&name_node);
        if self.is_type_name(&base) {
            return self.associated_call(node, &base, &name_node, args, expected);
        }
        let receiver = self.infer(&base);
        let receiver_ty = receiver.ty;
        if self.sig.types.involves_error(receiver_ty) {
            self.check_args_loosely(args);
            return self.error_expr(node);
        }
        // `value?.f()`: a `self` function called on the value unless it's
        // `null`, when the call gives `null` (and its arguments aren't
        // evaluated).
        let null_safe = callee
            .children_with_tokens()
            .any(|e| e.kind() == QUESTION_DOT);
        let members = self.sig.types.members(receiver_ty);
        if null_safe && members.len() > 1 && members.contains(&self.sig.types.null) {
            let null = self.sig.types.null;
            let present_ty = self
                .sig
                .types
                .union(members.into_iter().filter(|&m| m != null));
            if let Some(def) = self.find_self_function(present_ty, &name)
                && !self.is_property(def)
                && !self.sig.functions[&def].mutable_self
            {
                self.check_visible(&name_node, def);
                let base = base.clone();
                return self.null_safe(node, receiver, true, present_ty, |checker, present| {
                    checker.call_with(node, def, Some((present, base, None)), args, expected)
                });
            }
            // A `self` function every remaining alternative provides.
            if self.union_dispatch(present_ty, &name) {
                let (base, name_node) = (base.clone(), name_node.clone());
                return self.null_safe(node, receiver, true, present_ty, |c, present| {
                    c.union_call(node, &base, &name_node, present, args, present_ty, expected)
                });
            }
        }
        // A `never` value can't exist: calling anything on it never runs.
        if receiver_ty == self.sig.types.never {
            self.check_args_loosely(args);
            let never = self.sig.types.never;
            return self.make(node, ExprKind::Unreachable, never);
        }
        if name == "catch" && matches!(self.sig.types.kind(receiver_ty), TypeKind::Result(..)) {
            return self.catch_call(node, receiver, args);
        }
        // The body helpers by the names other frameworks use (`json`,
        // which `fetch` uses for reading one), or given a status too,
        // which is `setStatus`'s job for every body alike.
        let helper = match name.as_str() {
            "html" | "json" | "text" => Some((
                true,
                format!("set{}{}", name[..1].to_uppercase(), &name[1..]),
            )),
            "setHtml" | "setText" if args.len() == 2 => Some((false, name.clone())),
            // `setJson(Type, value, status)`, or a value and a status
            // with no type.
            "setJson"
                if args.len() == 3 || (args.len() == 2 && !self.is_type_argument(&args[0])) =>
            {
                Some((false, name.clone()))
            }
            _ => None,
        };
        if let Some((renamed, helper)) = helper
            && let TypeKind::Named(decl, _) = *self.sig.types.kind(receiver_ty)
            && self.sig.types.decl(decl).name == "Response"
            && self.program.info(self.sig.types.decl(decl).file).module == "@skate.http"
        {
            let text = |a: &SyntaxNode| a.text().to_string().trim().to_string();
            // `setJson` writes a value as a type, which the fix names:
            // the one given, or else the value's own.
            let typed =
                helper == "setJson" && args.first().is_some_and(|a| self.is_type_argument(a));
            let (value_at, status_at) = if typed { (1, 2) } else { (0, 1) };
            let mut written = None;
            for (i, arg) in args.iter().enumerate() {
                if matches!(arg.kind(), TYPE_ARG_EXPR | LAMBDA_EXPR) || self.is_type_argument(arg) {
                    continue;
                }
                let ty = self.infer(arg).ty;
                if i == value_at {
                    written = Some(ty);
                }
            }
            let mut value = args.get(value_at).map(text).unwrap_or_default();
            let mut inserted = None;
            let mut fixable = true;
            if helper == "setJson" {
                let named = if typed {
                    args.first().map(text)
                } else {
                    written.and_then(|ty| self.type_argument_text(ty))
                };
                match named {
                    Some(named) => {
                        if !typed && let Some(arg) = args.first() {
                            inserted = Some((trimmed_range(arg).start, format!("{named}, ")));
                        }
                        value = format!("{named}, {value}");
                    }
                    None => {
                        fixable = false;
                        value = format!("User, {value}");
                    }
                }
            }
            let status = args.get(status_at).map(text);
            let receiver_text = base.text().to_string().trim().to_string();
            self.analysis.diagnostics.push(if renamed {
                errors::body_helper_renamed(
                    file,
                    trimmed_range(&name_node),
                    &name,
                    &helper,
                    &receiver_text,
                    &value,
                    status.as_deref(),
                    fixable.then_some(inserted),
                )
            } else {
                errors::status_on_body(
                    file,
                    trimmed_range(&args[status_at]),
                    &helper,
                    &receiver_text,
                    &value,
                    status.as_deref().unwrap_or_default(),
                )
            });
            return self.error_expr(node);
        }
        // `render` is what other template libraries call it: here one
        // `fill` both fills some placeholders and finishes the template.
        if name == "render" && self.is_template(receiver_ty) {
            self.check_args_loosely(args);
            // The template's kind, not its placeholders' types, which
            // would only get in the way here.
            let type_name = match self.sig.types.kind(receiver_ty) {
                TypeKind::Html(_) => "Html",
                TypeKind::Xml(_) => "Xml",
                TypeKind::Sql(_) => "Sql",
                _ => "Text",
            };
            self.analysis.diagnostics.push(errors::unknown_member(
                file,
                name_range(&name_node),
                type_name,
                &name,
                &["fill".to_string()],
                errors::Lookup::BuiltIn(Some(crate::builtins::ForeignMember {
                    note: "`fill` gives values to a template's placeholders. When it has a value for every one, it returns the finished value. When it has only some, it returns a template with the rest still open.",
                    replacement: Some("fill"),
                    help: "",
                })),
            ));
            return self.error_expr(node);
        }
        if name == "fill" {
            if self.open_placeholders(receiver_ty).is_some() {
                return self.fill_call(node, receiver, args);
            }
            let finished = match Language::of(&self.sig.types, receiver_ty) {
                Some((language, p)) if p == self.sig.types.empty_record => Some(language),
                _ => None,
            };
            if let Some(language) = finished {
                self.check_args_loosely(args);
                let call = trimmed_range(node);
                let start = name_range(&name_node).start.saturating_sub(1);
                self.analysis.diagnostics.push(errors::already_finished(
                    file,
                    start..call.end,
                    &name,
                    language.noun(),
                ));
                return self.error_expr(node);
            }
        }
        // Queries join with a query between them: never with text, which
        // could be data.
        if name == "join"
            && let TypeKind::Array(item) = *self.sig.types.kind(receiver_ty)
            && let TypeKind::Sql(_) = self.sig.types.kind(item)
            && let [separator] = args
        {
            let sql = self
                .sig
                .types
                .intern(TypeKind::Sql(self.sig.types.empty_record));
            let separator_node = separator;
            let separator = self.infer(separator_node);
            if separator.ty != sql && !self.sig.types.involves_error(separator.ty) {
                let shown = self.sig.types.display(separator.ty);
                let literal = (separator_node.kind() == LITERAL)
                    .then(|| match &separator.kind {
                        ExprKind::Const(Const::String(text)) => Some(text.clone()),
                        _ => None,
                    })
                    .flatten();
                self.analysis.diagnostics.push(errors::sql_separator(
                    file,
                    trimmed_range(separator_node),
                    &shown,
                    literal.as_deref(),
                ));
                return self.error_expr(node);
            }
            return self.make(
                node,
                ExprKind::PrimOp(PrimOp::SqlJoin, vec![receiver, separator]),
                item,
            );
        }
        // Pages join with a page between them, and XML with XML, never
        // with text, which would go in as markup unescaped.
        if name == "join"
            && let TypeKind::Array(item) = *self.sig.types.kind(receiver_ty)
            && let Some((language @ (Language::Html | Language::Xml), _)) =
                Language::of(&self.sig.types, item)
            && let [separator] = args
        {
            let empty = self.sig.types.empty_record;
            let markup = language.ty(&mut self.sig.types, empty);
            let separator_node = separator;
            let separator = self.infer(separator_node);
            if separator.ty != markup && !self.sig.types.involves_error(separator.ty) {
                let shown = self.sig.types.display(separator.ty);
                let literal = (separator_node.kind() == LITERAL)
                    .then(|| match &separator.kind {
                        ExprKind::Const(Const::String(text)) => Some(text.clone()),
                        _ => None,
                    })
                    .flatten();
                self.analysis.diagnostics.push(errors::markup_separator(
                    file,
                    trimmed_range(separator_node),
                    &shown,
                    literal.as_deref(),
                    language.label(),
                ));
                return self.error_expr(node);
            }
            return self.make(
                node,
                ExprKind::PrimOp(PrimOp::TemplateJoin, vec![receiver, separator]),
                item,
            );
        }
        if name == "join"
            && let TypeKind::Array(item) = *self.sig.types.kind(receiver_ty)
            && self.open_placeholders(item).is_some()
            && let [separator] = args
        {
            let string = self.sig.types.string;
            let separator = self.check(separator, string);
            return self.make(
                node,
                ExprKind::PrimOp(PrimOp::TemplateJoin, vec![receiver, separator]),
                item,
            );
        }
        if let TypeKind::Named(decl, _) = *self.sig.types.kind(receiver_ty)
            && let Some(declared) = self.local_members.get(&(decl, name.clone())).cloned()
            && let Some((local, ty, _)) = self.local(declared.start)
        {
            // `made.shown()` for a getter, which is read without `()`.
            if self.local_getters.contains(&(decl, name.clone())) {
                let call = trimmed_range(node);
                self.analysis.diagnostics.push(property_called(
                    file,
                    name_range(&name_node).start..call.end,
                    &name,
                    name_range(&name_node).end..call.end,
                ));
                self.check_args_loosely(args);
                return self.error_expr(node);
            }
            // Resolution can't reach a member name -- it needs the
            // receiver's type -- so the only record that this local is
            // used is the one made here.
            self.resolve_member(&name_node, declared);
            let function = self.make(callee, ExprKind::Local(local), ty);
            return self.call_value_with(node, callee, function, Some(receiver), args);
        }
        if name == "lookup"
            && self.find_self_function(receiver_ty, &name).is_none()
            && let Some(lookup) = self.lookup_call(node, receiver.clone(), args)
        {
            return lookup;
        }
        // Searching for a value compares items with `==`.
        if matches!(name.as_str(), "has" | "indexOf" | "lastIndexOf")
            && let TypeKind::Array(item) = *self.sig.types.kind(receiver_ty)
            && let Some(part) = self.sig.types.incomparable_value(item)
        {
            self.check_args_loosely(args);
            let (array, item, part) = (
                self.sig.types.display(receiver_ty),
                self.sig.types.display(item),
                self.sig.types.display(part),
            );
            self.analysis.diagnostics.push(errors::search_incomparable(
                file,
                trimmed_range(node),
                &name,
                &array,
                &item,
                &part,
            ));
            return self.error_expr(node);
        }
        // Sorting without a usable comparison is refused once the
        // arguments are checked, in `sorted_without_order`: telling
        // `sort(compare)` from `sort(null)` needs the comparison's type,
        // and counting the arguments could not.
        if let Some(def) = self.find_self_function(receiver_ty, &name) {
            self.check_visible(&name_node, def);
            if self.is_property(def) {
                let call = trimmed_range(node);
                self.analysis.diagnostics.push(property_called(
                    file,
                    name_range(&name_node).start..call.end,
                    &name,
                    name_range(&name_node).end..call.end,
                ));
                self.check_args_loosely(args);
                return self.error_expr(node);
            }
            let place = if self.sig.functions[&def].mutable_self {
                let saved = self.changed_by.replace(name.clone());
                let place = self.place(&base);
                let place = self.whole_member(&base, place);
                self.changed_by = saved;
                match place {
                    Some((place, _)) => Some(place),
                    None => {
                        // `place` reports constants and captured
                        // bindings; anything else isn't a place at all.
                        if !matches!(base.kind(), NAME_REF | FIELD_EXPR | PAREN_EXPR) {
                            let text = base.text().to_string();
                            self.analysis.diagnostics.push(not_on_a_place(
                                file,
                                trimmed_range(&base),
                                &name,
                                text.trim(),
                            ));
                        }
                        self.check_args_loosely(args);
                        return self.error_expr(node);
                    }
                }
            } else {
                None
            };
            return self.call_with(
                node,
                def,
                Some((receiver, base.clone(), place)),
                args,
                expected,
            );
        }
        // A requirement of an abstract type: dispatched on the value. A
        // variable has its bound's requirements, whichever type it is.
        let declared = match *self.sig.types.kind(receiver_ty) {
            TypeKind::Param(param) => self.sig.types.bounds.get(&param).copied(),
            _ => Some(receiver_ty),
        };
        if let Some(TypeKind::Named(decl, _)) = declared.map(|ty| self.sig.types.kind(ty).clone())
            && let Some(requirement) = self
                .sig
                .types
                .decl(decl)
                .requirements
                .iter()
                .find(|r| r.name == name)
                .cloned()
        {
            if requirement.getter {
                // `failed.message()`: a getter is read like a field.
                let call = trimmed_range(node);
                self.analysis.diagnostics.push(property_called(
                    file,
                    name_range(&name_node).start..call.end,
                    &name,
                    name_range(&name_node).end..call.end,
                ));
                self.check_args_loosely(args);
                return self.error_expr(node);
            }
            // A `mutable self` requirement writes the provider's final
            // `self` back where the receiver came from, so it needs a
            // place, as an ordinary `mutable self` call does.
            let place = if requirement.mutable_self {
                let saved = self.changed_by.replace(name.clone());
                let place = self.place(&base);
                let place = self.whole_member(&base, place);
                self.changed_by = saved;
                match place {
                    Some((place, _)) => Some(place),
                    None => {
                        if !matches!(base.kind(), NAME_REF | FIELD_EXPR | PAREN_EXPR) {
                            let text = base.text().to_string();
                            self.analysis.diagnostics.push(not_on_a_place(
                                file,
                                trimmed_range(&base),
                                &name,
                                text.trim(),
                            ));
                        }
                        self.check_args_loosely(args);
                        return self.error_expr(node);
                    }
                }
            } else {
                None
            };
            return self.required_call(node, decl, requirement, receiver, args, place);
        }
        // A `self` function every alternative of a union provides,
        // dispatched on the value's type as a property is.
        if self.union_dispatch(receiver_ty, &name) {
            return self.union_call(
                node,
                &base,
                &name_node,
                receiver,
                args,
                receiver_ty,
                expected,
            );
        }
        // A field holding a function: called without a receiver. In the
        // file that declares an opaque type, a field of what it holds
        // too, as `.` reads one there (`self.wrap(handler)`).
        let mut receiver = receiver;
        let mut receiver_ty = receiver_ty;
        if let Some(representation) = self.opaque_view(receiver_ty)
            && self
                .sig
                .types
                .fields(representation)
                .is_some_and(|fields| fields.iter().any(|f| f.name == name))
        {
            let span = receiver.span;
            receiver = Expr {
                kind: ExprKind::Coerce(Box::new(receiver)),
                ty: representation,
                span,
            };
            receiver_ty = representation;
        }
        let fields = self.sig.types.fields(receiver_ty);
        if let Some(fields) = &fields
            && let Some(index) = fields.iter().position(|f| f.name == name)
        {
            let field_ty = fields[index].ty;
            let get = self.make(
                callee,
                ExprKind::GetField(
                    Box::new(receiver),
                    FieldRef {
                        index: index as u32,
                        name,
                    },
                ),
                field_ty,
            );
            return self.call_value(node, callee, get, args);
        }

        if name == "count" {
            // Checked first, so the error can tell a function argument
            // (`filter(test).length`) from a value.
            self.check_args_loosely(args);
            self.unknown_member_error(&name_node, receiver_ty, &name);
        } else {
            self.unknown_member_error(&name_node, receiver_ty, &name);
            self.check_args_loosely(args);
        }
        self.error_expr(node)
    }

    /// A call through a function value: positional and complete.
    pub(super) fn call_value(
        &mut self,
        node: &SyntaxNode,
        callee: &SyntaxNode,
        value: Expr,
        args: &[SyntaxNode],
    ) -> Expr {
        self.call_value_with(node, callee, value, None, args)
    }

    /// A call through a function value, with the value a local type's
    /// `self` function is called on as its first argument.
    fn call_value_with(
        &mut self,
        node: &SyntaxNode,
        callee: &SyntaxNode,
        value: Expr,
        receiver: Option<Expr>,
        args: &[SyntaxNode],
    ) -> Expr {
        let file = self.file();
        let function = match self.sig.types.kind(value.ty).clone() {
            TypeKind::Function(f) => f,
            TypeKind::Error => {
                self.check_args_loosely(args);
                return self.error_expr(node);
            }
            _ => {
                let found = self.sig.types.display(value.ty);
                self.analysis.diagnostics.push(errors::not_callable(
                    file,
                    trimmed_range(callee),
                    &found,
                ));
                return self.error_expr(node);
            }
        };
        if let Some(named) = args.iter().find(|a| a.kind() == NAMED_ARG) {
            self.analysis
                .diagnostics
                .push(errors::named_on_value(file, trimmed_range(named)));
            return self.error_expr(node);
        }
        let offset = usize::from(receiver.is_some());
        if args.len() + offset != function.params.len() {
            let name = callee.text().to_string();
            let signature = self.signature(
                name.trim(),
                &function.params[offset.min(function.params.len())..],
                node,
            );
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &signature,
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        }
        if self.context_first_call(&callee.text().to_string(), &function.params[offset..], args) {
            return self.error_expr(node);
        }
        let mut values: Vec<Expr> = receiver.into_iter().collect();
        for (arg, param) in args.iter().zip(function.params.iter().skip(offset)) {
            let value = self.check(arg, param.ty);
            values.push(value);
        }
        self.make(
            node,
            ExprKind::CallValue {
                callee: Box::new(value),
                args: values,
            },
            function.ret,
        )
    }

    /// Checks arguments that can't be matched to a known function, so
    /// mistakes inside them are still found.
    pub(super) fn check_args_loosely(&mut self, args: &[SyntaxNode]) {
        for arg in args {
            // A named argument's value; any other argument is the value.
            let value = match arg.kind() {
                NAMED_ARG => arg
                    .children()
                    .filter(|c| is_expr(c.kind()))
                    .last()
                    .unwrap_or(arg.clone()),
                _ => arg.clone(),
            };
            // The callee is unknown, so a type named here may well be
            // the argument of a `$Name: type` parameter: not a mistake.
            if !matches!(value.kind(), TYPE_ARG_EXPR | LAMBDA_EXPR) && !self.names_a_type(&value) {
                let _ = self.infer(&value);
            }
        }
    }

    /// Whether an expression is a bare name of a type: a declared type,
    /// a local one, or a built-in such as `string`.
    fn names_a_type(&self, value: &SyntaxNode) -> bool {
        if value.kind() != NAME_REF {
            return false;
        }
        let file = self.file();
        let at = name_range(value);
        match self.analysis.resolution(file, at.start) {
            Some(Resolution::Def(def)) => matches!(self.analysis.def(*def).kind, DefKind::Type),
            Some(Resolution::Local { range, .. }) => {
                self.sig.entries.contains_key(&(file, range.start))
            }
            Some(Resolution::Builtin) => {
                crate::builtins::TYPES.contains(&value.text().to_string().trim())
            }
            None => false,
        }
    }

    pub(super) fn check_visible(&mut self, name_node: &SyntaxNode, def: DefId) {
        let file = self.file();
        let def = self.analysis.def(def).clone();
        if def.exported || def.file == file {
            return;
        }
        self.analysis.diagnostics.push(not_exported(
            file,
            name_range(name_node),
            &def.name,
            (def.file, def.name_range),
        ));
    }

    /// A local type's associated declaration `Type.name`, as a value.
    fn local_associated(&mut self, base: &SyntaxNode, name_node: &SyntaxNode) -> Option<Expr> {
        let owner = self.lower_type_name(base);
        let TypeKind::Named(decl, _) = *self.sig.types.kind(owner) else {
            return None;
        };
        let name = name_text(name_node);
        let declared = self.local_members.get(&(decl, name)).cloned()?;
        let (local, ty, _) = self.local(declared.start)?;
        self.resolve_member(name_node, declared);
        Some(self.make(base, ExprKind::Local(local), ty))
    }

    /// The getters of a local type: each one's function is a local made
    /// where the type is declared, as a local `self` function is, so it
    /// can use what the block declared before it.
    pub(super) fn local_getters(&mut self, type_decl: &SyntaxNode, out: &mut Vec<Stmt>) {
        let file = self.file();
        let Some(type_name) = type_decl.children().find(|c| c.kind() == NAME) else {
            return;
        };
        let Some(crate::signatures::TypeEntry::Decl(decl)) = self
            .sig
            .entries
            .get(&(file, name_range(&type_name).start))
            .copied()
        else {
            return;
        };
        let Some(body) = type_decl.children().find(|c| c.kind() == RECORD_TYPE) else {
            return;
        };
        // `self` is the type with its own variables, which the getter's
        // type may use too.
        let params = self.sig.types.decl(decl).params.clone();
        let args: Vec<TypeId> = params
            .iter()
            .map(|&p| self.sig.types.intern(TypeKind::Param(p)))
            .collect();
        let receiver = self.sig.types.intern(TypeKind::Named(decl, args.clone()));
        let mut vars = self
            .frames
            .last()
            .map(|f| f.vars.clone())
            .unwrap_or_default();
        vars.open = false;
        for (&param, &ty) in params.iter().zip(&args) {
            vars.names.insert(self.sig.types.display(ty), param);
        }
        let type_name = name_text(&type_name);
        for getter in body.children().filter(|c| c.kind() == RECORD_TYPE_GETTER) {
            // One without a function is a requirement, lowered with the
            // type.
            let (Some(name), Some(lambda)) = (
                getter.children().find(|c| c.kind() == NAME),
                getter.children().find(|c| c.kind() == LAMBDA_EXPR),
            ) else {
                continue;
            };
            let member = name_text(&name);
            self.check_getter_lambda(file, &member, &getter, &lambda);
            let ret = getter
                .children()
                .find(|c| c.kind() == TYPE_ANNOTATION)
                .and_then(|a| a.children().find(|c| c.kind().is_type()))
                .map(|t| self.sig.lower(self.analysis, file, &t, &mut vars))
                .unwrap_or(self.sig.types.error);
            let ty = self.sig.types.intern(TypeKind::Function(FnType {
                params: vec![FnParam {
                    name: "self".to_string(),
                    ty: receiver,
                    has_default: false,
                }],
                ret,
            }));
            let function = self.check(&lambda, ty);
            let local = self.new_local(&format!("{type_name}.{member}"), ty, false);
            self.bind_name(&name, local);
            out.push(Stmt::Let(local, function));
            self.local_members
                .insert((decl, member.clone()), name_range(&name));
            self.local_getters.insert((decl, member));
        }
    }

    /// `value.name` for a local type's getter: a call of the function
    /// its declaration made.
    pub(super) fn local_getter_read(
        &mut self,
        node: &SyntaxNode,
        name_node: &SyntaxNode,
        value: Expr,
        nullable: bool,
        present_ty: TypeId,
    ) -> Option<Expr> {
        let TypeKind::Named(decl, args) = self.sig.types.kind(present_ty).clone() else {
            return None;
        };
        let name = name_text(name_node);
        if !self.local_getters.contains(&(decl, name.clone())) {
            return None;
        }
        let declared = self.local_members.get(&(decl, name)).cloned()?;
        let (local, ty, _) = self.local(declared.start)?;
        self.resolve_member(name_node, declared);
        let TypeKind::Function(function) = self.sig.types.kind(ty).clone() else {
            return None;
        };
        // A generic local type's getter gives its type in the receiver's
        // own arguments.
        let params = self.sig.types.decl(decl).params.clone();
        let map: HashMap<_, _> = params.into_iter().zip(args).collect();
        let ret = self.sig.types.substitute(function.ret, &map);
        let callee = self.make(name_node, ExprKind::Local(local), ty);
        Some(self.null_safe(
            node,
            value,
            nullable,
            present_ty,
            move |checker, present| {
                checker.make(
                    node,
                    ExprKind::CallValue {
                        callee: Box::new(callee),
                        args: vec![present],
                    },
                    ret,
                )
            },
        ))
    }

    /// Records that the member name at `name_node` refers to a local, so
    /// that going to its definition -- and the unused-value lint -- find
    /// it like any other use of the name.
    fn resolve_member(&mut self, name_node: &SyntaxNode, declared: Range<usize>) {
        let file = self.file();
        self.analysis.resolve(
            file,
            name_range(name_node),
            Resolution::Local {
                file,
                range: declared,
            },
        );
    }

    /// The type `base` names, as it is declared: its own name and file.
    /// `import … [Environment as Variables]` makes `Variables` name
    /// `Environment`, and two files may each declare a `Config`, so the
    /// text written before the dot says neither. A built-in type
    /// (`integer`) has no declaration to resolve to, and is its text.
    fn owner(&self, base: &SyntaxNode) -> (String, Option<FileId>) {
        let file = self.file();
        match self.analysis.resolution(file, name_range(base).start) {
            Some(Resolution::Def(def)) if self.analysis.def(*def).kind == DefKind::Type => {
                let def = self.analysis.def(*def);
                (def.name.clone(), Some(def.file))
            }
            _ => (name_text(base), None),
        }
    }

    /// The associated declarations of the type `base` names.
    fn associated_defs(&self, base: &SyntaxNode) -> Vec<(DefId, &crate::Def)> {
        let (type_name, file) = self.owner(base);
        self.analysis
            .defs
            .iter()
            .enumerate()
            .filter(
                |(_, d)| matches!(&d.kind, DefKind::Associated { type_name: t } if *t == type_name),
            )
            .filter(|(_, d)| file.is_none_or(|file| d.file == file))
            .map(|(i, d)| (DefId(i as u32), d))
            .collect()
    }

    /// The associated declaration `Type.name`.
    pub(super) fn associated(&self, base: &SyntaxNode, name: &str) -> Option<DefId> {
        let (type_name, _) = self.owner(base);
        let full = format!("{type_name}.{name}");
        self.associated_defs(base)
            .into_iter()
            .find(|(_, d)| d.name == full)
            .map(|(id, _)| id)
    }

    fn associated_call(
        &mut self,
        node: &SyntaxNode,
        base: &SyntaxNode,
        name_node: &SyntaxNode,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let name = name_text(name_node);
        let Some(def) = self.associated(base, &name) else {
            if let Some(value) = self.local_associated(base, name_node) {
                let callee = node.children().next().unwrap_or(node.clone());
                return self.call_value(node, &callee, value, args);
            }
            self.report_unknown_associated(base, &name);
            self.check_args_loosely(args);
            return self.error_expr(node);
        };
        self.check_visible(name_node, def);
        if self.functions.contains_key(&def) {
            return self.call_with(node, def, None, args, expected);
        }
        // An associated constant holding a function.
        let callee = node.children().next().unwrap_or(node.clone());
        let value = self.associated_value(&callee, def);
        self.call_value(node, &callee, value, args)
    }

    /// `Type.name` as a value: an associated constant, or an associated
    /// function as a function value.
    pub(super) fn associated_field(
        &mut self,
        node: &SyntaxNode,
        base: &SyntaxNode,
        name_node: &SyntaxNode,
    ) -> Expr {
        let name = name_text(name_node);
        let Some(def) = self.associated(base, &name) else {
            if let Some(value) = self.local_associated(base, name_node) {
                return value;
            }
            self.report_unknown_associated(base, &name);
            return self.error_expr(node);
        };
        if self.i18n_call(def).is_some() {
            let file = self.file();
            self.analysis
                .diagnostics
                .push(super::i18n::create_as_value(file, trimmed_range(node)));
            return self.error_expr(node);
        }
        self.associated_value(node, def)
    }

    fn associated_value(&mut self, node: &SyntaxNode, def: DefId) -> Expr {
        if let Some(&fid) = self.functions.get(&def) {
            let ty = self.sig.functions[&def].ty;
            return self.make(node, ExprKind::Function(fid), ty);
        }
        let ty = self.global_type(def);
        match self.globals.get(&def) {
            Some(&gid) => self.make(node, ExprKind::Global(gid), ty),
            None => {
                let mut e = self.error_expr(node);
                e.ty = ty;
                e
            }
        }
    }

    fn report_unknown_associated(&mut self, base: &SyntaxNode, name: &str) {
        // Shown as written, so a renamed import reads as the reader's own
        // name; looked up as declared.
        let type_name = name_text(base);
        let (declared, declared_in) = self.owner(base);
        let file = self.file();
        let built_in = crate::builtins::TYPES.contains(&declared.as_str())
            || declared_in.is_some_and(|f| self.program.info(f).is_std);
        let known: Vec<String> = self
            .associated_defs(base)
            .into_iter()
            .map(|(_, d)| d.name[declared.len() + 1..].to_string())
            .collect();
        let at = trimmed_range(base);
        self.analysis.diagnostics.push(unknown_member(
            file,
            at.end + 1..at.end + 1 + name.len(),
            &type_name,
            name,
            &known,
            if let Some(new) = crate::builtins::renamed(&declared, name).filter(|_| built_in) {
                Lookup::Renamed(new)
            } else if built_in {
                Lookup::Associated
            } else {
                Lookup::Record
            },
        ));
    }

    pub(super) fn requirement_id(&mut self, decl: TypeDeclId, name: &str) -> RequirementId {
        if let Some(i) = self
            .module
            .dispatch
            .iter()
            .position(|d| d.declared_on == decl && d.name == name)
        {
            return RequirementId(i as u32);
        }
        self.module.dispatch.push(Dispatch {
            declared_on: decl,
            name: name.to_string(),
            table: Vec::new(),
        });
        RequirementId(self.module.dispatch.len() as u32 - 1)
    }

    fn required_call(
        &mut self,
        node: &SyntaxNode,
        decl: TypeDeclId,
        requirement: crate::types::Requirement,
        receiver: Expr,
        args: &[SyntaxNode],
        place: Option<Place>,
    ) -> Expr {
        let file = self.file();
        let receiver_ty = receiver.ty;
        let mut map = HashMap::new();
        map.insert(requirement.self_param, receiver_ty);
        let ty = self.sig.types.substitute(requirement.ty, &map);
        let TypeKind::Function(function) = self.sig.types.kind(ty).clone() else {
            self.check_args_loosely(args);
            return self.error_expr(node);
        };
        if args.len() + 1 != function.params.len() || args.iter().any(|a| a.kind() == NAMED_ARG) {
            let name = requirement.name.clone();
            let signature = self.signature(
                &name,
                &function.params[1.min(function.params.len())..],
                node,
            );
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &signature,
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        }
        let mut values = vec![receiver];
        for (arg, param) in args.iter().zip(function.params.iter().skip(1)) {
            values.push(self.check(arg, param.ty));
        }
        let requirement_id = self.requirement_id(decl, &requirement.name);
        self.make(
            node,
            ExprKind::CallRequired {
                requirement: requirement_id,
                args: values,
                place,
            },
            function.ret,
        )
    }

    /// The dispatch tables: for each requirement called on an abstract
    /// type, the providing function of every concrete type extending it.
    pub(super) fn fill_dispatch(&mut self) {
        let decls: Vec<TypeDeclId> = self.sig.types.decls().map(|(id, _)| id).collect();
        for i in 0..self.module.dispatch.len() {
            let (declared_on, name) = {
                let d = &self.module.dispatch[i];
                (d.declared_on, d.name.clone())
            };
            let mut table = Vec::new();
            for &decl in &decls {
                if !self.sig.types.decl(decl).ancestors.contains(&declared_on)
                    || !self.missing_requirements(decl).is_empty()
                {
                    continue;
                }
                if let Some(provider) = self.provider(decl, &name)
                    && let Some(&fid) = self.functions.get(&provider)
                {
                    table.push((decl, fid));
                } else if let Some(fid) = self.field_reader(decl, &name) {
                    // A required getter a stored field provides.
                    table.push((decl, fid));
                }
            }
            self.module.dispatch[i].table = table;
        }
    }

    /// Whether a `self` function is declared with `property`.
    pub(super) fn is_property(&self, def: DefId) -> bool {
        matches!(
            self.analysis.def(def).kind,
            DefKind::SelfFunction { property: true, .. }
        )
    }

    /// A getter's lambda may name `self`'s type, which must be the
    /// record it's in, and doesn't repeat the getter's own type.
    pub(super) fn check_getter_lambda(
        &mut self,
        file: FileId,
        name: &str,
        getter: &SyntaxNode,
        lambda: &SyntaxNode,
    ) {
        let type_name = getter
            .ancestors()
            .find(|a| a.kind() == TYPE_DECL)
            .and_then(|decl| decl.children().find(|c| c.kind() == NAME))
            .map(|name| crate::collect::name_text(&name))
            .unwrap_or_default();
        let first = lambda
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .and_then(|list| list.children().find(|c| c.kind() == PARAM));
        let Some(first) = first else {
            self.analysis
                .diagnostics
                .push(getter_without_self(file, trimmed_range(lambda), name));
            return;
        };
        let is_self = first
            .children()
            .find(|c| c.kind() == IDENT_PAT)
            .and_then(|pattern| pattern.children().find(|c| c.kind() == NAME))
            .is_some_and(|name| crate::collect::name_text(&name) == "self");
        if !is_self {
            self.analysis
                .diagnostics
                .push(getter_without_self(file, trimmed_range(&first), name));
        }
        if let Some(annotation) = first.children().find(|c| c.kind() == TYPE_ANNOTATION)
            && annotation
                .children_with_tokens()
                .any(|e| e.kind() == MUTABLE_KW)
        {
            self.analysis.diagnostics.push(property_changes_self(
                file,
                trimmed_range(&first),
                name,
            ));
        } else if let Some(annotation) = first.children().find(|c| c.kind() == TYPE_ANNOTATION) {
            let written = annotation
                .children()
                .find(|c| c.kind().is_type())
                .map(|t| t.text().to_string().trim().to_string())
                .unwrap_or_default();
            let bare = written.split('<').next().unwrap_or_default().trim();
            if bare != type_name {
                self.analysis.diagnostics.push(getter_self_type(
                    file,
                    trimmed_range(&annotation),
                    name,
                    &type_name,
                    &written,
                ));
            }
        }
        if let Some(ret) = lambda.children().find(|c| c.kind() == RET_TYPE) {
            self.analysis
                .diagnostics
                .push(getter_return_type(file, trimmed_range(&ret), name));
        }
    }

    /// A property's shape: only `self`, which it doesn't change, and a
    /// value that can't be a failure.
    pub(super) fn check_properties(&mut self, from: u32) {
        let defs: Vec<DefId> = (from..self.analysis.defs.len() as u32)
            .map(DefId)
            .filter(|&d| self.is_property(d))
            .collect();
        for def in defs {
            let info = self.analysis.def(def).clone();
            let Some(decl) = self.decl(&info) else {
                continue;
            };
            let Some(lambda) = decl.children().find(|c| c.kind() == LAMBDA_EXPR) else {
                continue;
            };
            // A record type with a body declares its computed members as
            // getters there; `property` is for types without one.
            if decl.kind() == BINDING_DECL
                && let Some(owner) = self.self_decl(def)
                && let owner_info = self.sig.types.decl(owner)
                && !owner_info.native
                && owner_info.opaque.is_none()
                && !owner_info.local
            {
                let type_name = owner_info.name.clone();
                let type_exported = self
                    .analysis
                    .defs_named(&type_name)
                    .find(|(_, d)| d.kind == DefKind::Type && d.file == info.file)
                    .is_some_and(|(_, d)| d.exported);
                self.analysis.diagnostics.push(property_on_record(
                    info.file,
                    info.name_range.clone(),
                    &info.name,
                    &type_name,
                    move_into_body(&decl, &lambda, &info.name, &type_name),
                    info.exported == type_exported,
                ));
                continue;
            }
            let params: Vec<SyntaxNode> = lambda
                .children()
                .find(|c| c.kind() == PARAM_LIST)
                .map(|list| list.children().filter(|c| c.kind() == PARAM).collect())
                .unwrap_or_default();
            if params.len() > 1 {
                let first = trimmed_range(&params[1]);
                let last = trimmed_range(&params[params.len() - 1]);
                self.analysis.diagnostics.push(property_parameters(
                    info.file,
                    first.start..last.end,
                    &info.name,
                ));
            }
            if self.sig.functions[&def].mutable_self {
                self.analysis.diagnostics.push(property_changes_self(
                    info.file,
                    trimmed_range(&params[0]),
                    &info.name,
                ));
            }
            let ty = self.sig.functions[&def].ty;
            if let TypeKind::Function(function) = self.sig.types.kind(ty)
                && matches!(self.sig.types.kind(function.ret), TypeKind::Result(..))
            {
                let at = lambda
                    .children()
                    .find(|c| c.kind() == RET_TYPE)
                    .map(|annotation| trimmed_range(&annotation))
                    .unwrap_or_else(|| info.name_range.clone());
                self.analysis
                    .diagnostics
                    .push(property_fails(info.file, at, &info.name));
            }
        }
    }

    /// Rules on the `self` functions of record types: no redefining one a
    /// parent has, and a function providing a requirement must have its
    /// type.
    pub(super) fn check_self_functions(&mut self, from: u32) {
        let defs: Vec<DefId> = (from..self.analysis.defs.len() as u32)
            .map(DefId)
            .filter(|&d| matches!(self.analysis.def(d).kind, DefKind::SelfFunction { .. }))
            .collect();
        for def in defs {
            let Some(decl) = self.owner_decl(def) else {
                continue;
            };
            let info = self.analysis.def(def).clone();
            let decl_info = self.sig.types.decl(decl).clone();
            // One name, one function, however each `self` is written:
            // `self: Entity` and `self: $E extends Entity` both take the
            // name on `Entity`.
            let earlier = self
                .self_functions_named(&info.name)
                .into_iter()
                .find(|&f| f.0 < def.0 && self.owner_decl(f) == Some(decl))
                .filter(|&f| self.self_decl(f).is_none() || self.self_decl(def).is_none());
            if let Some(earlier) = earlier {
                let first = self.analysis.def(earlier).clone();
                self.analysis.diagnostics.push(generic_self_twice(
                    info.file,
                    info.name_range.clone(),
                    &info.name,
                    &decl_info.name,
                    (first.file, first.name_range),
                ));
            }
            // Inherited `self` functions can't be redefined.
            for &ancestor in decl_info.ancestors.iter().skip(1) {
                let inherited = self
                    .self_functions_named(&info.name)
                    .into_iter()
                    .find(|&f| self.owner_decl(f) == Some(ancestor));
                if let Some(inherited) = inherited {
                    let parent = self.analysis.def(inherited).clone();
                    let parent_name = self.sig.types.decl(ancestor).name.clone();
                    self.analysis.diagnostics.push(redefined_self_function(
                        info.file,
                        info.name_range.clone(),
                        &info.name,
                        &decl_info.name,
                        &parent_name,
                        (parent.file, parent.name_range),
                    ));
                    break;
                }
            }
            // A function providing a requirement has the requirement's type.
            let Some(requirement) = decl_info
                .requirements
                .iter()
                .find(|r| r.name == info.name)
                .cloned()
            else {
                continue;
            };
            // A getter provides a required getter, and a `self` function a
            // required `self` function: the two are read differently.
            let is_getter = self.is_property(def);
            if is_getter != requirement.getter {
                let parent = decl_info
                    .ancestors
                    .iter()
                    .rev()
                    .map(|&a| self.sig.types.decl(a))
                    .find(|a| a.requirements.iter().any(|r| r.name == info.name))
                    .map_or_else(|| decl_info.name.clone(), |a| a.name.clone());
                self.analysis.diagnostics.push(requirement_kind(
                    info.file,
                    info.name_range.clone(),
                    &info.name,
                    &parent,
                    &decl_info.name,
                    requirement.getter,
                ));
                continue;
            }
            let args: Vec<TypeId> = decl_info
                .params
                .iter()
                .map(|&p| self.sig.types.intern(TypeKind::Param(p)))
                .collect();
            let receiver = self.sig.types.intern(TypeKind::Named(decl, args));
            let mut map = HashMap::new();
            map.insert(requirement.self_param, receiver);
            let wanted = self.sig.types.substitute(requirement.ty, &map);
            let have = self.sig.functions[&def].ty;
            if !self.sig.types.fits(have, wanted) && !self.sig.types.involves_error(have) {
                let (have, wanted) = (self.sig.types.display(have), self.sig.types.display(wanted));
                let parent = decl_info.name.clone();
                self.analysis.diagnostics.push(requirement_mismatch(
                    info.file,
                    info.range.clone(),
                    &info.name,
                    &parent,
                    &wanted,
                    &have,
                ));
            } else if self.sig.functions[&def].mutable_self != requirement.mutable_self {
                // Named after the type that asks for it: the farthest
                // ancestor with the requirement.
                let parent = decl_info
                    .ancestors
                    .iter()
                    .rev()
                    .map(|&a| self.sig.types.decl(a))
                    .find(|a| a.requirements.iter().any(|r| r.name == info.name))
                    .map_or_else(|| decl_info.name.clone(), |a| a.name.clone());
                self.analysis.diagnostics.push(requirement_mutability(
                    info.file,
                    info.name_range.clone(),
                    &info.name,
                    &parent,
                    requirement.mutable_self,
                ));
            } else if !self.sig.functions[&def].hidden.is_empty() {
                // Dispatch passes the written arguments only: a provider
                // that needs a type when it runs would never get it.
                let var = self.sig.functions[&def].hidden[0];
                let shown = self.sig.types.intern(TypeKind::Param(var));
                let var = self.sig.types.display(shown);
                self.analysis
                    .diagnostics
                    .push(crate::check_errors::hidden_type_value(
                        info.file,
                        info.name_range.clone(),
                        &info.name,
                        &var,
                        true,
                    ));
            }
        }
    }
}

/// What reading a name gives for one member of a union.
enum MemberRead {
    /// Its field: the position in the member's record, and its type.
    Field(u32, TypeId),
    Property(DefId),
}

/// The edits that move `property name = (self: T): R => body;` into
/// `T`'s body as `getter name: R = (self) => body`, when the declaration
/// is plain enough to move: `self` only, and a written type.
fn move_into_body(
    decl: &SyntaxNode,
    lambda: &SyntaxNode,
    name: &str,
    type_name: &str,
) -> Option<Vec<(Range<usize>, String)>> {
    let params: Vec<SyntaxNode> = lambda
        .children()
        .find(|c| c.kind() == PARAM_LIST)?
        .children()
        .filter(|c| c.kind() == PARAM)
        .collect();
    if params.len() != 1 {
        return None;
    }
    let ret = lambda
        .children()
        .find(|c| c.kind() == RET_TYPE)?
        .children()
        .find(|c| c.kind().is_type())?;
    let body = lambda.children().filter(|c| is_expr(c.kind())).last()?;
    let root = decl.ancestors().last()?;
    let body_node = root
        .children()
        .filter(|c| c.kind() == TYPE_DECL)
        .find(|t| {
            t.children()
                .find(|c| c.kind() == NAME)
                .is_some_and(|n| crate::collect::name_text(&n) == type_name)
        })?
        .children()
        .find(|c| c.kind() == RECORD_TYPE)?;
    let close = body_node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == R_CURLY)
        .last()?;
    let close_at = usize::from(close.text_range().start());
    let before = body_node
        .children_with_tokens()
        .filter(|e| !e.kind().is_trivia() && e.kind() != R_CURLY)
        .last();
    let comma = match before {
        Some(element) if element.kind() == COMMA || element.kind() == L_CURLY => "",
        _ => ",",
    };
    let entry = format!(
        "{comma} getter {name}: {} = (self) => {}, ",
        ret.text().to_string().trim(),
        body.text().to_string().trim()
    );
    // The declaration and the line break after it; a comment above it
    // stays where it is.
    let range = trimmed_range(decl);
    let start = range.start;
    let mut end = range.end;
    let text = root.text().to_string();
    if text[end..].starts_with('\n') {
        end += 1;
    }
    Some(vec![
        (close_at..close_at, entry),
        (start..end, String::new()),
    ])
}

/// `items.count(argument)`, called with one argument: the call, `items`
/// and the argument.
fn counted_with(name_node: &SyntaxNode) -> Option<(SyntaxNode, SyntaxNode, SyntaxNode)> {
    let field = name_node.parent().filter(|p| p.kind() == FIELD_EXPR)?;
    let call = field.parent().filter(|p| p.kind() == CALL_EXPR)?;
    let base = field.children().find(|c| is_expr(c.kind()))?;
    let arguments: Vec<SyntaxNode> = call
        .children()
        .find(|c| c.kind() == ARG_LIST)?
        .children()
        .filter(|c| is_expr(c.kind()))
        .collect();
    let [argument] = arguments.as_slice() else {
        return None;
    };
    Some((call, base, argument.clone()))
}
