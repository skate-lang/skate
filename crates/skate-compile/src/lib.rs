//! Compiles the checked IR to bytecode.
//!
//! [`compile`] takes an analysed program and produces [`Code`]: every
//! function lowered to instructions, and the tables they use (record
//! layouts, field names, constants, trace sites, dispatch tables).
//!
//! Generic bodies stay polymorphic: they run on tagged values. Only
//! functions with explicit type parameters (`$Row: type`) are
//! instantiated, once per list of types they're called with, so a type
//! built from a parameter (`$Row[]`) is a constant in each instance. The
//! instances are found from the roots (every function without type
//! parameters) through a worklist.

mod emit;
mod liveness;

use std::collections::HashMap;

use skate_bytecode::{
    Code, Constant, Dispatch, FieldId, Function, FunctionId, Global, HookTable, KnownErrors,
    Layout, Location, Native, Signature, Tag, TypeDesc, Width,
};
use skate_diagnostics::FileId;
use skate_semantics::ir::{self, Module};
use skate_semantics::types::{FloatKind, IntKind, Lit, TypeDeclId, TypeId, TypeKind, Types};
use skate_semantics::{Analysis, Program};

/// How to compile.
#[derive(Debug, Clone)]
pub struct Options {
    /// Move a local into another register at its last use instead of
    /// copying it, so a value changed in a loop stays unique. Off only to
    /// measure what it does, or to rule it out when chasing a bug.
    pub moves: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { moves: true }
    }
}

/// Compiles an analysed program. The analysis must have no errors: a
/// function the checker poisoned compiles to a single `Unreachable`.
pub fn compile(program: &Program, analysis: &Analysis, options: &Options) -> Code {
    let mut compiler = Compiler {
        program,
        module: &analysis.module,
        types: analysis.types.clone(),
        options: options.clone(),
        code: Code::default(),
        files: HashMap::new(),
        field_ids: HashMap::new(),
        shapes: HashMap::new(),
        natives: HashMap::new(),
        hook_ids: HashMap::new(),
        ids: HashMap::new(),
        instances: HashMap::new(),
        lambda_instances: HashMap::new(),
        worklist: Vec::new(),
    };
    compiler.run();
    compiler.code
}

/// The types an instance's type parameters stand for.
pub(crate) type Substitution = HashMap<skate_semantics::types::TypeParamId, TypeDesc>;

pub(crate) struct Compiler<'a> {
    program: &'a Program,
    module: &'a Module,
    /// A copy, so field types can be substituted.
    types: Types,
    options: Options,
    code: Code,
    files: HashMap<FileId, u32>,
    field_ids: HashMap<String, FieldId>,
    /// Anonymous shapes by their field names (sorted).
    shapes: HashMap<Vec<String>, Tag>,
    natives: HashMap<String, u16>,
    hook_ids: HashMap<String, u16>,
    /// Functions without type parameters: compiled once.
    ids: HashMap<ir::FunctionId, FunctionId>,
    /// Instances of functions with type parameters, by the types.
    instances: HashMap<(ir::FunctionId, Vec<TypeDesc>), FunctionId>,
    /// A lambda made inside an instance, compiled with that instance's
    /// types: a closure in `reader<Order>` that calls `Json.decode($Data,
    /// …)` decodes an `Order`. Keyed by the lambda and the types.
    lambda_instances: HashMap<(ir::FunctionId, Vec<(u32, TypeDesc)>), FunctionId>,
    worklist: Vec<(ir::FunctionId, Substitution, FunctionId)>,
}

