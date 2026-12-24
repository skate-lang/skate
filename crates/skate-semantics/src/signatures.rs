//! Turns type expressions into types: declared types (records and
//! aliases), and the signatures of top-level functions, which are fully
//! annotated. Bodies are checked later, against these.
//!
//! Names in type expressions were already resolved; this reads the
//! resolution map. A name that didn't resolve, or a construct a later
//! checker stage handles, becomes the error type, which fits everything
//! silently.

use std::collections::HashMap;
use std::ops::Range;

use skate_diagnostics::{Diagnostic, FileId};
use skate_syntax::SyntaxKind::*;
use skate_syntax::{Parse, SyntaxNode, trimmed_range};

use crate::collect::{name_range, name_text, span};
use crate::types::{
    AliasName, DefaultAt, Field, FloatKind, FnParam, FnType, IntKind, Lit, Requirement, TypeDecl,
    TypeDeclId, TypeId, TypeKind, TypeParamId, Types,
};
use crate::{Analysis, DefId, DefKind, Resolution};

/// What a declared type name stands for.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TypeEntry {
    /// A record type: nominal, with a runtime tag.
    Decl(TypeDeclId),
    /// `type A = B`: another name for a type.
    Alias(TypeId),
    /// `type Handler<$Context> = …`: an alias with type variables, in
    /// [`Signatures::generic_aliases`]. `Handler<UserContext>` is its
    /// body with the variables filled in.
    GenericAlias(usize),
}

/// An alias that takes type arguments.
#[derive(Debug, Clone)]
pub(crate) struct GenericAlias {
    pub params: Vec<TypeParamId>,
    pub body: TypeId,
}

/// Where an alias was written, and the type and name it stands for
/// there: what a message about that code shows the type as.
#[derive(Debug, Clone)]
pub struct AliasSite {
    pub file: FileId,
    pub at: usize,
    pub ty: TypeId,
    pub name: AliasName,
}

/// A function's type and the type variables it's generic over.
#[derive(Debug, Clone)]
pub(crate) struct Signature {
    pub vars: Vec<TypeParamId>,
    pub ty: TypeId,
    /// Declared `(self: mutable T, …)`: changes the value it's called on.
    pub mutable_self: bool,
    /// Type variables the body needs as *types* when it runs (`$Data`
    /// passed to `Json.decode($Data, …)`) without a `$Data: type`
    /// parameter: bound by an argument's type instead (`self:
    /// Box<$Data>`). Each is passed as a hidden type argument after the
    /// written ones, as a native's wire types are, so the function is
    /// compiled once per type it's given.
    pub hidden: Vec<TypeParamId>,
}

/// The type variables visible while a type expression is lowered,
/// declared by use: `$Item` in a signature.
#[derive(Debug, Default, Clone)]
pub(crate) struct TypeVars {
    pub names: HashMap<String, TypeParamId>,
    /// Whether a new `$Name` may be declared here (in a signature), or
    /// must already exist (in a body).
    pub open: bool,
    /// In a type declaration's body: the type, whose `<…>` list is where
    /// a variable is declared, for the error when one isn't.
    pub owner: Option<VarOwner>,
}

/// A type declaration that owns the variables in its `<…>` list.
#[derive(Debug, Clone)]
pub(crate) struct VarOwner {
    pub name: String,
    /// Where a declaration of the variable goes: just after the name
    /// (no list yet) or just before the list's `>`.
    pub insert_at: usize,
    pub has_list: bool,
}

/// Where a type declaration is: its file and the start of its name.
type DeclKey = (FileId, usize);

/// A field's default as the checker lowers it: the field it belongs to,
/// and the type the value must have.
#[derive(Debug, Clone)]
pub(crate) struct DefaultField {
    /// The record type's name, or `type` for one written without a name.
    pub owner: String,
    pub name: String,
    /// The field's type as declared, type variables and all.
    pub ty: TypeId,
    /// Where the field's type is written, for a mismatch to point at.
    pub annotation: std::ops::Range<usize>,
}

pub(crate) struct Signatures {
    pub types: Types,
    /// Declared types, by where their name is declared.
    pub entries: HashMap<DeclKey, TypeEntry>,
    /// Top-level functions' signatures.
    pub functions: HashMap<DefId, Signature>,
    /// The aliases with type variables, by [`TypeEntry::GenericAlias`].
    pub generic_aliases: Vec<GenericAlias>,
    /// Every use of an alias, in the order lowered.
    pub alias_sites: Vec<AliasSite>,
    /// Each field default lowered so far, by where it's written: what
    /// the checker needs to lower it to a function.
    pub field_defaults: HashMap<DefaultAt, DefaultField>,
    /// Type declarations by where their name is, for lowering on demand.
    decl_nodes: HashMap<DeclKey, SyntaxNode>,
    /// Declarations being lowered, to catch `type A = B; type B = A;`.
    in_progress: Vec<DeclKey>,
    /// Where each top-level definition's name is, to find its entry.
    def_keys: HashMap<DefId, DeclKey>,
    /// What `Self` stands for while a type's requirements are lowered.
    current_self: Option<TypeParamId>,
    /// The built-in `Error`, declared in the standard library.
    pub error_decl: Option<TypeDeclId>,
    /// `@skate.html`'s `Html`, which is `TypeKind::Html`.
    html_decl: Option<TypeDeclId>,
    /// `@skate.xml`'s `Xml`, which is `TypeKind::Xml`.
    xml_decl: Option<TypeDeclId>,
    /// `@skate.sql`'s `Sql`, which is `TypeKind::Sql`.
    sql_decl: Option<TypeDeclId>,
    /// `@skate.typing`'s `opaque`, by definition identity rather than by
    /// name, so renaming it on import keeps working and a program's own
    /// `opaque` can't impersonate it. Found in `collect`, which is where
    /// the program's files are known.
    opaque_def: Option<DefId>,
}

impl Signatures {
    /// The entry for the type declared with its name at `key`, lowering
    /// it the first time it's asked for.
    pub fn entry(&mut self, analysis: &mut Analysis, key: DeclKey) -> Option<TypeEntry> {
        if let Some(entry) = self.entries.get(&key) {
            return Some(*entry);
        }
        let node = self.decl_nodes.get(&key)?.clone();
        if self.in_progress.contains(&key) {
            let name = node
                .children()
                .find(|c| c.kind() == NAME)
                .map(|n| name_text(&n))
                .unwrap_or_default();
            analysis.diagnostics.push(
                Diagnostic::error("E0301", format!("the type `{name}` is defined in terms of itself"))
                    .primary(span(key.0, key.1..key.1 + name.len()), "refers back to itself")
                    .note("An alias is another name for a type, so following the names has to reach a real type. A record type may refer to itself, because its fields are values: `type Tree = { children: Tree[] };`.")
                    .help("give one of the types a record body, or point the alias at a type that doesn't lead back here"),
            );
            return Some(TypeEntry::Alias(self.types.error));
        }
        self.in_progress.push(key);
        let entry = self.lower_decl(analysis, key, &node, &TypeVars::default());
        self.in_progress.pop();
        self.entries.insert(key, entry);
        Some(entry)
    }

    /// Declares a local type (one inside a function body) so it can be
    /// lowered with the enclosing function's type variables.
    pub fn declare_local(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        node: &SyntaxNode,
        vars: &TypeVars,
    ) {
        let Some(name) = node.children().find(|c| c.kind() == NAME) else {
            return;
        };
        let key = (file, name_range(&name).start);
        if self.entries.contains_key(&key) {
            return;
        }
        self.decl_nodes.insert(key, node.clone());
        self.in_progress.push(key);
        let entry = self.lower_decl(analysis, key, node, vars);
        self.in_progress.pop();
        self.entries.insert(key, entry);
    }

    /// Whether a type declaration's body is `opaque(…)`: an applied
    /// type whose name is `@skate.typing`'s `opaque`, by definition
    /// identity rather than by spelling.
    fn is_opaque(&self, analysis: &Analysis, file: FileId, body: &SyntaxNode) -> bool {
        if body.kind() != APPLIED_TYPE {
            return false;
        }
        let Some(name) = body.children().find(|c| c.kind() == NAME_REF) else {
            return false;
        };
        matches!(
            analysis.resolution(file, name_range(&name).start),
            Some(Resolution::Def(def)) if Some(*def) == self.opaque_def
        )
    }

    /// The one type `opaque(…)` is applied to. `opaque` takes exactly
    /// one: none hides nothing, and several would be a type with no way
    /// to say which part is which.
    fn opaque_representation(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        body: &SyntaxNode,
        vars: &mut TypeVars,
    ) -> TypeId {
        let args: Vec<SyntaxNode> = body
            .children()
            .find(|c| c.kind() == TYPE_ARG_LIST)
            .map(|list| list.children().filter(|c| c.kind().is_type()).collect())
            .unwrap_or_default();
        match args.as_slice() {
            [one] => self.lower(analysis, file, one, vars),
            _ => {
                analysis.diagnostics.push(crate::check_errors::opaque_arity(
                    file,
                    trimmed_range(body),
                    args.len(),
                ));
                self.types.error
            }
        }
    }

