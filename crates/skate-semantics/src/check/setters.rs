//! Setters and private members of a record type: what runs when a member
//! is assigned, and who may touch a member outside its type's file.

use skate_diagnostics::{Applicability, Diagnostic, Edit};

use super::*;
use crate::collect::span;
use crate::types::TypeDeclId;

/// Who may touch a member outside its type's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Privacy {
    /// `private x`: nobody outside reads or sets it.
    Private,
}

/// What a record type's own body declares about its members, beyond
/// their types.
#[derive(Debug, Clone, Default)]
pub(super) struct Members {
    pub(super) privacy: HashMap<String, Privacy>,
    /// A stored field's setter: every value put in it passes through.
    pub(super) field_setters: HashMap<String, DefId>,
    /// A getter's setter: what assigning it does.
    pub(super) setters: HashMap<String, DefId>,
    /// Where each stored field is declared.
    pub(super) fields: HashMap<String, Range<usize>>,
}

impl Checker<'_> {
    /// Reads every record type's body for its setters and privacy, and
    /// reports a setter that isn't directly under its member.
    pub(super) fn collect_members(&mut self, parsed: &[(FileId, Parse)]) {
        let setters: HashMap<(FileId, usize), DefId> = self
            .analysis
            .defs
            .iter()
            .enumerate()
            .filter(|(_, d)| matches!(d.kind, DefKind::Setter { .. }))
            .map(|(i, d)| ((d.file, d.range.start), DefId(i as u32)))
            .collect();
        for (file, parse) in parsed {
            for decl in parse
                .syntax_node()
                .descendants()
                .filter(|c| c.kind() == TYPE_DECL)
            {
                let Some(body) = decl.children().find(|c| c.kind() == RECORD_TYPE) else {
                    continue;
                };
                let Some(name) = decl.children().find(|c| c.kind() == NAME) else {
                    continue;
                };
                let id = match self
                    .sig
                    .entry(self.analysis, (*file, name_range(&name).start))
                {
                    Some(TypeEntry::Decl(id)) => id,
                    _ => continue,
                };
                let type_name = name_text(&name);
                let members = self.read_members(*file, &type_name, &body, &setters);
                self.members.insert(id, members);
            }
        }
    }

    fn read_members(
        &mut self,
        file: FileId,
        type_name: &str,
        body: &SyntaxNode,
        setters: &HashMap<(FileId, usize), DefId>,
    ) -> Members {
        let mut members = Members::default();
        let entries: Vec<SyntaxNode> = body
            .children()
            .filter(|c| {
                matches!(
                    c.kind(),
                    RECORD_TYPE_FIELD | RECORD_TYPE_GETTER | RECORD_TYPE_SETTER
                )
            })
            .collect();
        let entry_name = |entry: &SyntaxNode| {
            entry
                .children()
                .find(|c| c.kind() == NAME)
                .map(|n| name_text(&n))
                .unwrap_or_default()
        };
        for (at, entry) in entries.iter().enumerate() {
            let name = entry_name(entry);
            if entry.kind() == RECORD_TYPE_FIELD {
                members.fields.insert(name.clone(), trimmed_range(entry));
            }
            if entry.children().any(|c| c.kind() == PRIVACY) {
                members.privacy.insert(name.clone(), Privacy::Private);
            }
            if entry.kind() != RECORD_TYPE_SETTER {
                continue;
            }
            let range = trimmed_range(entry);
            let member = entries[..at]
                .iter()
                .rev()
                .find(|e| e.kind() != RECORD_TYPE_SETTER && entry_name(e) == name);
            let Some(member) = member else {
                let later = entries[at + 1..]
                    .iter()
                    .any(|e| e.kind() != RECORD_TYPE_SETTER && entry_name(e) == name);
                let diagnostic = if later {
                    setter_first(file, range, &name)
                } else {
                    orphan_setter(file, range, &name, type_name)
                };
                self.analysis.diagnostics.push(diagnostic);
                continue;
            };
            let required = member.kind() == RECORD_TYPE_GETTER
                && !member.children().any(|c| c.kind() == LAMBDA_EXPR);
            let hook_or_requirement = member.kind() == RECORD_TYPE_FIELD
                && (name.starts_with('@')
                    || member
                        .children()
                        .find(|c| c.kind() == TYPE_ANNOTATION)
                        .and_then(|a| a.children().find(|c| c.kind().is_type()))
                        .is_some_and(|t| t.kind() == FUNCTION_TYPE));
            if required || hook_or_requirement {
                self.analysis.diagnostics.push(setter_on_requirement(
                    file,
                    range,
                    &name,
                    trimmed_range(member),
                ));
                continue;
            }
            let Some(&def) = setters.get(&(file, range.start)) else {
                continue;
            };
            let table = if member.kind() == RECORD_TYPE_FIELD {
                &mut members.field_setters
            } else {
                &mut members.setters
            };
            if table.contains_key(&name) {
                let first = self.analysis.def(table[&name]).range.clone();
                self.analysis
                    .diagnostics
                    .push(second_setter(file, range, &name, first));
                continue;
            }
            // Directly under its member, or under the member's other
            // setter (already refused).
            let member_at = entries.iter().position(|e| e == member).unwrap_or(at);
            if member_at + 1 != at {
                let text = entry.text().to_string();
                let indent = indent_of(entry);
                self.analysis.diagnostics.push(setter_apart(
                    file,
                    range,
                    &name,
                    trimmed_range(member),
                    &text,
                    &indent,
                    entries.get(member_at + 1).map(trimmed_range),
                    removal(entry),
                ));
            }
            table.insert(name, def);
        }
        members
    }

    /// What a type and the types it extends say about a member: the
    /// nearest declaration wins, as for fields.
    fn member_info<T: Copy>(
        &self,
        decl: TypeDeclId,
        pick: impl Fn(&Members) -> Option<T>,
    ) -> Option<(TypeDeclId, T)> {
        self.sig
            .types
            .decl(decl)
            .ancestors
            .iter()
            .find_map(|a| self.members.get(a).and_then(&pick).map(|v| (*a, v)))
    }

    pub(super) fn privacy(&self, decl: TypeDeclId, name: &str) -> Option<(TypeDeclId, Privacy)> {
        self.member_info(decl, |m| m.privacy.get(name).copied())
    }

    pub(super) fn field_setter(&self, decl: TypeDeclId, name: &str) -> Option<DefId> {
        self.member_info(decl, |m| m.field_setters.get(name).copied())
            .map(|(_, def)| def)
    }

    pub(super) fn computed_setter(&self, decl: TypeDeclId, name: &str) -> Option<DefId> {
        self.member_info(decl, |m| m.setters.get(name).copied())
            .map(|(_, def)| def)
    }

    /// Where a record type stores `name`, when it does.
    pub(super) fn field_index(&self, decl: TypeDeclId, name: &str) -> Option<usize> {
        self.sig
            .types
            .decl(decl)
            .fields
            .iter()
            .position(|f| f.name == name)
    }

    /// A function reading a stored field, for a required getter the field
    /// provides: what a call through the abstract type runs.
    pub(super) fn field_reader(&mut self, decl: TypeDeclId, name: &str) -> Option<FunctionId> {
        let index = self.field_index(decl, name)?;
        if let Some(&fid) = self.field_readers.get(&(decl, name.to_string())) {
            return Some(fid);
        }
        let info = self.sig.types.decl(decl).clone();
        let args: Vec<TypeId> = info
            .params
            .iter()
            .map(|&p| self.sig.types.intern(TypeKind::Param(p)))
            .collect();
        let receiver = self.sig.types.intern(TypeKind::Named(decl, args));
        let ty = info.fields[index].ty;
        let span = self.span(info.file, info.name_range.clone());
        let value = Expr {
            kind: ExprKind::GetField(
                Box::new(Expr {
                    kind: ExprKind::Local(LocalId(0)),
                    ty: receiver,
                    span,
                }),
                FieldRef {
                    index: index as u32,
                    name: name.to_string(),
                },
            ),
            ty,
            span,
        };
        let fid = self.add_function(Function {
            name: format!("{}.{name}", info.name),
            file: info.file,
            def: None,
            params: vec![LocalId(0)],
            locals: vec![Local {
                name: "self".to_string(),
                ty: receiver,
                mutable: false,
            }],
            captures: Vec::new(),
            ret: ty,
            body: Block {
                stmts: vec![Stmt::Return(Some(value))],
            },
            native: false,
            poisoned: false,
        });
        self.field_readers.insert((decl, name.to_string()), fid);
        Some(fid)
    }

    /// A type extending one with private members, from another file:
    /// refused, since the subtype couldn't be built there.
    pub(super) fn check_private_parents(&mut self, from: usize) {
        let decls: Vec<TypeDeclId> = self
            .sig
            .types
            .decls()
            .skip(from)
            .map(|(id, _)| id)
            .collect();
        for decl in decls {
            let info = self.sig.types.decl(decl).clone();
            for &parent in info.ancestors.iter().skip(1) {
                let parent_info = self.sig.types.decl(parent);
                if parent_info.file == info.file {
                    continue;
                }
                let Some(members) = self.members.get(&parent) else {
                    continue;
                };
                let mut hidden: Vec<String> = members.privacy.keys().cloned().collect();
                hidden.sort();
                let Some(first) = hidden.first().cloned() else {
                    continue;
                };
                let parent_name = parent_info.name.clone();
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0226",
                        format!("`{}` can't extend `{parent_name}` from another file", info.name),
                    )
                    .primary(span(info.file, info.name_range.clone()), "declared here")
                    .note(format!("`{parent_name}`'s `{first}` is private to its file. A subtype has every member of its parent, so this file couldn't build one."))
                    .help(format!(
                        "declare `{}` in `{parent_name}`'s file, or hold {} `{parent_name}` in a field instead of extending it",
                        info.name,
                        crate::check_errors::article(&parent_name),
                    )),
                );
                break;
            }
        }
    }

    /// A stored field providing a required getter has the getter's type.
    pub(super) fn check_field_providers(&mut self, from: usize) {
        let decls: Vec<TypeDeclId> = self
            .sig
            .types
            .decls()
            .skip(from)
            .map(|(id, _)| id)
            .collect();
        for decl in decls {
            let info = self.sig.types.decl(decl).clone();
            for requirement in info.requirements.iter().filter(|r| r.getter) {
                if self.provider(decl, &requirement.name).is_some() {
                    continue;
                }
                let Some(index) = self.field_index(decl, &requirement.name) else {
                    continue;
                };
                let args: Vec<TypeId> = info
                    .params
                    .iter()
                    .map(|&p| self.sig.types.intern(TypeKind::Param(p)))
                    .collect();
                let receiver = self.sig.types.intern(TypeKind::Named(decl, args));
                let mut map = HashMap::new();
                map.insert(requirement.self_param, receiver);
                let wanted = self.sig.types.substitute(requirement.ty, &map);
                let wanted = match self.sig.types.kind(wanted) {
                    TypeKind::Function(f) => f.ret,
                    _ => continue,
                };
                let have = info.fields[index].ty;
                if self.sig.types.fits(have, wanted)
                    || self.sig.types.involves_error(have)
                    || self.sig.types.involves_error(wanted)
                {
                    continue;
                }
                let Some(at) = self
                    .members
                    .get(&decl)
                    .and_then(|m| m.fields.get(&requirement.name))
                    .cloned()
                else {
                    continue;
                };
                let parent = info
                    .ancestors
                    .iter()
                    .rev()
                    .map(|&a| self.sig.types.decl(a))
                    .find(|a| a.requirements.iter().any(|r| r.name == requirement.name))
                    .map_or_else(|| info.name.clone(), |a| a.name.clone());
                let (have, wanted) = (self.sig.types.display(have), self.sig.types.display(wanted));
                self.analysis
                    .diagnostics
                    .push(crate::check_errors::requirement_mismatch(
                        info.file,
                        at,
                        &requirement.name,
                        &parent,
                        &wanted,
                        &have,
                    ));
            }
        }
    }

    /// A getter's type read on a value of `base_ty`, the record's type
    /// arguments put in.
    pub(super) fn property_type_on(&mut self, def: DefId, base_ty: TypeId) -> TypeId {
        let ret = self.function_ret(def);
        let TypeKind::Named(decl, args) = self.sig.types.kind(base_ty).clone() else {
            return ret;
        };
        let bound: HashMap<_, _> = self
            .sig
            .types
            .decl(decl)
            .params
            .clone()
            .into_iter()
            .zip(args)
            .collect();
        self.sig.types.substitute(ret, &bound)
    }

    /// The record type a value of `ty` is, when it's exactly one.
    pub(super) fn named_decl(&self, ty: TypeId) -> Option<TypeDeclId> {
        match self.sig.types.kind(ty) {
            TypeKind::Named(decl, _) => Some(*decl),
            _ => None,
        }
    }

    /// Whether code in the current file is outside `decl`'s file.
    fn outside(&self, decl: TypeDeclId) -> bool {
        self.frames
            .last()
            .is_some_and(|f| f.file != self.sig.types.decl(decl).file)
    }

    /// Refuses reading a `private` member outside its type's file.
    pub(super) fn check_private_read(&mut self, name_node: &SyntaxNode, base_ty: TypeId) {
        let name = name_text(name_node);
        let Some(decl) = self.named_decl(base_ty) else {
            return;
        };
        if let Some((owner, Privacy::Private)) = self.privacy(decl, &name)
            && self.outside(owner)
        {
            let file = self.file();
            let type_name = self.sig.types.decl(owner).name.clone();
            self.analysis.diagnostics.push(private_member(
                file,
                name_range(name_node),
                &name,
                &type_name,
                false,
            ));
        }
    }

    /// Refuses setting a `private` or `private(set)` member outside its
    /// type's file.
    pub(super) fn check_private_write(&mut self, name_node: &SyntaxNode, base_ty: TypeId) -> bool {
        let name = name_text(name_node);
        let Some(decl) = self.named_decl(base_ty) else {
            return true;
        };
        if let Some((owner, _)) = self.privacy(decl, &name)
            && self.outside(owner)
        {
            let file = self.file();
            let type_name = self.sig.types.decl(owner).name.clone();
            self.analysis.diagnostics.push(private_member(
                file,
                name_range(name_node),
                &name,
                &type_name,
                true,
            ));
            return false;
        }
        true
    }

    /// The members of `decl` private to a file other than this one.
    pub(super) fn hidden_members(&self, decl: TypeDeclId) -> Vec<String> {
        self.sig
            .types
            .decl(decl)
            .fields
            .iter()
            .filter_map(|f| {
                self.privacy(decl, &f.name)
                    .map(|(owner, _)| (owner, f.name.clone()))
            })
            .filter(|(owner, _)| self.outside(*owner))
            .map(|(_, name)| name)
            .collect()
    }

    /// Refuses copying a private member out by a spread, `{ ...account }`,
    /// or a pattern that names it or takes the rest: each would read it
    /// unseen. For a pattern, only what it takes counts.
    pub(super) fn check_private_copy(
        &mut self,
        at: &SyntaxNode,
        ty: TypeId,
        pattern: Option<&SyntaxNode>,
    ) {
        let Some(decl) = self.named_decl(ty) else {
            return;
        };
        let hidden = self.hidden_members(decl);
        if hidden.is_empty() {
            return;
        }
        let taken = match pattern {
            None => hidden.first().cloned(),
            Some(pattern) => pattern
                .children()
                .filter(|c| c.kind() == RECORD_PAT_FIELD)
                .find_map(|field| {
                    if field.children().any(|c| c.kind() == REST_PAT) {
                        return hidden.first().cloned();
                    }
                    field
                        .children()
                        .find(|c| c.kind() == NAME_REF)
                        .map(|n| name_text(&n))
                        .filter(|n| hidden.contains(n))
                }),
        };
        let Some(member) = taken else {
            return;
        };
        let type_name = self.sig.types.decl(decl).name.clone();
        let file = self.file();
        self.analysis.diagnostics.push(
            Diagnostic::error(
                "E0225",
                format!("`{member}` is private to `{type_name}`'s file"),
            )
            .primary(span(file, trimmed_range(at)), format!("copies `{member}` out"))
            .note("`private` hides a member outside its type's file, so no code here can read it, not even to copy it.")
            .help("name the members you want instead, leaving out the private ones"),
        );
    }

    /// Refuses building a value of a type with private members outside
    /// its file: building one sets every member.
    pub(super) fn check_private_construction(&mut self, node: &SyntaxNode, decl: TypeDeclId) {
        let hidden = self.hidden_members(decl);
        if hidden.is_empty() {
            return;
        }
        let type_name = self.sig.types.decl(decl).name.clone();
        let builders: Vec<String> = self
            .analysis
            .defs
            .iter()
            .filter(|d| {
                d.exported
                    && d.file == self.sig.types.decl(decl).file
                    && matches!(&d.kind, DefKind::Associated { type_name: t } if *t == type_name)
            })
            .map(|d| {
                if d.name.contains('.') {
                    d.name.clone()
                } else {
                    format!("{type_name}.{}", d.name)
                }
            })
            .collect();
        let file = self.file();
        self.analysis.diagnostics.push(private_construction(
            file,
            trimmed_range(node),
            &type_name,
            &hidden,
            &builders,
        ));
    }

    /// Every stored field's setter, for the decoders: a decoded value is
    /// put in its field as a built one is.
    pub(super) fn fill_gates(&mut self) {
        let decls: Vec<TypeDeclId> = self.members.keys().copied().collect();
        let mut field_setters = Vec::new();
        for decl in self.sig.types.decls().map(|(id, _)| id).collect::<Vec<_>>() {
            let ancestors = &self.sig.types.decl(decl).ancestors;
            if !ancestors.iter().any(|a| decls.contains(a)) {
                continue;
            }
            for (index, field) in self.sig.types.decl(decl).fields.clone().iter().enumerate() {
                if let Some(def) = self.field_setter(decl, &field.name)
                    && let Some(&function) = self.functions.get(&def)
                {
                    field_setters.push((decl, index as u32, function));
                }
            }
        }
        field_setters.sort_by_key(|&(decl, index, _)| (decl.0, index));
        self.module.field_setters = field_setters;
    }

    /// The fields of a value being built, each through its setter.
    pub(super) fn through_field_setters(
        &mut self,
        tag: Option<TypeDeclId>,
        values: Vec<Expr>,
    ) -> Vec<Expr> {
        let Some(decl) = tag else {
            return values;
        };
        let fields = self.sig.types.decl(decl).fields.clone();
        values
            .into_iter()
            .zip(fields)
            .map(
                |(value, field)| match self.field_setter(decl, &field.name) {
                    Some(def) => self.through_field_setter(def, value, field.ty),
                    None => value,
                },
            )
            .collect()
    }

    /// A value put through a stored field's setter.
    pub(super) fn through_field_setter(&mut self, def: DefId, value: Expr, ty: TypeId) -> Expr {
        let Some(&callee) = self.functions.get(&def) else {
            return value;
        };
        let span = value.span;
        let value = self.as_wider(value, ty);
        Expr {
            kind: ExprKind::Call {
                callee,
                args: vec![value],
            },
            ty,
            span,
        }
    }

    /// A place a `mutable self` call or an element write changes in
    /// part: refused when it's a member with a setter, which wouldn't run.
    pub(super) fn whole_member(
        &mut self,
        base: &SyntaxNode,
        place: Option<(Place, TypeId)>,
    ) -> Option<(Place, TypeId)> {
        let place = place?;
        if self.placed_setter.take().is_some() {
            self.refuse_computed_part(base);
            return None;
        }
        if !self.refuse_partial_write(base) {
            return None;
        }
        Some(place)
    }

    /// E0227 for changing part of a computed member in place: its getter
    /// makes a new value each time, so only assigning it whole runs its
    /// setter.
    pub(super) fn refuse_computed_part(&mut self, base: &SyntaxNode) {
        let name = base
            .children()
            .filter(|c| c.kind() == NAME_REF)
            .last()
            .map(|n| name_text(&n))
            .unwrap_or_default();
        let whole = base.text().to_string().trim().to_string();
        let file = self.file();
        self.analysis
            .diagnostics
            .push(partial_write(file, trimmed_range(base), &name, &whole));
    }

    /// E0227 for a place that changes part of a field with a setter, or of a
    /// computed member, without assigning it whole: neither setter would
    /// run.
    pub(super) fn refuse_partial_write(&mut self, at: &SyntaxNode) -> bool {
        let Some((decl, name)) = self.placed.take() else {
            return true;
        };
        let has_setter = self.field_setter(decl, &name).is_some();
        if !has_setter {
            return true;
        }
        let file = self.file();
        let whole = at.text().to_string().trim().to_string();
        self.analysis
            .diagnostics
            .push(partial_write(file, trimmed_range(at), &name, &whole));
        false
    }

    /// The checks on a setter's function: its parameters are fixed by
    /// the member it's under, and the `self` of a getter's setter is `mutable`.
    pub(super) fn check_setter_lambda(
        &mut self,
        id: DefId,
        def: &crate::Def,
        setter: &SyntaxNode,
        lambda: &SyntaxNode,
    ) {
        let Some(signature) = self.sig.functions.get(&id).cloned() else {
            // Under no member: reported with the body.
            return;
        };
        let file = def.file;
        let name = def.name.clone();
        let type_name = setter
            .ancestors()
            .find(|a| a.kind() == TYPE_DECL)
            .and_then(|decl| decl.children().find(|c| c.kind() == NAME))
            .map(|name| name_text(&name))
            .unwrap_or_default();
        let params: Vec<SyntaxNode> = lambda
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .map(|list| list.children().filter(|c| c.kind() == PARAM).collect())
            .unwrap_or_default();
        let is_self = |param: &SyntaxNode| {
            param
                .children()
                .find(|c| c.kind() == IDENT_PAT)
                .and_then(|p| p.children().find(|c| c.kind() == NAME))
                .is_some_and(|n| name_text(&n) == "self")
        };
        let at = lambda
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .map_or_else(|| trimmed_range(lambda), |l| trimmed_range(&l));
        let shown = match self.sig.types.kind(signature.ty) {
            TypeKind::Function(f) => f.params.last().map(|p| self.sig.types.display(p.ty)),
            _ => None,
        }
        .unwrap_or_default();
        if !signature.mutable_self {
            // A stored field's setter: given the new value only.
            if params.len() != 1 || is_self(&params[0]) {
                self.analysis
                    .diagnostics
                    .push(field_setter_shape(file, at, &name, &shown));
            }
            return;
        }
        if params.len() != 2 || !is_self(&params[0]) {
            self.analysis
                .diagnostics
                .push(getter_setter_shape(file, at, &name, &type_name, &shown));
            return;
        }
        let first = &params[0];
        let annotation = first.children().find(|c| c.kind() == TYPE_ANNOTATION);
        let mutable = annotation
            .as_ref()
            .is_some_and(|a| a.children_with_tokens().any(|e| e.kind() == MUTABLE_KW));
        if mutable {
            return;
        }
        // Where the fix writes `mutable`: before the type written, or the
        // whole annotation after `self`.
        let edit = match annotation
            .as_ref()
            .and_then(|a| a.children().find(|c| c.kind().is_type()))
        {
            Some(ty) => Edit::insert(span(file, trimmed_range(&ty)), "mutable "),
            None => {
                let end = trimmed_range(first).end;
                Edit::insert(span(file, end..end), format!(": mutable {type_name}"))
            }
        };
        self.analysis.diagnostics.push(
            Diagnostic::error(
                "E0223",
                format!("the setter `{name}` changes the `{type_name}`, so its `self` has to be `mutable`"),
            )
            .primary(span(file, trimmed_range(first)), "write `self: mutable` here")
            .note("A function that changes the value it's called on says so with `mutable`, and so does a setter. So a reader sees which functions change a value.")
            .suggest(
                format!("write `self: mutable {type_name}`"),
                [edit],
                Applicability::Mechanical,
            ),
        );
    }
}