impl<'a> Compiler<'a> {
    fn run(&mut self) {
        self.layouts();
        self.code.errors = KnownErrors {
            out_of_range: self.std_tag("OutOfRange"),
            missing_key: self.std_tag("MissingKey"),
            index_out_of_range: self.std_tag("IndexOutOfRange"),
            // Dispatch tables keep the IR's order.
            message: self
                .module
                .error_message
                .map(|r| skate_bytecode::RequirementId(r.0 as u16)),
        };
        self.code.announcements = self.module.announcements.clone();
        self.code.embedded = self
            .module
            .embedded
            .iter()
            .map(|file| skate_bytecode::EmbeddedFile {
                written: file.written.clone(),
                path: file.path.clone(),
                package: file.package.clone(),
                hash: file.hash,
                contents: file.contents.clone(),
            })
            .collect();
        self.code.std_types = self
            .types
            .decls()
            .filter(|(_, d)| self.program.info(d.file).is_std)
            .map(|(id, d)| (d.name.clone(), tag(id)))
            .collect();
        // Ids first, so calls can refer to functions compiled later.
        let module = self.module;
        for (i, function) in module.functions.iter().enumerate() {
            let fid = ir::FunctionId(i as u32);
            if self.takes_types(function) && !function.native {
                continue;
            }
            let id = self.placeholder(
                function.name.clone(),
                module.symbol(fid).to_string(),
                function.file,
            );
            self.ids.insert(fid, id);
            self.worklist.push((fid, Substitution::new(), id));
        }
        self.field_types();
        for global in &module.globals {
            let init = self.ids[&global.init];
            self.code.globals.push(Global {
                name: global.name.clone(),
                init,
                result: matches!(self.types.kind(global.ty), TypeKind::Result(..)),
            });
        }
        let module = self.module;
        while let Some((fid, substitution, id)) = self.worklist.pop() {
            let function = &module.functions[fid.0 as usize];
            let symbol = module.symbol(fid).to_string();
            let mut compiled = emit::function(self, function, &symbol, &substitution);
            // An instance keeps the name and symbol with its types.
            compiled.name = std::mem::take(&mut self.code.functions[id.0 as usize].name);
            compiled.symbol = std::mem::take(&mut self.code.functions[id.0 as usize].symbol);
            self.code.functions[id.0 as usize] = compiled;
        }
        // A top-level `try` leaves a constant's initialiser with the
        // failure, which stops the load: what it returns is a `Result`
        // whatever the constant's type.
        for global in &self.code.globals {
            if !global.result {
                let signature = &mut self.code.functions[global.init.0 as usize].signature;
                let ret = std::mem::take(&mut signature.ret);
                signature.ret =
                    TypeDesc::Result(Box::new(ret), Box::new(TypeDesc::Var("$Error".to_string())));
            }
        }
        for &(file, function) in &module.test_top_levels {
            let file = self.file(file);
            self.code.test_files.push((file, self.ids[&function]));
        }
        for &(decl, index, function) in &module.gates {
            if let Some(&id) = self.ids.get(&function) {
                self.code.layouts[decl.0 as usize]
                    .gates
                    .push((index as u16, id));
            }
        }
        // Each type's defaults, its inherited ones included, for the
        // decoders: a field whose key is absent takes its default.
        let decls: Vec<_> = self.types.decls().map(|(id, d)| (id, d.clone())).collect();
        for (id, decl) in decls {
            for (index, field) in decl.fields.iter().enumerate() {
                if let Some(id_) = self.field_default_id(field) {
                    self.code.layouts[id.0 as usize]
                        .defaults
                        .push((index as u16, id_));
                }
            }
        }
        for dispatch in &module.dispatch {
            let table = dispatch
                .table
                .iter()
                .filter_map(|(decl, f)| Some((tag(*decl), *self.ids.get(f)?)))
                .collect();
            self.code.requirements.push(Dispatch {
                name: dispatch.name.clone(),
                table,
            });
        }
    }

    /// The compiled function computing a field's default, when it has
    /// one that was lowered.
    fn field_default_id(&self, field: &skate_semantics::types::Field) -> Option<FunctionId> {
        let function = self.module.field_default(field.default?)?;
        self.ids.get(&function).copied()
    }