    fn lower_decl(
        &mut self,
        analysis: &mut Analysis,
        key: DeclKey,
        node: &SyntaxNode,
        outer: &TypeVars,
    ) -> TypeEntry {
        let file = key.0;
        let name = node
            .children()
            .find(|c| c.kind() == NAME)
            .map(|n| name_text(&n))
            .unwrap_or_default();
        let mut vars = TypeVars {
            names: outer.names.clone(),
            open: true,
            owner: None,
        };
        let mut params = Vec::new();
        let generic_list = node.children().find(|c| c.kind() == GENERIC_PARAM_LIST);
        // Each variable's default, lowered once the variables exist.
        let mut default_nodes: Vec<Option<SyntaxNode>> = Vec::new();
        if let Some(list) = &generic_list {
            for param in list.children().filter(|c| c.kind() == GENERIC_PARAM) {
                let Some(token) = param
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| t.kind() == TYPE_VAR)
                else {
                    continue;
                };
                let text = crate::collect::sigil_name(token.text());
                let id = self.types.add_param(&text);
                self.types.set_param_owner(id, &name);
                vars.names.insert(text, id);
                params.push(id);
                default_nodes.push(param.children().find(|c| c.kind().is_type()));
            }
        }
        // The body uses only the variables the list declares (and an
        // enclosing function's, for a local type): the list says what
        // `Box<integer>` means, so a variable the body would add has no
        // position in it.
        vars.open = false;
        vars.owner = Some(VarOwner {
            name: name.clone(),
            insert_at: match &generic_list {
                Some(list) => usize::from(list.text_range().end()) - 1,
                None => node
                    .children()
                    .find(|c| c.kind() == NAME)
                    .map_or(key.1 + name.len(), |n| usize::from(n.text_range().end())),
            },
            has_list: generic_list.is_some(),
        });
        let mut body = node.children().filter(|c| c.kind().is_type()).last();
        // `type A = ({ … });`: parentheses only group, so the body is
        // written bare, the one way to declare a type of its own. Taken
        // as written, they would make it an alias of a record with no
        // name instead.
        if let Some(written) = body.clone().filter(|b| b.kind() == PAREN_TYPE) {
            let mut inner = written.clone();
            while inner.kind() == PAREN_TYPE
                && let Some(next) = inner.children().find(|c| c.kind().is_type())
            {
                inner = next;
            }
            if inner.kind() == RECORD_TYPE
                || inner.text() == "native"
                || self.is_opaque(analysis, file, &inner)
            {
                analysis
                    .diagnostics
                    .push(crate::check_errors::parenthesised_body(
                        file, &name, &written, &inner,
                    ));
                body = Some(inner);
            }
        }
        let is_record = body.as_ref().is_some_and(|b| b.kind() == RECORD_TYPE);
        // `= native` (resolution allows the name only in std files).
        let native = body.as_ref().is_some_and(|b| b.text() == "native");
        // `= opaque(B)`: a type of its own that hides `B`, so it is
        // declared rather than aliased -- an alias would *be* `B`, which
        // is the whole thing opacity rules out.
        let opaque = body
            .as_ref()
            .is_some_and(|b| self.is_opaque(analysis, file, b));
        if !is_record && !native && !opaque {
            // An alias's arguments are all written where it's used.
            if let Some(default) = default_nodes.iter().flatten().next() {
                analysis.diagnostics.push(
                    Diagnostic::error("E0353", format!("`{name}` is an alias, so its type variables can't have defaults"))
                        .primary(span(file, trimmed_range(default)), "a default")
                        .note("A default stands in for a type argument left out where the type is named. An alias is written with all of its arguments, so there's nothing for a default to stand in for.")
                        .help("remove the default, and write the argument where the alias is used"),
                );
            }
            let ty = match &body {
                Some(body) => self.lower(analysis, file, body, &mut vars),
                None => self.types.error,
            };
            if params.is_empty() {
                self.types.name_alias(ty, &name);
                return TypeEntry::Alias(ty);
            }
            // `Handler<$A>` and `Handler<$B>` would be the same type if
            // the body didn't say where `$Context` goes.
            let used = self.types.params_in(ty);
            if !self.types.involves_error(ty)
                && let Some(list) = &generic_list
            {
                for (param, node) in params
                    .iter()
                    .zip(list.children().filter(|c| c.kind() == GENERIC_PARAM))
                {
                    if !used.contains(param) {
                        let shown = self.types.intern(TypeKind::Param(*param));
                        let var = self.types.display(shown);
                        analysis
                            .diagnostics
                            .push(crate::check_errors::unused_alias_variable(
                                file, list, &node, &name, &var,
                            ));
                    }
                }
            }
            self.generic_aliases.push(GenericAlias { params, body: ty });
            return TypeEntry::GenericAlias(self.generic_aliases.len() - 1);
        }
        // A record type: declare it before its fields so it can refer to
        // itself.
        let id = self.types.add_decl(TypeDecl {
            name: name.clone(),
            file,
            name_range: key.1..key.1 + name.len(),
            params: params.clone(),
            parents: Vec::new(),
            fields: Vec::new(),
            ancestors: Vec::new(),
            local: node.parent().is_some_and(|p| p.kind() != SOURCE_FILE),
            requirements: Vec::new(),
            hooks: Vec::new(),
            native,
            // Filled in below, once the declaration exists: the
            // representation is lowered in the type's own scope.
            opaque: None,
            unknown_parent: false,
            defaults: Vec::new(),
        });
        self.types.decl_mut(id).ancestors.push(id);
        self.entries.insert(key, TypeEntry::Decl(id));
        let defaults = self.lower_defaults(analysis, file, &name, &default_nodes, &mut vars);
        self.types.decl_mut(id).defaults = defaults;
        if opaque {
            let body = body.expect("an opaque type has a body");
            let representation = self.opaque_representation(analysis, file, &body, &mut vars);
            self.types.decl_mut(id).opaque = Some(representation);
            // `extends` would give the type a parent that can't see what
            // it holds, and a subtype that can't be built. Refused for
            // now rather than read and quietly dropped.
            if let Some(clause) = node.children().find(|c| c.kind() == EXTENDS_CLAUSE) {
                analysis.diagnostics.push(crate::check_errors::unsupported(
                    file,
                    trimmed_range(&clause),
                    "`extends` on an opaque type",
                    "an opaque type can't be given parents",
                    Some(format!(
                        "declare `{name}` without `extends`; a record type holding one can have parents"
                    )),
                ));
            }
            return TypeEntry::Decl(id);
        }
        if native {
            // A native type has no fields, and for now no parents: the
            // runtime's handles carry no type tag, so a requirement this
            // type promised to provide couldn't be dispatched. Reading
            // the clause and quietly dropping it is the one outcome not
            // allowed, so it's refused instead.
            if let Some(clause) = node.children().find(|c| c.kind() == EXTENDS_CLAUSE) {
                analysis.diagnostics.push(crate::check_errors::unsupported(
                    file,
                    trimmed_range(&clause),
                    "`extends` on a native type",
                    "a native type can't be given parents",
                    Some(format!(
                        "declare `{name}` without `extends` for now; a record type whose members are `native` can have parents"
                    )),
                ));
            }
            return TypeEntry::Decl(id);
        }
        let mut parents = Vec::new();
        let mut inherited: Vec<Field> = Vec::new();
        let mut requirements: Vec<Requirement> = Vec::new();
        let mut hooks: Vec<String> = Vec::new();
        let mut ancestors = vec![id];
        let mut unknown_parent = false;
        // Fields two parents give different defaults, which this type
        // must settle by declaring the field itself.
        let mut two_defaults: Vec<(String, std::ops::Range<usize>)> = Vec::new();
        if let Some(clause) = node.children().find(|c| c.kind() == EXTENDS_CLAUSE) {
            for parent in clause.children().filter(|c| c.kind().is_type()) {
                let ty = self.lower(analysis, file, &parent, &mut vars);
                parents.push(ty);
                match self.types.kind(ty).clone() {
                    TypeKind::Error => unknown_parent = true,
                    TypeKind::Named(parent_decl, _) => {
                        unknown_parent |= self.types.decl(parent_decl).unknown_parent;
                        for &ancestor in &self.types.decl(parent_decl).ancestors.clone() {
                            if !ancestors.contains(&ancestor) {
                                ancestors.push(ancestor);
                            }
                        }
                        for field in self.types.fields(ty).unwrap_or_default() {
                            match inherited.iter().find(|f| f.name == field.name) {
                                None => inherited.push(field),
                                Some(earlier) if earlier.ty != field.ty => {
                                    let (a, b) = (
                                        self.types.display(earlier.ty),
                                        self.types.display(field.ty),
                                    );
                                    analysis.diagnostics.push(
                                        Diagnostic::error(
                                            "E0321",
                                            format!("`{name}` inherits two different `{}` fields", field.name),
                                        )
                                        .primary(
                                            span(file, trimmed_range(&clause)),
                                            format!("`{}` is `{a}` in one parent and `{b}` in another", field.name),
                                        )
                                        .note("A type with several parents has all their fields, so a field both parents have must have one type.")
                                        .help("give the field the same type in both parents, or rename it in one"),
                                    );
                                }
                                Some(earlier) if earlier.default != field.default => {
                                    two_defaults.push((field.name.clone(), trimmed_range(&clause)));
                                }
                                Some(_) => {}
                            }
                        }
                        for hook in self.types.decl(parent_decl).hooks.clone() {
                            if !hooks.contains(&hook) {
                                hooks.push(hook);
                            }
                        }
                        for requirement in self.types.decl(parent_decl).requirements.clone() {
                            if !requirements.iter().any(|r: &Requirement| r.name == requirement.name) {
                                requirements.push(requirement);
                            }
                        }
                    }
                    _ => analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0302",
                            format!("`{name}` can only extend record types"),
                        )
                        .primary(
                            span(file, trimmed_range(&parent)),
                            format!("`{}` isn't a record type", self.types.display(ty)),
                        )
                        .note("`extends` adds the fields of a declared record type, and makes the new type usable wherever the parent is expected.")
                        .help("extend a type declared with a record body, such as `type Person = { name: string };`"),
                    ),
                }
            }
        }
        let mut fields = Vec::new();
        let self_param = self.types.add_param("Self");
        if let Some(body) = &body {
            for field in body.children().filter(|c| c.kind() == RECORD_TYPE_FIELD) {
                if let Some(lowered) =
                    self.lower_field(analysis, file, &field, &mut vars, Some(&name))
                {
                    if lowered.is_hook() {
                        if !hooks.contains(&lowered.name) {
                            hooks.push(lowered.name);
                        }
                    } else {
                        fields.push(lowered);
                    }
                } else if let Some((req_name, ty_node)) = requirement_parts(&field) {
                    let saved = self.current_self.replace(self_param);
                    let ty = self.lower(analysis, file, &ty_node, &mut vars);
                    self.current_self = saved;
                    requirements.retain(|r| r.name != req_name);
                    requirements.push(Requirement {
                        name: req_name,
                        ty,
                        self_param,
                        mutable_self: changes_self(&ty_node),
                        getter: false,
                    });
                }
            }
            // `getter message: string` with no function: subtypes provide
            // it with a getter of their own. With a function, the getter is
            // this type's, a property declared in `collect`.
            for getter in body.children().filter(|c| c.kind() == RECORD_TYPE_GETTER) {
                if getter.children().any(|c| c.kind() == LAMBDA_EXPR) {
                    continue;
                }
                let (Some(name), Some(ty_node)) = (
                    getter
                        .children()
                        .find(|c| c.kind() == NAME)
                        .map(|n| name_text(&n)),
                    getter
                        .children()
                        .find(|c| c.kind() == TYPE_ANNOTATION)
                        .and_then(|a| a.children().find(|c| c.kind().is_type())),
                ) else {
                    continue;
                };
                let saved = self.current_self.replace(self_param);
                let ret = self.lower(analysis, file, &ty_node, &mut vars);
                self.current_self = saved;
                let receiver = self.types.intern(TypeKind::Param(self_param));
                let ty = self.types.intern(TypeKind::Function(FnType {
                    params: vec![FnParam {
                        name: "self".to_string(),
                        ty: receiver,
                        has_default: false,
                    }],
                    ret,
                }));
                requirements.retain(|r| r.name != name);
                requirements.push(Requirement {
                    name,
                    ty,
                    self_param,
                    mutable_self: false,
                    getter: true,
                });
            }
        }
        // Inherited fields first, so a subtype's layout starts with its
        // parent's.
        let own = std::mem::take(&mut fields);
        let own_at = |field: &str| {
            body.as_ref().and_then(|body| {
                body.children()
                    .filter(|c| c.kind() == RECORD_TYPE_FIELD)
                    .filter_map(|c| c.children().find(|n| n.kind() == NAME))
                    .find(|n| name_text(n) == field)
                    .map(|n| name_range(&n))
            })
        };
        for field in inherited {
            match own.iter().find(|f| f.name == field.name) {
                // The same field with a new default: what a subtype may
                // change about a field it inherits. Anything else would
                // make a value of this type a different one where it's
                // used as its parent.
                Some(redeclared) if redeclared.ty == field.ty && redeclared.default.is_some() => {
                    fields.push(redeclared.clone());
                }
                Some(redeclared) => {
                    if let Some(at) = own_at(&field.name) {
                        let from = self.declaring(&ancestors[1..], &field.name);
                        let diagnostic = crate::check::defaults::redeclared_field(
                            file,
                            at,
                            &name,
                            &field.name,
                            &self.types.display(field.ty),
                            &self.types.display(redeclared.ty),
                            redeclared.ty == field.ty,
                            from,
                        );
                        analysis.diagnostics.push(diagnostic);
                    }
                    // Reported: uses of the field say nothing more.
                    fields.push(Field::new(field.name, self.types.error));
                }
                None => {
                    if let Some((_, clause)) = two_defaults.iter().find(|(n, _)| *n == field.name) {
                        analysis
                            .diagnostics
                            .push(crate::check::defaults::two_defaults(
                                file,
                                clause.clone(),
                                &name,
                                &field.name,
                                &self.types.display(field.ty),
                            ));
                    }
                    fields.push(field);
                }
            }
        }
        for field in own {
            if !fields.iter().any(|f: &Field| f.name == field.name) {
                fields.push(field);
            }
        }
        let decl = self.types.decl_mut(id);
        decl.parents = parents;
        decl.fields = fields;
        decl.ancestors = ancestors;
        decl.unknown_parent = unknown_parent;
        decl.requirements = requirements;
        decl.hooks = hooks;
        TypeEntry::Decl(id)
    }

    /// The type among `ancestors` that declares the field `name` in its
    /// own body, nearest first: its name, and where the field is.
    fn declaring(
        &self,
        ancestors: &[TypeDeclId],
        name: &str,
    ) -> Option<(String, FileId, std::ops::Range<usize>)> {
        ancestors.iter().find_map(|&ancestor| {
            let decl = self.types.decl(ancestor);
            let node = self.decl_nodes.get(&(decl.file, decl.name_range.start))?;
            let field = node
                .children()
                .find(|c| c.kind() == RECORD_TYPE)?
                .children()
                .filter(|c| c.kind() == RECORD_TYPE_FIELD)
                .filter_map(|c| c.children().find(|n| n.kind() == NAME))
                .find(|n| name_text(n) == name)?;
            Some((decl.name.clone(), decl.file, name_range(&field)))
        })
    }

    /// A data field of a record type; requirements (members whose type
    /// takes `self`) and hooks are a later stage's. `owner` is the
    /// record type's name, when it has one.
    fn lower_field(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        field: &SyntaxNode,
        vars: &mut TypeVars,
        owner: Option<&str>,
    ) -> Option<Field> {
        let name = field.children().find(|c| c.kind() == NAME)?;
        let name = name_text(&name);
        let default = field.children().find(|c| c.kind() == DEFAULT);
        if name.starts_with('@') {
            if let Some(default) = &default {
                analysis
                    .diagnostics
                    .push(crate::check::defaults::default_on_requirement(
                        file, field, default, &name, owner,
                    ));
            }
            // A hook requirement: a marker the constraint checks look for.
            return Some(Field::new(name, self.types.void));
        }
        let annotation = field.children().find(|c| c.kind() == TYPE_ANNOTATION)?;
        let ty_node = annotation.children().find(|c| c.kind().is_type())?;
        if is_requirement(&ty_node) {
            if let Some(default) = &default {
                analysis
                    .diagnostics
                    .push(crate::check::defaults::default_on_requirement(
                        file, field, default, &name, owner,
                    ));
            }
            return None;
        }
        let ty = self.lower(analysis, file, &ty_node, vars);
        let mut lowered = Field::new(name, ty);
        let Some(default) = default else {
            return Some(lowered);
        };
        // `label: string = (self) => …` is a getter without its keyword.
        if let Some(owner) = owner
            && ty_node.kind() != FUNCTION_TYPE
            && let Some(diagnostic) =
                crate::check::defaults::getter_without_keyword(file, field, &default, owner)
        {
            analysis.diagnostics.push(diagnostic);
            // Still defaulted, so the field isn't also reported missing;
            // with nothing to lower, a construction relying on it is an
            // error, as the program already has one.
            lowered.default = Some(DefaultAt {
                file,
                offset: trimmed_range(&default).start as u32,
            });
            return Some(lowered);
        }
        let at = DefaultAt {
            file,
            offset: trimmed_range(&default).start as u32,
        };
        self.field_defaults.insert(
            at,
            DefaultField {
                owner: owner.unwrap_or("type").to_string(),
                name: lowered.name.clone(),
                ty,
                annotation: trimmed_range(&ty_node),
            },
        );
        lowered.default = Some(at);
        Some(lowered)
    }

    /// Lowers a type expression.
    pub fn lower(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        node: &SyntaxNode,
        vars: &mut TypeVars,
    ) -> TypeId {
        match node.kind() {
            PATH_TYPE | NAME_REF => self.path_type(analysis, file, node, vars),
            // `opaque(B)` reaching here is `opaque(B)` somewhere other
            // than the whole right-hand side of a `type` declaration:
            // the grammar takes "a name applied to types" anywhere a
            // type goes, and only a declaration can give the result a
            // name to be known by. Accepting it silently would leave a
            // type that checks and means nothing.
            APPLIED_TYPE => {
                let opaque = self.is_opaque(analysis, file, node);
                let name = node.children().find(|c| c.kind() == NAME_REF);
                // An unknown name has already been reported, with an
                // import to add if that's what is missing.
                if name
                    .as_ref()
                    .is_some_and(|n| analysis.resolution(file, name_range(n).start).is_none())
                {
                    return self.types.error;
                }
                let shown = name.map(|n| name_text(&n)).unwrap_or_default();
                analysis.diagnostics.push(crate::check_errors::applied_type(
                    file,
                    trimmed_range(node),
                    &shown,
                    opaque,
                ));
                self.types.error
            }
            TYPE_ARG_EXPR => match node.children().find(|c| c.kind().is_type()) {
                Some(inner) => self.lower(analysis, file, &inner, vars),
                None => self.types.error,
            },
            PAREN_TYPE => match node.children().find(|c| c.kind().is_type()) {
                Some(inner) => self.lower(analysis, file, &inner, vars),
                None => self.types.error,
            },
            ARRAY_TYPE => match node.children().find(|c| c.kind().is_type()) {
                Some(inner) => {
                    let item = self.lower(analysis, file, &inner, vars);
                    self.types.array(item)
                }
                None => self.types.error,
            },
            UNION_TYPE => {
                let parts: Vec<(SyntaxNode, TypeId)> = node
                    .children()
                    .filter(|c| c.kind().is_type())
                    .map(|member| {
                        let ty = self.lower(analysis, file, &member, vars);
                        (member, ty)
                    })
                    .collect();
                let ty = self.types.union(parts.iter().map(|(_, t)| *t));
                self.types
                    .record_written_order(ty, parts.iter().map(|(_, t)| *t));
                if let Some(problem) = union_problem(&self.types, ty) {
                    analysis.diagnostics.push(invalid_union(
                        &mut self.types,
                        file,
                        node,
                        ty,
                        problem,
                    ));
                    return self.types.error;
                }
                ty
            }
            LITERAL_TYPE => literal_type(&mut self.types, node),
            RECORD_TYPE => {
                if let Some(getter) = node.children().find(|c| c.kind() == RECORD_TYPE_GETTER) {
                    analysis.diagnostics.push(
                        Diagnostic::error("E0219", "a getter belongs to a named record type")
                            .primary(span(file, trimmed_range(&getter)), "in a record type with no name")
                            .note("A getter is a member of the type it's declared in, so the type needs a name for its values to have it.")
                            .help("declare the record as a type of its own, `type Product = { … };`, and use its name here"),
                    );
                    return self.types.error;
                }
                let mut fields = Vec::new();
                for field in node.children().filter(|c| c.kind() == RECORD_TYPE_FIELD) {
                    // A shape with hooks (`{ @add }`) is a generic
                    // constraint; a requirement is a later stage's.
                    match self.lower_field(analysis, file, &field, vars, None) {
                        Some(lowered) => fields.push(lowered),
                        None => return self.types.error,
                    }
                }
                self.types.intern(TypeKind::Record(fields))
            }
            FUNCTION_TYPE => {
                let params = node
                    .children()
                    .find(|c| c.kind() == PARAM_LIST)
                    .map(|list| self.params(analysis, file, &list, vars))
                    .unwrap_or_default();
                let ret = node
                    .children()
                    .filter(|c| c.kind().is_type())
                    .last()
                    .map(|ret| self.lower(analysis, file, &ret, vars))
                    .unwrap_or(self.types.error);
                self.types
                    .intern(TypeKind::Function(FnType { params, ret }))
            }
            TYPE_VAR_TYPE => {
                let text = node
                    .children_with_tokens()
                    .find(|e| e.kind() == TYPE_VAR)
                    .and_then(|e| e.as_token().map(|t| crate::collect::sigil_name(t.text())))
                    .unwrap_or_default();
                if let Some(&id) = vars.names.get(&text) {
                    return self.types.intern(TypeKind::Param(id));
                }
                if !vars.open {
                    // In a type's body: its list is where it's declared.
                    if let Some(owner) = vars.owner.clone() {
                        let in_requirement = in_requirement_member(node);
                        analysis
                            .diagnostics
                            .push(crate::check_errors::undeclared_type_variable(
                                file,
                                trimmed_range(node),
                                &text,
                                &owner,
                                in_requirement,
                            ));
                    }
                    // Elsewhere the resolver reports type variables used
                    // where none is declared.
                    return self.types.error;
                }
                let id = self.types.add_param(&text);
                vars.names.insert(text.clone(), id);
                // `$Number extends { @add }` on first use.
                if let Some(written) = node.children().find(|c| c.kind().is_type()) {
                    let bound = self.lower(analysis, file, &written, vars);
                    let bound = self.usable_bound(analysis, file, &written, &text, bound);
                    self.types.bounds.insert(id, bound);
                }
                self.types.intern(TypeKind::Param(id))
            }
            // `$Row: type` parameters are a later stage's.
            _ => self.types.error,
        }
    }

    /// A constraint, refused (E0425) when it mentions a type variable.
    ///
    /// A constraint is checked as written and never substituted, so a
    /// variable inside one is never worked out: `$T extends Pair<$Item>`
    /// accepts nothing, because every argument is compared against
    /// `Pair<$Item>` with `$Item` still a variable. The bound becomes an
    /// error type so one diagnostic stands in for the cascade.
    fn usable_bound(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        written: &SyntaxNode,
        var: &str,
        bound: TypeId,
    ) -> TypeId {
        let Some(inner) = self.types.param_inside(bound) else {
            return bound;
        };
        let (constraint, inner) = (self.types.display(bound), self.types.display(inner));
        analysis
            .diagnostics
            .push(crate::check_errors::constraint_mentions_variable(
                file,
                trimmed_range(written),
                var,
                &constraint,
                &inner,
            ));
        self.types.error
    }

    /// The parameters of a function type or lambda, as written.
    pub fn params(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        list: &SyntaxNode,
        vars: &mut TypeVars,
    ) -> Vec<FnParam> {
        list.children()
            .filter(|c| c.kind() == PARAM)
            .map(|param| {
                let name = param
                    .children()
                    .find(|c| c.kind().is_declaration_pattern())
                    .map(|p| crate::collect::spelled(&p))
                    .unwrap_or_default();
                let annotation = param
                    .children()
                    .find(|c| c.kind() == TYPE_ANNOTATION)
                    .and_then(|a| a.children().find(|c| c.kind().is_type()));
                let ty = match annotation {
                    // `$Row: type extends Data`: a type passed as an
                    // argument, which the variable stands for.
                    Some(meta) if meta.kind() == META_TYPE && name.starts_with('$') => {
                        let id = match vars.names.get(&name) {
                            Some(&id) => id,
                            None => {
                                let id = self.types.add_param(&name);
                                vars.names.insert(name.clone(), id);
                                id
                            }
                        };
                        if let Some(written) = meta.children().find(|c| c.kind().is_type()) {
                            let bound = self.lower(analysis, file, &written, vars);
                            let bound = self.usable_bound(analysis, file, &written, &name, bound);
                            self.types.bounds.insert(id, bound);
                        }
                        self.types.type_args.insert(id);
                        self.types.intern(TypeKind::TypeArg(id))
                    }
                    Some(t) => self.lower(analysis, file, &t, vars),
                    None => self.types.error,
                };
                FnParam {
                    name,
                    ty,
                    has_default: param.children().any(|c| c.kind() == DEFAULT),
                }
            })
            .collect()
    }

    fn path_type(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        node: &SyntaxNode,
        vars: &mut TypeVars,
    ) -> TypeId {
        // A bare name is a type where a type argument is passed:
        // `db.fetchOne(User, query)`.
        let name_ref = if node.kind() == NAME_REF {
            node.clone()
        } else {
            match node.children().find(|c| c.kind() == NAME_REF) {
                Some(name_ref) => name_ref,
                None => return self.types.error,
            }
        };
        let name = name_text(&name_ref);
        let args: Vec<TypeId> = node
            .children()
            .find(|c| c.kind() == GENERIC_ARG_LIST)
            .map(|list| {
                list.children()
                    .filter(|c| c.kind().is_type())
                    .map(|arg| self.lower(analysis, file, &arg, vars))
                    .collect()
            })
            .unwrap_or_default();
        let at = name_range(&name_ref);
        match analysis.resolution(file, at.start).cloned() {
            Some(Resolution::Builtin) => self.builtin(analysis, file, node, &name, args),
            Some(Resolution::Def(def)) => {
                let Some(key) = self.def_keys.get(&def).copied() else {
                    return self.types.error;
                };
                self.named(analysis, file, node, key, &name, args)
            }
            Some(Resolution::Local {
                file: decl_file,
                range,
            }) => self.named(analysis, file, node, (decl_file, range.start), &name, args),
            None => self.types.error,
        }
    }

    /// Each type variable's default (`$Params = {}`), lowered with the
    /// declaration's variables in scope. A variable without one can't
    /// follow one with one: arguments are given by position, so a
    /// default is only ever for the ones left off the end.
    fn lower_defaults(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        name: &str,
        nodes: &[Option<SyntaxNode>],
        vars: &mut TypeVars,
    ) -> Vec<Option<TypeId>> {
        let mut defaults = Vec::new();
        let mut first_default: Option<Range<usize>> = None;
        for node in nodes {
            match node {
                Some(node) => {
                    first_default.get_or_insert_with(|| trimmed_range(node));
                    defaults.push(Some(self.lower(analysis, file, node, vars)));
                }
                None => {
                    if let Some(at) = &first_default {
                        analysis.diagnostics.push(
                            Diagnostic::error(
                                "E0353",
                                format!("in `{name}`, a type variable without a default follows one with a default"),
                            )
                            .primary(span(file, at.clone()), "a default before a variable without one")
                            .note("Type arguments are given by position, so a default can only stand in for arguments left off the end.")
                            .help("move the variables with defaults to the end, or give the later ones defaults too"),
                        );
                        first_default = None;
                    }
                    defaults.push(None);
                }
            }
        }
        if defaults.iter().all(Option::is_none) {
            return Vec::new();
        }
        defaults
    }

    /// `args` with the declaration's defaults put in for the arguments
    /// left off the end, each default seeing the arguments before it
    /// (`<$Key, $Value = $Key>`). Unchanged when a missing one has none.
    pub(crate) fn with_defaults(&mut self, decl: TypeDeclId, args: Vec<TypeId>) -> Vec<TypeId> {
        let declared = self.types.decl(decl);
        let (params, defaults) = (declared.params.clone(), declared.defaults.clone());
        if args.len() >= params.len() || defaults.is_empty() {
            return args;
        }
        let mut filled = args.clone();
        for i in args.len()..params.len() {
            let Some(Some(default)) = defaults.get(i).copied() else {
                return args;
            };
            let map: HashMap<TypeParamId, TypeId> =
                params.iter().copied().zip(filled.iter().copied()).collect();
            filled.push(self.types.substitute(default, &map));
        }
        filled
    }

    fn named(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        node: &SyntaxNode,
        key: DeclKey,
        name: &str,
        args: Vec<TypeId>,
    ) -> TypeId {
        match self.entry(analysis, key) {
            // `Html` alone has no open placeholders.
            Some(TypeEntry::Decl(decl)) if Some(decl) == self.html_decl && args.len() <= 1 => {
                let params = args.first().copied().unwrap_or(self.types.empty_record);
                self.types.intern(TypeKind::Html(params))
            }
            Some(TypeEntry::Decl(decl)) if Some(decl) == self.xml_decl && args.len() <= 1 => {
                let params = args.first().copied().unwrap_or(self.types.empty_record);
                self.types.intern(TypeKind::Xml(params))
            }
            Some(TypeEntry::Decl(decl)) if Some(decl) == self.sql_decl && args.len() <= 1 => {
                let params = args.first().copied().unwrap_or(self.types.empty_record);
                self.types.intern(TypeKind::Sql(params))
            }
            Some(TypeEntry::Decl(decl)) => {
                let params = self.types.decl(decl).params.clone();
                let args = self.with_defaults(decl, args);
                if args.len() != params.len() {
                    let params: Vec<String> = params
                        .into_iter()
                        .map(|p| {
                            let ty = self.types.intern(TypeKind::Param(p));
                            self.types.display(ty)
                        })
                        .collect();
                    let given: Vec<String> = args.iter().map(|&a| self.types.display(a)).collect();
                    type_argument_count(analysis, file, node, name, &params, &given);
                    return self.types.error;
                }
                self.types.intern(TypeKind::Named(decl, args))
            }
            // An alias that leads back to itself, already reported.
            Some(TypeEntry::Alias(ty)) if self.types.is_error(ty) => ty,
            Some(TypeEntry::Alias(ty)) => {
                if !args.is_empty() {
                    let given: Vec<String> = args.iter().map(|&a| self.types.display(a)).collect();
                    type_argument_count(analysis, file, node, name, &[], &given);
                    return self.types.error;
                }
                self.alias_used(file, node, ty, name, args);
                ty
            }
            Some(TypeEntry::GenericAlias(alias)) => {
                let GenericAlias { params, body } = self.generic_aliases[alias].clone();
                if args.len() != params.len() {
                    let params: Vec<String> = params
                        .into_iter()
                        .map(|p| {
                            let ty = self.types.intern(TypeKind::Param(p));
                            self.types.display(ty)
                        })
                        .collect();
                    let given: Vec<String> = args.iter().map(|&a| self.types.display(a)).collect();
                    type_argument_count(analysis, file, node, name, &params, &given);
                    return self.types.error;
                }
                let map: HashMap<TypeParamId, TypeId> =
                    params.into_iter().zip(args.iter().copied()).collect();
                let ty = self.types.substitute(body, &map);
                self.alias_used(file, node, ty, name, args);
                ty
            }
            // A value where a type is expected: the resolver's or a later
            // stage's to report.
            None => self.types.error,
        }
    }

    /// Records an alias written at `node`, as `name<args>`, standing for
    /// `ty`: messages about the code around it show the type that way.
    fn alias_used(
        &mut self,
        file: FileId,
        node: &SyntaxNode,
        ty: TypeId,
        name: &str,
        args: Vec<TypeId>,
    ) {
        if Types::names_itself(ty, &args) {
            return;
        }
        self.types.name_alias_use(ty, name, args.clone());
        self.alias_sites.push(AliasSite {
            file,
            at: trimmed_range(node).start,
            ty,
            name: AliasName {
                name: name.to_string(),
                args,
            },
        });
    }

    fn builtin(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        node: &SyntaxNode,
        name: &str,
        args: Vec<TypeId>,
    ) -> TypeId {
        let simple = match name {
            "string" => Some(self.types.string),
            "integer" | "s64" => Some(self.types.integer),
            "float" | "f64" => Some(self.types.float),
            "f32" => Some(self.types.intern(TypeKind::Float(FloatKind::F32))),
            "decimal" => Some(self.types.decimal),
            "bytes" => Some(self.types.bytes),
            "boolean" => Some(self.types.boolean),
            "Data" => Some(self.types.intern(TypeKind::Data)),
            "Ordering" => Some(self.types.ordering()),
            "void" => Some(self.types.void),
            "never" => Some(self.types.never),
            "Self" => self
                .current_self
                .map(|p| self.types.intern(TypeKind::Param(p))),
            _ => IntKind::ALL
                .iter()
                .find(|kind| kind.name() == name)
                .map(|&kind| self.types.intern(TypeKind::Int(kind))),
        };
        let params: &[&str] = match (name, simple) {
            (_, Some(ty)) => {
                if args.is_empty() {
                    return ty;
                }
                &[]
            }
            ("Map", None) => &["$Key", "$Value"],
            ("Result", None) => &["$Value", "$Error"],
            ("Set" | "Iterator", None) => &["$Item"],
            ("Secret", None) => &["$Value"],
            ("Text", None) => &["$Placeholders"],
            ("Error", None) => {
                return match self.error_decl {
                    Some(decl) => self.types.intern(TypeKind::Named(decl, Vec::new())),
                    None => self.types.error,
                };
            }
            _ => return self.types.error,
        };
        if args.len() != params.len() {
            let params: Vec<String> = params.iter().map(|p| p.to_string()).collect();
            let given: Vec<String> = args.iter().map(|&a| self.types.display(a)).collect();
            type_argument_count(analysis, file, node, name, &params, &given);
            return self.types.error;
        }
        if matches!(name, "Map" | "Set")
            && let Some(part) = self.types.incomparable_part(args[0])
        {
            let (key, part) = (self.types.display(args[0]), self.types.display(part));
            let what = if name == "Map" { "keys" } else { "items" };
            let inside = if key == part {
                String::new()
            } else {
                format!(" (it holds `{part}`)")
            };
            analysis.diagnostics.push(
                Diagnostic::error("E0329", format!("`{key}` can't be {} `{name}`'s {what}", crate::check_errors::article(name)))
                    .primary(span(file, trimmed_range(node)), format!("`{key}` can't be compared"))
                    .note(format!("A `{name}` finds its {what} by comparing them with `==`, and `{key}`{inside} can't be compared: {}.", if part.starts_with('$') { "a type variable with no `extends` stands for any type, including functions and iterators" } else { "functions and iterators can't" }))
                    .help(format!("use something comparable as the {what}, such as an `id` or a name")),
            );
            return self.types.error;
        }
        match name {
            "Map" => self.types.intern(TypeKind::Map(args[0], args[1])),
            "Secret" => match self.types.secret_decl {
                Some(decl) => self.types.intern(TypeKind::Named(decl, args)),
                None => self.types.error,
            },
            "Result" => {
                if let Some(bad) = self.not_an_error(args[1]) {
                    let shown = self.types.display(bad);
                    let value = self.types.display(args[0]);
                    analysis
                        .diagnostics
                        .push(crate::check_errors::not_an_error_type(
                            file,
                            trimmed_range(node),
                            &shown,
                            self.can_extend_error(bad),
                            &format!("Result<{value}, SimpleError>"),
                        ));
                    return self.types.error;
                }
                self.types.intern(TypeKind::Result(args[0], args[1]))
            }
            "Set" => self.types.intern(TypeKind::Set(args[0])),
            "Iterator" => self.types.intern(TypeKind::Iterator(args[0])),
            _ => self.types.intern(TypeKind::Text(args[0])),
        }
    }
}