/// The whitespace before an entry on its line, for a fix that moves one.
fn indent_of(entry: &SyntaxNode) -> String {
    let mut indent = String::new();
    let mut token = entry.first_token().and_then(|t| t.prev_token());
    while let Some(t) = token {
        if t.kind() != WHITESPACE {
            break;
        }
        let text = t.text().to_string();
        indent = text.rsplit('\n').next().unwrap_or_default().to_string();
        if text.contains('\n') {
            break;
        }
        token = t.prev_token();
    }
    indent
}

/// The range to delete to take an entry out of a body: the entry, its
/// `,` and the line break after it.
fn removal(entry: &SyntaxNode) -> Range<usize> {
    let range = trimmed_range(entry);
    let start = {
        // Back to the start of the line, when only whitespace is before.
        let mut start = range.start;
        if let Some(t) = entry.first_token().and_then(|t| t.prev_token())
            && t.kind() == WHITESPACE
        {
            let text = t.text().to_string();
            if let Some(newline) = text.rfind('\n') {
                start = usize::from(t.text_range().start()) + newline + 1;
            }
        }
        start
    };
    let mut end = range.end;
    let mut token = entry.last_token().and_then(|t| t.next_token());
    while let Some(t) = token {
        match t.kind() {
            COMMA => end = t.text_range().end().into(),
            WHITESPACE => {
                let text = t.text().to_string();
                if let Some(newline) = text.find('\n') {
                    end = usize::from(t.text_range().start()) + newline + 1;
                    break;
                }
                end = t.text_range().end().into();
            }
            _ => break,
        }
        token = t.next_token();
    }
    start..end
}