    /// A function's slot, filled in when it's compiled.
    fn placeholder(&mut self, name: String, symbol: String, file: FileId) -> FunctionId {
        let file = self.file(file);
        let id = FunctionId(self.code.functions.len() as u32);
        self.code.functions.push(Function {
            name,
            symbol,
            file,
            params: 0,
            captures: 0,
            frame_size: 0,
            signature: Signature::default(),
            mutable_self: false,
            ops: Vec::new(),
            source_map: Vec::new(),
            consts: 0..0,
            sites: 0..0,
            native: None,
            not_compiled: true,
            register_names: Vec::new(),
        });
        id
    }

    fn takes_types(&self, function: &ir::Function) -> bool {
        function.params.iter().any(|p| {
            matches!(
                self.types.kind(function.locals[p.0 as usize].ty),
                TypeKind::TypeArg(_)
            )
        })
    }

    /// The compiled function a call reaches: the function itself, or its
    /// instance for the types passed (found or queued).
    pub(crate) fn callee(&mut self, fid: ir::FunctionId, type_args: Vec<TypeDesc>) -> FunctionId {
        if let Some(&id) = self.ids.get(&fid) {
            return id;
        }
        let key = (fid, type_args);
        if let Some(&id) = self.instances.get(&key) {
            return id;
        }
        let module = self.module;
        let function = &module.functions[fid.0 as usize];
        let params: Vec<_> = function
            .params
            .iter()
            .filter_map(
                |p| match self.types.kind(function.locals[p.0 as usize].ty) {
                    TypeKind::TypeArg(var) => Some(*var),
                    _ => None,
                },
            )
            .collect();
        let shown: Vec<String> = key.1.iter().map(|t| self.describe(t)).collect();
        // A default argument of a generic function is compiled as an
        // instance with no types of its own: it's named as the function
        // is, without an empty `<>`.
        let shown = if shown.is_empty() {
            String::new()
        } else {
            format!("<{}>", shown.join(", "))
        };
        let name = format!("{}{shown}", function.name);
        let symbol = format!("{}{shown}", module.symbol(fid));
        let substitution: Substitution = params.into_iter().zip(key.1.iter().cloned()).collect();
        let id = self.placeholder(name, symbol, function.file);
        self.instances.insert(key, id);
        self.worklist.push((fid, substitution, id));
        id
    }

    /// The compiled lambda a closure made inside an instance reaches: the
    /// lambda itself outside one, else an instance of it with the
    /// enclosing instance's types (found or queued), so a type variable
    /// it uses as a type is the one the instance was made for.
    pub(crate) fn lambda(
        &mut self,
        fid: ir::FunctionId,
        substitution: &Substitution,
    ) -> FunctionId {
        if substitution.is_empty() {
            return self.callee(fid, Vec::new());
        }
        let mut types: Vec<(u32, TypeDesc)> = substitution
            .iter()
            .map(|(var, ty)| (var.0, ty.clone()))
            .collect();
        types.sort_by_key(|(var, _)| *var);
        let key = (fid, types);
        if let Some(&id) = self.lambda_instances.get(&key) {
            return id;
        }
        let module = self.module;
        let function = &module.functions[fid.0 as usize];
        let shown: Vec<String> = key.1.iter().map(|(_, t)| self.describe(t)).collect();
        let shown = format!("<{}>", shown.join(", "));
        let name = format!("{}{shown}", function.name);
        let symbol = format!("{}{shown}", module.symbol(fid));
        let id = self.placeholder(name, symbol, function.file);
        self.lambda_instances.insert(key, id);
        self.worklist.push((fid, substitution.clone(), id));
        id
    }