/// Whether a type is opaque over something that may itself be `null`,
/// so that `T | null` has two ways to be `null` and no way to tell them
/// apart. A generic one is asked with its arguments in: `Box<string | null>`
/// over `opaque($Value)` can hold `null`, and `Box<string>` can't.
fn opaque_over_null(types: &Types, ty: TypeId) -> bool {
    let TypeKind::Named(decl, args) = types.kind(ty) else {
        return false;
    };
    let decl = types.decl(*decl);
    let Some(representation) = decl.opaque else {
        return false;
    };
    types.members(representation).into_iter().any(|member| {
        if member == types.null {
            return true;
        }
        let TypeKind::Param(param) = types.kind(member) else {
            return false;
        };
        decl.params
            .iter()
            .position(|p| p == param)
            .and_then(|i| args.get(i))
            .is_some_and(|&arg| types.members(arg).contains(&types.null))
    })
}

/// Why a union isn't allowed: its members (other than `null`) must be
/// one type, literals of one kind, or named record types.
pub(crate) fn union_problem(types: &Types, ty: TypeId) -> Option<(TypeId, TypeId)> {
    let all = types.members(ty);
    // `T | null` for an opaque `T` is the one union an opaque type can
    // be in, and only while what it holds can't be `null` as well.
    if all.contains(&types.null)
        && let Some(&opaque) = all.iter().find(|&&m| opaque_over_null(types, m))
    {
        return Some((opaque, types.null));
    }
    let members: Vec<TypeId> = all.into_iter().filter(|&m| m != types.null).collect();
    if members.len() < 2 {
        return None;
    }
    let kind_of = |m: TypeId| -> u8 {
        match types.kind(m) {
            TypeKind::Literal(Lit::String(_)) => 1,
            TypeKind::Literal(Lit::Int { .. }) => 2,
            TypeKind::Literal(Lit::Bool(_)) => 3,
            // An opaque type has no tag at runtime -- a value *is* what it
            // holds -- so nothing can tell one from another type of the
            // same shape. It therefore mixes with nothing, itself included,
            // and `5` is the group for such types.
            TypeKind::Named(decl, _) if types.decl(*decl).opaque.is_some() => 5,
            TypeKind::Named(..) => 4,
            TypeKind::Error | TypeKind::Param(_) => 0,
            _ => 5,
        }
    };
    let first = members[0];
    members
        .iter()
        .skip(1)
        .find(|&&m| {
            let (a, b) = (kind_of(first), kind_of(m));
            a != 0 && b != 0 && (a != b || a == 5)
        })
        .map(|&m| (first, m))
}

