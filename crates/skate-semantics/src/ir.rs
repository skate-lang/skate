//! The typed IR: what the checker hands to the backends.
//!
//! A tree of statements and expressions with structured control flow and
//! flat locals. Every expression has a type and a span; names are gone
//! (references are ids), implicit subtyping is an explicit `Coerce`, and
//! sugar (compound assignment, named and default arguments, shorthand
//! fields) is spelled out. Backends never read syntax trees.

use std::fmt::Write as _;
use std::ops::Range;

use skate_diagnostics::FileId;

use crate::DefId;
use crate::types::{DefaultAt, TypeDeclId, TypeId, Types};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FunctionId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SpanId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequirementId(pub u32);

/// The whole program, lowered.
#[derive(Debug, Default, Clone)]
pub struct Module {
    pub functions: Vec<Function>,
    /// The stable name each function is rendered by, parallel to
    /// `functions`: filled in once lowering is done, by
    /// `crate::symbols`. Empty while the checker is still adding
    /// functions.
    pub symbols: Vec<String>,
    /// Top-level constants, each computed by its initialiser function.
    pub globals: Vec<Global>,
    pub spans: Vec<(FileId, Range<usize>)>,
    /// For a call written with a name (`f(x)`, `a.b(x)`, a property
    /// read `a.b`), the span of that name, by the call's own span and
    /// sorted by it: a call is located at what it calls, so each call
    /// in a chain gets its own line and column in a stack trace.
    pub call_names: Vec<(SpanId, SpanId)>,
    /// Required `self` functions called on abstract types: for each, the
    /// function that provides it for every concrete type that has it.
    pub dispatch: Vec<Dispatch>,
    /// Operator hooks whose operands are all one record type: what a
    /// `CallHook` on values of that type runs.
    pub operator_hooks: Vec<OperatorHook>,
    /// `Error`'s `message`, for reporting a failure that stopped a run.
    pub error_message: Option<RequirementId>,
    /// Each test file's top-level calls, in order, as one function.
    pub test_top_levels: Vec<(FileId, FunctionId)>,
    /// Stored fields with a setter, by type and field position: the
    /// function every decoded value passes through, as a built one does.
    pub field_setters: Vec<(TypeDeclId, u32, FunctionId)>,
    /// Every field default, by where it's written, sorted: the function
    /// a decoder calls for a field whose key is absent, as a
    /// construction leaving the field out does.
    pub field_defaults: Vec<(DefaultAt, FunctionId)>,
    /// The files `embedFile` and `embedFiles` made part of the program,
    /// each once, read when it was checked: what `ExprKind::EmbeddedFile`
    /// indexes.
    pub embedded: Vec<crate::embed::Embedded>,
    /// The languages a translator serves with missing messages that come
    /// from the default unannounced, each the warning the program logs as
    /// it starts: a headline, then the lines that explain it.
    pub announcements: Vec<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct OperatorHook {
    pub name: String,
    pub decl: TypeDeclId,
    pub function: FunctionId,
}

/// One requirement's dispatch table.
#[derive(Debug, Clone)]
pub struct Dispatch {
    /// The abstract type that declares the requirement.
    pub declared_on: TypeDeclId,
    pub name: String,
    /// For each concrete type (by its tag) that provides it.
    pub table: Vec<(TypeDeclId, FunctionId)>,
}

impl Module {
    pub fn function(&self, id: FunctionId) -> &Function {
        &self.functions[id.0 as usize]
    }

    /// The name renderings call this function by: `@skate.array.$Item[].length`,
    /// `index.Circle.label`. See `crate::symbols` for how it is built
    /// and why it isn't the function's id.
    pub fn symbol(&self, id: FunctionId) -> &str {
        self.symbols
            .get(id.0 as usize)
            .expect("symbols are assigned once lowering is done")
    }

    /// The function a field's default is lowered to: `None` when it
    /// had errors, and so was never lowered.
    pub fn field_default(&self, at: DefaultAt) -> Option<FunctionId> {
        self.field_defaults
            .binary_search_by_key(&at, |&(at, _)| at)
            .ok()
            .map(|i| self.field_defaults[i].1)
    }

    pub fn span(&self, id: SpanId) -> &(FileId, Range<usize>) {
        &self.spans[id.0 as usize]
    }