    fn describe(&self, ty: &TypeDesc) -> String {
        match ty {
            // With its arguments, or its fields' types for a shape, so
            // two instances never share a name.
            TypeDesc::Record { .. } => skate_bytecode::type_text(&self.code, ty),
            TypeDesc::Array(item) => format!("{}[]", self.describe(item)),
            TypeDesc::Union(members) => members
                .iter()
                .map(|m| self.describe(m))
                .collect::<Vec<_>>()
                .join(" | "),
            TypeDesc::String => "string".to_string(),
            TypeDesc::Bool => "boolean".to_string(),
            TypeDesc::Null => "null".to_string(),
            TypeDesc::Decimal => "decimal".to_string(),
            TypeDesc::Int(w) | TypeDesc::Float(w) => width_name(*w),
            other => format!("{other:?}"),
        }
    }

    pub(crate) fn file(&mut self, file: FileId) -> u32 {
        if let Some(&index) = self.files.get(&file) {
            return index;
        }
        let index = self.code.files.len() as u32;
        self.code
            .files
            .push(self.program.files.get(file).name.clone());
        let info = self.program.info(file);
        self.code.origins.push(match &info.package {
            _ if info.is_std => skate_bytecode::Origin::Std,
            Some(package) => skate_bytecode::Origin::Package(package.clone()),
            None => skate_bytecode::Origin::App,
        });
        self.files.insert(file, index);
        index
    }

    /// Where a span starts, for trace sites and source maps.
    pub(crate) fn location(&mut self, span: ir::SpanId, function: &str) -> Location {
        let (file, range) = self.module.span(span).clone();
        let position = self.program.files.get(file).position(range.start);
        Location {
            file: self.file(file),
            line: position.line as u32,
            column: position.column as u32,
            function: function.to_string(),
        }
    }

    pub(crate) fn field(&mut self, name: &str) -> FieldId {
        if let Some(&id) = self.field_ids.get(name) {
            return id;
        }
        let id = FieldId(self.code.fields.len() as u16);
        self.code.fields.push(name.to_string());
        self.field_ids.insert(name.to_string(), id);
        id
    }

    /// A native's id, its entry made with `signature` the first time.
    pub(crate) fn native(
        &mut self,
        name: &str,
        signature: impl FnOnce(&mut Self) -> Signature,
    ) -> u16 {
        if let Some(&id) = self.natives.get(name) {
            return id;
        }
        let signature = signature(self);
        let id = self.code.natives.len() as u16;
        self.code.natives.push(Native {
            name: name.to_string(),
            signature,
        });
        self.natives.insert(name.to_string(), id);
        id
    }

    /// One of the language's own natives, which no `native` declaration
    /// describes: the signature is written here. What it takes is
    /// whatever the operation is lowered from, so a type the checker
    /// had there and the native doesn't care about is a `Var`.
    pub(crate) fn builtin_native(&mut self, name: &str) -> u16 {
        self.native(name, |c| {
            let any = |name: &str| TypeDesc::Var(name.to_string());
            let boxed = |ty: TypeDesc| Box::new(ty);
            let item = || boxed(any("$Item"));
            let (params, ret) = match name {
                "iterate" => (vec![any("$Items")], TypeDesc::Iterator(item())),
                "iterator_done" => (vec![TypeDesc::Iterator(item())], TypeDesc::Bool),
                "iterator_next" => (vec![TypeDesc::Iterator(item())], any("$Item")),
                "map_entries" => (
                    vec![
                        TypeDesc::Map(boxed(any("$Key")), boxed(any("$Value"))),
                        TypeDesc::Type(boxed(any("$Entry"))),
                    ],
                    TypeDesc::Iterator(boxed(any("$Entry"))),
                ),
                "map_from_record" => (
                    vec![any("$Record"), TypeDesc::Type(boxed(any("$Record")))],
                    TypeDesc::Map(boxed(TypeDesc::String), boxed(any("$Value"))),
                ),
                "set_from" => (vec![any("$Items")], TypeDesc::Set(item())),
                "bytes_from_text" => (vec![TypeDesc::String], TypeDesc::Bytes),
                "text_from_bytes" => {
                    let error = match c.std_tag("InvalidUtf8") {
                        Some(tag) => TypeDesc::Record {
                            tag,
                            args: Vec::new(),
                            defaults: Vec::new(),
                        },
                        None => any("InvalidUtf8"),
                    };
                    (
                        vec![TypeDesc::Bytes],
                        TypeDesc::Result(boxed(TypeDesc::String), boxed(error)),
                    )
                }
                "template_join" => (
                    vec![TypeDesc::Array(boxed(any("$Template"))), TypeDesc::String],
                    any("$Template"),
                ),
                "sql_join" => (
                    vec![TypeDesc::Array(boxed(any("Sql"))), any("Sql")],
                    any("Sql"),
                ),
                "shape_test" => (
                    vec![any("$Value"), TypeDesc::Type(boxed(any("$Shape")))],
                    TypeDesc::Bool,
                ),
                "shape_read" => (
                    vec![any("$Value"), TypeDesc::Type(boxed(any("$Shape")))],
                    any("$Shape"),
                ),
                other => unreachable!("`{other}` is one of the language's own natives"),
            };
            Signature {
                params,
                captures: Vec::new(),
                ret,
            }
        })
    }