fn orphan_setter(file: FileId, at: Range<usize>, name: &str, type_name: &str) -> Diagnostic {
    Diagnostic::error(
        "E0224",
        format!("`{type_name}` has no field or getter `{name}` for this setter to belong to"),
    )
    .primary(span(file, at), format!("a setter for `{name}`"))
    .note("A setter runs when a member is assigned, so it sits directly under that member: a stored field, or a getter.")
    .help(format!("declare the field just above it, such as `{name}: string,`, or remove the setter"))
}

fn setter_first(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0224", format!("the setter `{name}` comes before `{name}` itself"))
        .primary(span(file, at), "move this under `{name}`".replace("{name}", name))
        .note("A setter sits directly under its member, so a reader finds the member first, then its setter.")
        .help(format!("move the setter to just after `{name}`'s own entry"))
}

fn setter_on_requirement(
    file: FileId,
    at: Range<usize>,
    name: &str,
    member: Range<usize>,
) -> Diagnostic {
    Diagnostic::error(
        "E0224",
        format!("`{name}` is required of subtypes, so it can't have a setter here"),
    )
    .primary(span(file, at), "a setter")
    .secondary(span(file, member), "required here")
    .note("Requiring a setter is planned; for now each subtype gives its own getter or field, and its own setter.")
    .help("remove the setter, and give it in each subtype that implements the member")
}