fn invalid_union(
    types: &mut Types,
    file: FileId,
    node: &SyntaxNode,
    ty: TypeId,
    (a, b): (TypeId, TypeId),
) -> Diagnostic {
    // An opaque type is refused for a reason of its own. The general note
    // would tell the reader to put it in a record type, which is the right
    // fix, but would give the wrong reason for it.
    let opaque = [a, b]
        .into_iter()
        .find(|&m| matches!(types.kind(m), TypeKind::Named(decl, _) if types.decl(*decl).opaque.is_some()));
    let (a, b) = (types.display(a), types.display(b));
    let _ = ty;
    if let Some(opaque) = opaque {
        let shown = types.display(opaque);
        let held = types
            .representation(opaque)
            .map(|representation| types.display(representation))
            .unwrap_or_default();
        // `T | null` where `T` itself holds a `null` is the same
        // problem from the other side, and needs its own sentence: the
        // reader is looking at a union that *is* the allowed shape.
        let note = if opaque_over_null(types, opaque) {
            format!(
                "`{shown}` holds a `{held}`, which can already be `null`. `{shown} | null` would have two kinds of `null`, and a running program couldn't tell them apart."
            )
        } else {
            format!(
                "`{shown}` is an opaque type, and a running program sees only the `{held}` it holds. `is` and `match` couldn't tell it from the other alternative, so they could take the wrong arm without saying so. The only union an opaque type can be in is `{shown} | null`."
            )
        };
        return Diagnostic::error("E0320", format!("a union can't mix `{a}` and `{b}`"))
            .primary(span(file, trimmed_range(node)), "these can't share a union")
            .note(note)
            .help(if opaque_over_null(types, opaque) {
                format!(
                    "drop the `| null` and let `{shown}` hold the `null`, or make what it holds non-null and keep the `| null`"
                )
            } else {
                format!(
                    "put each alternative in a record type of its own (`type Stamped = {{ at: {shown} }};`) and make the union of those, or keep them in separate fields"
                )
            });
    }
    Diagnostic::error("E0320", format!("a union can't mix `{a}` and `{b}`"))
        .primary(span(file, trimmed_range(node)), "these can't share a union")
        .note("A union is literals of one kind (`'paid' | 'refunded'`), or named record types (`Circle | Square`); any type can also be `| null`. Values of other mixes can't be told apart reliably with `is` and `match`.")
        .help("give each alternative a named record type, such as `type Amount = { value: integer };`, and make the union of those")
}