    /// The span of the name a call is written with, when it has one.
    pub fn call_name(&self, call: SpanId) -> Option<SpanId> {
        self.call_names
            .binary_search_by_key(&call, |&(at, _)| at)
            .ok()
            .map(|i| self.call_names[i].1)
    }
}

#[derive(Debug, Clone)]
pub struct Function {
    /// For stack traces: the constant's name, or the enclosing one's with
    /// an ordinal for a lambda (`main#1`).
    pub name: String,
    pub file: FileId,
    pub def: Option<DefId>,
    pub params: Vec<LocalId>,
    /// Every binding, parameter and capture, flat.
    pub locals: Vec<Local>,
    /// For a lambda: its locals that hold captured values, in the order
    /// `MakeClosure` passes them.
    pub captures: Vec<LocalId>,
    pub ret: TypeId,
    pub body: Block,
    /// Declared with a `native` body in a standard-library file.
    pub native: bool,
    /// The body had errors, or uses something not lowered yet; no backend
    /// runs it.
    pub poisoned: bool,
}

#[derive(Debug, Clone)]
pub struct Local {
    pub name: String,
    pub ty: TypeId,
    pub mutable: bool,
}

#[derive(Debug, Clone)]
pub struct Global {
    pub name: String,
    pub def: DefId,
    pub ty: TypeId,
    pub init: FunctionId,
}

#[derive(Debug, Default, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let(LocalId, Expr),
    Assign(Place, Expr),
    Expr(Expr),
    If(Expr, Block, Block),
    Loop(Block),
    Break,
    Continue,
    Return(Option<Expr>),
    /// `defer <statement>`: run when the enclosing block ends, on every
    /// way out of it, in reverse order of the `defer`s. It can't leave.
    Defer(Block),
}

/// Where an assignment writes: a local, or a field or element within one.
#[derive(Debug, Clone)]
pub enum Place {
    Local(LocalId),
    Field(Box<Place>, FieldRef),
    Index(Box<Place>, Box<Expr>),
}

/// A field, by its position in the static type's field list (declared
/// order for a named type, name order for an anonymous one).
#[derive(Debug, Clone)]
pub struct FieldRef {
    pub index: u32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: TypeId,
    pub span: SpanId,
}