fn second_setter(file: FileId, at: Range<usize>, name: &str, first: Range<usize>) -> Diagnostic {
    Diagnostic::error("E0224", format!("`{name}` has two setters"))
        .primary(span(file, at), "a second setter")
        .secondary(span(file, first), "the first")
        .note("One name is one member: a field or getter, and at most one setter under it.")
        .help("keep one setter, doing everything assigning it should do")
}

#[allow(clippy::too_many_arguments)]
fn setter_apart(
    file: FileId,
    at: Range<usize>,
    name: &str,
    member: Range<usize>,
    text: &str,
    indent: &str,
    after_member: Option<Range<usize>>,
    remove: Range<usize>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0224",
        format!("the setter `{name}` isn't directly under `{name}`"),
    )
    .primary(span(file, at), "this setter")
    .secondary(span(file, member), format!("`{name}` is declared here"))
    .note(
        "A setter sits directly under its member, so everything about the member is in one place.",
    );
    match after_member {
        Some(next) => diagnostic.suggest(
            format!("move it to just under `{name}`"),
            [
                Edit::insert(
                    span(file, next.start..next.start),
                    format!("{},\n{indent}", text.trim()),
                ),
                Edit::delete(span(file, remove)),
            ],
            Applicability::Mechanical,
        ),
        None => diagnostic.help(format!("move it to just under `{name}`")),
    }
}