    /// The table a `CallHook` of this name dispatches through.
    pub(crate) fn hook(&mut self, name: &str) -> u16 {
        if let Some(&id) = self.hook_ids.get(name) {
            return id;
        }
        let table: Vec<(Tag, FunctionId)> = self
            .module
            .operator_hooks
            .iter()
            .filter(|h| h.name == name)
            .filter_map(|h| Some((tag(h.decl), *self.ids.get(&h.function)?)))
            .collect();
        let id = self.code.hooks.len() as u16;
        self.code.hooks.push(HookTable {
            name: name.to_string(),
            table,
        });
        self.hook_ids.insert(name.to_string(), id);
        id
    }

    /// The entry of the HTML slot table for `slot`.
    pub(crate) fn slot(&mut self, slot: &ir::Slot) -> u16 {
        if let Some(index) = self.code.slots.iter().position(|s| s == slot) {
            return index as u16;
        }
        self.code.slots.push(slot.clone());
        (self.code.slots.len() - 1) as u16
    }

    // ---- types ----

    fn layouts(&mut self) {
        let decls: Vec<_> = self.types.decls().map(|(id, d)| (id, d.clone())).collect();
        for (_, decl) in &decls {
            let fields = decl.fields.iter().map(|f| self.field(&f.name)).collect();
            self.code.layouts.push(Layout {
                name: decl.name.clone(),
                fields,
                ancestors: decl.ancestors.iter().map(|&a| tag(a)).collect(),
                field_types: Vec::new(),
                named: true,
                opaque: None,
                gates: Vec::new(),
                defaults: Vec::new(),
            });
        }
        // The empty record always has a layout: the runtime fills a
        // request's `params` with one when no route has matched it.
        let empty = self.types.empty_record;
        self.shape(empty);
    }

    /// Each named layout's field types. They refer to other layouts, so
    /// they come after every layout exists; and a record type with no
    /// name inside one carries its defaults' functions, so they come
    /// after every function has its id.
    fn field_types(&mut self) {
        let decls: Vec<_> = self.types.decls().map(|(id, d)| (id, d.clone())).collect();
        for (id, decl) in &decls {
            let params: Substitution = decl
                .params
                .iter()
                .enumerate()
                .map(|(i, &p)| (p, TypeDesc::Param(i as u16)))
                .collect();
            let field_types = decl
                .fields
                .iter()
                .map(|f| self.type_desc(f.ty, &params))
                .collect();
            let opaque = decl.opaque.map(|hidden| self.type_desc(hidden, &params));
            let layout = &mut self.code.layouts[id.0 as usize];
            layout.field_types = field_types;
            layout.opaque = opaque;
        }
    }

