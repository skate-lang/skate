//! Name resolution and type checking.
//!
//! [`analyze`] takes a [`Program`] (a project's files plus the standard
//! library) and produces an [`Analysis`]: the semantic diagnostics, every
//! definition, and what each name refers to (for go-to-definition and
//! references in the language server).
//!
//! The design (see the type-checker research) keeps stable ids in every
//! output — [`DefId`]s for definitions, file ids and byte ranges for
//! names — and never stores syntax nodes, so results can be cached and
//! shared.
//!
//! For now this covers names: definitions, imports, scopes with no
//! shadowing, unknown names, cycles between top-level values. Types come
//! next.

mod builtins;
pub mod capabilities;
mod check;
mod check_errors;
mod check_lints;
mod collect;
pub mod commands;
mod cycles;
pub mod destinations;
pub mod docs;
pub mod docs_json;
pub mod embed;
pub mod entrypoint;
pub mod examples;
pub mod file_grants;
mod forms;
mod hooks;
pub mod i18n;
pub mod ir;
pub mod lookalikes;
pub mod parameters;
mod program;
pub mod reach;
mod resolve;
mod returns;
pub mod scripts;
mod signatures;
mod sql;
mod symbols;
pub mod types;

use std::collections::HashMap;

use std::ops::Range;

pub use builtins::TYPES as BUILTIN_TYPES;
pub use collect::NEVER_IMPORTED;
pub use program::{
    CatalogFile, FileInfo, PackageInfo, PackageSource, Program, Project, STD_FILES, ScriptSource,
    list_catalogs, locate_std_file,
};
use skate_diagnostics::{Diagnostic, FileId, Level, Span};

/// Identifies a definition within one analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefId(pub u32);

/// What a top-level definition is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefKind {
    /// A constant whose value is a lambda.
    Function,
    /// Any other constant (or a name from destructuring).
    Value,
    Type,
    /// A function whose first parameter is `self`, for the named type: only
    /// callable as `value.name()`, or read as `value.name` when it's
    /// declared with `property`.
    SelfFunction {
        type_name: String,
        property: bool,
    },
    /// `Type.name`, declared in the type's file.
    Associated {
        type_name: String,
    },
    /// `@add` and friends: called by the language, never by name.
    Hook,
    /// `setter sku = …` in a record type's body: run by the language when
    /// the member is assigned (and, for a stored field, whenever a value
    /// is put in it), never called by name.
    Setter {
        type_name: String,
    },
}

#[derive(Debug, Clone)]
pub struct Def {
    pub name: String,
    pub kind: DefKind,
    pub file: FileId,
    /// The range of the name in its declaration.
    pub name_range: Range<usize>,
    /// The range of the whole declaration (for outlines).
    pub range: Range<usize>,
    pub exported: bool,
}

/// What a name refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// A top-level definition (possibly in another file).
    Def(DefId),
    /// A parameter, local constant or binding: where it was declared.
    Local { file: FileId, range: Range<usize> },
    /// A built-in name or type (`ok`, `panic`, `string`, …).
    Builtin,
}

/// The result of analysing a program.
#[derive(Debug, Default, Clone)]
pub struct Analysis {
    pub diagnostics: Vec<Diagnostic>,
    /// Warnings the checker finds on the way, for the lint stage of `skate check` (which
    /// adds its own): they need the checker's types and coverage, but
    /// aren't errors.
    pub lints: Vec<Diagnostic>,
    pub defs: Vec<Def>,
    /// Definitions by name, in declaration order.
    by_name: HashMap<String, Vec<DefId>>,
    /// Every resolved name: (file, start offset) → (name range, target).
    resolutions: HashMap<(FileId, usize), (Range<usize>, Resolution)>,
    /// The program's types.
    pub types: types::Types,
    /// The program lowered to the typed IR.
    pub module: ir::Module,
    /// The type of each checked expression, by file and range.
    expr_types: Vec<(FileId, Range<usize>, types::TypeId)>,
    /// Every use of an alias: what hover shows a type as, in the
    /// definition that wrote it.
    alias_sites: Vec<signatures::AliasSite>,
    /// Each `ProfileParameters.decode(T, …)` in the program's own code
    /// whose `T` is a type rather than a type variable: what `skate check`
    /// reads every profile's parameters against.
    pub profile_decodes: Vec<ProfileDecode>,
    /// Each `HttpClient.configure` and `Redis.configure` in the
    /// program's own code whose destination is a literal (for Redis, its
    /// host and port): what `skate check` reads `[network] destinations`
    /// against.
    pub client_destinations: Vec<ClientDestination>,
    /// Each `Database.configure` in the program's own code whose URL is
    /// a literal: what `skate check` reads `[files]` against.
    pub database_urls: Vec<ClientDestination>,
    /// Each `FileReader.open`, `FileWriter.open` and `File` function on
    /// a path in the program's own code whose path is a literal, and
    /// what it does with the path: what `skate check` reads `[files]`
    /// against too.
    pub file_paths: Vec<(ClientDestination, FileUse)>,
    /// Each `Command.configure` in the program's own code whose program is a
    /// literal: what `skate check` reads `[commands] run` against.
    pub command_programs: Vec<ClientDestination>,
    /// Where each local value is declared, by file and name range: not
    /// parameters, local types or top-level names, which are definitions.
    /// What the lint for names nothing reads looks through.
    pub locals: Vec<(FileId, Range<usize>)>,
    /// Every documentable item, with its doc comment and resolved links.
    pub docs: docs::Docs,
    /// Each translated message read in code (`t.welcomeBack`), for the
    /// editor: where it's defined and what hover shows.
    pub messages: Vec<MessageUse>,
    /// Each translator the program builds, with its catalogs: what
    /// `skate check --translations` reports. A chain extended by another
    /// `addMessages` is the longer one only.
    pub translators: Vec<i18n::TranslatorReport>,
    /// Each top-level route table in the program's own code, read from
    /// its code as the conflict check reads it: what `skate routes`
    /// lists.
    pub route_tables: Vec<RouteTable>,
}