#[derive(Debug, Clone)]
pub enum Const {
    /// A whole number, in range for the expression's type.
    Int {
        negative: bool,
        magnitude: u128,
    },
    /// A fraction as written (without `_`), for a `decimal` or `float`.
    Fraction(String),
    String(String),
    Bool(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Negate,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
    /// `&&` and `||` evaluate their right side only when needed.
    And,
    Or,
    /// A number converted to the expression's type: a widening one
    /// always succeeds; a narrowing one gives a `Result` that fails with
    /// `OutOfRange` when the value isn't exactly a value of the target.
    Convert,
    /// `Map(record)`: a `Map` from a record's field names to their values.
    MapFromRecord,
    /// `bytes(text)`: the text's UTF-8 bytes.
    BytesFromText,
    /// `string(data)`: the bytes as text, or an `InvalidUtf8`.
    TextFromBytes,
    /// A `Map`'s entries as an `Iterator<{ key, value }>`. Takes the
    /// map and the entry record's type, which says what to build.
    MapEntries,
    /// `Set(items)` from an array, a `Set` or an `Iterator`, dropping
    /// repeats.
    SetFrom,
    /// An array's element or a map's value by key, as a `Result` (the
    /// `@get` contract): `IndexOutOfRange` or `MissingKey` when absent.
    Get,
    /// An array's number of elements.
    Length,
    /// An array's element at an index known to be in range (a `for`
    /// loop's).
    Element,
    /// An `Iterator` over an array or a `Set`, in insertion order. A
    /// `Map` goes through `MapEntries`, which builds its records.
    Iterate,
    /// Whether an iterator has no items left. Iterators are handles to
    /// state that `IteratorNext` advances; a `for` loop asks this before
    /// each item.
    IteratorDone,
    /// An iterator's next item, after `IteratorDone` said there is one.
    IteratorNext,
    /// A built-in value (a number, `boolean`, `string` or `null`) as text:
    /// what a template interpolation shows. `null` shows as nothing.
    ToText,
    /// `templates.join(separator)` on text templates with unfilled
    /// placeholders, or on pages with a page between them: one template,
    /// the separator between them.
    TemplateJoin,
    /// `queries.join(separator)`: one query, the separator (a query too)
    /// between them.
    SqlJoin,
}

impl PrimOp {
    fn name(self) -> &'static str {
        match self {
            PrimOp::Add => "add",
            PrimOp::Subtract => "subtract",
            PrimOp::Multiply => "multiply",
            PrimOp::Divide => "divide",
            PrimOp::Remainder => "remainder",
            PrimOp::Negate => "negate",
            PrimOp::Less => "less",
            PrimOp::LessEqual => "less_equal",
            PrimOp::Greater => "greater",
            PrimOp::GreaterEqual => "greater_equal",
            PrimOp::Equal => "equal",
            PrimOp::NotEqual => "not_equal",
            PrimOp::And => "and",
            PrimOp::Or => "or",
            PrimOp::Convert => "convert",
            PrimOp::MapFromRecord => "map_from_record",
            PrimOp::BytesFromText => "bytes_from_text",
            PrimOp::TextFromBytes => "text_from_bytes",
            PrimOp::MapEntries => "map_entries",
            PrimOp::SetFrom => "set_from",
            PrimOp::Get => "get",
            PrimOp::Length => "length",
            PrimOp::Element => "element",
            PrimOp::Iterate => "iterate",
            PrimOp::IteratorDone => "iterator_done",
            PrimOp::IteratorNext => "iterator_next",
            PrimOp::ToText => "to_text",
            PrimOp::TemplateJoin => "template_join",
            PrimOp::SqlJoin => "sql_join",
        }
    }
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Const(Const),
    Null,
    Local(LocalId),
    Global(GlobalId),
    /// A top-level function used as a value.
    Function(FunctionId),
    /// A record with its fields in the type's order; `tag` is set for a
    /// named type.
    MakeRecord {
        tag: Option<TypeDeclId>,
        fields: Vec<Expr>,
    },
    GetField(Box<Expr>, FieldRef),
    MakeArray(Vec<Expr>),
    /// A direct call; arguments in declaration order, defaults filled in.
    Call {
        callee: FunctionId,
        args: Vec<Expr>,
    },
    /// A call to a `mutable self` function: the first argument is the
    /// value at `place`, and the function's final `self` is written back
    /// to it (copy-in, copy-out).
    CallMutating {
        callee: FunctionId,
        place: Place,
        args: Vec<Expr>,
    },
    /// A call to a required `self` function on a value of an abstract
    /// type: dispatched on the value's runtime tag through
    /// `Module::dispatch`. For a `mutable self` requirement, `place` is
    /// where the provider's final `self` is written back, as for
    /// `CallMutating`.
    CallRequired {
        requirement: RequirementId,
        args: Vec<Expr>,
        place: Option<Place>,
    },
    /// A hook called on values of a type variable (`a + b` where
    /// `a: $Number extends { @add }`): the hook for the values' runtime
    /// type, the language's own for built-in types.
    CallHook {
        hook: String,
        args: Vec<Expr>,
    },
    /// A type passed as an argument (`db.fetchOne(User, query)`): what the
    /// callee's `$Row: type` parameter stands for in this call. Bodies
    /// stay polymorphic; natives such as decoders read it.
    TypeArg(TypeId),
    /// `embedFile('assets/site.css')`: the `EmbeddedFile` for
    /// `Module::embedded[i]`, whose bytes were read when the program was
    /// checked.
    EmbeddedFile(u32),
    /// A call through a function value.
    CallValue {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    MakeClosure {
        function: FunctionId,
        captures: Vec<Expr>,
    },
    PrimOp(PrimOp, Vec<Expr>),
    /// An implicit subtyping step: the value's type is `value.ty`, the
    /// expression's is the target.
    Coerce(Box<Expr>),
    /// `cond ? then : else` as a value.
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a ?? b` on a nullable value: `a` unless it's `null`.
    OrElse(Box<Expr>, Box<Expr>),
    /// Statements, then a value.
    Block(Block, Box<Expr>),
    /// `panic(message)`; after `??` on a `Result`, the failure that
    /// caused it.
    Panic(Box<Expr>, Option<Box<Expr>>),
    /// Whether a value of a union passes a test: `x is Admin`, a `match`
    /// arm. Always `boolean`.
    TypeTest(Box<Expr>, Test),
    /// A value known (by a passed test) to have the expression's type,
    /// which is narrower than the value's.
    Downcast(Box<Expr>),
    /// A successful `Result` holding the value.
    MakeOk(Box<Expr>),
    /// A failed `Result` holding the error; the span is its first step
    /// in the error return trace.
    MakeFailure(Box<Expr>, SpanId),
    /// Whether a `Result` failed. Always `boolean`.
    IsFailure(Box<Expr>),
    /// The value of a `Result` known to have succeeded.
    UnwrapOk(Box<Expr>),
    /// The error of a `Result` known to have failed.
    UnwrapFailure(Box<Expr>),
    /// A failed `Result` passed on (by `try`), with the span added to its
    /// error return trace.
    Propagate(Box<Expr>, SpanId),
    /// A `Result` (the first) made while handling the failure in the
    /// second (`?? fail`, `.catch`): if it failed, its error return
    /// trace starts with the handled failure's.
    ContinueTrace(Box<Expr>, Box<Expr>),
    /// A template with unfilled placeholders, in order: its text, the
    /// values of its interpolations (each a `string`, or a template whose
    /// placeholders it takes on) and its placeholders.
    Template(Vec<TemplatePart>),
    /// `template.fill({ … })`: these placeholders
    /// filled. A `string` (or `Html`) when none are left open, otherwise
    /// the template with the rest.
    Render(Box<Expr>, Vec<Filling>),
    /// A SQL query, part by part.
    Sql(Vec<SqlPart>),
    /// A value written in an HTML template's slot, escaped for where the
    /// slot is: a `string`, or for a whole attribute a `boolean` or
    /// `null`. Gives the HTML text.
    Escape(Box<Expr>, Box<Slot>),
    /// A place control never reaches: the fallback of an exhaustive
    /// `match`.
    Unreachable,
    /// Something that wasn't lowered (an error, or a construct of a later
    /// checker stage); its function is poisoned.
    Error,
}

/// A part of a template with unfilled placeholders.
#[derive(Debug, Clone)]
pub enum TemplatePart {
    Text(String),
    /// A `string`, or another template (its placeholders become this
    /// one's).
    Value(Expr),
    /// A placeholder; in an HTML template, with where it is.
    Placeholder(String, Option<Slot>),
    /// A choice between variants by placeholders' values: a translated
    /// message's `.match`.
    Select(Selection),
    /// A translated message's placeholder: its value written for the
    /// message's language (a number in its form) and isolated from the
    /// text around it; in an HTML message, with where it is.
    Format {
        name: String,
        slot: Option<Slot>,
        locale: String,
        number: bool,
    },
    /// A translated message's markup, `{#link}…{/link}`, around the
    /// parts it wraps: filled with a page template whose `{$content}`
    /// takes them.
    Wrap(String, Vec<TemplatePart>),
}

/// A translated message's `.match`: its selectors, by placeholder, and
/// its variants, made of text and placeholders.
#[derive(Debug, Clone)]
pub struct Selection {
    /// The message's language, whose plural rules a plural selector asks.
    pub locale: String,
    /// Each selector's placeholder, and whether it's a number chosen by
    /// its plural category (else a string matched exactly).
    pub selectors: Vec<(String, bool)>,
    pub variants: Vec<Variant>,
}

/// One of a selection's variants: a key per selector (`None` for `*`)
/// and its parts, text and placeholders only.
#[derive(Debug, Clone)]
pub struct Variant {
    pub keys: Vec<Option<String>>,
    pub parts: Vec<TemplatePart>,
}

/// A part of a SQL query.
#[derive(Debug, Clone)]
pub enum SqlPart {
    /// SQL text from the template.
    Text(String),
    /// A value, bound as a parameter.
    Bind(Expr),
    /// A query, inserted with its values and placeholders.
    Fragment(Expr),
    /// A `string`, as a quoted identifier.
    Identifier(Expr),
    /// A `string`, as a sort direction (`ASC` or `DESC`).
    Direction(Expr),
    Placeholder(String),
}

/// A placeholder's value in `fill`: shown as text (a `string`;
/// for HTML, also a `boolean` or `null`), or `Html` inserted as markup.
#[derive(Debug, Clone)]
pub struct Filling {
    pub name: String,
    pub value: Expr,
    pub markup: bool,
}

pub use skate_html::Slot;

/// What a type test checks.
#[derive(Debug, Clone)]
pub enum Test {
    /// The value's runtime tag is this record type or one of its
    /// subtypes.
    Tag(TypeDeclId),
    /// The value is of a built-in type: a number type, `string`,
    /// `boolean`, an array, a function.
    Kind(TypeId),
    Null,
    /// Anything but `null`: what an opaque type's arm tests, since a
    /// value *is* what the type holds and there is no tag to look for.
    NotNull,
    /// The value has every field this record type names, each holding a
    /// value of that field's type, checked at run time: a `Json` is read
    /// as `readAs` reads it, and any other value by its own fields. What
    /// a test on a type variable or a `Json` lowers to; named types are
    /// told apart by their tags instead.
    Shape(TypeId),
}

/// Writes the module as text, for `skate build --emit intermediate` and
/// snapshots.
pub fn pretty(module: &Module, types: &Types) -> String {
    write_module(module, types, &|_, _| true, true)
}

/// Writes the globals and functions of the files `keep` accepts.
pub fn pretty_files(module: &Module, types: &Types, keep: &dyn Fn(FileId) -> bool) -> String {
    write_module(module, types, &|file, _| keep(file), true)
}

/// Writes the globals, dispatch tables and functions whose function
/// `keep` accepts, given its file and its symbol (`index.total`).
pub fn pretty_where(module: &Module, types: &Types, keep: &dyn Fn(FileId, &str) -> bool) -> String {
    write_module(module, types, keep, false)
}

/// `every_dispatch` writes every dispatch table, as the whole program or
/// some of its files show them; otherwise only those calling a function
/// `keep` accepts.
fn write_module(
    module: &Module,
    types: &Types,
    keep: &dyn Fn(FileId, &str) -> bool,
    every_dispatch: bool,
) -> String {
    let kept = |id: FunctionId| keep(module.function(id).file, module.symbol(id));
    let mut out = String::new();
    let globals = module
        .globals
        .iter()
        .enumerate()
        .filter(|(_, g)| kept(g.init))
        .collect::<Vec<_>>();
    for (i, global) in &globals {
        let _ = writeln!(
            out,
            "global g{i} {}: {} = {}",
            global.name,
            types.display(global.ty),
            module.symbol(global.init)
        );
    }
    if !globals.is_empty() {
        out.push('\n');
    }
    let mut dispatched = false;
    for (i, dispatch) in module.dispatch.iter().enumerate() {
        if !every_dispatch && !dispatch.table.iter().any(|&(_, f)| kept(f)) {
            continue;
        }
        dispatched = true;
        let table: Vec<String> = dispatch
            .table
            .iter()
            .map(|(decl, f)| format!("{} => {}", types.decl(*decl).name, module.symbol(*f)))
            .collect();
        let _ = writeln!(
            out,
            "dispatch r{i} {}.{}: {}",
            types.decl(dispatch.declared_on).name,
            dispatch.name,
            table.join(", ")
        );
    }
    if dispatched {
        out.push('\n');
    }
    // Every embedded file, as the code that names it shows it: its path,
    // size and the start of its hash, never its bytes.
    for (i, file) in module.embedded.iter().enumerate() {
        let hash: String = file.hash[..4].iter().map(|b| format!("{b:02x}")).collect();
        let written = if file.written == file.path {
            String::new()
        } else {
            format!(" (matched by '{}')", file.written)
        };
        let _ = writeln!(
            out,
            "embedded #{i} '{}'{written}: {} bytes, sha256 {hash}…",
            file.path,
            file.contents.len()
        );
    }
    if !module.embedded.is_empty() {
        out.push('\n');
    }
    let mut first = true;
    for (i, function) in module.functions.iter().enumerate() {
        if !kept(FunctionId(i as u32)) {
            continue;
        }
        if !first {
            out.push('\n');
        }
        first = false;
        Printer {
            out: &mut out,
            module,
            types,
            function,
        }
        .function(FunctionId(i as u32));
    }
    out
}

struct Printer<'a> {
    out: &'a mut String,
    module: &'a Module,
    types: &'a Types,
    function: &'a Function,
}

impl Printer<'_> {
    fn function(&mut self, id: FunctionId) {
        let f = self.function;
        let params: Vec<String> = f.params.iter().map(|&p| self.local(p)).collect();
        let _ = write!(
            self.out,
            "fn {}({}): {}",
            self.module.symbol(id),
            params.join(", "),
            self.types.display(f.ret)
        );
        if !f.captures.is_empty() {
            let captures: Vec<String> = f.captures.iter().map(|&c| self.local(c)).collect();
            let _ = write!(self.out, " captures [{}]", captures.join(", "));
        }
        if f.poisoned {
            self.out.push_str(" poisoned");
        }
        if f.native {
            self.out.push_str(" = native\n");
            return;
        }
        self.out.push_str(" {\n");
        self.block(&f.body, 1);
        self.out.push_str("}\n");
    }