fn field_setter_shape(file: FileId, at: Range<usize>, name: &str, ty: &str) -> Diagnostic {
    Diagnostic::error(
        "E0222",
        format!("`{name}` is stored, so its setter is given only the new `{ty}`"),
    )
    .primary(span(file, at), "these parameters")
    .note(format!("Every value put in `{name}` passes through its setter, and what the setter gives back is stored."))
    .help(format!("take the new value and give back the one to store: `setter {name} = ({name}) => {name}`"))
}

fn getter_setter_shape(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    ty: &str,
) -> Diagnostic {
    let _ = ty;
    Diagnostic::error(
        "E0222",
        format!("`{name}` isn't stored, so its setter is given the `{type_name}` to change and the new value"),
    )
    .primary(span(file, at), "these parameters")
    .note(format!("A setter under a getter runs when `{name}` is assigned: it changes the fields that `{name}` is computed from."))
    .help(format!("write `setter {name} = (self: mutable {type_name}, value) => {{ … }}`"))
}

fn private_member(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    write: bool,
) -> Diagnostic {
    let label = if write { "set here" } else { "read here" };
    let diagnostic = Diagnostic::error(
        "E0225",
        format!("`{name}` is private to `{type_name}`'s file"),
    )
    .primary(span(file, at), label)
    .note("`private` hides a member outside its type's file: only that file reads and sets it, so it decides what the member holds.");
    if write {
        diagnostic.help(format!("call a function from `{type_name}`'s file that changes it, or add one there taking `self: mutable {type_name}`"))
    } else {
        diagnostic.help(format!("use a getter or function from `{type_name}`'s file that gives what you need, or add one there under another name"))
    }
}