impl Signatures {
    /// A member of `ty` that isn't an error type, if any.
    pub fn not_an_error(&self, ty: TypeId) -> Option<TypeId> {
        let error = self.error_decl?;
        self.types
            .members(ty)
            .into_iter()
            .find(|&m| match self.types.kind(m) {
                TypeKind::Named(decl, _) => !self.types.decl(*decl).ancestors.contains(&error),
                TypeKind::Error | TypeKind::Never | TypeKind::Param(_) => false,
                _ => true,
            })
    }

    /// Whether a type that isn't an error type could be made one: a
    /// declared record type.
    pub fn can_extend_error(&self, ty: TypeId) -> bool {
        match self.types.kind(ty) {
            TypeKind::Named(decl, _) => !self.types.decl(*decl).native,
            _ => false,
        }
    }
}

/// A requirement's name and function type node.
fn requirement_parts(field: &SyntaxNode) -> Option<(String, SyntaxNode)> {
    let name = name_text(&field.children().find(|c| c.kind() == NAME)?);
    let ty = field
        .children()
        .find(|c| c.kind() == TYPE_ANNOTATION)?
        .children()
        .find(|c| c.kind().is_type())?;
    (is_requirement(&ty) && !name.starts_with('@')).then_some((name, ty))
}

/// `area: (self: Self) => float`: a member that subtypes provide as a
/// `self` function.
fn is_requirement(ty: &SyntaxNode) -> bool {
    ty.kind() == FUNCTION_TYPE
        && ty
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .and_then(|list| list.children().find(|c| c.kind() == PARAM))
            .is_some_and(|param| param.text().to_string().trim_start().starts_with("self"))
}