    /// Where a failure is made or passed on, for its trace, written as
    /// the byte offset in the function's own file (`@1407`). Never the
    /// span's index in the program-wide table: every standard-library
    /// change renumbers that, so a snapshot would move for code it
    /// doesn't contain. No case in the corpus has a site outside its
    /// function's file; one would be marked, since the offset alone
    /// would then point into the wrong text.
    fn site(&mut self, site: SpanId) {
        let (file, range) = &self.module.spans[site.0 as usize];
        let _ = write!(self.out, " @{}", range.start);
        if *file != self.function.file {
            self.out.push_str(" (in another file)");
        }
    }

    fn local(&self, id: LocalId) -> String {
        let local = &self.function.locals[id.0 as usize];
        format!(
            "{}{}%{}: {}",
            if local.mutable { "mutable " } else { "" },
            local.name,
            id.0,
            self.types.display(local.ty)
        )
    }

    fn indent(&mut self, depth: usize) {
        for _ in 0..depth {
            self.out.push_str("    ");
        }
    }

    fn block(&mut self, block: &Block, depth: usize) {
        for stmt in &block.stmts {
            self.stmt(stmt, depth);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, depth: usize) {
        self.indent(depth);
        match stmt {
            Stmt::Let(local, value) => {
                let local = self.local(*local);
                let _ = write!(self.out, "let {local} = ");
                self.expr(value, depth);
                self.out.push('\n');
            }
            Stmt::Assign(place, value) => {
                self.place(place, depth);
                self.out.push_str(" = ");
                self.expr(value, depth);
                self.out.push('\n');
            }
            Stmt::Expr(value) => {
                self.expr(value, depth);
                self.out.push('\n');
            }
            Stmt::If(cond, then, otherwise) => {
                self.out.push_str("if ");
                self.expr(cond, depth);
                self.out.push_str(" {\n");
                self.block(then, depth + 1);
                self.indent(depth);
                if otherwise.stmts.is_empty() {
                    self.out.push_str("}\n");
                } else {
                    self.out.push_str("} else {\n");
                    self.block(otherwise, depth + 1);
                    self.indent(depth);
                    self.out.push_str("}\n");
                }
            }
            Stmt::Loop(body) => {
                self.out.push_str("loop {\n");
                self.block(body, depth + 1);
                self.indent(depth);
                self.out.push_str("}\n");
            }
            Stmt::Defer(body) => {
                self.out.push_str("defer {\n");
                self.block(body, depth + 1);
                self.indent(depth);
                self.out.push_str("}\n");
            }
            Stmt::Break => self.out.push_str("break\n"),
            Stmt::Continue => self.out.push_str("continue\n"),
            Stmt::Return(None) => self.out.push_str("return\n"),
            Stmt::Return(Some(value)) => {
                self.out.push_str("return ");
                self.expr(value, depth);
                self.out.push('\n');
            }
        }
    }

    fn place(&mut self, place: &Place, depth: usize) {
        match place {
            Place::Local(id) => {
                let name = &self.function.locals[id.0 as usize].name;
                let _ = write!(self.out, "{name}%{}", id.0);
            }
            Place::Field(base, field) => {
                self.place(base, depth);
                let _ = write!(self.out, ".{}#{}", field.name, field.index);
            }
            Place::Index(base, index) => {
                self.place(base, depth);
                self.out.push('[');
                self.expr(index, depth);
                self.out.push(']');
            }
        }
    }

    /// Where an HTML or XML value goes: ` @attribute`, or with a whole
    /// attribute ` @attribute whole " disabled"`.
    fn slot(&mut self, slot: &Slot) {
        let context = match slot.context {
            skate_html::Context::Text => "text",
            skate_html::Context::EscapableText => "escapable_text",
            skate_html::Context::Attribute => "attribute",
            skate_html::Context::UrlWhole => "url",
            skate_html::Context::UrlPath => "url_path",
            skate_html::Context::UrlQuery => "url_query",
            skate_html::Context::JsonScript => "json_script",
            skate_html::Context::XmlText => "xml_text",
            skate_html::Context::XmlAttribute => "xml_attribute",
        };
        let _ = write!(self.out, " @{context}");
        if let Some(whole) = &slot.whole {
            let _ = write!(self.out, " whole {:?}", whole.bare);
        }
    }

    /// A template's parts, comma-separated; a selection as `select(…)`
    /// with its selectors, then each variant's keys and parts.
    fn template_parts(&mut self, parts: &[TemplatePart], depth: usize) {
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            match part {
                TemplatePart::Text(text) => {
                    let _ = write!(self.out, "{text:?}");
                }
                TemplatePart::Value(value) => self.expr(value, depth),
                TemplatePart::Placeholder(name, slot) => {
                    let _ = write!(self.out, "${name}");
                    if let Some(slot) = slot {
                        self.slot(slot);
                    }
                }
                TemplatePart::Format {
                    name,
                    slot,
                    locale,
                    number,
                } => {
                    let kind = if *number { "number" } else { "text" };
                    let _ = write!(self.out, "format ${name} {kind} {locale}");
                    if let Some(slot) = slot {
                        self.slot(slot);
                    }
                }
                TemplatePart::Wrap(name, parts) => {
                    let _ = write!(self.out, "wrap ${name}(");
                    self.template_parts(parts, depth);
                    self.out.push(')');
                }
                TemplatePart::Select(selection) => {
                    let _ = write!(self.out, "select {}", selection.locale);
                    for (name, plural) in &selection.selectors {
                        let kind = if *plural { "plural" } else { "exact" };
                        let _ = write!(self.out, " ${name} {kind}");
                    }
                    self.out.push('(');
                    for (i, variant) in selection.variants.iter().enumerate() {
                        if i > 0 {
                            self.out.push_str("; ");
                        }
                        let keys: Vec<String> = variant
                            .keys
                            .iter()
                            .map(|key| match key {
                                Some(key) => format!("{key:?}"),
                                None => "*".to_string(),
                            })
                            .collect();
                        let _ = write!(self.out, "{}: ", keys.join(" "));
                        self.template_parts(&variant.parts, depth);
                    }
                    self.out.push(')');
                }
            }
        }
    }

