//! Types as arguments: a type variable that only the return type mentions
//! is declared `$Row: type` and passed as an argument (`db.fetchOne(User, q)`,
//! `emptyList(string)`). Which arguments are types is decided by the
//! callee's parameters. Also the `Data` property such parameters are
//! often constrained by.

use super::*;
use crate::check_errors::{FieldOf, NotAVariable};

/// A wire format a value crosses, which decides what may cross it: see
/// [`Checker::boundary`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Boundary {
    Json,
    Form,
    Sql,
    /// Environment variables: text, as a form is, and single-valued.
    Environment,
    /// A Redis reply: text, bytes, numbers, booleans, null, arrays,
    /// sets and maps, read into the declared type.
    Redis,
    /// A TOML document, read as JSON is, with dates and times of its own
    /// and no `null`.
    Toml,
    /// No format of its own: a program's own `extends Data`.
    Any,
}

impl Checker<'_> {
    /// Whether an argument is written as a type: a type's name, or a
    /// type form such as `User[]` or `User | null`.
    pub(super) fn is_type_argument(&self, arg: &SyntaxNode) -> bool {
        match arg.kind() {
            TYPE_ARG_EXPR => true,
            NAME_REF => {
                let file = self.file();
                match self.analysis.resolution(file, name_range(arg).start) {
                    Some(Resolution::Builtin) => {
                        crate::builtins::TYPES.contains(&name_text(arg).as_str())
                    }
                    Some(Resolution::Def(def)) => self.analysis.def(*def).kind == DefKind::Type,
                    Some(Resolution::Local { file, range }) => {
                        self.sig.entries.contains_key(&(*file, range.start))
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// The type passed for a `$Row: type` parameter, as an IR argument.
    pub(super) fn type_argument(
        &mut self,
        arg: &SyntaxNode,
        var: TypeParamId,
        param: &str,
        function: &str,
    ) -> Option<Expr> {
        if arg.kind() == OBJECT_EXPR && self.reads_as_record_type(arg) {
            self.record_type_unmarked(arg, arg, true, function);
            return None;
        }
        if !self.is_type_argument(arg) {
            let value = self.infer(arg);
            if !self.sig.types.involves_error(value.ty) {
                let file = self.file();
                let found = self.sig.types.display(value.ty);
                self.analysis.diagnostics.push(errors::value_for_type(
                    file,
                    trimmed_range(arg),
                    param,
                    function,
                    &found,
                ));
            }
            return None;
        }
        if let Some(braces) = unmarked_record_type(arg) {
            self.record_type_unmarked(arg, &braces, false, function);
        }
        let ty = self.lower_type(arg);
        if self.sig.types.involves_error(ty) {
            return None;
        }
        let _ = var;
        self.check_type_available(arg, ty);
        Some(self.make(arg, ExprKind::TypeArg(ty), ty))
    }

    /// The type a call that leaves out a `$Row: type` parameter passes:
    /// its default, written as the argument would be (`$Context: type =
    /// type {}`) and read in the declaring file, the first time it's
    /// needed, so a mistake in it is reported once, at the default. A
    /// default names no type variable, and fits the parameter's
    /// `extends`. `None` for a parameter with no default, or a default
    /// with an error in it.
    pub(super) fn type_default(&mut self, def: DefId, index: usize) -> Option<TypeId> {
        if let Some(&ty) = self.type_defaults.get(&(def, index)) {
            return ty;
        }
        let ty = self.read_type_default(def, index);
        self.type_defaults.insert((def, index), ty);
        ty
    }

    fn read_type_default(&mut self, def: DefId, index: usize) -> Option<TypeId> {
        let callee = self.analysis.def(def).clone();
        let function = self.function_type(def)?;
        let TypeKind::TypeArg(var) = *self.sig.types.kind(function.params.get(index)?.ty) else {
            return None;
        };
        let decl = self.decl(&callee)?;
        let lambda = decl.children().find(|c| c.kind() == LAMBDA_EXPR)?;
        let list = lambda.children().find(|c| c.kind() == PARAM_LIST)?;
        let default = list
            .children()
            .filter(|c| c.kind() == PARAM)
            .nth(index)?
            .children()
            .find(|c| c.kind() == DEFAULT)?
            .children()
            .next()?;
        let param = function.params[index].name.clone();
        // No variable is in scope there: a default is one type for every
        // call.
        if let Some(named) = default
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .find(|token| token.kind() == TYPE_VAR)
        {
            self.analysis
                .diagnostics
                .push(errors::type_default_names_variable(
                    callee.file,
                    trimmed_range(&default),
                    &param,
                    named.text(),
                ));
            return None;
        }
        self.frames.push(Frame {
            file: callee.file,
            name: format!("{}#default.{param}", callee.name),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret: None,
            returned: Vec::new(),
            vars: TypeVars {
                names: HashMap::new(),
                open: false,
                owner: None,
            },
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: false,
            def: None,
            poisoned: false,
            lambdas: 0,
            ret_at: None,
            expecting: None,
        });
        let value = self.type_argument(&default, var, &param, &callee.name);
        let ty = match value.map(|value| value.kind) {
            Some(ExprKind::TypeArg(ty)) => Some(ty),
            _ => None,
        };
        if let Some(found) = ty
            && let Some(problem) = self.unsatisfied(var, found, def)
        {
            let shown_var = self.sig.types.intern(TypeKind::Param(var));
            let (var_name, shown) = (
                self.sig.types.display(shown_var),
                self.sig.types.display(found),
            );
            let constraint = self
                .sig
                .types
                .bounds
                .get(&var)
                .map(|&b| self.sig.types.display(b))
                .unwrap_or_default();
            self.analysis.diagnostics.push(errors::unsatisfied(
                callee.file,
                trimmed_range(&default),
                &shown,
                &var_name,
                &constraint,
                &problem,
                &callee.name,
            ));
            self.frames.pop();
            return None;
        }
        self.frames.pop();
        ty
    }

    /// Whether braces written where a type goes hold only types,
    /// `{ id: integer }`, so that adding `type` makes them the record
    /// type they look like. A field holding a value, a shorthand field
    /// or a spread means they were meant as a value.
    fn reads_as_record_type(&self, object: &SyntaxNode) -> bool {
        object.children().all(|field| {
            if field.kind() != OBJECT_FIELD {
                return false;
            }
            let mut parts = field.children();
            let key = parts.next();
            let value = parts.next();
            match (key, value) {
                (Some(key), Some(value)) if key.kind() == NAME_REF => {
                    self.is_type_argument(&value)
                        || (value.kind() == OBJECT_EXPR && self.reads_as_record_type(&value))
                }
                _ => false,
            }
        })
    }

    fn record_type_unmarked(
        &mut self,
        arg: &SyntaxNode,
        braces: &SyntaxNode,
        is_value: bool,
        function: &str,
    ) {
        let file = self.file();
        let written = arg.text().to_string();
        self.analysis.diagnostics.push(errors::record_type_unmarked(
            file,
            trimmed_range(arg),
            trimmed_range(braces).start,
            written.trim(),
            is_value,
            function,
        ));
    }

    /// The type variables a `native` is handed the *type* of alongside
    /// the value, in the order its parameters mention them.
    ///
    /// A parameter declared `$Value extends Data` is the encode
    /// direction: a value is passed and only read. The decode direction
    /// is `$Row: type extends Data`, where the caller passes the type
    /// itself and a value of it is built. Writing a value out was
    /// driven by the runtime value alone, which held while every
    /// plain-data type's value said what it was; an opaque type's value
    /// *is* its representation and says nothing, so a `Timestamp` would
    /// write the microseconds it holds instead of RFC 3339. So the
    /// compiler passes the type after the arguments the program wrote,
    /// and the codec is told what it is writing -- as the decoding
    /// natives have always been told what they are reading.
    ///
    /// Only for a `native`: it reads its arguments by position and has
    /// no body to go out of step with. A Skate function's arity is its
    /// parameter list.
    pub(super) fn wire_types(&self, function: &FnType, vars: &[TypeParamId]) -> Vec<TypeParamId> {
        let mut wanted: Vec<TypeParamId> = Vec::new();
        for param in &function.params {
            for &var in vars {
                if wanted.contains(&var) || self.sig.types.type_args.contains(&var) {
                    continue;
                }
                let data = self
                    .sig
                    .types
                    .bounds
                    .get(&var)
                    .is_some_and(|&bound| matches!(self.sig.types.kind(bound), TypeKind::Data));
                if data && self.mentions_param(param.ty, var) {
                    wanted.push(var);
                }
            }
        }
        wanted
    }

    /// How a fix names `ty` as a type argument, the type an encoder
    /// writes a value as: a name, `Name[]` or a union of them bare, as
    /// `Json.decode` takes them, and a record type after `type`. A
    /// literal's type is widened, so `'hi'` is a `string`. `None` for a
    /// type with an error in it, or with arguments (`Map<string,
    /// integer>`), which only a name of its own can pass.
    pub(super) fn type_argument_text(&mut self, ty: TypeId) -> Option<String> {
        if self.sig.types.involves_error(ty) {
            return None;
        }
        let ty = self.sig.types.widen(ty);
        let shown = self.sig.types.display(ty);
        let bare = shown.split(" | ").all(|member| {
            let name = member.trim_end_matches("[]");
            name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$')
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
        });
        if bare {
            return Some(shown);
        }
        // A generic type's arguments outside a record type read as a
        // comparison (E0166), and only a name of its own passes one.
        let mut depth = 0;
        for c in shown.chars() {
            match c {
                '{' | '(' => depth += 1,
                '}' | ')' => depth -= 1,
                '<' if depth == 0 => return None,
                _ => {}
            }
        }
        Some(format!("type {shown}"))
    }

    /// A type written where a value is expected.
    pub(super) fn type_for_value(&mut self, node: &SyntaxNode, param: &str, function: &str) {
        let file = self.file();
        let text = node.text().to_string();
        let text = text.trim();
        self.analysis.diagnostics.push(errors::type_for_value(
            file,
            trimmed_range(node),
            text,
            param,
            function,
            errors::written_value(text),
        ));
    }

    /// A call that leaves out its type argument: `db.fetchOne(query)` for
    /// `db.fetchOne(User, query)`. Reported once, instead of a value where a
    /// type goes and a missing last argument.
    pub(super) fn missing_type_argument(
        &mut self,
        node: &SyntaxNode,
        function: &FnType,
        slots: &[Option<SyntaxNode>],
        name: &str,
    ) -> bool {
        let Some(index) = function
            .params
            .iter()
            .position(|p| matches!(self.sig.types.kind(p.ty), TypeKind::TypeArg(_)))
        else {
            return false;
        };
        let Some(given) = &slots[index] else {
            return false;
        };
        if self.is_type_argument(given) {
            return false;
        }
        let short = function
            .params
            .iter()
            .zip(slots)
            .skip(index + 1)
            .any(|(p, s)| s.is_none() && !p.has_default);
        if !short {
            return false;
        }
        // Each argument is still checked, once: the value's type is
        // what an encoder's fix names.
        let mut found = Vec::new();
        for slot in slots.iter().flatten() {
            if slot.kind() != LAMBDA_EXPR && !self.is_type_argument(slot) {
                let ty = self.infer(slot).ty;
                found.push((slot.clone(), ty));
            }
        }
        let file = self.file();
        let param = function.params[index].name.clone();
        let at = trimmed_range(given);
        // An encoder: the type is the one the value after it is written
        // as (`value: $Value`), so the value given is the one to write.
        let var = match self.sig.types.kind(function.params[index].ty) {
            TypeKind::TypeArg(var) => Some(*var),
            _ => None,
        };
        let encodes = function.params.get(index + 1).is_some_and(
            |p| matches!(self.sig.types.kind(p.ty), TypeKind::Param(v) if Some(*v) == var),
        ) && slots.get(index + 1).is_none_or(|s| s.is_none());
        let written = found
            .iter()
            .find(|(slot, _)| slot == given)
            .map(|(_, ty)| *ty);
        let diagnostic = match written {
            Some(ty) if encodes => {
                let value = given.text().to_string().trim().to_string();
                let call = node.text().to_string().trim().to_string();
                let shown = self.type_argument_text(ty);
                let widened = self.sig.types.widen(ty);
                errors::encoder_missing_type(
                    file,
                    trimmed_range(node),
                    at.start,
                    name,
                    &call,
                    &value,
                    &self.sig.types.display(widened),
                    shown.as_deref(),
                )
            }
            _ => errors::missing_type_argument(file, trimmed_range(node), at.start, &param, name),
        };
        self.analysis.diagnostics.push(diagnostic);
        true
    }

    /// Whether a function type has `$Row: type` parameters.
    pub(super) fn takes_types(&self, ty: TypeId) -> bool {
        match self.sig.types.kind(ty) {
            TypeKind::Function(function) => function
                .params
                .iter()
                .any(|p| matches!(self.sig.types.kind(p.ty), TypeKind::TypeArg(_))),
            _ => false,
        }
    }

    /// A type variable a top-level function's return type mentions but
    /// no parameter determines: it has to be passed as a type.
    pub(super) fn check_return_only(
        &mut self,
        def: &crate::Def,
        lambda: &SyntaxNode,
        signature: &crate::signatures::Signature,
    ) {
        let TypeKind::Function(function) = self.sig.types.kind(signature.ty).clone() else {
            return;
        };
        // A signature with a refused constraint (E0425) gets one message,
        // not two: a variable mentioned only inside that constraint would
        // also look undetermined, and E0420's advice (pass it as a type)
        // does not make such a signature callable.
        if signature.vars.iter().any(|var| {
            self.sig
                .types
                .bounds
                .get(var)
                .is_some_and(|&bound| self.sig.types.involves_error(bound))
        }) {
            return;
        }
        for &var in &signature.vars {
            let declared = function
                .params
                .iter()
                .any(|p| self.mentions_param(p.ty, var));
            if declared || !self.mentions_param(function.ret, var) {
                continue;
            }
            let param_ty = self.sig.types.intern(TypeKind::Param(var));
            let shown = self.sig.types.display(param_ty);
            // After `self`, where type parameters conventionally go.
            let list = lambda.children().find(|c| c.kind() == PARAM_LIST);
            let params: Vec<SyntaxNode> = list
                .iter()
                .flat_map(|l| l.children().filter(|c| c.kind() == PARAM))
                .collect();
            let after_self = params
                .first()
                .filter(|p| p.text().to_string().trim_start().starts_with("self"));
            let (insert, text) = match (after_self, &list) {
                (Some(first), _) => (trimmed_range(first).end, format!(", {shown}: type")),
                (None, Some(list)) => {
                    let at = trimmed_range(list).start + 1;
                    let text = if params.is_empty() {
                        format!("{shown}: type")
                    } else {
                        format!("{shown}: type, ")
                    };
                    (at, text)
                }
                (None, None) => continue,
            };
            let ret = lambda
                .children()
                .find(|c| c.kind() == RET_TYPE)
                .map(|r| trimmed_range(&r))
                .unwrap_or(def.name_range.clone());
            self.analysis.diagnostics.push(errors::return_only_variable(
                def.file, ret, &shown, &def.name, insert, &text,
            ));
        }
    }

    /// Which wire format a `Data` parameter crosses, from the function
    /// it belongs to.
    ///
    /// `Data` gates **three** formats -- JSON text, form-encoded text
    /// and SQL values -- and a type may have a codec for one and not
    /// another, so which boundary it is has to be known before a type
    /// can be let through one. Only the standard library's own
    /// functions have a format of their own; a program's own
    /// `extends Data` could pass the value on to any of them, so it
    /// gets none and nothing is exempt there.
    ///
    /// `vX - Codec protocols` replaces this with a lookup of the
    /// format's own protocol, which is why it is a table rather than
    /// three special cases spread about.
    pub(super) fn boundary(&self, def: DefId) -> Boundary {
        let def = self.analysis.def(def);
        let info = self.program.info(def.file);
        if !info.is_std {
            return Boundary::Any;
        }
        match info.module.as_str() {
            "@skate.json" => Boundary::Json,
            "@skate.sql" => Boundary::Sql,
            // `decodeForm` reads a form; `decodeJson` and `response.json`
            // read and write JSON.
            // `decodeForm` reads a form and `setForm` writes one, a file
            // in it as a part of its own.
            "@skate.http" if matches!(def.name.as_str(), "decodeForm" | "setForm") => {
                Boundary::Form
            }
            "@skate.http" => Boundary::Json,
            // A WebSocket's and a group's `sendJson` write JSON.
            "@skate.http.websocket" | "@skate.http.groups" => Boundary::Json,
            // A profile's parameters arrive typed and nested, as JSON
            // does; environment variables are flat text.
            "@skate.process" if def.name.starts_with("ProfileParameters.") => Boundary::Json,
            // A `Shared` value is kept in memory, frozen, as a top-level
            // constant is: no format, so any `Data`.
            "@skate.process" if def.name.starts_with("Environment.") => Boundary::Environment,
            "@skate.process" => Boundary::Any,
            "@skate.redis" => Boundary::Redis,
            "@skate.toml" => Boundary::Toml,
            _ => Boundary::Any,
        }
    }

    /// Keeps the type a program reads its profile parameters into, so
    /// `skate check` can read every profile's table against it. A type
    /// variable is left to the decoder, which refuses at load what it
    /// can't read.
    pub(super) fn note_profile_decode(
        &mut self,
        ty: TypeId,
        def: DefId,
        file: FileId,
        argument: Option<&SyntaxNode>,
    ) {
        let callee = self.analysis.def(def);
        let is_decode = callee.name == "ProfileParameters.decode"
            && self.program.info(callee.file).module == "@skate.process"
            && self.program.info(callee.file).is_std;
        if !is_decode || self.program.info(file).is_std || self.sig.types.involves_error(ty) {
            return;
        }
        if self.sig.types.param_inside(ty).is_some() {
            return;
        }
        let Some(argument) = argument else {
            return;
        };
        if let Some(field) = self.secret_field(ty, &mut Vec::new()) {
            let shown = self.sig.types.display(ty);
            self.analysis
                .diagnostics
                .push(crate::check_errors::secret_parameter(
                    file,
                    trimmed_range(argument),
                    &shown,
                    &field,
                ));
            return;
        }
        self.analysis.profile_decodes.push(crate::ProfileDecode {
            ty,
            file,
            range: trimmed_range(argument),
        });
    }

    /// The path to the first field of `ty` that holds a `Secret`, looking
    /// through arrays, unions and nested records.
    fn secret_field(
        &mut self,
        ty: TypeId,
        seen: &mut Vec<crate::types::TypeDeclId>,
    ) -> Option<String> {
        let mut found = None;
        for member in self.sig.types.members(ty) {
            let kind = self.sig.types.kind(member).clone();
            match kind {
                TypeKind::Named(decl, _) if Some(decl) == self.sig.types.secret_decl => {
                    return Some(String::new());
                }
                TypeKind::Array(item) => found = self.secret_field(item, seen),
                TypeKind::Named(decl, _) if seen.contains(&decl) => {}
                TypeKind::Record(_) | TypeKind::Named(..) => {
                    if let TypeKind::Named(decl, _) = kind {
                        seen.push(decl);
                    }
                    for field in self.sig.types.fields(member).unwrap_or_default() {
                        if let Some(inner) = self.secret_field(field.ty, seen) {
                            return Some(if inner.is_empty() {
                                field.name
                            } else {
                                format!("{}.{inner}", field.name)
                            });
                        }
                    }
                }
                _ => {}
            }
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// What keeps a type from being read out of environment variables,
    /// for `Environment.decode`: each field has to be one piece of text
    /// or something read from one. A type variable isn't looked into: a
    /// generic function can pass any type along, and the decoder refuses
    /// it by name when it arrives.
    pub(super) fn not_a_variable(&mut self, ty: TypeId, def: DefId) -> Option<NotAVariable> {
        if self.boundary(def) != Boundary::Environment {
            return None;
        }
        if matches!(
            self.sig.types.kind(ty),
            TypeKind::Param(_) | TypeKind::TypeArg(_) | TypeKind::Error
        ) {
            return None;
        }
        let shown = self.sig.types.display(ty);
        let is_record = matches!(
            self.sig.types.kind(ty),
            TypeKind::Record(_) | TypeKind::Named(..)
        );
        let fields = is_record.then(|| self.sig.types.fields(ty)).flatten();
        let Some(fields) = fields else {
            return Some(NotAVariable::NotARecord { shown });
        };
        let declared = match *self.sig.types.kind(ty) {
            TypeKind::Named(decl, _) => {
                let decl = self.sig.types.decl(decl);
                Some((decl.file, decl.name_range.clone()))
            }
            _ => None,
        };
        let null = self.sig.types.null;
        for field in fields {
            let members = self.sig.types.members(field.ty);
            let optional = members.contains(&null);
            for member in members {
                let kind = self.sig.types.kind(member).clone();
                let opaque_or_json = matches!(kind, TypeKind::Named(decl, _)
                    if self.sig.types.decl(decl).opaque.is_some()
                        || Some(decl) == self.sig.types.json_decl);
                let of = FieldOf {
                    settings: shown.clone(),
                    declared: declared.clone(),
                    field: field.name.clone(),
                    shown: self.sig.types.display(field.ty),
                    optional,
                };
                match kind {
                    TypeKind::Array(_) => return Some(NotAVariable::List(of)),
                    TypeKind::Record(_) | TypeKind::Named(..) if !opaque_or_json => {
                        let inner = self
                            .sig
                            .types
                            .fields(member)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|inner| (inner.name, self.sig.types.display(inner.ty)))
                            .collect();
                        return Some(NotAVariable::Nested(of, inner));
                    }
                    _ => {}
                }
            }
        }
        None
    }

    /// Whether the standard library has a codec for this type at this
    /// boundary, which is what lets a value of it be *read* without its
    /// own constructor: the codec builds it, so opacity is kept.
    fn has_codec(&self, decl: crate::types::TypeDeclId, boundary: Boundary) -> bool {
        // A span: ISO 8601 out, both text forms in, in JSON (and so in
        // `skate.toml`'s parameters, read as JSON). SQL has no portable
        // column type for one yet; a form or an environment variable
        // would be text, but no codec reaches them yet.
        // A TOML file writes a span as text too (`timeout = '30s'`).
        if Some(decl) == self.sig.types.duration_decl {
            return matches!(boundary, Boundary::Json | Boundary::Toml);
        }
        if Some(decl) != self.sig.types.timestamp_decl {
            return false;
        }
        match boundary {
            // RFC 3339 out, the accepted forms in.
            Boundary::Json => true,
            // The database's own form out, its columns in.
            Boundary::Sql => true,
            // `<input type="datetime-local" />` sends `2026-11-01T12:34`:
            // no seconds and no offset, so reading one means deciding
            // what a browser meant by it. Undecided, so unread.
            Boundary::Form => false,
            // An environment variable holding an instant would be RFC
            // 3339, which the accept side already reads -- but the
            // decoder reaches a codec by boundary, and this one has
            // none yet. Refusing says so with a fix; accepting would
            // build a `Timestamp` the codec never saw.
            Boundary::Environment => false,
            // A reply holds only the number; its unit is the command's.
            Boundary::Redis => false,
            // An offset date-time in, or text as JSON's; nothing out yet.
            Boundary::Toml => true,
            Boundary::Any => false,
        }
    }

    /// What keeps a type from being plain data, if anything: the part
    /// that's a function or a handle, with the field it's in.
    ///
    /// `constructing` says which way the data is going. Writing a value
    /// out only reads it, so an opaque type is fine -- what reaches the
    /// wire is what it holds. Reading one *builds* a value, and an
    /// opaque type can only be built by the file that declares it, so
    /// decoding would hand back one that never went through its
    /// constructor: `skate check` clean, and an invalid value in the
    /// program. That is the split the `Data` row couldn't make.
    pub(super) fn not_data(
        &mut self,
        ty: TypeId,
        constructing: bool,
        boundary: Boundary,
    ) -> Option<String> {
        self.not_data_inner(ty, &mut Vec::new(), "", constructing, boundary)
    }

    fn not_data_inner(
        &mut self,
        ty: TypeId,
        seen: &mut Vec<crate::types::TypeDeclId>,
        path: &str,
        constructing: bool,
        boundary: Boundary,
    ) -> Option<String> {
        let at = |what: String| {
            if path.is_empty() {
                what
            } else {
                format!("`{path}` is {what}")
            }
        };
        match self.sig.types.kind(ty).clone() {
            TypeKind::Error
            | TypeKind::Null
            | TypeKind::Bool
            | TypeKind::Int(_)
            | TypeKind::Float(_)
            | TypeKind::Decimal
            | TypeKind::Literal(_)
            | TypeKind::Never => None,
            TypeKind::Text(params) if params == self.sig.types.empty_record => None,
            TypeKind::Array(item) => {
                self.not_data_inner(item, seen, &format!("{path}[]"), constructing, boundary)
            }
            TypeKind::Union(items) => items
                .iter()
                .find_map(|&item| self.not_data_inner(item, seen, path, constructing, boundary)),
            TypeKind::Param(param) => {
                let bound = self.sig.types.bounds.get(&param).copied();
                match bound.map(|b| self.sig.types.kind(b).clone()) {
                    Some(TypeKind::Data) => None,
                    _ => {
                        let shown = self.sig.types.display(ty);
                        Some(at(format!(
                            "`{shown}`, which isn't declared `extends Data`"
                        )))
                    }
                }
            }
            // A reply has no JSON in it: a value stored as JSON is text,
            // read as a `string` and then decoded, each step written.
            TypeKind::Named(decl, _)
                if Some(decl) == self.sig.types.json_decl && boundary == Boundary::Redis =>
            {
                Some(at(
                    "a `Json`, which can't be read from a Redis reply: a value stored as JSON is text"
                        .to_string(),
                ))
            }
            // TOML has dates and times, which no `Json` can hold.
            TypeKind::Named(decl, _)
                if Some(decl) == self.sig.types.json_decl && boundary == Boundary::Toml =>
            {
                Some(at(
                    "a `Json`, which can't be read from TOML: TOML has dates and times JSON can't hold"
                        .to_string(),
                ))
            }
            TypeKind::Named(decl, _) if Some(decl) == self.sig.types.json_decl => None,
            // A file a form sends, as a part of its own: a form's reader
            // builds one and its writer sends one. No other format has a
            // place for its `bytes`.
            TypeKind::Named(decl, _) if Some(decl) == self.sig.types.form_file_decl => {
                (boundary != Boundary::Form).then(|| {
                    at("a `FormFile`, a file a form sends, which only `decodeForm` reads and `setForm` writes: no other format has a place for its `bytes`".to_string())
                })
            }
            // A secret is read like what it holds, and wrapped; it's
            // never written out, at any boundary.
            TypeKind::Named(decl, args) if Some(decl) == self.sig.types.secret_decl => {
                if constructing {
                    let inner = args.first().copied()?;
                    return self.not_data_inner(inner, seen, path, constructing, boundary);
                }
                Some(at(
                    "a `Secret`, which is never written out: write `.reveal()` where the value has to leave it".to_string(),
                ))
            }
            // A `Timestamp` is *not* exempted here yet, deliberately.
            // Exempting it makes `Json.encode` accept one and write the
            // microseconds it holds, because `encode` is driven by the
            // runtime value and an opaque type's value is indis-
            // tinguishable from its representation. Until a codec can
            // be told what a value *is*, refusing is the honest answer:
            // a refusal is a diagnostic, a number on the wire is a
            // silent wrong answer. See `Types::timestamp_decl`.
            // `type Database = native;`: the runtime makes its values, so
            // it has no fields of its own. Its empty field list would
            // otherwise read exactly like a record that declares none,
            // and nothing would disqualify it.
            // `type Timestamp = opaque(s64);`: what it holds is what
            // crosses the boundary, so writing one out is fine. Reading
            // one back would build it without its constructor, which is
            // the one thing opacity exists to prevent.
            TypeKind::Named(decl, _) if self.sig.types.decl(decl).opaque.is_some() => {
                let representation = self.sig.types.representation(ty)?;
                if !constructing {
                    // Named as itself when what it holds can't cross:
                    // the reader wrote `IpAddress`, and the `bytes`
                    // inside, with `bytes`' own fix, is hidden from them.
                    return self
                        .not_data_inner(representation, seen, "", constructing, boundary)
                        .map(|_| {
                            let name = self.sig.types.decl(decl).name.clone();
                            let article = if name.starts_with(['A', 'E', 'I', 'O', 'U']) {
                                "an"
                            } else {
                                "a"
                            };
                            at(format!(
                                "{article} `{name}`, which isn't plain data: what it holds is hidden in its own file"
                            ))
                        });
                }
                // A type the standard library has a codec for at this
                // boundary is *read by the codec*, not built field by
                // field, so nothing is made without going through the
                // type's own functions -- which is what the decision *An
                // opaque type's decode door* allows. Every other opaque
                // type is refused, and so is this one at a boundary whose
                // codec doesn't exist.
                if self.has_codec(decl, boundary) {
                    return None;
                }
                // Redis sends an instant or a span as a bare number,
                // and the command, not the reply, says its unit.
                if boundary == Boundary::Redis
                    && (Some(decl) == self.sig.types.duration_decl
                        || Some(decl) == self.sig.types.timestamp_decl)
                {
                    let shown = self.sig.types.decl(decl).name.clone();
                    let (from, command) = if Some(decl) == self.sig.types.timestamp_decl {
                        ("fromSeconds", "EXPIRETIME")
                    } else {
                        ("fromMilliseconds", "PTTL")
                    };
                    return Some(at(format!(
                        "a `{shown}`, which can't be read from a Redis reply: a reply holds only the number, and the command says its unit, as `{shown}.{from}` reads `{command}`'s"
                    )));
                }
                if Some(decl) == self.sig.types.duration_decl {
                    let shown = self.sig.types.decl(decl).name.clone();
                    let why = match boundary {
                        Boundary::Sql => {
                            "a database column yet: SQL has no portable type for a span (SQLite has none), so store a count, such as `duration.toSeconds()`, and read it back with `Duration.fromSeconds`"
                        }
                        _ => "here yet, only from JSON and `skate.toml`: read the field as a `string` and pass it to `Duration.parse`",
                    };
                    return Some(at(format!("a `{shown}`, which can't be read from {why}")));
                }
                if Some(decl) == self.sig.types.timestamp_decl {
                    let shown = self.sig.types.decl(decl).name.clone();
                    let why = if boundary == Boundary::Form {
                        "a form yet: a `datetime-local` field sends `2026-11-01T12:34`, with no seconds and no offset"
                    } else {
                        "an environment variable yet"
                    };
                    return Some(at(format!(
                        "a `{shown}`, which can't be read from {why}, so read the field as a `string` and pass it to `{shown}.parse`"
                    )));
                }
                let shown = self.sig.types.decl(decl).name.clone();
                Some(at(format!(
                    "an opaque type, `{shown}`: only the file that declares it can build one, so decoding would make a `{shown}` that never went through its own functions"
                )))
            }
            TypeKind::Named(decl, _) if self.sig.types.decl(decl).native => {
                let shown = self.sig.types.decl(decl).name.clone();
                Some(at(format!(
                    "a `{shown}`, which is built into Skate and has no fields of its own, so there's nothing to write"
                )))
            }
            TypeKind::Record(_) | TypeKind::Named(..) => {
                let prefix = match self.sig.types.kind(ty) {
                    TypeKind::Named(decl, _) => {
                        if seen.contains(decl) {
                            return None;
                        }
                        seen.push(*decl);
                        // Writing a private member out would publish
                        // what its file hides; reading one builds the
                        // value, which only that file does.
                        let hidden = self.hidden_members(*decl);
                        if let Some(first) = hidden.first() {
                            return Some(at(format!(
                                "a type whose `{first}` is private to its own file, so only that file writes one out or reads one in"
                            )));
                        }
                        self.sig.types.decl(*decl).name.clone()
                    }
                    _ => path.to_string(),
                };
                let fields = self.sig.types.fields(ty).unwrap_or_default();
                fields.iter().find_map(|f| {
                    let field_path = if prefix.is_empty() {
                        f.name.clone()
                    } else {
                        format!("{prefix}.{}", f.name)
                    };
                    self.not_data_inner(f.ty, seen, &field_path, constructing, boundary)
                })
            }
            // A JSON object is a `Map` with `string` keys, so JSON reads
            // and writes one. No other format has a form for it: a form
            // or an environment variable has names known in advance, a
            // column holds one value, and a program's own `extends Data`
            // could pass it on to any of them.
            TypeKind::Map(key, value) => {
                let key_shown = self.sig.types.display(key);
                let string_keys =
                    matches!(self.sig.types.kind(key), TypeKind::Text(p) if *p == self.sig.types.empty_record);
                match boundary {
                    Boundary::Redis => self
                        .not_data_inner(key, seen, &format!("{path}[…]"), constructing, boundary)
                        .or_else(|| {
                            self.not_data_inner(
                                value,
                                seen,
                                &format!("{path}[…]"),
                                constructing,
                                boundary,
                            )
                        }),
                    Boundary::Json | Boundary::Toml if string_keys => self.not_data_inner(
                        value,
                        seen,
                        &format!("{path}[…]"),
                        constructing,
                        boundary,
                    ),
                    Boundary::Json => Some(at(format!(
                        "a `Map` with `{key_shown}` keys, and JSON names an object's members with strings"
                    ))),
                    Boundary::Toml => Some(at(format!(
                        "a `Map` with `{key_shown}` keys, and TOML names a table's keys with strings"
                    ))),
                    Boundary::Sql => Some(at(
                        "a `Map`, which a database column can't hold".to_string(),
                    )),
                    Boundary::Form | Boundary::Environment => {
                        let source = if boundary == Boundary::Form {
                            "a form"
                        } else {
                            "environment variables"
                        };
                        Some(at(format!(
                            "a `Map`, which can't be read from {source}: the names to read are a record type's fields"
                        )))
                    }
                    Boundary::Any => Some(at(
                        "a `Map`, which is plain data only to JSON's and TOML's own functions".to_string(),
                    )),
                }
            }
            // A database has a binary column (a BLOB), so a row's
            // `bytes` field reads one byte for byte, as a Redis reply's
            // bulk string does.
            TypeKind::Bytes if matches!(boundary, Boundary::Sql | Boundary::Redis) => None,
            // A reply's sets and maps are its own: `SMEMBERS`, `HGETALL`.
            TypeKind::Set(item) if boundary == Boundary::Redis => {
                self.not_data_inner(item, seen, &format!("{path}[]"), constructing, boundary)
            }
            // `bytes` is deliberately not plain data elsewhere: JSON has
            // no byte type, so allowing it would silently choose an
            // encoding.
            TypeKind::Bytes if boundary == Boundary::Toml => Some(at(
                "`bytes`, which can't be read from TOML: TOML has no byte type"
                    .to_string(),
            )),
            TypeKind::Bytes => Some(at(
                "`bytes`, which isn't plain data: JSON has no byte type, so the encoding is written out (`data.toBase64()`)"
                    .to_string(),
            )),
            _ => {
                let shown = self.sig.types.display(ty);
                let what = match self.sig.types.kind(ty) {
                    TypeKind::Function(_) => format!("a function, `{shown}`"),
                    _ => format!("`{shown}`, which isn't plain data"),
                };
                Some(at(what))
            }
        }
    }
}

/// The record type that starts a type argument written without `type`:
/// the braces of `{ id: integer }[]` or `{ id: integer } | null`.
fn unmarked_record_type(arg: &SyntaxNode) -> Option<SyntaxNode> {
    if arg.kind() != TYPE_ARG_EXPR
        || arg
            .children_with_tokens()
            .any(|child| child.kind() == TYPE_KW)
    {
        return None;
    }
    let mut ty = arg.children().find(|c| c.kind().is_type())?;
    loop {
        match ty.kind() {
            RECORD_TYPE => return Some(ty),
            ARRAY_TYPE | UNION_TYPE => ty = ty.children().find(|c| c.kind().is_type())?,
            _ => return None,
        }
    }
}