/// `(self: mutable Self, …)`: a requirement whose provider changes its
/// receiver.
fn changes_self(ty: &SyntaxNode) -> bool {
    ty.children()
        .find(|c| c.kind() == PARAM_LIST)
        .and_then(|list| list.children().find(|c| c.kind() == PARAM))
        .is_some_and(|param| {
            param
                .descendants_with_tokens()
                .any(|t| t.kind() == MUTABLE_KW)
        })
}

/// `'paid'`, `42`, `-1`, `true`, `null` as a type.
pub(crate) fn literal_type(types: &mut Types, node: &SyntaxNode) -> TypeId {
    let text = node.text().to_string();
    let text = text.trim();
    match text {
        "null" => types.null,
        "true" => types.intern(TypeKind::Literal(Lit::Bool(true))),
        "false" => types.intern(TypeKind::Literal(Lit::Bool(false))),
        _ if text.starts_with(['\'', '"']) => match crate::check::string_value(text) {
            Some(value) => types.intern(TypeKind::Literal(Lit::String(value))),
            None => types.error,
        },
        _ => match crate::check::int_value(text) {
            Some(lit) => types.intern(TypeKind::Literal(lit)),
            None => types.error,
        },
    }
}

/// E0303: the wrong number of type arguments. `params` are the type's
/// type variables and `given` the arguments written.
fn type_argument_count(
    analysis: &mut Analysis,
    file: FileId,
    node: &SyntaxNode,
    name: &str,
    params: &[String],
    given: &[String],
) {
    let (expected, found) = (params.len(), given.len());
    let wanted = match expected {
        0 => format!("`{name}` takes no type arguments"),
        1 => format!("`{name}` takes 1 type argument"),
        n => format!("`{name}` takes {n} type arguments"),
    };
    let note = if params.is_empty() {
        format!("`{name}` isn't generic, so it's written without `<…>`.")
    } else {
        format!("`{name}` takes `<{}>`.", params.join(", "))
    };
    // The arguments given, then `…` for each one missing, or with the
    // extra ones dropped.
    let fixed: Vec<&str> = (0..expected)
        .map(|i| given.get(i).map_or("…", String::as_str))
        .collect();
    let help = if expected == 0 {
        format!("write `{name}` without `<…>`")
    } else {
        format!("write `{name}<{}>`", fixed.join(", "))
    };
    analysis.diagnostics.push(
        Diagnostic::error(
            "E0303",
            format!(
                "{wanted}, but {found} {} given",
                if found == 1 { "was" } else { "were" }
            ),
        )
        .primary(
            span(file, trimmed_range(node)),
            "wrong number of type arguments",
        )
        .note(note)
        .help(help),
    );
}

impl Signatures {
    pub(crate) fn new() -> Self {
        Signatures {
            types: Types::new(),
            entries: HashMap::new(),
            functions: HashMap::new(),
            generic_aliases: Vec::new(),
            alias_sites: Vec::new(),
            field_defaults: HashMap::new(),
            decl_nodes: HashMap::new(),
            in_progress: Vec::new(),
            def_keys: HashMap::new(),
            current_self: None,
            error_decl: None,
            html_decl: None,
            xml_decl: None,
            opaque_def: None,
            sql_decl: None,
        }
    }

    /// Everything but the syntax, which can't be shared between threads:
    /// see [`Signatures::restore`].
    pub(crate) fn save(self) -> Saved {
        let Signatures {
            types,
            entries,
            functions,
            generic_aliases,
            alias_sites,
            field_defaults,
            decl_nodes,
            in_progress,
            def_keys,
            current_self,
            error_decl,
            html_decl,
            xml_decl,
            sql_decl,
            opaque_def,
        } = self;
        assert!(
            in_progress.is_empty() && current_self.is_none(),
            "saved between declarations"
        );
        Saved {
            types,
            entries,
            functions,
            generic_aliases,
            alias_sites,
            field_defaults,
            decl_keys: decl_nodes.into_keys().collect(),
            def_keys,
            error_decl,
            html_decl,
            xml_decl,
            sql_decl,
            opaque_def,
        }
    }

    /// The signatures [`Signatures::save`] kept, with each top-level
    /// declaration's syntax found again in `parsed`. A local type's
    /// isn't: it's lowered with the body it's in, and nothing outside
    /// that body can name it, so nothing reads it again.
    pub(crate) fn restore(saved: Saved, parsed: &[(FileId, Parse)]) -> Signatures {
        let Saved {
            types,
            entries,
            functions,
            generic_aliases,
            alias_sites,
            field_defaults,
            decl_keys,
            def_keys,
            error_decl,
            html_decl,
            xml_decl,
            sql_decl,
            opaque_def,
        } = saved;
        let saved: std::collections::HashSet<DeclKey> = decl_keys.into_iter().collect();
        let mut decl_nodes = HashMap::new();
        for (file, parse) in parsed {
            for decl in parse
                .syntax_node()
                .children()
                .filter(|c| c.kind() == TYPE_DECL)
            {
                if let Some(name) = decl.children().find(|c| c.kind() == NAME) {
                    let key = (*file, name_range(&name).start);
                    if saved.contains(&key) {
                        decl_nodes.insert(key, decl);
                    }
                }
            }
        }
        Signatures {
            types,
            entries,
            functions,
            generic_aliases,
            alias_sites,
            field_defaults,
            decl_nodes,
            in_progress: Vec::new(),
            def_keys,
            current_self: None,
            error_decl,
            html_decl,
            xml_decl,
            opaque_def,
            sql_decl,
        }
    }
}

/// [`Signatures`] without its syntax, which can be shared between
/// threads: the standard library's, kept with its analysis.
#[derive(Clone)]
pub(crate) struct Saved {
    types: Types,
    entries: HashMap<DeclKey, TypeEntry>,
    functions: HashMap<DefId, Signature>,
    generic_aliases: Vec<GenericAlias>,
    alias_sites: Vec<AliasSite>,
    field_defaults: HashMap<DefaultAt, DefaultField>,
    /// Where each declaration in `decl_nodes` is.
    decl_keys: Vec<DeclKey>,
    def_keys: HashMap<DefId, DeclKey>,
    error_decl: Option<TypeDeclId>,
    html_decl: Option<TypeDeclId>,
    xml_decl: Option<TypeDeclId>,
    sql_decl: Option<TypeDeclId>,
    opaque_def: Option<DefId>,
}

