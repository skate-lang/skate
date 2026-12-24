//! Types: an interner that keeps one representation per type, the
//! declarations of named types, subtyping (`fits`) and display.
//!
//! Types are normalised when they're interned, so equal types have equal
//! ids: unions are flattened, sorted and deduplicated, `never` disappears
//! from them and a one-member union is its member; record fields are
//! sorted by name. A union's members are *shown* in another order, the
//! one the reader wrote (see [`Types::order_members`]), which never
//! affects identity.

use std::collections::HashMap;
use std::fmt::Write as _;

use skate_diagnostics::FileId;

/// An interned type: equal types have equal ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(u32);

/// A named type's declaration, in [`Types::decl`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeDeclId(pub u32);

/// A type variable (`$Item`) of one declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeParamId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IntKind {
    S8,
    S16,
    S32,
    S64,
    U8,
    U16,
    U32,
    U64,
}

impl IntKind {
    pub const ALL: [IntKind; 8] = [
        IntKind::S8,
        IntKind::S16,
        IntKind::S32,
        IntKind::S64,
        IntKind::U8,
        IntKind::U16,
        IntKind::U32,
        IntKind::U64,
    ];

    pub fn name(self) -> &'static str {
        match self {
            IntKind::S8 => "s8",
            IntKind::S16 => "s16",
            IntKind::S32 => "s32",
            IntKind::S64 => "s64",
            IntKind::U8 => "u8",
            IntKind::U16 => "u16",
            IntKind::U32 => "u32",
            IntKind::U64 => "u64",
        }
    }

    /// The smallest and largest values of the type.
    pub fn range(self) -> (i128, u128) {
        match self {
            IntKind::S8 => (i8::MIN.into(), 127),
            IntKind::S16 => (i16::MIN.into(), 32_767),
            IntKind::S32 => (i32::MIN.into(), 2_147_483_647),
            IntKind::S64 => (i64::MIN.into(), 9_223_372_036_854_775_807),
            IntKind::U8 => (0, u8::MAX.into()),
            IntKind::U16 => (0, u16::MAX.into()),
            IntKind::U32 => (0, u32::MAX.into()),
            IntKind::U64 => (0, u64::MAX.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FloatKind {
    F32,
    F64,
}

/// The value of a literal type: `'paid'`, `42`, `true`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lit {
    String(String),
    /// A whole number, negative when `negative` is set (so `u128::MAX`
    /// and `i128::MIN` both fit).
    Int {
        negative: bool,
        magnitude: u128,
    },
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Field {
    pub name: String,
    pub ty: TypeId,
    /// `theme: string = 'light'`: what the field has when it's left out
    /// of a value being built or decoded. A record type with no name
    /// carries it too, but structural comparison ignores it: two shapes
    /// that differ only by a default fit each other.
    pub default: Option<DefaultAt>,
}

/// Where a field's default is written: the file, and where its `DEFAULT`
/// node starts. The checker lowers each to a function once, which every
/// construction and decode that leaves the field out calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefaultAt {
    pub file: FileId,
    pub offset: u32,
}

impl Field {
    /// A field with no default.
    pub fn new(name: impl Into<String>, ty: TypeId) -> Self {
        Field {
            name: name.into(),
            ty,
            default: None,
        }
    }

    /// A hook a shape requires, `{ @add }`, rather than a field.
    pub fn is_hook(&self) -> bool {
        self.name.starts_with('@')
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FnParam {
    /// The parameter's name; function values carry none that matter.
    pub name: String,
    pub ty: TypeId,
    pub has_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FnType {
    pub params: Vec<FnParam>,
    pub ret: TypeId,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TypeKind {
    /// The type of something that couldn't be checked; fits everything
    /// silently so one mistake gives one diagnostic.
    Error,
    /// No values: `panic(…)`, `return`, the empty union.
    Never,
    /// Only as a return type: the function returns nothing.
    Void,
    Null,
    Bool,
    Int(IntKind),
    Float(FloatKind),
    Decimal,
    /// Bytes: an immutable, compact sequence of `u8`, beside `string`.
    Bytes,
    /// A one-value type: `'paid'`, `42`, `true`.
    Literal(Lit),
    /// A text template with unfilled placeholders `P` (an anonymous record).
    /// `string` is `Text<{}>`.
    Text(TypeId),
    /// An HTML template with unfilled placeholders `P` (an anonymous record),
    /// from `@skate.html`. `Html` alone is `Html<{}>`.
    Html(TypeId),
    /// An XML template with unfilled placeholders `P`, from `@skate.xml`.
    /// `Xml` alone is `Xml<{}>`.
    Xml(TypeId),
    /// A SQL query with unfilled placeholders `P`, from `@skate.sql`. `Sql`
    /// alone is `Sql<{}>`.
    Sql(TypeId),
    Array(TypeId),
    /// An anonymous record; fields sorted by name.
    Record(Vec<Field>),
    /// A declared record type with its type arguments.
    Named(TypeDeclId, Vec<TypeId>),
    /// At least two members, sorted, no duplicates, no `never`, no nested
    /// unions.
    Union(Vec<TypeId>),
    Function(FnType),
    Map(TypeId, TypeId),
    Set(TypeId),
    /// A lazy sequence, read once: `db.stream(…)`, `map.keys()`.
    Iterator(TypeId),
    /// `Result<T, E>`: a `T`, or a failure holding an `E`. Never with an
    /// `E` of `never` (that's just `T`).
    Result(TypeId, TypeId),
    /// A type variable inside its declaration.
    Param(TypeParamId),
    /// The parameter type of `$Row: type`: the argument is a type, which
    /// the variable stands for.
    TypeArg(TypeParamId),
    /// The built-in `Data` property, only as a constraint: plain data,
    /// with no functions or handles anywhere inside.
    Data,
    /// An inference variable, only while one body is checked.
    Infer(u32),
}

/// A declared record type.
#[derive(Debug, Clone)]
pub struct TypeDecl {
    pub name: String,
    pub file: FileId,
    /// Where the name is declared.
    pub name_range: std::ops::Range<usize>,
    pub params: Vec<TypeParamId>,
    /// The types it extends, as written.
    pub parents: Vec<TypeId>,
    /// Inherited fields (in the parents' order), then its own.
    pub fields: Vec<Field>,
    /// Itself and every type it extends, directly or not.
    pub ancestors: Vec<TypeDeclId>,
    /// Declared inside a function body.
    pub local: bool,
    /// The `self` functions subtypes must provide (inherited ones first),
    /// with `Self` standing for the type being checked.
    pub requirements: Vec<Requirement>,
    /// The hooks it requires, `type Numeric = { @add, @compare }`
    /// (inherited ones first).
    pub hooks: Vec<String>,
    /// `type Database = native;` in a std file: the runtime makes its
    /// values; Skate code can't build one.
    pub native: bool,
    /// `type Timestamp = opaque(s64);`: the representation the type
    /// hides. The type is its own, not the representation's, and only
    /// the declaring file may see through it -- which is what makes an
    /// associated function the single way to build one.
    ///
    /// Distinct from `fields` being empty: a type with no fields
    /// declares none, while an opaque type has something and won't say
    /// what. Reading an empty field list as "nothing to disqualify it"
    /// is how a handle once passed for plain data, so anything walking
    /// a type's parts has to ask about this.
    pub opaque: Option<TypeId>,
    /// A parent couldn't be resolved (its import or declaration has
    /// already been reported), here or further up, so the type may be
    /// anything it was meant to extend: it fits any named type, rather
    /// than giving a second error for the same mistake.
    pub unknown_parent: bool,
    /// A type variable's default, by position (`$Params = {}`): used
    /// when the type is written with fewer arguments. Only trailing
    /// variables have one.
    pub defaults: Vec<Option<TypeId>>,
}

/// A required `self` function: `message: (self: Self) => string`.
#[derive(Debug, Clone)]
pub struct Requirement {
    pub name: String,
    /// A function type whose `Self` is `self_param`.
    pub ty: TypeId,
    pub self_param: TypeParamId,
    /// `(self: mutable Self, …)`: the provider changes its receiver.
    pub mutable_self: bool,
    /// `getter message: string`: provided by a getter and read without
    /// `()`, rather than a `self` function called with them.
    pub getter: bool,
}

/// The name an alias is shown by, with the arguments written where it's
/// used: `Handler` and `[UserContext]` for `Handler<UserContext>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasName {
    pub name: String,
    pub args: Vec<TypeId>,
}

/// Where the order a union is shown in came from, weakest first: a
/// stronger order replaces a weaker one, and the first of equal strength
/// stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OrderSource {
    /// Made by the checker (what's left after narrowing, the join of two
    /// branches): the order of the members it was made from, `null` last.
    Made,
    /// Written in a standard-library file.
    WrittenInStd,
    /// Written in one of the program's own files.
    Written,
}

/// The order a union's members are shown in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ShownOrder {
    members: Vec<TypeId>,
    source: OrderSource,
}

/// The interner and the named types' declarations of one analysis.
#[derive(Debug, Clone)]
pub struct Types {
    kinds: Vec<TypeKind>,
    ids: HashMap<TypeKind, TypeId>,
    decls: Vec<TypeDecl>,
    /// Names of type variables, for display.
    param_names: Vec<String>,
    /// What declares each variable that has an owner: a function or type.
    param_owners: HashMap<TypeParamId, String>,
    /// Alias names, preferred when displaying a type: the first written
    /// for each type.
    aliases: HashMap<TypeId, AliasName>,
    /// The alias names written in the definitions being checked,
    /// innermost last: what the reader wrote in the code in front of
    /// them comes before a name written elsewhere for the same type.
    sites: Vec<HashMap<TypeId, AliasName>>,
    /// The order each union's members are shown in, beside the sorted
    /// list its identity uses: the order the reader wrote, which is what
    /// they'll search their code for.
    orders: HashMap<TypeId, ShownOrder>,
    /// What each constrained type variable extends: `$N extends { @add }`.
    pub bounds: HashMap<TypeParamId, TypeId>,
    pub error: TypeId,
    pub never: TypeId,
    pub void: TypeId,
    pub null: TypeId,
    pub boolean: TypeId,
    pub integer: TypeId,
    pub float: TypeId,
    pub decimal: TypeId,
    pub string: TypeId,
    pub bytes: TypeId,
    pub empty_record: TypeId,
    /// `@skate.json`'s `Json`: a `native` type that is plain data.
    pub json_decl: Option<TypeDeclId>,
    /// `@skate.timestamp`'s `Timestamp`. It is an opaque type, so by the
    /// ordinary rule it would be refused at a decode boundary and
    /// written out as the number it holds. Both are wrong for it: the
    /// standard library's codecs know this type and give it its own wire
    /// form (RFC 3339 in JSON, the database's own form in SQL), which is
    /// what `Opaque types on the wire` decided. The exemption is a
    /// standard-library privilege until `vX - Codec protocols` lets any
    /// type declare the same thing.
    pub timestamp_decl: Option<TypeDeclId>,
    /// `@skate.timestamp`'s `Duration`, `opaque(s64)` microseconds: the
    /// same privilege for JSON (ISO 8601) and `skate.toml` (both text
    /// forms), and none yet for SQL, which has no portable column type.
    pub duration_decl: Option<TypeDeclId>,
    /// The built-in `Secret<$Value>`, declared opaque in `@skate.secret`.
    pub secret_decl: Option<TypeDeclId>,
    /// `@skate.http`'s `FormFile`, a file sent in a form: its `bytes`
    /// keep it out of every format but a form's, which `decodeForm`
    /// reads it from and `setForm` writes it to as a part of its own.
    pub form_file_decl: Option<TypeDeclId>,
    /// `@skate.html`'s `ResourceUrl`, an opaque type: what an interpolation
    /// at the start of a URL the page loads as its own (`<script src>`)
    /// must hold.
    pub resource_url_decl: Option<TypeDeclId>,
    /// The type parameters a caller passes a *type* to (`$Row: type
    /// extends Data`), as against those inferred from a value
    /// (`$Value extends Data`). The difference is the direction: the
    /// first has a value of the type **built** for it, the second only
    /// reads one that exists -- so a type that can be written out but
    /// not constructed from outside satisfies one and not the other.
    pub type_args: std::collections::HashSet<TypeParamId>,
}

impl Default for Types {
    fn default() -> Self {
        Types::new()
    }
}

impl Types {
    /// Everything the interner holds, written out with its maps sorted,
    /// so two interners that hold the same types write the same text:
    /// what [`crate::Analysis::fingerprint`] compares.
    pub(crate) fn write_sorted(&self) -> String {
        fn sorted<K: std::fmt::Debug + Ord, V: std::fmt::Debug>(
            map: impl IntoIterator<Item = (K, V)>,
        ) -> String {
            let mut entries: Vec<(K, V)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            format!("{entries:?}")
        }
        let mut type_args: Vec<_> = self.type_args.iter().collect();
        type_args.sort();
        let mut sites = Vec::new();
        for site in &self.sites {
            sites.push(sorted(site.iter()));
        }
        format!(
            "kinds {:?}\nids {}\ndecls {:?}\nparam names {:?}\nparam owners {}\naliases {}\nsites {sites:?}\norders {}\nbounds {}\nbuilt in {:?}\ntype args {type_args:?}\n",
            self.kinds,
            sorted(self.ids.iter().map(|(kind, id)| (*id, kind))),
            self.decls,
            self.param_names,
            sorted(self.param_owners.iter()),
            sorted(self.aliases.iter()),
            sorted(self.orders.iter()),
            sorted(self.bounds.iter()),
            (
                [
                    self.error,
                    self.never,
                    self.void,
                    self.null,
                    self.boolean,
                    self.integer,
                    self.float,
                    self.decimal,
                    self.string,
                    self.bytes,
                    self.empty_record,
                ],
                self.json_decl,
                self.timestamp_decl,
                self.duration_decl,
                self.secret_decl,
                self.form_file_decl,
                self.resource_url_decl,
            ),
        )
    }

    pub fn new() -> Self {
        let mut types = Types {
            kinds: Vec::new(),
            ids: HashMap::new(),
            decls: Vec::new(),
            param_names: Vec::new(),
            param_owners: HashMap::new(),
            aliases: HashMap::new(),
            sites: Vec::new(),
            orders: HashMap::new(),
            bounds: HashMap::new(),
            error: TypeId(0),
            never: TypeId(0),
            void: TypeId(0),
            null: TypeId(0),
            boolean: TypeId(0),
            integer: TypeId(0),
            float: TypeId(0),
            decimal: TypeId(0),
            string: TypeId(0),
            bytes: TypeId(0),
            empty_record: TypeId(0),
            json_decl: None,
            timestamp_decl: None,
            duration_decl: None,
            secret_decl: None,
            form_file_decl: None,
            resource_url_decl: None,
            type_args: std::collections::HashSet::new(),
        };
        types.error = types.raw(TypeKind::Error);
        types.never = types.raw(TypeKind::Never);
        types.void = types.raw(TypeKind::Void);
        types.null = types.raw(TypeKind::Null);
        types.boolean = types.raw(TypeKind::Bool);
        types.integer = types.raw(TypeKind::Int(IntKind::S64));
        types.float = types.raw(TypeKind::Float(FloatKind::F64));
        types.decimal = types.raw(TypeKind::Decimal);
        types.bytes = types.raw(TypeKind::Bytes);
        types.empty_record = types.raw(TypeKind::Record(Vec::new()));
        types.string = types.raw(TypeKind::Text(types.empty_record));
        types
    }

    fn raw(&mut self, kind: TypeKind) -> TypeId {
        if let Some(&id) = self.ids.get(&kind) {
            return id;
        }
        let id = TypeId(u32::try_from(self.kinds.len()).expect("fewer than 2^32 types"));
        self.kinds.push(kind.clone());
        self.ids.insert(kind, id);
        id
    }

    /// Interns a type, normalising it first.
    pub fn intern(&mut self, kind: TypeKind) -> TypeId {
        match kind {
            TypeKind::Union(members) => self.union(members),
            TypeKind::Result(value, error) if error == self.never => value,
            TypeKind::Record(mut fields) => {
                fields.sort_by(|a, b| a.name.cmp(&b.name));
                fields.dedup_by(|a, b| a.name == b.name);
                self.raw(TypeKind::Record(fields))
            }
            kind => self.raw(kind),
        }
    }

    /// The union of `members`: flattened, sorted, deduplicated, without
    /// `never`; one member is that member, none is `never`.
    ///
    /// A union made for the first time is shown with its members in the
    /// order given (a nested union's in its own shown order), each at its
    /// first appearance, with `null` last: so what's left of a union
    /// keeps its order, and two branches joined show the first branch's
    /// members first.
    pub fn union(&mut self, members: impl IntoIterator<Item = TypeId>) -> TypeId {
        let flat = self.flatten_members(members);
        if flat.contains(&self.error) {
            return self.error;
        }
        let mut sorted = flat.clone();
        sorted.sort();
        sorted.dedup();
        match sorted.len() {
            0 => self.never,
            1 => sorted[0],
            _ => {
                let ty = self.raw(TypeKind::Union(sorted));
                let mut shown = Self::dedup_in_order(flat);
                if let Some(at) = shown.iter().position(|&m| m == self.null) {
                    let null = shown.remove(at);
                    shown.push(null);
                }
                self.record_order(ty, shown, OrderSource::Made);
                ty
            }
        }
    }

    /// `members` with nested unions spread out in their shown order and
    /// `never` left out.
    fn flatten_members(&self, members: impl IntoIterator<Item = TypeId>) -> Vec<TypeId> {
        let mut flat = Vec::new();
        for member in members {
            match self.kind(member) {
                TypeKind::Union(_) => flat.extend(self.order_members(member)),
                TypeKind::Never => {}
                _ => flat.push(member),
            }
        }
        flat
    }

    fn dedup_in_order(members: Vec<TypeId>) -> Vec<TypeId> {
        let mut out: Vec<TypeId> = Vec::with_capacity(members.len());
        for member in members {
            if !out.contains(&member) {
                out.push(member);
            }
        }
        out
    }

    fn record_order(&mut self, ty: TypeId, members: Vec<TypeId>, source: OrderSource) {
        match self.orders.get(&ty) {
            Some(existing) if existing.source >= source => {}
            _ => {
                self.orders.insert(ty, ShownOrder { members, source });
            }
        }
    }

    /// Remembers the order a union was written in, `written` being its
    /// members as the reader wrote them: the union is shown that way
    /// everywhere. The first order a program's own file writes wins over
    /// any other; failing one, the first a standard-library file writes
    /// (see [`Types::settle_std_orders`]); failing that, the order the
    /// checker first made it in.
    pub fn record_written_order(&mut self, ty: TypeId, written: impl IntoIterator<Item = TypeId>) {
        if !matches!(self.kind(ty), TypeKind::Union(_)) {
            return;
        }
        let flat = self.flatten_members(written);
        let members = Self::dedup_in_order(flat);
        self.record_order(ty, members, OrderSource::Written);
    }

    /// Marks every order written so far as the standard library's, once
    /// its files are analysed: an order the program's own files write
    /// for the same union is then shown instead, since the program's are
    /// the reader's own.
    pub fn settle_std_orders(&mut self) {
        for order in self.orders.values_mut() {
            if order.source == OrderSource::Written {
                order.source = OrderSource::WrittenInStd;
            }
        }
    }

    /// A union's members in the order they're shown in: as the reader
    /// wrote the union, or as the checker made it. Any other type is
    /// its own one member. Identity, equality and subtyping use the
    /// sorted list in [`TypeKind::Union`]; this is for display and for
    /// making a union from another, so the new one keeps the order.
    pub fn order_members(&self, ty: TypeId) -> Vec<TypeId> {
        match self.kind(ty) {
            TypeKind::Union(members) => match self.orders.get(&ty) {
                Some(order) => order.members.clone(),
                None => members.clone(),
            },
            _ => vec![ty],
        }
    }

    pub fn nullable(&mut self, ty: TypeId) -> TypeId {
        self.union([ty, self.null])
    }

    pub fn array(&mut self, item: TypeId) -> TypeId {
        self.raw(TypeKind::Array(item))
    }

    pub fn kind(&self, id: TypeId) -> &TypeKind {
        &self.kinds[id.0 as usize]
    }

    pub fn add_decl(&mut self, decl: TypeDecl) -> TypeDeclId {
        let id = TypeDeclId(u32::try_from(self.decls.len()).expect("fewer than 2^32 types"));
        self.decls.push(decl);
        id
    }

    pub fn decl(&self, id: TypeDeclId) -> &TypeDecl {
        &self.decls[id.0 as usize]
    }

    pub fn decl_mut(&mut self, id: TypeDeclId) -> &mut TypeDecl {
        &mut self.decls[id.0 as usize]
    }

    pub fn decls(&self) -> impl Iterator<Item = (TypeDeclId, &TypeDecl)> {
        self.decls
            .iter()
            .enumerate()
            .map(|(i, decl)| (TypeDeclId(i as u32), decl))
    }

    pub fn add_param(&mut self, name: &str) -> TypeParamId {
        let id = TypeParamId(u32::try_from(self.param_names.len()).expect("few type variables"));
        self.param_names.push(name.to_string());
        id
    }

    /// Records what declares a type variable (`show`, `Context`), for a
    /// message where two variables of the same name meet.
    pub fn set_param_owner(&mut self, id: TypeParamId, owner: &str) {
        self.param_owners.insert(id, owner.to_string());
    }

    /// The variables in `ty`, each once, in the order they appear.
    pub fn params_in(&self, ty: TypeId) -> Vec<TypeParamId> {
        fn walk(types: &Types, ty: TypeId, out: &mut Vec<TypeParamId>) {
            match types.kind(ty) {
                TypeKind::Param(id) | TypeKind::TypeArg(id) => {
                    if !out.contains(id) {
                        out.push(*id);
                    }
                }
                TypeKind::Text(inner)
                | TypeKind::Html(inner)
                | TypeKind::Xml(inner)
                | TypeKind::Sql(inner)
                | TypeKind::Array(inner)
                | TypeKind::Set(inner)
                | TypeKind::Iterator(inner) => walk(types, *inner, out),
                TypeKind::Map(a, b) | TypeKind::Result(a, b) => {
                    walk(types, *a, out);
                    walk(types, *b, out);
                }
                TypeKind::Union(items) | TypeKind::Named(_, items) => {
                    for &item in items {
                        walk(types, item, out);
                    }
                }
                TypeKind::Record(fields) => {
                    for field in fields {
                        walk(types, field.ty, out);
                    }
                }
                TypeKind::Function(function) => {
                    for param in &function.params {
                        walk(types, param.ty, out);
                    }
                    walk(types, function.ret, out);
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        walk(self, ty, &mut out);
        out
    }

    /// When two different variables in `a` and `b` share a name, a note
    /// saying whose each is: two types that print the same and differ.
    pub fn same_named_params(&self, a: TypeId, b: TypeId) -> Option<String> {
        let (left, right) = (self.params_in(a), self.params_in(b));
        for &l in &left {
            for &r in &right {
                let name = &self.param_names[l.0 as usize];
                if l != r && name == &self.param_names[r.0 as usize] {
                    let owner = |id: TypeParamId| match self.param_owners.get(&id) {
                        Some(owner) => format!("`{owner}`'s"),
                        None => "another".to_string(),
                    };
                    return Some(format!(
                        "These are two different type variables named `{name}`: {} and {}. Each stands for its own type, so one can't be used for the other.",
                        owner(r),
                        owner(l)
                    ));
                }
            }
        }
        None
    }

    /// Remembers `name` as the alias to show for `ty`, when the alias
    /// names a union, record or function type (`type Plan = 'basic'
    /// | 'pro'`). An alias of a simpler type (`type UserId = integer`)
    /// would rename every use of that type, so it isn't shown.
    pub fn name_alias(&mut self, ty: TypeId, name: &str) {
        self.name_alias_use(ty, name, Vec::new());
    }

    /// Remembers an alias as it's written where it's used, `Handler`
    /// with its arguments (`Handler<UserContext>`) for the type it
    /// stands for there: the first name written for a type is shown
    /// everywhere, and a name written in the definition being checked
    /// is shown in it. Only unions, records and functions are named, as
    /// in [`Types::name_alias`].
    pub fn name_alias_use(&mut self, ty: TypeId, name: &str, args: Vec<TypeId>) {
        if !self.nameable(ty)
            || args.iter().any(|&a| self.involves_error(a))
            || Self::names_itself(ty, &args)
        {
            return;
        }
        let alias = AliasName {
            name: name.to_string(),
            args,
        };
        if let Some(site) = self.sites.last_mut() {
            site.entry(ty).or_insert_with(|| alias.clone());
        }
        self.aliases.entry(ty).or_insert(alias);
    }

    /// Whether an alias written with `args` would name `ty` by itself:
    /// `Same<{ x: integer }>`, where `type Same<$T> = $T`, *is* `{ x:
    /// integer }`, so showing the record by that name would show its
    /// argument the same way, without end.
    pub fn names_itself(ty: TypeId, args: &[TypeId]) -> bool {
        args.contains(&ty)
    }

    fn nameable(&self, ty: TypeId) -> bool {
        matches!(
            self.kind(ty),
            TypeKind::Union(_) | TypeKind::Record(_) | TypeKind::Function(_)
        ) && ty != self.empty_record
    }

    /// Starts showing the alias names one definition wrote, `names`
    /// and any written while it's checked, until [`Types::leave_site`].
    pub fn enter_site(&mut self, names: impl IntoIterator<Item = (TypeId, AliasName)>) {
        let mut site = HashMap::new();
        for (ty, name) in names {
            site.entry(ty).or_insert(name);
        }
        self.sites.push(site);
    }

    pub fn leave_site(&mut self) {
        self.sites.pop();
    }

    /// The alias name a type is shown by, if any.
    pub fn alias_name(&self, ty: TypeId) -> Option<&AliasName> {
        self.sites
            .last()
            .and_then(|site| site.get(&ty))
            .or_else(|| self.aliases.get(&ty))
    }

    /// The members of a union, or the type itself.
    pub fn members(&self, ty: TypeId) -> Vec<TypeId> {
        match self.kind(ty) {
            TypeKind::Union(members) => members.clone(),
            _ => vec![ty],
        }
    }

    pub fn is_error(&self, ty: TypeId) -> bool {
        matches!(self.kind(ty), TypeKind::Error)
    }

    /// The type variable inside `ty`, if any: what stops a constraint
    /// from being usable, since a constraint is never substituted.
    pub fn param_inside(&self, ty: TypeId) -> Option<TypeId> {
        match self.kind(ty) {
            TypeKind::Param(_) | TypeKind::TypeArg(_) => Some(ty),
            TypeKind::Text(inner)
            | TypeKind::Html(inner)
            | TypeKind::Xml(inner)
            | TypeKind::Sql(inner)
            | TypeKind::Array(inner)
            | TypeKind::Set(inner)
            | TypeKind::Iterator(inner) => self.param_inside(*inner),
            TypeKind::Map(key, value) | TypeKind::Result(key, value) => self
                .param_inside(*key)
                .or_else(|| self.param_inside(*value)),
            TypeKind::Union(items) | TypeKind::Named(_, items) => {
                items.iter().find_map(|&item| self.param_inside(item))
            }
            TypeKind::Record(fields) => fields.iter().find_map(|f| self.param_inside(f.ty)),
            TypeKind::Function(function) => self
                .param_inside(function.ret)
                .or_else(|| function.params.iter().find_map(|p| self.param_inside(p.ty))),
            _ => None,
        }
    }

    /// Every named type a type mentions, its own arguments included.
    pub fn named_in(&self, ty: TypeId, found: &mut Vec<TypeDeclId>) {
        match self.kind(ty) {
            TypeKind::Text(inner)
            | TypeKind::Html(inner)
            | TypeKind::Xml(inner)
            | TypeKind::Sql(inner)
            | TypeKind::Array(inner)
            | TypeKind::Set(inner)
            | TypeKind::Iterator(inner) => self.named_in(*inner, found),
            TypeKind::Map(key, value) | TypeKind::Result(key, value) => {
                self.named_in(*key, found);
                self.named_in(*value, found);
            }
            TypeKind::Union(items) => {
                for &item in items {
                    self.named_in(item, found);
                }
            }
            TypeKind::Named(decl, items) => {
                if !found.contains(decl) {
                    found.push(*decl);
                }
                for &item in items {
                    self.named_in(item, found);
                }
            }
            TypeKind::Record(fields) => {
                for field in fields {
                    self.named_in(field.ty, found);
                }
            }
            TypeKind::Function(function) => {
                self.named_in(function.ret, found);
                for param in &function.params {
                    self.named_in(param.ty, found);
                }
            }
            _ => {}
        }
    }

    /// Whether the type is or contains `Error`: mismatches involving it
    /// aren't reported.
    pub fn involves_error(&self, ty: TypeId) -> bool {
        match self.kind(ty) {
            TypeKind::Error => true,
            TypeKind::Text(inner)
            | TypeKind::Html(inner)
            | TypeKind::Xml(inner)
            | TypeKind::Sql(inner)
            | TypeKind::Array(inner)
            | TypeKind::Set(inner)
            | TypeKind::Iterator(inner) => self.involves_error(*inner),
            TypeKind::Map(key, value) | TypeKind::Result(key, value) => {
                self.involves_error(*key) || self.involves_error(*value)
            }
            TypeKind::Union(items) | TypeKind::Named(_, items) => {
                items.iter().any(|&item| self.involves_error(item))
            }
            TypeKind::Record(fields) => fields.iter().any(|f| self.involves_error(f.ty)),
            TypeKind::Function(function) => {
                self.involves_error(function.ret)
                    || function.params.iter().any(|p| self.involves_error(p.ty))
            }
            _ => false,
        }
    }

    /// The part of a type that stops `==` comparing its values: a
    /// function or an `Iterator`, anywhere inside. Comparability is an
    /// automatic property; there's nothing to declare.
    pub fn incomparable_part(&mut self, ty: TypeId) -> Option<TypeId> {
        self.incomparable(ty, &mut Vec::new(), false)
    }

    /// As `incomparable_part`, for a comparison the program actually
    /// makes. An **unconstrained type variable** has nothing to compare
    /// on, so a body that compares two of them is refused -- while a
    /// declaration that merely names `Set<$Item>` is not, because it
    /// decides nothing: the instance's own type is checked where it is
    /// made. `@skate.set`'s own signatures are the reason the two have to
    /// be told apart.
    pub fn incomparable_value(&mut self, ty: TypeId) -> Option<TypeId> {
        self.incomparable(ty, &mut Vec::new(), true)
    }

    /// `'less' | 'equal' | 'greater'`: the built-in `Ordering`, what
    /// `@compare` and `sort`'s comparison return.
    pub fn ordering(&mut self) -> TypeId {
        let members: Vec<TypeId> = ["less", "equal", "greater"]
            .iter()
            .map(|o| self.intern(TypeKind::Literal(Lit::String(o.to_string()))))
            .collect();
        let ordering = self.union(members);
        self.name_alias(ordering, "Ordering");
        ordering
    }

    /// The part of `ty` that `sort` can't order without a comparison:
    /// `None` for numbers, `string` and literal unions of them.
    pub fn unorderable_part(&mut self, ty: TypeId) -> Option<TypeId> {
        match self.kind(ty).clone() {
            TypeKind::Error
            | TypeKind::Never
            | TypeKind::Int(_)
            | TypeKind::Float(_)
            | TypeKind::Decimal
            | TypeKind::Literal(Lit::String(_) | Lit::Int { .. }) => None,
            TypeKind::Text(params) if params == self.empty_record => None,
            TypeKind::Union(members) => members.iter().find_map(|&m| self.unorderable_part(m)),
            _ => Some(ty),
        }
    }

    fn incomparable(
        &mut self,
        ty: TypeId,
        seen: &mut Vec<TypeDeclId>,
        in_value: bool,
    ) -> Option<TypeId> {
        match self.kind(ty).clone() {
            TypeKind::Function(_) | TypeKind::Iterator(_) => Some(ty),
            // `==` on a secret leaks it through timing: E0357.
            TypeKind::Named(decl, _) if Some(decl) == self.secret_decl => Some(ty),
            TypeKind::Text(inner)
            | TypeKind::Html(inner)
            | TypeKind::Xml(inner)
            | TypeKind::Sql(inner)
            | TypeKind::Array(inner)
            | TypeKind::Set(inner) => self.incomparable(inner, seen, in_value),
            TypeKind::Map(key, value) | TypeKind::Result(key, value) => self
                .incomparable(key, seen, in_value)
                .or_else(|| self.incomparable(value, seen, in_value)),
            TypeKind::Union(items) => items
                .iter()
                .find_map(|&item| self.incomparable(item, seen, in_value)),
            TypeKind::Record(_) | TypeKind::Named(..) => {
                if let TypeKind::Named(decl, _) = *self.kind(ty) {
                    // A recursive type is as comparable as its other parts.
                    if seen.contains(&decl) {
                        return None;
                    }
                    seen.push(decl);
                }
                let fields = self.fields(ty).unwrap_or_default();
                fields
                    .iter()
                    .find_map(|f| self.incomparable(f.ty, seen, in_value))
            }
            // A type variable is as comparable as what it stands for. An
            // unconstrained one stands for any type, functions and
            // iterators included, so a comparison on its values has nothing
            // to work with: without this, a generic function could compare
            // values that a direct `==` refuses, and closures were compared
            // by reference identity.
            TypeKind::Param(param) => match self.bounds.get(&param).copied() {
                Some(bound) => self.incomparable(bound, seen, in_value),
                None => in_value.then_some(ty),
            },
            _ => None,
        }
    }

    /// The fields of a record type, named or anonymous, with the type's
    /// arguments substituted.
    pub fn fields(&mut self, ty: TypeId) -> Option<Vec<Field>> {
        match self.kind(ty).clone() {
            TypeKind::Record(fields) => Some(fields.into_iter().filter(|f| !f.is_hook()).collect()),
            // A type variable has the fields of the shape it extends.
            TypeKind::Param(param) => {
                let bound = *self.bounds.get(&param)?;
                self.fields(bound)
            }
            TypeKind::Named(decl, args) => {
                let decl = self.decl(decl).clone();
                let map: HashMap<TypeParamId, TypeId> =
                    decl.params.iter().copied().zip(args).collect();
                Some(
                    decl.fields
                        .iter()
                        .map(|field| Field {
                            name: field.name.clone(),
                            ty: self.substitute(field.ty, &map),
                            default: field.default,
                        })
                        .collect(),
                )
            }
            _ => None,
        }
    }

    /// What an opaque type holds, with the type's arguments substituted:
    /// a `Router<Site>` over `opaque(Entry<$Context>[])` holds
    /// `Entry<Site>[]`. The declaration's own variables never leave it,
    /// since a function's `$Context` is another variable with the same
    /// name. `None` for a type that isn't opaque.
    pub fn representation(&mut self, ty: TypeId) -> Option<TypeId> {
        let TypeKind::Named(decl, args) = self.kind(ty).clone() else {
            return None;
        };
        let decl = self.decl(decl);
        let representation = decl.opaque?;
        let map: HashMap<TypeParamId, TypeId> = decl.params.clone().into_iter().zip(args).collect();
        Some(self.substitute(representation, &map))
    }

    /// Whether two types are the same apart from field defaults, which
    /// structural comparison ignores: `{ note: string | null = null }` is
    /// `{ note: string | null }`.
    pub fn same(&mut self, a: TypeId, b: TypeId) -> bool {
        a == b || self.plain(a) == self.plain(b)
    }

    /// `ty` with every field default taken out of the record types with
    /// no name inside it.
    pub fn plain(&mut self, ty: TypeId) -> TypeId {
        let kind = match self.kind(ty).clone() {
            TypeKind::Record(fields) => TypeKind::Record(
                fields
                    .into_iter()
                    .map(|f| Field::new(f.name, self.plain(f.ty)))
                    .collect(),
            ),
            TypeKind::Array(inner) => TypeKind::Array(self.plain(inner)),
            TypeKind::Set(inner) => TypeKind::Set(self.plain(inner)),
            TypeKind::Iterator(inner) => TypeKind::Iterator(self.plain(inner)),
            TypeKind::Map(key, value) => TypeKind::Map(self.plain(key), self.plain(value)),
            TypeKind::Result(value, error) => {
                TypeKind::Result(self.plain(value), self.plain(error))
            }
            TypeKind::Union(_) => TypeKind::Union(
                self.order_members(ty)
                    .into_iter()
                    .map(|t| self.plain(t))
                    .collect(),
            ),
            TypeKind::Named(decl, args) => {
                TypeKind::Named(decl, args.iter().map(|&t| self.plain(t)).collect())
            }
            _ => return ty,
        };
        self.intern(kind)
    }

    /// Replaces type variables by the types `map` gives them.
    pub fn substitute(&mut self, ty: TypeId, map: &HashMap<TypeParamId, TypeId>) -> TypeId {
        if map.is_empty() {
            return ty;
        }
        let kind = self.kind(ty).clone();
        let kind = match kind {
            TypeKind::Param(param) => return map.get(&param).copied().unwrap_or(ty),
            TypeKind::Text(inner) => TypeKind::Text(self.substitute(inner, map)),
            TypeKind::Html(inner) => TypeKind::Html(self.substitute(inner, map)),
            TypeKind::Xml(inner) => TypeKind::Xml(self.substitute(inner, map)),
            TypeKind::Sql(inner) => TypeKind::Sql(self.substitute(inner, map)),
            TypeKind::Array(inner) => TypeKind::Array(self.substitute(inner, map)),
            TypeKind::Set(inner) => TypeKind::Set(self.substitute(inner, map)),
            TypeKind::Iterator(inner) => TypeKind::Iterator(self.substitute(inner, map)),
            TypeKind::Map(key, value) => {
                TypeKind::Map(self.substitute(key, map), self.substitute(value, map))
            }
            TypeKind::Result(value, error) => {
                TypeKind::Result(self.substitute(value, map), self.substitute(error, map))
            }
            TypeKind::Union(_) => TypeKind::Union(
                self.order_members(ty)
                    .into_iter()
                    .map(|t| self.substitute(t, map))
                    .collect(),
            ),
            TypeKind::Named(decl, args) => TypeKind::Named(
                decl,
                args.iter().map(|&t| self.substitute(t, map)).collect(),
            ),
            TypeKind::Record(fields) => TypeKind::Record(
                fields
                    .into_iter()
                    .map(|f| Field {
                        name: f.name,
                        ty: self.substitute(f.ty, map),
                        default: f.default,
                    })
                    .collect(),
            ),
            TypeKind::Function(function) => TypeKind::Function(FnType {
                params: function
                    .params
                    .into_iter()
                    .map(|p| FnParam {
                        name: p.name,
                        ty: self.substitute(p.ty, map),
                        has_default: p.has_default,
                    })
                    .collect(),
                ret: self.substitute(function.ret, map),
            }),
            _ => return ty,
        };
        let substituted = self.intern(kind);
        // `Handler<$Context>` with `$Context` filled in is still that
        // alias, `Handler<UserContext>`, so it's shown by that name.
        if substituted != ty
            && let Some(alias) = self.alias_name(ty).filter(|a| !a.args.is_empty()).cloned()
        {
            let args = alias
                .args
                .iter()
                .map(|&a| self.substitute(a, map))
                .collect();
            self.name_alias_use(substituted, &alias.name, args);
        }
        substituted
    }

    /// Whether some declared type extends both named types, so that a
    /// value of one can also be the other: an `HttpError` can be a
    /// `DecodeError`, since `InvalidBody` extends both.
    pub fn share_subtype(&self, a: TypeId, b: TypeId) -> bool {
        let (TypeKind::Named(a, _), TypeKind::Named(b, _)) = (self.kind(a), self.kind(b)) else {
            return false;
        };
        self.decls
            .iter()
            .any(|decl| decl.ancestors.contains(a) && decl.ancestors.contains(b))
    }

    /// Whether `ty` is a page template with placeholders of its own,
    /// `Html<{ content: Html }>`: the type of a translated message's
    /// markup, which the message fills with the words it wraps.
    pub fn is_wrapping(&self, ty: TypeId) -> bool {
        matches!(self.kind(ty), TypeKind::Html(params) if *params != self.empty_record)
    }

    /// Whether a value of type `sub` can be used where `sup` is expected.
    /// Value semantics make arrays, `Map` values, record fields and
    /// returns covariant; parameters are contravariant.
    pub fn fits(&mut self, sub: TypeId, sup: TypeId) -> bool {
        if sub == sup {
            return true;
        }
        let (sub_kind, sup_kind) = (self.kind(sub).clone(), self.kind(sup).clone());
        // A shape of hooks only (`{ @toString }`, an unfilled placeholder's
        // type) asks for what a value can do; where it's used checks it.
        if let TypeKind::Record(wanted) = &sup_kind
            && !wanted.is_empty()
            && wanted.iter().all(Field::is_hook)
        {
            return true;
        }
        match (&sub_kind, &sup_kind) {
            (TypeKind::Error, _) | (_, TypeKind::Error) | (TypeKind::Never, _) => true,
            (TypeKind::Union(members), _) => members.iter().all(|&m| self.fits(m, sup)),
            (_, TypeKind::Union(members)) => members.iter().any(|&m| self.fits(sub, m)),
            (TypeKind::Literal(lit), _) => {
                let widened = self.widen_literal(lit);
                widened == sup
            }
            // Text naming some of the placeholders wanted, each accepting
            // what it's given: what fills a template may offer more
            // values than it uses. `` `{$day}/{$month}` `` fits a regex
            // replacement's `Text<{ day: string, month: string, year:
            // string }>`, and so does `'-'`.
            (TypeKind::Text(a), TypeKind::Text(b)) => {
                let (Some(have), Some(wanted)) = (self.fields(*a), self.fields(*b)) else {
                    return false;
                };
                have.iter().all(|h| {
                    wanted
                        .iter()
                        .find(|w| w.name == h.name)
                        .is_some_and(|w| self.fits(w.ty, h.ty))
                })
            }
            // The same placeholders, each accepting what the wanted one
            // is given: `Html<{ name: { @toString } }>` fits
            // `Html<{ name: string }>`.
            (TypeKind::Html(a), TypeKind::Html(b))
            | (TypeKind::Xml(a), TypeKind::Xml(b))
            | (TypeKind::Sql(a), TypeKind::Sql(b)) => {
                let (Some(have), Some(wanted)) = (self.fields(*a), self.fields(*b)) else {
                    return false;
                };
                // Markup (`Html<{ content: Html }>`) only as itself: any
                // other placeholder given a template would leave its
                // `content` open.
                have.len() == wanted.len()
                    && wanted.iter().all(|w| {
                        have.iter().find(|h| h.name == w.name).is_some_and(|h| {
                            if self.is_wrapping(w.ty) || self.is_wrapping(h.ty) {
                                w.ty == h.ty
                            } else {
                                self.fits(w.ty, h.ty)
                            }
                        })
                    })
            }
            (TypeKind::Array(a), TypeKind::Array(b))
            | (TypeKind::Set(a), TypeKind::Set(b))
            | (TypeKind::Iterator(a), TypeKind::Iterator(b)) => self.fits(*a, *b),
            (TypeKind::Map(ka, va), TypeKind::Map(kb, vb)) => {
                self.same(*ka, *kb) && self.fits(*va, *vb)
            }
            (TypeKind::Result(va, ea), TypeKind::Result(vb, eb)) => {
                self.fits(*va, *vb) && self.fits(*ea, *eb)
            }
            (TypeKind::Named(a, args_a), TypeKind::Named(b, args_b)) => {
                if self.decl(*a).unknown_parent {
                    return true;
                }
                if a == b {
                    let (args_a, args_b) = (args_a.clone(), args_b.clone());
                    return args_a.len() == args_b.len()
                        && args_a.iter().zip(&args_b).all(|(&x, &y)| self.same(x, y));
                }
                if !self.decl(*a).ancestors.contains(b) {
                    return false;
                }
                // Neither is generic: being an ancestor is enough.
                if args_a.is_empty() && args_b.is_empty() {
                    return true;
                }
                // A subtype fits its parent as the parent is written in
                // its `extends` clause, with this type's arguments put
                // in: `Box<integer>` is a `Base`, and `Page<User>` is a
                // `Listing<User>` when `Page<$T> extends Listing<$T>`.
                let (a, args_a) = (*a, args_a.clone());
                let map: HashMap<TypeParamId, TypeId> = self
                    .decl(a)
                    .params
                    .iter()
                    .copied()
                    .zip(args_a.iter().copied())
                    .collect();
                let parents = self.decl(a).parents.clone();
                parents.into_iter().any(|parent| {
                    let reaches = matches!(
                        self.kind(parent),
                        TypeKind::Named(p, _) if self.decl(*p).ancestors.contains(b)
                    );
                    reaches && {
                        let parent = self.substitute(parent, &map);
                        self.fits(parent, sup)
                    }
                })
            }
            // A named record fits an anonymous shape that its fields
            // satisfy; an anonymous record never becomes a named one.
            (TypeKind::Record(_) | TypeKind::Named(..), TypeKind::Record(wanted)) => {
                let Some(have) = self.fields(sub) else {
                    return false;
                };
                wanted.iter().all(|w| {
                    have.iter()
                        .find(|h| h.name == w.name)
                        .is_some_and(|h| self.fits(h.ty, w.ty))
                })
            }
            // A function may take fewer parameters than the type passes:
            // the arguments it doesn't take are dropped, and the ones it
            // does are checked against the type's first, in order. It
            // can't take more, defaults or not, since a call through the
            // type never fills them.
            (TypeKind::Function(a), TypeKind::Function(b)) => {
                a.params.len() <= b.params.len()
                    && a.params
                        .iter()
                        .zip(&b.params)
                        .all(|(x, y)| self.fits(y.ty, x.ty))
                    && (b.ret == self.void || self.fits(a.ret, b.ret))
            }
            // Whichever type `$E extends Entity` stands for is an `Entity`,
            // so it fits wherever its bound does. Not the other way round:
            // an `Entity` isn't whichever type the caller has.
            (TypeKind::Param(param), _) => match self.bounds.get(param).copied() {
                Some(bound) => self.fits(bound, sup),
                None => false,
            },
            _ => false,
        }
    }

    /// The primitive type a literal belongs to.
    pub fn widen_literal(&mut self, lit: &Lit) -> TypeId {
        match lit {
            Lit::String(_) => self.string,
            Lit::Int { .. } => self.integer,
            Lit::Bool(_) => self.boolean,
        }
    }

    /// A literal type widened to its primitive; other types unchanged.
    pub fn widen(&mut self, ty: TypeId) -> TypeId {
        match self.kind(ty).clone() {
            TypeKind::Literal(lit) => self.widen_literal(&lit),
            TypeKind::Union(_) => {
                let widened: Vec<TypeId> = self
                    .order_members(ty)
                    .into_iter()
                    .map(|m| self.widen(m))
                    .collect();
                self.union(widened)
            }
            _ => ty,
        }
    }

    /// How the type is written in messages: `string`, `integer`, alias
    /// names where known.
    pub fn display(&self, ty: TypeId) -> String {
        let mut out = String::new();
        self.write(&mut out, ty, false);
        out
    }

    /// How the type is written without the alias it's known by, if it
    /// has one: what `Handler<UserContext>` stands for. Aliases inside
    /// it are still shown by name.
    pub fn display_expanded(&self, ty: TypeId) -> String {
        let mut out = String::new();
        self.write_kind(&mut out, ty, false);
        out
    }

    /// Writes a type as `name`, the alias it's shown by, would be
    /// written: `Handler<UserContext>`.
    pub fn display_alias(&self, alias: &AliasName) -> String {
        let mut out = alias.name.clone();
        self.write_args(&mut out, &alias.args);
        out
    }

    fn write(&self, out: &mut String, ty: TypeId, in_union: bool) {
        if let Some(alias) = self.alias_name(ty) {
            out.push_str(&alias.name);
            self.write_args(out, &alias.args);
            return;
        }
        self.write_kind(out, ty, in_union);
    }

    fn write_kind(&self, out: &mut String, ty: TypeId, in_union: bool) {
        match self.kind(ty) {
            TypeKind::Error => out.push_str("<error>"),
            TypeKind::Never => out.push_str("never"),
            TypeKind::Void => out.push_str("void"),
            TypeKind::Null => out.push_str("null"),
            TypeKind::Bool => out.push_str("boolean"),
            TypeKind::Int(IntKind::S64) => out.push_str("integer"),
            TypeKind::Int(kind) => out.push_str(kind.name()),
            TypeKind::Float(FloatKind::F64) => out.push_str("float"),
            TypeKind::Float(FloatKind::F32) => out.push_str("f32"),
            TypeKind::Decimal => out.push_str("decimal"),
            TypeKind::Bytes => out.push_str("bytes"),
            TypeKind::Literal(Lit::String(text)) => {
                let _ = write!(out, "'{}'", text.replace('\'', "\\'"));
            }
            TypeKind::Literal(Lit::Int {
                negative,
                magnitude,
            }) => {
                let _ = write!(out, "{}{magnitude}", if *negative { "-" } else { "" });
            }
            TypeKind::Literal(Lit::Bool(value)) => {
                let _ = write!(out, "{value}");
            }
            TypeKind::Text(params) if *params == self.empty_record => out.push_str("string"),
            TypeKind::Text(params) => {
                out.push_str("Text<");
                self.write(out, *params, false);
                out.push('>');
            }
            TypeKind::Html(params) if *params == self.empty_record => out.push_str("Html"),
            TypeKind::Xml(params) if *params == self.empty_record => out.push_str("Xml"),
            TypeKind::Sql(params) if *params == self.empty_record => out.push_str("Sql"),
            TypeKind::Sql(params) => {
                out.push_str("Sql<");
                self.write(out, *params, false);
                out.push('>');
            }
            TypeKind::Html(params) => {
                out.push_str("Html<");
                self.write(out, *params, false);
                out.push('>');
            }
            TypeKind::Xml(params) => {
                out.push_str("Xml<");
                self.write(out, *params, false);
                out.push('>');
            }
            TypeKind::Array(item) => {
                let needs_parens =
                    matches!(self.kind(*item), TypeKind::Union(_) | TypeKind::Function(_))
                        && self.alias_name(*item).is_none();
                if needs_parens {
                    out.push('(');
                }
                self.write(out, *item, false);
                if needs_parens {
                    out.push(')');
                }
                out.push_str("[]");
            }
            TypeKind::Record(fields) if fields.is_empty() => out.push_str("{}"),
            TypeKind::Record(fields) => {
                out.push_str("{ ");
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if field.is_hook() {
                        out.push_str(&field.name);
                        continue;
                    }
                    let _ = write!(out, "{}: ", field.name);
                    self.write(out, field.ty, false);
                }
                out.push_str(" }");
            }
            TypeKind::Named(decl, args) => {
                out.push_str(&self.decl(*decl).name);
                // Trailing arguments that are their defaults are left
                // off, as people write them: `Request`, not `Request<{}>`.
                let defaults = &self.decl(*decl).defaults;
                let mut shown = args.len();
                while shown > 0
                    && defaults.get(shown - 1).copied().flatten() == Some(args[shown - 1])
                {
                    shown -= 1;
                }
                self.write_args(out, &args[..shown]);
            }
            TypeKind::Union(members) => {
                if in_union {
                    out.push('(');
                }
                // As the reader wrote it; a union with no order kept has
                // `null` last, as people write it: `User | null`.
                let ordered = match self.orders.get(&ty) {
                    Some(order) => order.members.clone(),
                    None => {
                        let mut ordered: Vec<TypeId> = members
                            .iter()
                            .copied()
                            .filter(|&m| m != self.null)
                            .collect();
                        if members.contains(&self.null) {
                            ordered.push(self.null);
                        }
                        ordered
                    }
                };
                for (i, member) in ordered.iter().enumerate() {
                    if i > 0 {
                        out.push_str(" | ");
                    }
                    self.write(out, *member, true);
                }
                if in_union {
                    out.push(')');
                }
            }
            TypeKind::Function(function) => {
                if in_union {
                    out.push('(');
                }
                out.push('(');
                for (i, param) in function.params.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", param.name);
                    self.write(out, param.ty, false);
                }
                out.push_str(") => ");
                self.write(out, function.ret, false);
                if in_union {
                    out.push(')');
                }
            }
            TypeKind::Map(key, value) => {
                out.push_str("Map");
                self.write_args(out, &[*key, *value]);
            }
            TypeKind::Set(item) => {
                out.push_str("Set");
                self.write_args(out, &[*item]);
            }
            TypeKind::Iterator(item) => {
                out.push_str("Iterator");
                self.write_args(out, &[*item]);
            }
            TypeKind::Result(value, error) => {
                out.push_str("Result");
                self.write_args(out, &[*value, *error]);
            }
            TypeKind::Param(param) => out.push_str(&self.param_names[param.0 as usize]),
            TypeKind::TypeArg(_) => out.push_str("type"),
            TypeKind::Data => out.push_str("Data"),
            TypeKind::Infer(_) => out.push('_'),
        }
    }

    fn write_args(&self, out: &mut String, args: &[TypeId]) {
        if args.is_empty() {
            return;
        }
        out.push('<');
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.write(out, *arg, false);
        }
        out.push('>');
    }
}

#[cfg(test)]
mod tests {

    /// Two variables named `$V`, one `show`'s and one `Holder`'s, print
    /// alike in a type; the note says whose each is. One variable on both
    /// sides, or two of different names, gets no note.
    #[test]
    fn same_named_variables_say_whose_they_are() {
        let mut types = Types::new();
        let string = types.string;
        let shows = types.add_param("$V");
        types.set_param_owner(shows, "show");
        let holders = types.add_param("$V");
        types.set_param_owner(holders, "Holder");
        let other = types.add_param("$W");
        let function = |types: &mut Types, param: TypeParamId| {
            let ty = types.intern(TypeKind::Param(param));
            types.intern(TypeKind::Function(FnType {
                params: vec![FnParam {
                    name: "value".to_string(),
                    ty,
                    has_default: false,
                }],
                ret: string,
            }))
        };
        let (a, b, c) = (
            function(&mut types, shows),
            function(&mut types, holders),
            function(&mut types, other),
        );
        assert_eq!(types.display(a), types.display(b));
        assert_eq!(
            types.same_named_params(a, b).as_deref(),
            Some(
                "These are two different type variables named `$V`: `Holder`'s and `show`'s. Each stands for its own type, so one can't be used for the other."
            )
        );
        assert_eq!(types.same_named_params(a, a), None);
        assert_eq!(types.same_named_params(a, c), None);
    }

    use super::*;

    fn decl(types: &mut Types, name: &str, fields: Vec<Field>) -> TypeDeclId {
        let file = skate_diagnostics::Files::new().add("test.sk8", "");
        let id = types.add_decl(TypeDecl {
            name: name.to_string(),
            file,
            name_range: 0..0,
            params: Vec::new(),
            parents: Vec::new(),
            fields,
            ancestors: Vec::new(),
            local: false,
            requirements: Vec::new(),
            hooks: Vec::new(),
            native: false,
            opaque: None,
            unknown_parent: false,
            defaults: Vec::new(),
        });
        types.decl_mut(id).ancestors.push(id);
        id
    }

    fn string_lit(types: &mut Types, text: &str) -> TypeId {
        types.intern(TypeKind::Literal(Lit::String(text.to_string())))
    }

    #[test]
    fn unions_are_normalised() {
        let mut types = Types::new();
        let (s, n, i) = (types.string, types.null, types.integer);
        let a = types.union([s, n]);
        let b = types.union([n, s, s]);
        assert_eq!(a, b);
        let nested = types.union([a, i]);
        let flat = types.union([s, i, n]);
        assert_eq!(nested, flat);
        let never = types.never;
        assert_eq!(types.union([s, never]), s);
        assert_eq!(types.union(Vec::new()), never);
        // Made first from `string | null` and `integer`: shown in that
        // order, `null` last, whatever order the ids sort in.
        assert_eq!(types.display(flat), "string | integer | null");
    }

    /// A union is shown in the order it was written, though the order
    /// never changes which type it is. One the program writes wins over
    /// one the standard library wrote, and over one the checker made;
    /// the first the program writes stays.
    #[test]
    fn unions_are_shown_as_written() {
        let mut types = Types::new();
        let (s, i, b) = (types.string, types.integer, types.boolean);
        // The ids sort `boolean`, `integer`, `string`: each order below
        // differs from that and from the others.
        assert!(b < i && i < s);
        let made = types.union([s, b, i]);
        assert_eq!(types.display(made), "string | boolean | integer");
        let std = types.union([i, s, b]);
        assert_eq!(std, made);
        types.record_written_order(std, [i, s, b]);
        assert_eq!(types.display(made), "integer | string | boolean");
        types.settle_std_orders();
        // Made again in another order: the written order stays.
        types.union([b, s, i]);
        assert_eq!(types.display(made), "integer | string | boolean");
        types.record_written_order(made, [s, i, b]);
        assert_eq!(types.display(made), "string | integer | boolean");
        types.record_written_order(made, [b, i, s]);
        assert_eq!(types.display(made), "string | integer | boolean");
        // `null` stays where the reader wrote it; what's made from the
        // union keeps its order, with `null` moved last.
        let n = types.null;
        let nullable = types.union([s, n, i]);
        types.record_written_order(nullable, [n, s, i]);
        assert_eq!(types.display(nullable), "null | string | integer");
        let rest: Vec<TypeId> = types
            .order_members(nullable)
            .into_iter()
            .filter(|&m| m != s)
            .collect();
        let rest = types.union(rest);
        assert_eq!(types.display(rest), "integer | null");
        let widened = types.union([b, nullable]);
        assert_eq!(types.display(widened), "boolean | string | integer | null");
    }

    #[test]
    fn records_are_sorted_by_field_name() {
        let mut types = Types::new();
        let (s, i) = (types.string, types.integer);
        let a = types.intern(TypeKind::Record(vec![
            Field {
                name: "name".into(),
                ty: s,
                default: None,
            },
            Field {
                name: "id".into(),
                ty: i,
                default: None,
            },
        ]));
        let b = types.intern(TypeKind::Record(vec![
            Field {
                name: "id".into(),
                ty: i,
                default: None,
            },
            Field {
                name: "name".into(),
                ty: s,
                default: None,
            },
        ]));
        assert_eq!(a, b);
        assert_eq!(types.display(a), "{ id: integer, name: string }");
    }

    #[test]
    fn subtyping() {
        let mut types = Types::new();
        let (s, i, n) = (types.string, types.integer, types.null);
        let name_field = Field {
            name: "name".into(),
            ty: s,
            default: None,
        };
        let user = decl(&mut types, "User", vec![name_field.clone()]);
        let admin = decl(
            &mut types,
            "Admin",
            vec![
                name_field.clone(),
                Field {
                    name: "level".into(),
                    ty: i,
                    default: None,
                },
            ],
        );
        types.decl_mut(admin).ancestors.push(user);
        let user_ty = types.intern(TypeKind::Named(user, Vec::new()));
        let admin_ty = types.intern(TypeKind::Named(admin, Vec::new()));
        assert!(types.fits(admin_ty, user_ty));
        assert!(!types.fits(user_ty, admin_ty));
        // Covariant arrays.
        let admins = types.array(admin_ty);
        let users = types.array(user_ty);
        assert!(types.fits(admins, users));
        // A named type fits a shape; an anonymous record never fits a
        // named type.
        let shape = types.intern(TypeKind::Record(vec![name_field]));
        assert!(types.fits(user_ty, shape));
        assert!(!types.fits(shape, user_ty));
        // Literals fit their primitive and unions containing it.
        let paid = string_lit(&mut types, "paid");
        assert!(types.fits(paid, s));
        let maybe = types.union([s, n]);
        assert!(types.fits(paid, maybe));
        assert!(!types.fits(maybe, s));
        let never = types.never;
        assert!(types.fits(never, user_ty));
    }

    #[test]
    fn display_uses_familiar_names() {
        let mut types = Types::new();
        let (s, i, n) = (types.string, types.integer, types.null);
        assert_eq!(types.display(s), "string");
        assert_eq!(types.display(i), "integer");
        let maybe = types.union([s, n]);
        let list = types.array(maybe);
        assert_eq!(types.display(list), "(string | null)[]");
        let id = types.intern(TypeKind::Int(IntKind::S64));
        assert_eq!(types.display(id), "integer");
        // Aliases of unions are shown; aliases of primitives aren't.
        let paid = string_lit(&mut types, "paid");
        let pending = string_lit(&mut types, "pending");
        let status = types.union([paid, pending]);
        types.name_alias(status, "Status");
        types.name_alias(i, "UserId");
        assert_eq!(types.display(status), "Status");
        assert_eq!(types.display(i), "integer");
    }
}