fn private_construction(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    hidden: &[String],
    builders: &[String],
) -> Diagnostic {
    let list = hidden
        .iter()
        .map(|h| format!("`{h}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let help = match builders.first() {
        Some(builder) => format!("build one with `{builder}(…)`"),
        None => format!(
            "export a function from `{type_name}`'s file that builds one, such as `export constant {type_name}.create = (…): {type_name} => {type_name}({{ … }});`"
        ),
    };
    Diagnostic::error(
        "E0226",
        format!("`{type_name}` has private members, so it's built only in its own file"),
    )
    .primary(
        span(file, at),
        format!(
            "{} `{type_name}` built here",
            crate::check_errors::article(type_name)
        ),
    )
    .note(format!(
        "Building a value sets every member, and {list} can only be set in `{type_name}`'s file."
    ))
    .help(help)
}

fn partial_write(file: FileId, at: Range<usize>, name: &str, whole: &str) -> Diagnostic {
    Diagnostic::error(
        "E0227",
        format!("`{name}` has a setter, so you can't change only a part of it"),
    )
    .primary(span(file, at), format!("changes part of `{name}`"))
    .note(format!("Every value put in `{name}` passes through its setter. Changing part of it in place would skip the setter."))
    .help(format!("copy `{whole}` into a `mutable` binding, change that, and assign it back to `{whole}`"))
}