/// Collects the type declarations of the files of `parsed`, ready to be
/// lowered on demand, and returns where each top-level one is, for
/// [`lower`]. `defs` is where their definitions start.
pub(crate) fn declare(
    parsed: &[(FileId, Parse)],
    analysis: &Analysis,
    signatures: &mut Signatures,
    defs: usize,
) -> Vec<DeclKey> {
    for (id, def) in analysis.defs.iter().enumerate().skip(defs) {
        if def.kind == DefKind::Type {
            signatures
                .def_keys
                .insert(DefId(id as u32), (def.file, def.name_range.start));
        }
    }
    let mut top_level = Vec::new();
    for (file, parse) in parsed {
        for decl in parse
            .syntax_node()
            .children()
            .filter(|c| c.kind() == TYPE_DECL)
        {
            if let Some(name) = decl.children().find(|c| c.kind() == NAME) {
                let key = (*file, name_range(&name).start);
                signatures.decl_nodes.insert(key, decl.clone());
                top_level.push(key);
            }
        }
    }
    top_level
}

/// Finds the types the compiler knows by name, in the standard library,
/// once its declarations are collected.
pub(crate) fn find_known(
    program: &crate::Program,
    analysis: &mut Analysis,
    signatures: &mut Signatures,
) {
    signatures.opaque_def = analysis
        .defs
        .iter()
        .position(|def| def.name == "opaque" && program.info(def.file).module == "@skate.typing")
        .map(|id| DefId(id as u32));
    // `Error` first: other declarations and signatures name it.
    let error_key = analysis
        .defs
        .iter()
        .find(|d| d.name == "Error" && d.kind == DefKind::Type)
        .map(|d| (d.file, d.name_range.start));
    if let Some(key) = error_key
        && let Some(TypeEntry::Decl(decl)) = signatures.entry(analysis, key)
    {
        signatures.error_decl = Some(decl);
    }
    // `Secret` too: a built-in name, declared opaque in `@skate.secret`,
    // which field types name.
    let secret_key = analysis
        .defs
        .iter()
        .find(|d| {
            d.name == "Secret"
                && d.kind == DefKind::Type
                && program.info(d.file).module == "@skate.secret"
        })
        .map(|d| (d.file, d.name_range.start));
    if let Some(key) = secret_key
        && let Some(TypeEntry::Decl(decl)) = signatures.entry(analysis, key)
    {
        signatures.types.secret_decl = Some(decl);
    }
    // `Html` next, for the same reason. Each of these is the type the
    // compiler knows by name, so it is found by the file it comes from,
    // as `opaque` is by its definition: a program's own `Timestamp` is
    // its own type and gets none of this. `native` alone would not do
    // it -- only the standard library declares a `native` type, but any
    // file may declare an opaque one.
    let keys = |analysis: &Analysis, name: &str, module: &str| -> Vec<DeclKey> {
        analysis
            .defs
            .iter()
            .filter(|d| {
                d.name == name && d.kind == DefKind::Type && program.info(d.file).module == module
            })
            .map(|d| (d.file, d.name_range.start))
            .collect()
    };
    let languages: Vec<(&str, DeclKey)> = keys(analysis, "Html", "@skate.html")
        .into_iter()
        .map(|k| ("Html", k))
        .chain(
            keys(analysis, "Xml", "@skate.xml")
                .into_iter()
                .map(|k| ("Xml", k)),
        )
        .chain(
            keys(analysis, "Sql", "@skate.sql")
                .into_iter()
                .map(|k| ("Sql", k)),
        )
        .chain(
            keys(analysis, "Json", "@skate.json")
                .into_iter()
                .map(|k| ("Json", k)),
        )
        .chain(
            keys(analysis, "Timestamp", "@skate.timestamp")
                .into_iter()
                .map(|k| ("Timestamp", k)),
        )
        .chain(
            keys(analysis, "Duration", "@skate.timestamp")
                .into_iter()
                .map(|k| ("Duration", k)),
        )
        .collect();
    for (name, key) in languages {
        if let Some(TypeEntry::Decl(decl)) = signatures.entry(analysis, key)
            // `Timestamp` is opaque rather than native, and the rest are
            // native.
            && (signatures.types.decl(decl).native || signatures.types.decl(decl).opaque.is_some())
        {
            match name {
                "Html" => signatures.html_decl = Some(decl),
                "Xml" => signatures.xml_decl = Some(decl),
                "Json" => signatures.types.json_decl = Some(decl),
                "Timestamp" => signatures.types.timestamp_decl = Some(decl),
                "Duration" => signatures.types.duration_decl = Some(decl),
                _ => signatures.sql_decl = Some(decl),
            }
        }
    }

    // `FormFile` is an ordinary record, found the same way: a program's
    // own `FormFile` is its own type.
    if let [key] = keys(analysis, "FormFile", "@skate.http")[..]
        && let Some(TypeEntry::Decl(decl)) = signatures.entry(analysis, key)
    {
        signatures.types.form_file_decl = Some(decl);
    }
    // `ResourceUrl` too, an opaque type: a program's own `ResourceUrl`
    // is its own type, and can't fill `<script src>`.
    if let [key] = keys(analysis, "ResourceUrl", "@skate.html")[..]
        && let Some(TypeEntry::Decl(decl)) = signatures.entry(analysis, key)
        && signatures.types.decl(decl).opaque.is_some()
    {
        signatures.types.resource_url_decl = Some(decl);
    }
}

/// Lowers the top-level type declarations [`declare`] found, then the
/// signatures of the top-level functions of the files of `parsed`,
/// whose definitions start at `defs`.
pub(crate) fn lower(
    parsed: &[(FileId, Parse)],
    analysis: &mut Analysis,
    signatures: &mut Signatures,
    top_level: Vec<DeclKey>,
    defs: usize,
) {
    for key in top_level {
        signatures.entry(analysis, key);
    }
    let functions: Vec<(DefId, FileId, Range<usize>)> = analysis
        .defs
        .iter()
        .enumerate()
        .skip(defs)
        .filter(|(_, def)| {
            matches!(
                def.kind,
                DefKind::Function
                    | DefKind::SelfFunction { .. }
                    | DefKind::Associated { .. }
                    | DefKind::Hook
            )
        })
        .map(|(id, def)| (DefId(id as u32), def.file, def.range.clone()))
        .collect();
    // Each top-level declaration's lambda, by where the declaration
    // starts (computed once: trimming a range walks its tokens).
    let mut lambdas: HashMap<(FileId, usize), SyntaxNode> = HashMap::new();
    for (file, parse) in parsed {
        for decl in parse
            .syntax_node()
            .children()
            .filter(|c| c.kind() == BINDING_DECL)
        {
            if let Some(lambda) = decl.children().find(|c| c.kind() == LAMBDA_EXPR) {
                lambdas.insert((*file, trimmed_range(&decl).start), lambda);
            }
        }
    }
    for (def, file, range) in functions {
        let Some(lambda) = lambdas.get(&(file, range.start)).cloned() else {
            continue;
        };
        let signature = signatures.lambda_signature(analysis, file, &lambda);
        let owner = analysis.def(def).name.clone();
        for &var in &signature.vars {
            signatures.types.set_param_owner(var, &owner);
        }
        signatures.functions.insert(def, signature);
    }
    // A getter's signature comes from its entry, not its lambda: `self`
    // is the record it's in, and it gives the type written after `:`.
    let mut getters: HashMap<(FileId, usize), (SyntaxNode, SyntaxNode)> = HashMap::new();
    for (file, parse) in parsed {
        for decl in parse
            .syntax_node()
            .children()
            .filter(|c| c.kind() == TYPE_DECL)
        {
            let Some(body) = decl.children().find(|c| c.kind() == RECORD_TYPE) else {
                continue;
            };
            for getter in body
                .children()
                .filter(|c| matches!(c.kind(), RECORD_TYPE_GETTER | RECORD_TYPE_SETTER))
            {
                getters.insert(
                    (*file, trimmed_range(&getter).start),
                    (decl.clone(), getter),
                );
            }
        }
    }
    let getter_defs: Vec<(DefId, FileId, usize)> = analysis
        .defs
        .iter()
        .enumerate()
        .skip(defs)
        .filter(|(_, def)| {
            matches!(
                def.kind,
                DefKind::SelfFunction { property: true, .. } | DefKind::Setter { .. }
            )
        })
        .map(|(id, def)| (DefId(id as u32), def.file, def.range.start))
        .filter(|(_, file, start)| getters.contains_key(&(*file, *start)))
        .collect();
    for (def, file, start) in getter_defs {
        let (decl, entry) = getters[&(file, start)].clone();
        let signature = if entry.kind() == RECORD_TYPE_SETTER {
            signatures.setter_signature(analysis, file, &decl, &entry)
        } else {
            signatures.getter_signature(analysis, file, &decl, &entry)
        };
        if let Some(signature) = signature {
            signatures.functions.insert(def, signature);
        }
    }
}