/// A `Routes` table read from its code, without running it: each route
/// with its full pattern and the steps it runs inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteTable {
    /// The top-level constant holding it.
    pub name: String,
    pub file: FileId,
    pub routes: Vec<ReadRoute>,
    /// The first expression the reader couldn't follow (a table from a
    /// function call, a pattern or prefix that isn't a literal), when
    /// there is one: what it adds is missing here, and its conflicts
    /// are found as the program loads instead.
    pub unread: Option<(FileId, Range<usize>)>,
}

/// One route of a [`RouteTable`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRoute {
    pub method: String,
    /// The whole pattern, a group's prefix joined: `/admin/users`.
    pub pattern: String,
    /// The handler as written, when it's a name: `handleUsers`.
    pub handler: Option<String>,
    /// The steps it runs inside, outermost first, each as written when
    /// it's a name.
    pub steps: Vec<Option<String>>,
    /// Where its pattern is written, quotes included.
    pub file: FileId,
    pub range: Range<usize>,
    /// The `addRoutes` calls it came through, innermost first: where
    /// each one's group is written, and the prefix it was added under.
    pub via: Vec<(FileId, Range<usize>, String)>,
}

impl ReadRoute {
    /// The route on one line, as `skate routes` shows it: the method,
    /// the pattern, then its steps in the order they run and its
    /// handler, `GET /account  requireUser → handleAccount`. A lambda
    /// shows as `(lambda)`.
    pub fn line(&self) -> String {
        let chain: Vec<String> = self
            .steps
            .iter()
            .chain(std::iter::once(&self.handler))
            .map(|name| name.clone().unwrap_or_else(|| "(lambda)".to_string()))
            .collect();
        format!("{} {}  {}", self.method, self.pattern, chain.join(" → "))
    }
}

/// A translated message read in code.
#[derive(Debug, Clone)]
pub struct MessageUse {
    pub file: FileId,
    /// The field's name, as written: `welcomeBack`.
    pub range: Range<usize>,
    /// Its key in the default language's catalog.
    pub defined: (FileId, Range<usize>),
    /// Hover's Markdown: the default's text and translator's note, then
    /// where else the message stands.
    pub hover: String,
}

/// What a call does with a literal path, for `[files]`'s check: reads a
/// file, writes or removes one (which needs `write`), lists a folder
/// (which needs a folder entry), inspects either (which needs a file
/// entry or a folder entry that is the folder or holds it), or makes a
/// folder (which needs a folder entry under `write` that is it or holds
/// it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileUse {
    Read,
    Write,
    List,
    Inspect,
    CreateFolder,
    Remove,
}

/// A client's destination as the program writes it, and where.
#[derive(Debug, Clone)]
pub struct ClientDestination {
    pub text: String,
    pub file: FileId,
    /// The literal, quotes included.
    pub range: Range<usize>,
}

/// A type the program reads a profile's parameters into, and where.
#[derive(Debug, Clone)]
pub struct ProfileDecode {
    pub ty: types::TypeId,
    pub file: FileId,
    /// The type argument.
    pub range: Range<usize>,
}

impl Analysis {
    pub fn def(&self, id: DefId) -> &Def {
        &self.defs[id.0 as usize]
    }

    pub(crate) fn add_def(&mut self, def: Def) -> DefId {
        let id = DefId(u32::try_from(self.defs.len()).expect("fewer than 2^32 definitions"));
        self.by_name.entry(def.name.clone()).or_default().push(id);
        self.defs.push(def);
        id
    }