    fn std_tag(&self, name: &str) -> Option<Tag> {
        self.types
            .decls()
            .find(|(_, d)| d.name == name && self.program.info(d.file).is_std)
            .map(|(id, _)| tag(id))
    }

    /// The layout of an anonymous record type with these fields.
    ///
    /// One layout serves every shape with these field names, whatever
    /// the fields' types: `{ id: 1 }` and a decoded `{ id: string }` are
    /// both `{ id }`. So the layout's field types are parameters, as a
    /// generic record's are, and each descriptor of a shape carries its
    /// own as the arguments ([`Self::type_desc`]). The layout used to
    /// keep the types of whichever shape came first, and a decode into
    /// another read its fields as those.
    pub(crate) fn shape(&mut self, ty: TypeId) -> Tag {
        let fields = match self.types.kind(ty) {
            TypeKind::Record(fields) => fields.clone(),
            _ => Vec::new(),
        };
        let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
        if let Some(&tag) = self.shapes.get(&names) {
            return tag;
        }
        let tag = Tag(self.code.layouts.len() as u16);
        let field_ids = names.iter().map(|n| self.field(n)).collect();
        self.code.layouts.push(Layout {
            name: self.types.display(ty),
            fields: field_ids,
            ancestors: vec![tag],
            field_types: Vec::new(),
            named: false,
            opaque: None,
            gates: Vec::new(),
            defaults: Vec::new(),
        });
        self.shapes.insert(names, tag);
        self.code.layouts[usize::from(tag.0)].field_types = (0..fields.len())
            .map(|i| TypeDesc::Param(i as u16))
            .collect();
        tag
    }