    fn wrap(&mut self, name: &str, value: &Expr, depth: usize) {
        let _ = write!(self.out, "{name}(");
        self.expr(value, depth);
        self.out.push(')');
    }

    fn list(&mut self, items: &[Expr], depth: usize) {
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            self.expr(item, depth);
        }
    }

    fn expr(&mut self, expr: &Expr, depth: usize) {
        match &expr.kind {
            ExprKind::Const(Const::Int {
                negative,
                magnitude,
            }) => {
                let _ = write!(
                    self.out,
                    "{}{magnitude}: {}",
                    if *negative { "-" } else { "" },
                    self.types.display(expr.ty)
                );
            }
            ExprKind::Const(Const::Fraction(text)) => {
                let _ = write!(self.out, "{text}: {}", self.types.display(expr.ty));
            }
            ExprKind::Const(Const::String(text)) => {
                let _ = write!(self.out, "{text:?}");
            }
            ExprKind::Const(Const::Bool(value)) => {
                let _ = write!(self.out, "{value}");
            }
            ExprKind::Null => self.out.push_str("null"),
            ExprKind::Local(id) => {
                let name = &self.function.locals[id.0 as usize].name;
                let _ = write!(self.out, "{name}%{}", id.0);
            }
            ExprKind::Global(id) => {
                let _ = write!(self.out, "g{}", id.0);
            }
            ExprKind::Function(id) => {
                let _ = write!(self.out, "{}", self.module.symbol(*id));
            }
            ExprKind::MakeRecord { tag, fields } => {
                let name = match tag {
                    Some(decl) => self.types.decl(*decl).name.clone(),
                    None => "record".to_string(),
                };
                let _ = write!(self.out, "{name} {{ ");
                self.list(fields, depth);
                self.out.push_str(" }");
            }
            ExprKind::GetField(base, field) => {
                self.expr(base, depth);
                let _ = write!(self.out, ".{}#{}", field.name, field.index);
            }
            ExprKind::MakeArray(items) => {
                self.out.push('[');
                self.list(items, depth);
                let _ = write!(self.out, "]: {}", self.types.display(expr.ty));
            }
            ExprKind::Call { callee, args } => {
                let _ = write!(self.out, "call {}(", self.module.symbol(*callee));
                self.list(args, depth);
                self.out.push(')');
            }
            ExprKind::CallMutating {
                callee,
                place,
                args,
            } => {
                let _ = write!(self.out, "call_mutating {}(", self.module.symbol(*callee));
                self.list(args, depth);
                self.out.push_str(") into ");
                self.place(place, depth);
            }
            ExprKind::CallRequired {
                requirement,
                args,
                place,
            } => {
                let _ = write!(self.out, "call_required r{}(", requirement.0);
                self.list(args, depth);
                self.out.push(')');
                if let Some(place) = place {
                    self.out.push_str(" into ");
                    self.place(place, depth);
                }
            }
            ExprKind::TypeArg(ty) => {
                let _ = write!(self.out, "type {}", self.types.display(*ty));
            }
            ExprKind::EmbeddedFile(index) => {
                let _ = write!(self.out, "embedded #{index}");
            }
            ExprKind::CallHook { hook, args } => {
                let _ = write!(self.out, "call_hook {hook}(");
                self.list(args, depth);
                self.out.push(')');
            }
            ExprKind::CallValue { callee, args } => {
                self.out.push_str("call_value ");
                self.expr(callee, depth);
                self.out.push('(');
                self.list(args, depth);
                self.out.push(')');
            }
            ExprKind::MakeClosure { function, captures } => {
                let _ = write!(self.out, "closure {} [", self.module.symbol(*function));
                self.list(captures, depth);
                self.out.push(']');
            }
            ExprKind::PrimOp(op, args) => {
                let _ = write!(self.out, "{}(", op.name());
                self.list(args, depth);
                self.out.push(')');
            }
            ExprKind::Coerce(value) => {
                self.out.push_str("coerce(");
                self.expr(value, depth);
                let _ = write!(self.out, " to {})", self.types.display(expr.ty));
            }
            ExprKind::If(cond, then, otherwise) => {
                self.out.push_str("if(");
                self.list(
                    &[(**cond).clone(), (**then).clone(), (**otherwise).clone()],
                    depth,
                );
                self.out.push(')');
            }
            ExprKind::OrElse(value, fallback) => {
                self.out.push_str("or_else(");
                self.expr(value, depth);
                self.out.push_str(", ");
                self.expr(fallback, depth);
                self.out.push(')');
            }
            ExprKind::Block(block, value) => {
                self.out.push_str("{\n");
                self.block(block, depth + 1);
                self.indent(depth + 1);
                self.expr(value, depth + 1);
                self.out.push('\n');
                self.indent(depth);
                self.out.push('}');
            }
            ExprKind::Panic(message, cause) => {
                self.out.push_str("panic(");
                self.expr(message, depth);
                if let Some(cause) = cause {
                    self.out.push_str(", cause: ");
                    self.expr(cause, depth);
                }
                self.out.push(')');
            }
            ExprKind::TypeTest(value, test) => {
                self.out.push_str("test(");
                self.expr(value, depth);
                match test {
                    Test::Tag(decl) => {
                        let _ = write!(self.out, " is {}", self.types.decl(*decl).name);
                    }
                    Test::Kind(ty) => {
                        let _ = write!(self.out, " is {}", self.types.display(*ty));
                    }
                    Test::Null => self.out.push_str(" is null"),
                    Test::NotNull => self.out.push_str(" is not null"),
                    Test::Shape(ty) => {
                        let _ = write!(self.out, " has the fields of {}", self.types.display(*ty));
                    }
                }
                self.out.push(')');
            }
            ExprKind::Downcast(value) => {
                self.out.push_str("downcast(");
                self.expr(value, depth);
                let _ = write!(self.out, " to {})", self.types.display(expr.ty));
            }
            ExprKind::Unreachable => self.out.push_str("unreachable"),
            ExprKind::MakeOk(value) => self.wrap("ok", value, depth),
            ExprKind::MakeFailure(value, site) => {
                self.out.push_str("failure(");
                self.expr(value, depth);
                self.out.push(')');
                self.site(*site);
            }
            ExprKind::IsFailure(value) => self.wrap("is_failure", value, depth),
            ExprKind::UnwrapOk(value) => self.wrap("unwrap_ok", value, depth),
            ExprKind::UnwrapFailure(value) => self.wrap("unwrap_failure", value, depth),
            ExprKind::Propagate(value, site) => {
                self.out.push_str("propagate(");
                self.expr(value, depth);
                self.out.push(')');
                self.site(*site);
            }
            ExprKind::Template(parts) => {
                self.out.push_str("template(");
                self.template_parts(parts, depth);
                self.out.push(')');
            }
            ExprKind::Render(template, values) => {
                self.out.push_str("render(");
                self.expr(template, depth);
                for filling in values {
                    let markup = if filling.markup { " markup" } else { "" };
                    let _ = write!(self.out, ", {}:{markup} ", filling.name);
                    self.expr(&filling.value, depth);
                }
                self.out.push(')');
            }
            ExprKind::Sql(parts) => {
                self.out.push_str("sql(");
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    let (name, value) = match part {
                        SqlPart::Text(text) => {
                            let _ = write!(self.out, "{text:?}");
                            continue;
                        }
                        SqlPart::Placeholder(name) => {
                            let _ = write!(self.out, "${name}");
                            continue;
                        }
                        SqlPart::Bind(value) => ("bind", value),
                        SqlPart::Fragment(value) => ("fragment", value),
                        SqlPart::Identifier(value) => ("identifier", value),
                        SqlPart::Direction(value) => ("direction", value),
                    };
                    let _ = write!(self.out, "{name} ");
                    self.expr(value, depth);
                }
                self.out.push(')');
            }
            ExprKind::Escape(value, slot) => {
                self.out.push_str("escape(");
                self.expr(value, depth);
                self.slot(slot);
                self.out.push(')');
            }
            ExprKind::ContinueTrace(value, from) => {
                self.out.push_str("continue_trace(");
                self.expr(value, depth);
                self.out.push_str(", from: ");
                self.expr(from, depth);
                self.out.push(')');
            }
            ExprKind::Error => self.out.push_str("<error>"),
        }
    }
}