    /// The definitions called `name`, with their ids.
    pub(crate) fn defs_named<'a>(
        &'a self,
        name: &str,
    ) -> impl Iterator<Item = (DefId, &'a Def)> + 'a {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .map(|id| (*id, self.def(*id)))
    }

    /// Records what the name at `range` refers to. Name resolution fills
    /// most of these in; the checker adds the ones that need a type to
    /// find, so every use of a name is in one place.
    pub(crate) fn resolve(&mut self, file: FileId, range: Range<usize>, resolution: Resolution) {
        self.resolutions
            .insert((file, range.start), (range, resolution));
    }

    /// What the name starting at `start` in `file` refers to.
    pub(crate) fn resolution(&self, file: FileId, start: usize) -> Option<&Resolution> {
        self.resolutions.get(&(file, start)).map(|(_, r)| r)
    }

    /// Every resolved name: where it is (file, range) and what it
    /// refers to.
    pub fn resolutions(&self) -> impl Iterator<Item = (FileId, &Range<usize>, &Resolution)> {
        self.resolutions
            .iter()
            .map(|((file, _), (range, resolution))| (*file, range, resolution))
    }

    /// The type of the expression or declared name at exactly `range`.
    pub fn type_of(&self, file: FileId, range: &Range<usize>) -> Option<types::TypeId> {
        self.expr_types
            .iter()
            .rev()
            .find(|(f, r, _)| *f == file && r == range)
            .map(|(_, _, ty)| *ty)
    }

    /// The name at `offset` in `file` and what it refers to.
    fn name_at(&self, file: FileId, offset: usize) -> Option<(&Range<usize>, &Resolution)> {
        self.resolutions
            .iter()
            .filter(|((f, _), (range, _))| *f == file && range.contains(&offset))
            .map(|(_, (range, resolution))| (range, resolution))
            .next()
    }

    /// The translated message read at `offset`, if one is.
    pub fn message_at(&self, file: FileId, offset: usize) -> Option<&MessageUse> {
        self.messages
            .iter()
            .find(|m| m.file == file && m.range.start <= offset && offset < m.range.end)
    }

    /// Where the name at `offset` is defined: a file and the range of the
    /// declared name. Also works on the declaration itself. A translated
    /// message's is its key, in the default language's catalog.
    pub fn definition_at(&self, file: FileId, offset: usize) -> Option<(FileId, Range<usize>)> {
        if let Some(message) = self.message_at(file, offset) {
            return Some(message.defined.clone());
        }
        if let Some((_, resolution)) = self.name_at(file, offset) {
            return match resolution {
                Resolution::Def(id) => {
                    let def = self.def(*id);
                    Some((def.file, def.name_range.clone()))
                }
                Resolution::Local { file, range } => Some((*file, range.clone())),
                Resolution::Builtin => None,
            };
        }
        self.defs
            .iter()
            .find(|def| def.file == file && def.name_range.contains(&offset))
            .map(|def| (def.file, def.name_range.clone()))
    }

    /// Every use of the definition (or local) found at `offset`, and its
    /// declaration.
    pub fn references(&self, file: FileId, offset: usize) -> Vec<(FileId, Range<usize>)> {
        let Some(target) = self.definition_at(file, offset) else {
            return Vec::new();
        };
        let mut found: Vec<(FileId, Range<usize>)> = self
            .resolutions
            .iter()
            .filter(|(_, (_, resolution))| match resolution {
                Resolution::Def(id) => {
                    let def = self.def(*id);
                    (def.file, def.name_range.clone()) == target
                }
                Resolution::Local { file, range } => (*file, range.clone()) == target,
                Resolution::Builtin => false,
            })
            .map(|((file, _), (range, _))| (*file, range.clone()))
            .collect();
        found.push(target);
        found.sort_by_key(|(file, range)| (*file, range.start));
        found.dedup();
        found
    }

    /// The innermost expression or declared name at `offset` and its
    /// type, as written in messages (for hover). A type shown by an
    /// alias's name, `Step<string>`, comes with what it stands for.
    pub fn type_at(
        &self,
        file: FileId,
        offset: usize,
    ) -> Option<(Range<usize>, String, Option<String>)> {
        let (range, ty) = self
            .expr_types
            .iter()
            .filter(|(f, range, _)| *f == file && range.start <= offset && offset < range.end)
            .min_by_key(|(_, range, _)| range.len())
            .filter(|(_, _, ty)| !self.types.is_error(*ty))
            .map(|(_, range, ty)| (range.clone(), *ty))?;
        // An alias written in the definition around the cursor is the
        // name the reader knows the type by there.
        let def = self
            .defs
            .iter()
            .filter(|def| def.file == file && def.range.contains(&offset))
            .min_by_key(|def| def.range.len());
        let written = def.and_then(|def| {
            self.alias_sites
                .iter()
                .find(|site| site.file == file && site.ty == ty && def.range.contains(&site.at))
        });
        let shown = match written {
            Some(site) => self.types.display_alias(&site.name),
            None => self.types.display(ty),
        };
        let expanded = self.types.display_expanded(ty);
        let expanded = (written.is_some() || self.types.alias_name(ty).is_some())
            .then_some(expanded)
            .filter(|expanded| *expanded != shown);
        Some((range, shown, expanded))
    }

    /// Everything the analysis holds, written out with its maps sorted:
    /// two analyses of one program are the same exactly when their
    /// fingerprints are. The first part doesn't depend on how types and
    /// functions are numbered (types are written as messages show them,
    /// the IR by its symbols); the second is every field as it is, ids
    /// and all. For the tests that hold the standard library's cached
    /// analysis to a fresh one.
    #[doc(hidden)]
    pub fn fingerprint(&self) -> (String, String) {
        use std::fmt::Write;
        let types = &self.types;
        let mut named = String::new();
        let mut resolutions: Vec<_> = self.resolutions.iter().collect();
        resolutions.sort_by_key(|(key, _)| **key);
        let mut expr_types: Vec<_> = self
            .expr_types
            .iter()
            .map(|(file, range, ty)| (*file, range.start, range.end, types.display(*ty)))
            .collect();
        expr_types.sort();
        let mut alias_sites: Vec<_> = self
            .alias_sites
            .iter()
            .map(|site| {
                (
                    site.file,
                    site.at,
                    types.display(site.ty),
                    &site.name.name,
                    site.name
                        .args
                        .iter()
                        .map(|&arg| types.display(arg))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        // In the order lowered, which keeps each file's in order.
        alias_sites.sort_by_key(|site| site.0);
        let profile_decodes: Vec<_> = self
            .profile_decodes
            .iter()
            .map(|decode| (types.display(decode.ty), decode.file, &decode.range))
            .collect();
        let mut index: Vec<_> = self.docs.index.iter().collect();
        index.sort();
        // The functions in order of their symbols, which name them.
        let ir = ir::pretty(&self.module, types);
        let mut ir: Vec<&str> = ir.split("\n\n").collect();
        ir.sort();
        let ir = ir.join("\n\n");
        let _ = write!(
            named,
            "diagnostics {:#?}\nlints {:#?}\ndefs {:#?}\nresolutions {resolutions:#?}\n\
             expr types {expr_types:#?}\nalias sites {alias_sites:#?}\n\
             profile decodes {profile_decodes:#?}\nclient destinations {:#?}\n\
             database urls {:#?}\nfile paths {:#?}\ncommand programs {:#?}\n\
             locals {:#?}\ndocs {:#?}\ndocs index {index:#?}\nmessages {:#?}\n\
             translators {:#?}\nroute tables {:#?}\nir {}\n",
            self.diagnostics,
            self.lints,
            self.defs,
            self.client_destinations,
            self.database_urls,
            self.file_paths,
            self.command_programs,
            self.locals,
            self.docs.files,
            self.messages,
            self.translators,
            self.route_tables,
            ir,
        );
        let mut by_name: Vec<_> = self.by_name.iter().collect();
        by_name.sort();
        let exact = format!(
            "by name {by_name:?}\ntypes {}\nmodule {:?}\nexpr types {:?}\nalias sites {:?}\nprofile decodes {:?}\n",
            types.write_sorted(),
            self.module,
            self.expr_types,
            self.alias_sites,
            self.profile_decodes,
        );
        (named, exact)
    }

    /// The top-level definitions of a file, in order (for outlines).
    pub fn symbols(&self, file: FileId) -> Vec<&Def> {
        let mut symbols: Vec<&Def> = self.defs.iter().filter(|def| def.file == file).collect();
        symbols.sort_by_key(|def| def.range.start);
        symbols
    }
}

/// Analyses a whole program.
///
/// The standard library's files are analysed first, on their own, and
/// the program's own files after them, carrying on from what each part
/// of the analysis made of the standard library: it never imports a
/// program's files, so that is the same whatever follows it. So it's
/// analysed once per process and kept, and a program pays only for its
/// own files and for the checks that look at every file at once, which
/// run last, over all of them. A program whose standard library isn't
/// the built-in one, file for file (a test's extra file, or its doc
/// comments asked for), has its own analysed, the same way.
pub fn analyze(program: &Program) -> Analysis {
    let parsed = collect::parse_all(program);
    let base = match cached_base(program) {
        Some(base) => base.clone(),
        None => analyze_std(program, &parsed),
    };
    analyze_rest(program, &parsed, base)
}

/// [`analyze`] without the kept standard library: its files analysed
/// again for this program. For the tests that hold the two to the same
/// result.
#[doc(hidden)]
pub fn analyze_uncached(program: &Program) -> Analysis {
    let parsed = collect::parse_all(program);
    let base = analyze_std(program, &parsed);
    analyze_rest(program, &parsed, base)
}

/// The standard library's analysis, as each part of the analysis leaves
/// it before the program's own files: [`analyze_rest`] carries on from
/// it.
#[derive(Clone)]
struct StdAnalysis {
    /// The files it covers: the program's first ones.
    ids: Vec<FileId>,
    analysis: Analysis,
    tables: collect::Tables,
    names: Vec<lookalikes::Declared>,
    needs: HashMap<DefId, resolve::Needs>,
    signatures: signatures::Saved,
    hooks: hooks::Hooks,
    checker: check::Saved,
}

/// The built-in standard library's analysis, made the first time it's
/// asked for; `None` when `program`'s standard library isn't that one,
/// file for file.
fn cached_base(program: &Program) -> Option<&'static StdAnalysis> {
    static BASE: std::sync::OnceLock<StdAnalysis> = std::sync::OnceLock::new();
    if program.std_docs || program.infos.len() < STD_FILES.len() {
        return None;
    }
    let (std, rest) = program.infos.split_at(STD_FILES.len());
    let same = std.iter().zip(STD_FILES).all(|(info, (module, text))| {
        let file = program.files.get(info.id);
        info.is_std
            && !info.is_test
            && info.package.is_none()
            && info.module == *module
            && file.text == *text
            && file.name == format!("<{module}>")
    });
    if !same || rest.first().is_some_and(|info| info.is_std) {
        return None;
    }
    let base = BASE.get_or_init(|| {
        let program = Program::new();
        analyze_std(&program, &collect::parse_all(&program))
    });
    std.iter()
        .map(|info| info.id)
        .eq(base.ids.iter().copied())
        .then_some(base)
}

/// Analyses the standard library's files, the leading ones of `program`.
fn analyze_std(program: &Program, parsed: &[(FileId, skate_syntax::Parse)]) -> StdAnalysis {
    let ids: Vec<FileId> = program
        .infos
        .iter()
        .take_while(|info| info.is_std)
        .map(|info| info.id)
        .collect();
    let parsed = &parsed[..ids.len()];
    let mut analysis = Analysis::default();
    let mut tables = collect::Tables::default();
    collect::collect(program, parsed, &mut analysis, &mut tables);
    let names = lookalikes::declared(program, parsed);
    let mut needs = HashMap::new();
    resolve::resolve(program, parsed, &tables, &mut analysis, &mut needs);
    let mut signatures = signatures::Signatures::new();
    let top_level = signatures::declare(parsed, &analysis, &mut signatures, 0);
    signatures::find_known(program, &mut analysis, &mut signatures);
    signatures::lower(parsed, &mut analysis, &mut signatures, top_level, 0);
    let mut hooks = hooks::start(program, &mut analysis, &mut signatures);
    hooks::collect(
        program,
        parsed,
        &mut analysis,
        &mut signatures,
        &mut hooks,
        0,
    );
    let mut checker = check::check(
        program,
        parsed,
        0,
        &mut analysis,
        &mut signatures,
        &hooks,
        check::Saved::default(),
        0,
        0,
    );
    // Its items, for links to resolve against, read with the types the
    // checker found.
    std::mem::swap(&mut analysis.types, &mut signatures.types);
    std::mem::swap(&mut analysis.expr_types, &mut checker.expr_types);
    docs::collect(program, parsed, &tables, &mut analysis);
    std::mem::swap(&mut analysis.types, &mut signatures.types);
    std::mem::swap(&mut analysis.expr_types, &mut checker.expr_types);
    StdAnalysis {
        ids,
        analysis,
        tables,
        names,
        needs,
        signatures: signatures.save(),
        hooks,
        checker,
    }
}

/// Analyses the files after the standard library's, carrying on from
/// `base`, then runs the checks that look at every file at once.
fn analyze_rest(
    program: &Program,
    parsed: &[(FileId, skate_syntax::Parse)],
    base: StdAnalysis,
) -> Analysis {
    let StdAnalysis {
        ids,
        mut analysis,
        mut tables,
        names,
        mut needs,
        signatures,
        mut hooks,
        checker,
    } = base;
    let files = ids.len();
    let rest = &parsed[files..];
    let defs = analysis.defs.len();
    collect::collect(program, rest, &mut analysis, &mut tables);
    lookalikes::check(program, rest, &names, &mut analysis);
    forms::check(program, parsed, &mut analysis);
    resolve::resolve(program, rest, &tables, &mut analysis, &mut needs);
    cycles::report(program, &tables, &needs, &mut analysis);
    resolve::report_unreachable(program, &tables, &mut analysis);
    let mut signatures = signatures::Signatures::restore(signatures, parsed);
    let decls = signatures.types.decls().count();
    let top_level = signatures::declare(rest, &analysis, &mut signatures, defs);
    signatures::lower(rest, &mut analysis, &mut signatures, top_level, defs);
    signatures::opaque_member_names(&signatures, &mut analysis);
    hooks::collect(
        program,
        rest,
        &mut analysis,
        &mut signatures,
        &mut hooks,
        defs,
    );
    let checked = check::check_rest(
        program,
        parsed,
        files,
        &mut analysis,
        &mut signatures,
        &hooks,
        checker,
        defs,
        decls,
    );
    check_package_api(program, &signatures, &mut analysis);
    analysis.alias_sites = std::mem::take(&mut signatures.alias_sites);
    analysis.types = signatures.types;
    analysis.module = checked.module;
    analysis.expr_types = checked.expr_types;
    symbols::assign(program, &mut analysis);
    docs::collect(program, rest, &tables, &mut analysis);
    docs::finish(program, &tables, &mut analysis);
    let at = |diagnostic: &Diagnostic| {
        diagnostic
            .primary_span()
            .map(|span| (span.file, span.start))
    };
    returns::check(&mut analysis);
    entrypoint::check(program, &mut analysis);
    scripts::check(program, &mut analysis);
    report_unlowered(program, parsed, &mut analysis);
    analysis.diagnostics.sort_by_key(at);
    analysis.lints.sort_by_key(at);
    analysis
}

/// E0221: a package's exported file can't show its dependents a type
/// from one of its private files. They couldn't name it, import it or
/// build one, so the package's API would hold something its users can
/// only receive.
fn check_package_api(
    program: &Program,
    signatures: &signatures::Signatures,
    analysis: &mut Analysis,
) {
    let private = |file: FileId| -> Option<(String, String)> {
        let info = program.info(file);
        let package = info.package.as_ref()?;
        let local = &info.module[package.len() + 1..];
        let exported = program
            .package(package)
            .is_some_and(|p| p.exports.iter().any(|e| e == local));
        (!exported).then(|| (package.clone(), local.to_string()))
    };
    let types = &signatures.types;
    let mut found = Vec::new();
    for (index, def) in analysis.defs.iter().enumerate() {
        if !def.exported {
            continue;
        }
        let info = program.info(def.file);
        let Some(package) = &info.package else {
            continue;
        };
        if private(def.file).is_some() {
            continue;
        }
        let mut mentioned = Vec::new();
        match &def.kind {
            DefKind::Type => {
                for (id, decl) in types.decls() {
                    if decl.file == def.file && decl.name == def.name && !decl.local {
                        for field in &decl.fields {
                            types.named_in(field.ty, &mut mentioned);
                        }
                        for &parent in &decl.parents {
                            types.named_in(parent, &mut mentioned);
                        }
                        mentioned.retain(|&d| d != id);
                    }
                }
            }
            _ => {
                if let Some(signature) = signatures.functions.get(&DefId(index as u32)) {
                    types.named_in(signature.ty, &mut mentioned);
                }
            }
        }
        for decl in mentioned {
            let decl = types.decl(decl);
            if let Some((owner, local)) = private(decl.file)
                && &owner == package
            {
                found.push(
                    Diagnostic::error(
                        "E0221",
                        format!(
                            "`{}` shows `{}` from `{owner}`'s private file `{local}`",
                            def.name, decl.name
                        ),
                    )
                    .primary(
                        Span {
                            file: def.file,
                            start: def.name_range.start,
                            end: def.name_range.end,
                        },
                        "exported from an exported file",
                    )
                    .note("A package's dependents can import only the files in its `exports`, so a type from any other file is one they can't name or build.")
                    .help(format!(
                        "add `'{local}'` to `exports` in the package's `skate.toml`, or move `{}` into an exported file",
                        decl.name
                    )),
                );
            }
        }
    }
    analysis.diagnostics.extend(found);
}

/// A poisoned function is one the VM will refuse, so a function with no
/// error reported on it must not be one: `skate check` passing and the
/// program then failing to run is the one outcome the checker must never
/// allow. Every known gap reports its own diagnostic (E0800); reaching
/// this means one didn't, which is a compiler bug, reported rather than
/// passed on.
///
/// Reported function by function, not program-wide: an error anywhere
/// used to silence this, so a mistake in one file could hide an
/// uncompilable function in another -- and `skate check <file>` would
/// then print "no problems found" over it, having been asked about that
/// file alone.
fn report_unlowered(
    program: &Program,
    parsed: &[(FileId, skate_syntax::Parse)],
    analysis: &mut Analysis,
) {
    // Where the errors point, secondary labels included: a cycle, for
    // one, is reported once for the whole group, with a label on each
    // member. A function poisoned around one of these was poisoned by
    // it, and that error is the report.
    let errors: Vec<(FileId, usize)> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == Level::Error)
        .flat_map(|d| {
            d.labels
                .iter()
                .map(|label| (label.span.file, label.span.start))
        })
        .collect();
    // A function can also be poisoned from outside its own range: by a
    // name or type its file couldn't import or declare. So an error on
    // one of its file's imports or type declarations, or anywhere in a
    // file it imports (transitively), explains it too. A mistake in a
    // file it doesn't depend on still can't hide it. Worked out only
    // for a poisoned function, which a program without errors never has:
    // it reads every file's imports, the standard library's too.
    let upstream = std::cell::OnceCell::new();
    let explained = |file: FileId, range: &Range<usize>| {
        upstream
            .get_or_init(|| upstream_errors(program, parsed, &errors))
            .contains(&file)
            || errors
                .iter()
                .any(|&(f, at)| f == file && range.contains(&at))
    };
    // Or by what it uses: a top-level value whose own declaration has an
    // error (a route table with a handler the checker couldn't type) has
    // no type to use, so `respond` reading it is poisoned by that error, not
    // by a gap in the compiler. Worked out only for a function nothing
    // else explains, which a program without errors never has.
    let mut uses: Option<HashMap<DefId, Vec<DefId>>> = None;
    let reaches_error = |def: DefId, uses: &mut Option<HashMap<DefId, Vec<DefId>>>| {
        let uses = uses.get_or_insert_with(|| uses_by_def(analysis));
        let mut seen = std::collections::HashSet::new();
        let mut stack = uses.get(&def).cloned().unwrap_or_default();
        while let Some(next) = stack.pop() {
            if !seen.insert(next) {
                continue;
            }
            let used = analysis.def(next);
            if explained(used.file, &used.range) {
                return true;
            }
            stack.extend(uses.get(&next).cloned().unwrap_or_default());
        }
        false
    };
    let unlowered: Vec<(FileId, Range<usize>, String)> = analysis
        .module
        .functions
        .iter()
        .filter(|f| f.poisoned && !program.info(f.file).is_std)
        // A syntax error leaves gaps in the tree, and it's the report:
        // this isn't a gap in the compiler.
        .filter(|f| {
            !parsed
                .iter()
                .any(|(file, parse)| *file == f.file && !parse.errors().is_empty())
        })
        .filter_map(|f| match f.def {
            Some(id) => {
                let def = analysis.def(id);
                (!explained(def.file, &def.range) && !reaches_error(id, &mut uses))
                    .then(|| (def.file, def.name_range.clone(), f.name.clone()))
            }
            // A lambda poisons the function around it, so this is one
            // without a definition of its own: a test file's top level
            // or a default argument. It has no range to look in, so
            // anything reported in its file counts as its report.
            None => (!explained(f.file, &(0..usize::MAX))).then(|| (f.file, 0..0, f.name.clone())),
        })
        .collect();
    for (file, range, name) in unlowered {
        analysis
            .diagnostics
            .push(check_errors::unsupported_unknown(file, range, &name));
    }
}

/// The top-level definitions each one names in its declaration.
fn uses_by_def(analysis: &Analysis) -> HashMap<DefId, Vec<DefId>> {
    let mut by_file: HashMap<FileId, Vec<(Range<usize>, DefId)>> = HashMap::new();
    for (index, def) in analysis.defs.iter().enumerate() {
        let id = DefId(u32::try_from(index).expect("fewer than 2^32 definitions"));
        by_file
            .entry(def.file)
            .or_default()
            .push((def.range.clone(), id));
    }
    let mut uses: HashMap<DefId, Vec<DefId>> = HashMap::new();
    for (&(file, at), (_, target)) in &analysis.resolutions {
        let Resolution::Def(target) = target else {
            continue;
        };
        let user = by_file
            .get(&file)
            .and_then(|defs| defs.iter().find(|(range, _)| range.contains(&at)));
        if let Some(&(_, user)) = user
            && user != *target
        {
            uses.entry(user).or_default().push(*target);
        }
    }
    uses
}

/// The files whose functions may have been poisoned by an error outside
/// them: one with an error on an import or a type declaration of its
/// own, or one that imports (directly or not) a file with any error.
fn upstream_errors(
    program: &Program,
    parsed: &[(FileId, skate_syntax::Parse)],
    errors: &[(FileId, usize)],
) -> std::collections::HashSet<FileId> {
    use skate_syntax::SyntaxKind::{IMPORT_DECL, IMPORT_PATH, NAME, TYPE_DECL};
    let mut imports: HashMap<FileId, Vec<FileId>> = HashMap::new();
    let mut tainted: std::collections::HashSet<FileId> = std::collections::HashSet::new();
    let erroneous: std::collections::HashSet<FileId> = errors.iter().map(|&(f, _)| f).collect();
    for (file, parse) in parsed {
        for item in parse.syntax_node().children() {
            let range = skate_syntax::trimmed_range(&item);
            let declares = matches!(item.kind(), IMPORT_DECL | TYPE_DECL);
            if declares
                && errors
                    .iter()
                    .any(|&(f, at)| f == *file && range.contains(&at))
            {
                tainted.insert(*file);
            }
            if item.kind() != IMPORT_DECL {
                continue;
            }
            let Some(path) = item.children().find(|c| c.kind() == IMPORT_PATH) else {
                continue;
            };
            let module: Vec<String> = path
                .children()
                .filter(|c| c.kind() == NAME)
                .map(|n| collect::name_text(&n))
                .collect();
            let module = module.join(".");
            if let Some(info) = program.infos.iter().find(|i| i.module == module) {
                imports.entry(*file).or_default().push(info.id);
            }
        }
    }
    // A file is tainted when anything it reaches has an error.
    for (file, _) in parsed {
        let mut seen = std::collections::HashSet::new();
        let mut stack = imports.get(file).cloned().unwrap_or_default();
        while let Some(next) = stack.pop() {
            if !seen.insert(next) {
                continue;
            }
            if erroneous.contains(&next) {
                tainted.insert(*file);
                break;
            }
            stack.extend(imports.get(&next).cloned().unwrap_or_default());
        }
    }
    tainted
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kept analysis is the built-in standard library's alone: a
    /// program whose standard library differs from it, even by a line,
    /// has its own analysed. Each is analysed after the built-in one is
    /// kept, so a check of the wrong thing would hand them it.
    #[test]
    fn only_the_built_in_standard_library_is_kept() {
        let errors = |program: &Program| -> Vec<FileId> {
            analyze(program)
                .diagnostics
                .iter()
                .filter(|d| d.level == Level::Error)
                .filter_map(|d| d.primary_span().map(|span| span.file))
                .collect()
        };
        let mut plain = Program::new();
        plain.add_file("index", "src/index.sk8", "constant one = 1;\n".into());
        assert_eq!(errors(&plain), [], "the built-in one is clean");

        // One file with a mistake added to its end.
        let mut changed = Program::new();
        changed.files = skate_diagnostics::Files::new();
        let broken = "\nexport constant broken = (): integer => 'one';\n";
        for (index, (module, text)) in STD_FILES.iter().enumerate() {
            let text = if index == 0 {
                format!("{text}{broken}")
            } else {
                text.to_string()
            };
            let id = changed.files.add(format!("<{module}>"), text);
            assert_eq!(id, changed.infos[index].id);
        }
        changed.add_file("index", "src/index.sk8", "constant one = 1;\n".into());
        assert_eq!(
            errors(&changed),
            [changed.infos[0].id],
            "the changed file's mistake"
        );

        // A file more.
        let mut extra = Program::new();
        let id = extra.add_file("@skate.extra", "<@skate.extra>", broken.to_string());
        extra.infos.last_mut().expect("the file was added").is_std = true;
        extra.add_file("index", "src/index.sk8", "constant one = 1;\n".into());
        assert_eq!(errors(&extra), [id], "the extra file's mistake");

        // Its doc comments, which the kept one leaves out.
        let mut documented = Program::new();
        documented.std_docs = true;
        assert!(
            analyze(&documented)
                .docs
                .files
                .iter()
                .any(|file| file.doc.is_some()),
            "the standard library's doc comments"
        );
    }

    /// The backstop is reported per function, so that a mistake in one
    /// file can't hide an uncompilable function in another: `skate check
    /// src/index.sk8` is asked about one file, and would print "no
    /// problems found" over the function the VM is going to refuse.
    ///
    /// No known gap is silent, so this poisons a function by hand to
    /// stand for the next one that is.
    #[test]
    fn an_error_elsewhere_doesnt_hide_an_unlowerable_function() {
        let mut program = Program::new();
        let index = program.add_file("index", "src/index.sk8", "constant one = 1;\n".into());
        let other = program.add_file(
            "lib.other",
            "src/lib/other.sk8",
            "constant two: string = 2;\n".into(),
        );
        program.entrypoint = Some(index);
        let mut analysis = analyze(&program);
        let reported: Vec<&str> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| d.code.as_str())
            .collect();
        assert_eq!(reported, ["E0304"], "only the other file's mistake");
        assert!(
            analysis
                .diagnostics
                .iter()
                .all(|d| d.primary_span().is_some_and(|span| span.file == other)),
            "and it is reported in that file alone"
        );

        let poisoned = analysis
            .module
            .functions
            .iter_mut()
            .find(|f| f.file == index)
            .expect("the entrypoint's one function");
        assert_eq!(poisoned.name, "one");
        poisoned.poisoned = true;
        report_unlowered(&program, &collect::parse_all(&program), &mut analysis);
        let backstop: Vec<FileId> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.code == "E0800")
            .filter_map(|d| d.primary_span().map(|span| span.file))
            .collect();
        assert_eq!(backstop, [index], "the poisoned function is reported");
    }

    /// A syntax error leaves a gap in the function's tree. Saying that gap
    /// is a bug in the compiler would be false, and the syntax error is
    /// already the report.
    #[test]
    fn a_syntax_error_isnt_called_a_compiler_bug() {
        let mut program = Program::new();
        let index = program.add_file(
            "index",
            "src/index.sk8",
            "constant g = (): void => {\n    {\n        constant temp = 1;\n    }\n};\n".into(),
        );
        program.entrypoint = Some(index);
        let analysis = analyze(&program);
        assert!(
            analysis.module.functions.iter().any(|f| f.poisoned),
            "the stray block has to poison `g`, or this proves nothing"
        );
        assert!(
            analysis.diagnostics.iter().all(|d| d.code != "E0800"),
            "no E0800 on a file with a syntax error"
        );
    }

    /// E0015 reports the space in `$ Item`; the checker must then see the
    /// same `$Item` as everywhere else, or one mistake gives two errors.
    #[test]
    fn a_space_after_a_sigil_is_only_reported_once() {
        let mut program = Program::new();
        let index = program.add_file(
            "index",
            "src/index.sk8",
            "constant first = (items: $ Item[]): $Item | null => null;\n".into(),
        );
        program.entrypoint = Some(index);
        let analysis = analyze(&program);
        let errors: Vec<&str> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| d.code.as_str())
            .collect();
        assert!(errors.is_empty(), "the checker added {errors:?}");
    }

    fn error_codes(analysis: &Analysis) -> Vec<(String, FileId)> {
        analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| {
                let file = d.primary_span().map(|s| s.file).expect("a primary span");
                (d.code.clone(), file)
            })
            .collect()
    }

    /// A misspelt package is one mistake, and gets one error. Its names
    /// reached a type's parent, `respond`'s signature, a call's type
    /// argument and a second file's lambdas: each used to add an error
    /// of its own, 18 in the guestbook, most of them false (a lowering
    /// gap, `EmptyField` not being an `Error`).
    #[test]
    fn a_misspelt_import_is_one_error() {
        let mut program = Program::new();
        let index = program.add_file(
            "index",
            "src/index.sk8",
            concat!(
                "import @skte.http [HttpError, Request, Response, Status];\n",
                "type Entry = { name: string };\n",
                "type Blank extends HttpError = {\n",
                "    field: string,\n",
                "    getter message: string = (self) => self.field,\n",
                "    getter status: integer = (self) => Status.unprocessableContent,\n",
                "};\n",
                "constant fails = (): Result<string, Error> => failure(Blank({ field: 'name' }));\n",
                "constant read = (request: Request): Result<Entry, Error> => request.decodeJson(Entry);\n",
                "export constant respond = (request: Request, response: Response): Response => response;\n",
            )
            .into(),
        );
        let other = program.add_file(
            "lib.other",
            "src/lib/other.sk8",
            concat!(
                "import index [respond];\n",
                "constant each = [1, 2].map((n) => n + 1);\n",
            )
            .into(),
        );
        let _ = other;
        program.entrypoint = Some(index);
        let analysis = analyze(&program);
        assert_eq!(error_codes(&analysis), [("E0200".to_string(), index)]);
    }

    /// A function renamed and still passed by its old name: the unknown
    /// name is the report. Nothing then fixed `map`'s `$Result`, which
    /// used to be a second error (E0405) about the same mistake.
    #[test]
    fn an_unknown_callback_is_one_error() {
        let mut program = Program::new();
        let index = program.add_file(
            "index",
            "src/index.sk8",
            concat!(
                "constant renderEntri = (n: integer): string => `{n}`;\n",
                // Nothing else fixes `$Result`: no expected type here.
                "export constant main = (): integer => [1, 2].map(renderEntry).length;\n",
            )
            .into(),
        );
        program.entrypoint = Some(index);
        let analysis = analyze(&program);
        assert_eq!(error_codes(&analysis), [("E0206".to_string(), index)]);
    }

    /// `"…"` means what `'…'` does. The formatter rewrites it, so the
    /// corpus never holds one, and a double-quoted literal read as the
    /// empty string: `"it's"` wasn't `'it\'s'`.
    #[test]
    fn double_quotes_mean_what_single_quotes_do() {
        let mut program = Program::new();
        let index = program.add_file(
            "index",
            "src/index.sk8",
            "export constant main = (): 'it\\'s' => \"it's\";\n".into(),
        );
        program.entrypoint = Some(index);
        let analysis = analyze(&program);
        assert_eq!(error_codes(&analysis), []);
    }

    /// The nearest wrong answer: silencing too much. A type whose parent
    /// is unknown may be any named type, but it's still not a `string`;
    /// and a mistake in a file that doesn't import the broken one is
    /// still reported.
    #[test]
    fn an_unknown_parent_still_isnt_a_string() {
        let mut program = Program::new();
        let index = program.add_file(
            "index",
            "src/index.sk8",
            concat!(
                "import @skte.http [HttpError];\n",
                "type Blank extends HttpError = { field: string };\n",
                "constant text: string = Blank({ field: 'name' });\n",
            )
            .into(),
        );
        let other = program.add_file(
            "lib.other",
            "src/lib/other.sk8",
            "constant two: string = 2;\n".into(),
        );
        program.entrypoint = Some(index);
        let analysis = analyze(&program);
        let codes = error_codes(&analysis);
        assert!(codes.contains(&("E0200".to_string(), index)), "{codes:?}");
        assert!(
            codes
                .iter()
                .any(|(code, file)| code == "E0304" && *file == index),
            "{codes:?}"
        );
        assert!(codes.iter().any(|(_, file)| *file == other), "{codes:?}");
    }

    /// The error codes `source`, as a whole program, is checked with.
    fn codes_of(source: &str) -> Vec<String> {
        let mut program = Program::new();
        let index = program.add_file("index", "src/index.sk8", source.into());
        program.entrypoint = Some(index);
        analyze(&program)
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| d.code.clone())
            .collect()
    }

    /// The type `fill` gives when a placeholder is given a template of
    /// its own language: what's left open, merged by name with the
    /// value's placeholders, an annotation's type winning over one no
    /// annotation gave. Each is held against the type it must be and
    /// the nearest one it mustn't.
    #[test]
    fn fill_merges_the_placeholders_of_what_it_is_given() {
        let none: Vec<String> = Vec::new();
        let intro = "constant intro = `my name is {$firstName}, my full name is {$fullName}`;\n";
        let merged = |annotation: &str| {
            format!(
                "{intro}constant merged: {annotation} = \
                 intro.fill({{ fullName: `{{$firstName}} {{$lastName}}` }});\n"
            )
        };
        // One `firstName`, and `lastName` brought by the value.
        assert_eq!(
            codes_of(&merged(
                "Text<{ firstName: { @toString }, lastName: { @toString } }>"
            )),
            none
        );
        // `lastName` didn't vanish: a type without it doesn't fit.
        assert_eq!(
            codes_of(&merged("Text<{ firstName: { @toString } }>")),
            ["E0304"]
        );

        // The template declared `count` an `integer`; the value's own
        // `{$count}` had no annotation, so the merged one is an `integer`.
        let typed = |annotation: &str| {
            format!(
                "constant counted: Text<{{ count: integer, rest: string }}> = \
                 `{{$count}} items{{$rest}}`;\n\
                 constant merged: {annotation} = counted.fill({{ rest: `, {{$count}} in all` }});\n"
            )
        };
        assert_eq!(codes_of(&typed("Text<{ count: integer }>")), none);
        assert_eq!(codes_of(&typed("Text<{ count: string }>")), ["E0304"]);

        // Two declared types for one name clash, however they relate.
        let clash = |second: &str| {
            format!(
                "constant counted: Text<{{ count: integer, rest: string }}> = `{{$count}}{{$rest}}`;\n\
                 constant other: Text<{{ count: {second} }}> = `{{$count}}`;\n\
                 constant merged = counted.fill({{ rest: other }});\n"
            )
        };
        assert_eq!(codes_of(&clash("integer")), none);
        assert_eq!(codes_of(&clash("string")), ["E0601"]);
        assert_eq!(codes_of(&clash("integer | null")), ["E0601"]);
    }
}