    /// A type as natives see it, with an instance's type parameters
    /// replaced.
    pub(crate) fn type_desc(&mut self, ty: TypeId, substitution: &Substitution) -> TypeDesc {
        match self.types.kind(ty).clone() {
            TypeKind::Null => TypeDesc::Null,
            TypeKind::Bool => TypeDesc::Bool,
            TypeKind::Int(kind) => TypeDesc::Int(int_width(kind)),
            TypeKind::Float(kind) => TypeDesc::Float(float_width(kind)),
            TypeKind::Decimal => TypeDesc::Decimal,
            TypeKind::Text(params) if params == self.types.empty_record => TypeDesc::String,
            TypeKind::Literal(Lit::String(text)) => TypeDesc::StrLiteral(text),
            TypeKind::Literal(Lit::Int {
                negative,
                magnitude,
            }) => {
                let value = magnitude as i128;
                TypeDesc::IntLiteral(if negative { -value } else { value })
            }
            TypeKind::Literal(Lit::Bool(value)) => TypeDesc::BoolLiteral(value),
            TypeKind::Array(item) => TypeDesc::Array(Box::new(self.type_desc(item, substitution))),
            TypeKind::Union(members) => TypeDesc::Union(
                members
                    .iter()
                    .map(|&t| self.type_desc(t, substitution))
                    .collect(),
            ),
            TypeKind::Map(key, value) => TypeDesc::Map(
                Box::new(self.type_desc(key, substitution)),
                Box::new(self.type_desc(value, substitution)),
            ),
            TypeKind::Set(item) => TypeDesc::Set(Box::new(self.type_desc(item, substitution))),
            TypeKind::Named(decl, _) if Some(decl) == self.types.json_decl => TypeDesc::Json,
            TypeKind::Named(decl, _) if Some(decl) == self.types.timestamp_decl => {
                TypeDesc::Timestamp
            }
            TypeKind::Bytes => TypeDesc::Bytes,
            TypeKind::Named(decl, _) if Some(decl) == self.types.duration_decl => {
                TypeDesc::Duration
            }
            TypeKind::Named(decl, ref args) if Some(decl) == self.types.secret_decl => {
                let inner = args.first().copied().unwrap_or(self.types.error);
                TypeDesc::Secret(Box::new(self.type_desc(inner, substitution)))
            }
            // `type Database = native;`: the runtime makes its values and
            // it has no fields, so describing it as a record would make it
            // indistinguishable from one that declares none -- which is
            // how a handle used to reach a native that decodes and come
            // back as an empty record. `Other` is the descriptor those
            // natives refuse.
            TypeKind::Named(decl, _) if self.types.decl(decl).native => {
                TypeDesc::Other(self.types.display(ty))
            }

            TypeKind::Named(decl, args) => TypeDesc::Record {
                tag: tag(decl),
                args: args
                    .iter()
                    .map(|&t| self.type_desc(t, substitution))
                    .collect(),
                defaults: Vec::new(),
            },
            TypeKind::Record(fields) => TypeDesc::Record {
                tag: self.shape(ty),
                args: fields
                    .iter()
                    .map(|f| self.type_desc(f.ty, substitution))
                    .collect(),
                defaults: fields
                    .iter()
                    .filter(|f| !f.is_hook())
                    .enumerate()
                    .filter_map(|(at, f)| Some((at as u16, self.field_default_id(f)?)))
                    .collect(),
            },
            TypeKind::Param(param) => match substitution.get(&param) {
                Some(desc) => desc.clone(),
                None => TypeDesc::Var(self.types.display(ty)),
            },
            // `$Row: type`'s parameter: the descriptor of what `$Row`
            // stands for in the instance.
            TypeKind::TypeArg(param) => {
                let var = self.types.intern(TypeKind::Param(param));
                TypeDesc::Type(Box::new(self.type_desc(var, substitution)))
            }
            TypeKind::Void => TypeDesc::Void,
            TypeKind::Never => TypeDesc::Never,
            TypeKind::Result(value, error) => TypeDesc::Result(
                Box::new(self.type_desc(value, substitution)),
                Box::new(self.type_desc(error, substitution)),
            ),
            TypeKind::Function(function) => TypeDesc::Function(
                function
                    .params
                    .iter()
                    .map(|p| self.type_desc(p.ty, substitution))
                    .collect(),
                Box::new(self.type_desc(function.ret, substitution)),
            ),
            TypeKind::Iterator(item) => {
                TypeDesc::Iterator(Box::new(self.type_desc(item, substitution)))
            }
            _ => TypeDesc::Other(self.types.display(ty)),
        }
    }

    /// A function's signature, with an instance's type parameters
    /// replaced.
    pub(crate) fn signature(
        &mut self,
        function: &ir::Function,
        substitution: &Substitution,
    ) -> Signature {
        let types = |c: &mut Self, locals: &[ir::LocalId]| -> Vec<TypeDesc> {
            locals
                .iter()
                .map(|l| c.type_desc(function.locals[l.0 as usize].ty, substitution))
                .collect()
        };
        Signature {
            params: types(self, &function.params),
            captures: types(self, &function.captures),
            ret: self.type_desc(function.ret, substitution),
        }
    }

    pub(crate) fn constant_type(&mut self, ty: TypeId, substitution: &Substitution) -> Constant {
        Constant::Type(self.type_desc(ty, substitution))
    }
}

pub(crate) fn tag(decl: TypeDeclId) -> Tag {
    Tag(decl.0 as u16)
}

pub fn int_width(kind: IntKind) -> Width {
    match kind {
        IntKind::S8 => Width::S8,
        IntKind::S16 => Width::S16,
        IntKind::S32 => Width::S32,
        IntKind::S64 => Width::S64,
        IntKind::U8 => Width::U8,
        IntKind::U16 => Width::U16,
        IntKind::U32 => Width::U32,
        IntKind::U64 => Width::U64,
    }
}

pub fn float_width(kind: FloatKind) -> Width {
    match kind {
        FloatKind::F32 => Width::F32,
        FloatKind::F64 => Width::F64,
    }
}

fn width_name(width: Width) -> String {
    width.name().to_string()
}