/// E0215 for an opaque type: a property or `self` function declared in
/// the type's own file with the name of a field of what it holds. In
/// that file the type can be read as its representation, so `self.path`
/// inside `property path` would mean the property, which would call
/// itself forever. `forms::member_names` can't see this one: an opaque
/// type's declaration has no record body, and whether its body is
/// `opaque(…)` at all is a matter of what `opaque` resolves to.
pub(crate) fn opaque_member_names(signatures: &Signatures, analysis: &mut Analysis) {
    let types = &signatures.types;
    let mut found = Vec::new();
    for (def, signature) in &signatures.functions {
        let def = analysis.def(*def);
        let DefKind::SelfFunction { property, .. } = def.kind else {
            continue;
        };
        let TypeKind::Function(function) = types.kind(signature.ty) else {
            continue;
        };
        let Some(receiver) = function.params.first() else {
            continue;
        };
        let TypeKind::Named(decl, _) = *types.kind(receiver.ty) else {
            continue;
        };
        let opaque = types.decl(decl);
        let Some(representation) = opaque.opaque else {
            continue;
        };
        // Elsewhere the type is only itself, and `self.path` can only
        // mean the member.
        if opaque.file != def.file {
            continue;
        }
        let (holds, held_name, fields) = match types.kind(representation) {
            TypeKind::Named(held, _) => {
                let held = types.decl(*held);
                (
                    format!("`{}`", held.name),
                    Some(held.name.clone()),
                    &held.fields,
                )
            }
            TypeKind::Record(fields) => ("a record".to_string(), None, fields),
            _ => continue,
        };
        if !fields.iter().any(|f| !f.is_hook() && f.name == def.name) {
            continue;
        }
        found.push((
            def.file,
            def.name_range.clone(),
            def.name.clone(),
            property,
            opaque.name.clone(),
            (opaque.file, opaque.name_range.clone()),
            holds,
            held_name,
        ));
    }
    found.sort_by_key(|a| (a.0, a.1.start));
    for (file, at, member, property, type_name, (type_file, type_at), holds, held_name) in found {
        let what = if property {
            "property"
        } else {
            "self function"
        };
        let stored = format!("stored{}", crate::collect::capitalised(&member));
        // Inside the file, `.` reaches the held record's fields.
        let read = match &held_name {
            Some(_) => format!("; the {what} then reads it as `self.{stored}`"),
            None => String::new(),
        };
        analysis.diagnostics.push(
            Diagnostic::error(
                "E0215",
                format!("`{type_name}` holds a field named `{member}`, so this {what} can't be named `{member}` too"),
            )
            .primary(span(file, at), format!("a {what} with the same name as the field"))
            .secondary(
                span(type_file, type_at),
                format!("`{type_name}` holds {holds}, which has a field `{member}`"),
            )
            .note(format!(
                "In this file, `.` on a `{type_name}` reaches the fields it holds as well as its members, so `self.{member}` would have two meanings here, and the field's would be hidden everywhere else. One name for both would mislead a reader, so the field needs another name."
            ))
            .help(format!(
                "rename the field in {holds}, such as `{stored}`: the {what} keeps the name `{member}`, so code outside this file doesn't change{read}"
            )),
        );
    }
}

/// The record type a getter entry is in, and its `self` type.
impl Signatures {
    /// A setter's signature, from the member it sits under. Under a
    /// stored field it's a gate, given the value and giving the value to
    /// store: `(sku: string) => string`. Under a getter it's a computed
    /// write, changing the record: `(self: mutable Product, value:
    /// decimal) => void`. A setter under neither has no signature; the
    /// body check reports it.
    fn setter_signature(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        decl: &SyntaxNode,
        setter: &SyntaxNode,
    ) -> Option<Signature> {
        let member = setter
            .children()
            .find(|c| c.kind() == NAME)
            .map(|n| name_text(&n))?;
        let body = decl.children().find(|c| c.kind() == RECORD_TYPE)?;
        let above = body.children().find(|c| {
            matches!(c.kind(), RECORD_TYPE_FIELD | RECORD_TYPE_GETTER)
                && c.children()
                    .find(|n| n.kind() == NAME)
                    .is_some_and(|n| name_text(&n) == member)
        })?;
        let name = decl.children().find(|c| c.kind() == NAME)?;
        let Some(TypeEntry::Decl(id)) = self.entry(analysis, (file, name_range(&name).start))
        else {
            return None;
        };
        let params = self.types.decl(id).params.clone();
        let args: Vec<TypeId> = params
            .iter()
            .map(|&p| self.types.intern(TypeKind::Param(p)))
            .collect();
        let mut vars = TypeVars {
            names: HashMap::new(),
            open: false,
            owner: None,
        };
        for (&param, &ty) in params.iter().zip(&args) {
            vars.names.insert(self.types.display(ty), param);
        }
        let ty = above
            .children()
            .find(|c| c.kind() == TYPE_ANNOTATION)
            .and_then(|a| a.children().find(|c| c.kind().is_type()))
            .map(|t| self.lower(analysis, file, &t, &mut vars))
            .unwrap_or(self.types.error);
        // The lambda's own names for its parameters, for the signature
        // shown in messages.
        let names: Vec<String> = setter
            .children()
            .find(|c| c.kind() == LAMBDA_EXPR)
            .and_then(|l| l.children().find(|c| c.kind() == PARAM_LIST))
            .map(|list| {
                list.children()
                    .filter(|c| c.kind() == PARAM)
                    .map(|p| {
                        p.children()
                            .find(|c| c.kind().is_declaration_pattern())
                            .map(|n| crate::collect::spelled(&n))
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let named = |at: usize, fallback: &str| {
            names
                .get(at)
                .filter(|n| !n.is_empty())
                .cloned()
                .unwrap_or_else(|| fallback.to_string())
        };
        if above.kind() == RECORD_TYPE_FIELD {
            return Some(Signature {
                vars: params,
                mutable_self: false,
                hidden: Vec::new(),
                ty: self.types.intern(TypeKind::Function(FnType {
                    params: vec![FnParam {
                        name: named(0, &member),
                        ty,
                        has_default: false,
                    }],
                    ret: ty,
                })),
            });
        }
        let receiver = self.types.intern(TypeKind::Named(id, args));
        Some(Signature {
            vars: params,
            mutable_self: true,
            hidden: Vec::new(),
            ty: self.types.intern(TypeKind::Function(FnType {
                params: vec![
                    FnParam {
                        name: "self".to_string(),
                        ty: receiver,
                        has_default: false,
                    },
                    FnParam {
                        name: named(1, "value"),
                        ty,
                        has_default: false,
                    },
                ],
                ret: self.types.void,
            })),
        })
    }

    fn getter_signature(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        decl: &SyntaxNode,
        getter: &SyntaxNode,
    ) -> Option<Signature> {
        let name = decl.children().find(|c| c.kind() == NAME)?;
        let Some(TypeEntry::Decl(id)) = self.entry(analysis, (file, name_range(&name).start))
        else {
            return None;
        };
        let params = self.types.decl(id).params.clone();
        let args: Vec<TypeId> = params
            .iter()
            .map(|&p| self.types.intern(TypeKind::Param(p)))
            .collect();
        let mut vars = TypeVars {
            names: HashMap::new(),
            open: false,
            owner: None,
        };
        for (&param, &ty) in params.iter().zip(&args) {
            vars.names.insert(self.types.display(ty), param);
        }
        let receiver = self.types.intern(TypeKind::Named(id, args));
        let ret = getter
            .children()
            .find(|c| c.kind() == TYPE_ANNOTATION)
            .and_then(|a| a.children().find(|c| c.kind().is_type()))
            .map(|t| self.lower(analysis, file, &t, &mut vars))
            .unwrap_or(self.types.error);
        Some(Signature {
            vars: params,
            mutable_self: false,
            hidden: Vec::new(),
            ty: self.types.intern(TypeKind::Function(FnType {
                params: vec![FnParam {
                    name: "self".to_string(),
                    ty: receiver,
                    has_default: false,
                }],
                ret,
            })),
        })
    }
}

impl Signatures {
    /// A lambda's type from its annotations: parameters without a type
    /// and a missing return type are the error type here (the body check
    /// reports top-level ones).
    pub fn lambda_signature(
        &mut self,
        analysis: &mut Analysis,
        file: FileId,
        lambda: &SyntaxNode,
    ) -> Signature {
        let mut vars = TypeVars {
            names: HashMap::new(),
            open: true,
            owner: None,
        };
        let params = lambda
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .map(|list| self.params(analysis, file, &list, &mut vars))
            .unwrap_or_default();
        let ret = lambda
            .children()
            .find(|c| c.kind() == RET_TYPE)
            .and_then(|r| r.children().find(|c| c.kind().is_type()))
            .map(|t| self.lower(analysis, file, &t, &mut vars))
            .unwrap_or(self.types.error);
        let mut ids: Vec<TypeParamId> = vars.names.values().copied().collect();
        ids.sort();
        let mutable_self = lambda
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .and_then(|list| list.children().find(|c| c.kind() == PARAM))
            .filter(|param| param.text().to_string().trim_start().starts_with("self"))
            .and_then(|param| param.children().find(|c| c.kind() == TYPE_ANNOTATION))
            .is_some_and(|a| a.children_with_tokens().any(|e| e.kind() == MUTABLE_KW));
        // A variable written as a type argument in the body, `$Data` in
        // `Json.decode($Data, text)`, is needed when the function runs.
        let hidden: Vec<TypeParamId> = ids
            .iter()
            .copied()
            .filter(|var| !self.types.type_args.contains(var))
            .filter(|var| {
                let name = vars
                    .names
                    .iter()
                    .find(|(_, v)| *v == var)
                    .map(|(n, _)| n.clone());
                name.is_some_and(|name| used_as_type_argument(lambda, &name))
            })
            .collect();
        Signature {
            vars: ids,
            mutable_self,
            hidden,
            ty: self
                .types
                .intern(TypeKind::Function(FnType { params, ret })),
        }
    }
}

/// Whether the body of `lambda` (lambdas inside it included) writes the
/// type variable `name` inside a type argument: `Json.decode($Data, …)`,
/// `Json.decode(type { items: $Data[] }, …)`.
fn used_as_type_argument(lambda: &SyntaxNode, name: &str) -> bool {
    lambda
        .children()
        .filter(|c| !matches!(c.kind(), PARAM_LIST | RET_TYPE))
        .flat_map(|c| c.descendants())
        .filter(|n| n.kind() == TYPE_ARG_EXPR)
        .flat_map(|n| n.descendants_with_tokens())
        .any(|e| {
            e.kind() == TYPE_VAR
                && e.as_token()
                    .is_some_and(|t| crate::collect::sigil_name(t.text()) == name)
        })
}

/// Whether a type variable is in a requirement member: a function type
/// whose first parameter is `self`, inside a record type's field.
fn in_requirement_member(node: &SyntaxNode) -> bool {
    node.ancestors()
        .filter(|a| a.kind() == FUNCTION_TYPE)
        .any(|function| {
            function
                .children()
                .find(|c| c.kind() == PARAM_LIST)
                .and_then(|list| list.children().next())
                .is_some_and(|param| {
                    let text = param.text().to_string();
                    let name = text
                        .trim_start()
                        .split([':', ' '])
                        .next()
                        .unwrap_or_default();
                    name == "self"
                })
        })
}
