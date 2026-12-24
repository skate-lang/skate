//! Checks function bodies and top-level constants against the signatures,
//! and lowers them to the IR as it goes.
//!
//! Checking is bidirectional and local: an expression is checked against
//! an expected type when its context gives one (an annotation, a
//! parameter, a field), and its type is inferred otherwise. Type
//! variables of a generic callee are inferred per call from the
//! arguments, lambdas last.
//!
//! Constructs that later checker stages handle (`Result` and `try`,
//! `match`, `is` tests, `self` functions, templates with interpolations,
//! conversions) get the error type, which fits everything silently, and
//! poison the function they're in so no backend runs it.

use std::collections::HashMap;
use std::ops::Range;

use skate_diagnostics::FileId;
use skate_syntax::SyntaxKind::{self, *};
use skate_syntax::ast::{self, AstNode};
use skate_syntax::{Parse, SyntaxNode, SyntaxToken, trimmed_range};

use crate::check_errors as errors;
use crate::hooks::Hooks;

mod context_order;
mod conversions;
pub(crate) mod defaults;
mod embed;
mod html;
mod i18n;
mod indexing;
mod members;
mod narrowing;
mod operators;
mod patterns;
mod pipeline;
mod redis;
mod refusals;
mod regex;
mod results;
mod routes;
mod setters;
mod sql;
mod templates;
mod type_args;
mod websocket;
use crate::collect::{close_enough, name_range, name_text};
use crate::ir::{
    Block, Const, Expr, ExprKind, FieldRef, Function, FunctionId, Global, GlobalId, Local, LocalId,
    Module, Place, PrimOp, SpanId, Stmt,
};
use crate::signatures::{Signatures, TypeEntry, TypeVars};
use crate::types::{
    Field, FnParam, FnType, IntKind, Lit, TypeDeclId, TypeId, TypeKind, TypeParamId,
};
use crate::{Analysis, DefId, DefKind, Program, Resolution};

/// What checking the bodies produces.
pub(crate) struct Checked {
    pub module: Module,
    /// The type of each checked expression, for hover.
    pub expr_types: Vec<(FileId, Range<usize>, TypeId)>,
}

/// A top-level constant's type while bodies are checked.
#[derive(Clone, Copy)]
pub(crate) enum GlobalState {
    Pending,
    InProgress,
    Done(TypeId),
}

/// One function being checked and lowered.
struct Frame {
    file: FileId,
    name: String,
    locals: Vec<Local>,
    /// Locals by where their name is declared.
    by_decl: HashMap<usize, LocalId>,
    /// Captured values: this frame's local, and where the outer variable
    /// is declared.
    captures: Vec<(LocalId, usize)>,
    /// The return type, when it's declared or expected.
    ret: Option<TypeId>,
    /// The types returned, when the return type is inferred.
    returned: Vec<TypeId>,
    vars: TypeVars,
    /// Statements destructuring the parameters, run before the body.
    prelude: Vec<Stmt>,
    /// Error types an unannotated lambda can fail with (`fail`, `try`).
    errors: Vec<TypeId>,
    /// A top-level constant's initialiser: it may fail with any error.
    top_level: bool,
    /// The top-level definition being checked.
    def: Option<DefId>,
    poisoned: bool,
    lambdas: u32,
    /// Where the declared return type is written, for a mismatch.
    ret_at: Option<Range<usize>>,
    /// The type being checked against and where it comes from, while a
    /// value is checked against it.
    expecting: Option<(TypeId, Origin)>,
    /// For a handler (a function taking a `Request` and a `Response`):
    /// where its `Request` parameter's name is declared, so passing it
    /// on to `send` can be warned about.
    handler_request: Option<usize>,
}

/// Where an expected type comes from, for a mismatch.
#[derive(Clone)]
enum Origin {
    /// The function's return type, written at this range when declared.
    Return(Option<Range<usize>>),
    /// A parameter of `function`, declared at `declared` when it's in
    /// the project.
    Argument {
        function: String,
        param: String,
        /// `function` is the standard library's.
        std: bool,
        /// The type `function` is a `self` function of: `WebSocket` for
        /// `socket.sendText(…)`.
        owner: Option<String>,
        declared: Option<(FileId, Range<usize>)>,
        /// The next parameter's type, when this argument is written in
        /// its place and that one is left out: a fix can add it after.
        next: Option<TypeId>,
    },
    /// A binding's type annotation, written at this range.
    Annotation(Range<usize>),
    /// A `mutable` with no annotation, `name` declared at this range,
    /// being assigned: its type is its first value's.
    Inferred(Range<usize>, String),
}

struct Checker<'a> {
    program: &'a Program,
    analysis: &'a mut Analysis,
    sig: &'a mut Signatures,
    hooks: &'a Hooks,
    /// Every file's syntax, which the declarations below are found in.
    parsed: &'a [(FileId, Parse)],
    module: Module,
    functions: HashMap<DefId, FunctionId>,
    globals: HashMap<DefId, GlobalId>,
    global_states: HashMap<DefId, GlobalState>,
    /// Top-level declarations by file and start, found the first time
    /// each is asked for: see [`Checker::decl_at`].
    decls: std::cell::RefCell<HashMap<(FileId, usize), Option<SyntaxNode>>>,
    /// Defaults of top-level functions' parameters, lowered on first use:
    /// a function taking the earlier parameters.
    defaults: HashMap<(DefId, usize), FunctionId>,
    /// Defaults of `$Row: type` parameters, read on first use: the type
    /// a call that leaves one out passes.
    type_defaults: HashMap<(DefId, usize), Option<TypeId>>,
    frames: Vec<Frame>,
    /// The frame depth of the `.catch` handler being checked: there, an
    /// `ok(value)` that nothing else gives an error type recovers.
    recovering: Option<usize>,
    expr_types: Vec<(FileId, Range<usize>, TypeId)>,
    /// `self` functions and associated declarations of local types: the
    /// range of the name the local holding each is declared with.
    local_members: HashMap<(crate::types::TypeDeclId, String), Range<usize>>,
    /// Which of `local_members` are getters, read without `()`.
    local_getters: std::collections::HashSet<(crate::types::TypeDeclId, String)>,
    /// The `mutable self` function whose receiver is being worked out as
    /// a place, so an error says what changes it.
    changed_by: Option<String>,
    /// What tests have narrowed names to, innermost scope last.
    narrowed: Vec<HashMap<narrowing::Key, narrowing::Narrow>>,
    /// What each test proves, by file and range, for the condition it's
    /// part of.
    tests: HashMap<(FileId, usize, usize), narrowing::Facts>,
    /// What an expression proves for the code after it when it ran to
    /// the end: `x ?? return 0` that `x` isn't `null`, by file and range.
    afters: HashMap<(FileId, usize, usize), Vec<narrowing::Narrow>>,
    /// What each record type's body says about its members: setters and
    /// privacy.
    members: HashMap<crate::types::TypeDeclId, setters::Members>,
    /// The member a place just worked out ends in, when it's a record's
    /// field: whether assigning it runs a setter.
    placed: Option<(crate::types::TypeDeclId, String)>,
    /// The getter's setter that a place just worked out ends in: the place is
    /// then the record it changes.
    placed_setter: Option<(DefId, TypeId)>,
    /// A function reading a stored field that provides a required getter,
    /// by type and field.
    field_readers: HashMap<(crate::types::TypeDeclId, String), FunctionId>,
    /// Each field default's function, once lowered.
    field_defaults: HashMap<crate::types::DefaultAt, FunctionId>,
    /// The translator call being checked as declared, by where it is,
    /// before the checker lowers it itself (`check/i18n.rs`).
    translator_call_at: Option<(FileId, Range<usize>)>,
    /// The message files read, by folder, prefix and the languages
    /// that type them.
    #[allow(clippy::type_complexity)]
    groups: HashMap<(std::path::PathBuf, String, Vec<String>), std::rc::Rc<i18n::Group>>,
    /// The bound translator's records, the whole and each section, by
    /// type: what reading a field of one finds, for the editor.
    message_views: HashMap<TypeId, (std::rc::Rc<i18n::MessageView>, Vec<String>)>,
    /// The translators checked whole, by where `create` is and the
    /// groups added.
    checked_translators: std::collections::HashSet<(FileId, usize, Vec<String>)>,
}

/// The checker's state between the standard library's files and the
/// program's own: everything but what's only set while a body is
/// checked, and the message files read, which only a program's own
/// code reads. It holds no syntax, which can't be shared between
/// threads: the checker finds that again (see [`Checker::decl_at`]).
#[derive(Clone, Default)]
pub(crate) struct Saved {
    module: Module,
    functions: HashMap<DefId, FunctionId>,
    globals: HashMap<DefId, GlobalId>,
    global_states: HashMap<DefId, GlobalState>,
    defaults: HashMap<(DefId, usize), FunctionId>,
    type_defaults: HashMap<(DefId, usize), Option<TypeId>>,
    /// The type of each checked expression so far.
    pub(crate) expr_types: Vec<(FileId, Range<usize>, TypeId)>,
    local_members: HashMap<(crate::types::TypeDeclId, String), Range<usize>>,
    local_getters: std::collections::HashSet<(crate::types::TypeDeclId, String)>,
    tests: HashMap<(FileId, usize, usize), narrowing::Facts>,
    afters: HashMap<(FileId, usize, usize), Vec<narrowing::Narrow>>,
    members: HashMap<crate::types::TypeDeclId, setters::Members>,
    field_readers: HashMap<(crate::types::TypeDeclId, String), FunctionId>,
    field_defaults: HashMap<crate::types::DefaultAt, FunctionId>,
    checked_translators: std::collections::HashSet<(FileId, usize, Vec<String>)>,
}

impl<'a> Checker<'a> {
    /// A checker carrying on from `saved`, with every file's syntax in
    /// `parsed`.
    fn resume(
        program: &'a Program,
        parsed: &'a [(FileId, Parse)],
        analysis: &'a mut Analysis,
        sig: &'a mut Signatures,
        hooks: &'a Hooks,
        saved: Saved,
    ) -> Self {
        let Saved {
            module,
            functions,
            globals,
            global_states,
            defaults,
            type_defaults,
            expr_types,
            local_members,
            local_getters,
            tests,
            afters,
            members,
            field_readers,
            field_defaults,
            checked_translators,
        } = saved;
        Checker {
            program,
            analysis,
            sig,
            hooks,
            parsed,
            module,
            functions,
            globals,
            global_states,
            decls: Default::default(),
            defaults,
            type_defaults,
            frames: Vec::new(),
            recovering: None,
            expr_types,
            changed_by: None,
            local_members,
            local_getters,
            narrowed: Vec::new(),
            tests,
            afters,
            members,
            placed: None,
            placed_setter: None,
            field_readers,
            field_defaults,
            translator_call_at: None,
            groups: HashMap::new(),
            checked_translators,
            message_views: HashMap::new(),
        }
    }

    /// What [`Checker::resume`] carries on from.
    fn save(self) -> Saved {
        assert!(
            self.frames.is_empty()
                && self.narrowed.is_empty()
                && self.recovering.is_none()
                && self.changed_by.is_none()
                && self.placed.is_none()
                && self.placed_setter.is_none()
                && self.translator_call_at.is_none(),
            "saved while a body is being checked"
        );
        // A translator's message files are the program's own, never the
        // standard library's, which is all that's saved.
        assert!(
            self.groups.is_empty() && self.message_views.is_empty(),
            "saved with message files read"
        );
        Saved {
            module: self.module,
            functions: self.functions,
            globals: self.globals,
            global_states: self.global_states,
            defaults: self.defaults,
            type_defaults: self.type_defaults,
            expr_types: self.expr_types,
            local_members: self.local_members,
            local_getters: self.local_getters,
            tests: self.tests,
            afters: self.afters,
            members: self.members,
            field_readers: self.field_readers,
            field_defaults: self.field_defaults,
            checked_translators: self.checked_translators,
        }
    }
}

/// Checks and lowers the bodies of the files of `parsed` from index
/// `new` on, carrying on from `saved`, which checked the files before
/// them. Their definitions start at `defs`, and the type declarations
/// their signatures added at `decls`. What only the whole program can
/// fill in is left to [`check_rest`], which checks the last files.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check(
    program: &Program,
    parsed: &[(FileId, Parse)],
    new: usize,
    analysis: &mut Analysis,
    sig: &mut Signatures,
    hooks: &Hooks,
    saved: Saved,
    defs: usize,
    decls: usize,
) -> Saved {
    let mut checker = Checker::resume(program, parsed, analysis, sig, hooks, saved);
    checker.check_files(&parsed[new..], defs, decls);
    checker.save()
}

/// Like [`check`], for the program's last files, then fills in what
/// only the whole program can: the dispatch tables, the hooks and setters
/// the backends look up, every field default, and the route tables.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_rest(
    program: &Program,
    parsed: &[(FileId, Parse)],
    new: usize,
    analysis: &mut Analysis,
    sig: &mut Signatures,
    hooks: &Hooks,
    saved: Saved,
    defs: usize,
    decls: usize,
) -> Checked {
    let mut checker = Checker::resume(program, parsed, analysis, sig, hooks, saved);
    checker.check_files(&parsed[new..], defs, decls);
    if let Some(error) = checker.sig.error_decl {
        checker.module.error_message = Some(checker.requirement_id(error, "message"));
    }
    checker.fill_dispatch();
    checker.fill_operator_hooks();
    checker.fill_gates();
    checker.fill_defaults();
    // Globals are created once their initialiser is checked, after the
    // values it reads: creation order is evaluation order.
    Checked {
        module: checker.module,
        expr_types: checker.expr_types,
    }
}

impl Checker<'_> {
    /// The bodies of the files of `parsed`, whose definitions start at
    /// `defs` and whose signatures' type declarations start at `decls`.
    fn check_files(&mut self, parsed: &[(FileId, Parse)], defs: usize, decls: usize) {
        let program = self.program;
        // Every top-level function gets its id first, so calls can refer
        // to functions checked later.
        let defs: Vec<(DefId, crate::Def)> = self
            .analysis
            .defs
            .iter()
            .enumerate()
            .skip(defs)
            .map(|(i, d)| (DefId(i as u32), d.clone()))
            .collect();
        for (id, def) in &defs {
            if self.sig.functions.contains_key(id) {
                let ret = self.function_ret(*id);
                let fid = self.add_function(Function {
                    name: def.name.clone(),
                    file: def.file,
                    def: Some(*id),
                    params: Vec::new(),
                    locals: Vec::new(),
                    captures: Vec::new(),
                    ret,
                    body: Block::default(),
                    native: false,
                    poisoned: false,
                });
                self.functions.insert(*id, fid);
            } else if matches!(def.kind, DefKind::Value | DefKind::Associated { .. }) {
                self.global_states.insert(*id, GlobalState::Pending);
            }
        }
        self.collect_members(parsed);
        self.collect_field_defaults(parsed);
        self.check_field_providers(decls);
        self.check_private_parents(decls);
        let first = defs.first().map_or(u32::MAX, |(id, _)| id.0);
        self.check_self_functions(first);
        self.check_properties(first);
        for (id, def) in &defs {
            let std = program.info(def.file).is_std;
            if self.functions.contains_key(id) {
                self.enter_site(def);
                self.check_function(*id, def);
                self.sig.types.leave_site();
            } else if matches!(def.kind, DefKind::Value | DefKind::Associated { .. }) && !std {
                self.global_type(*id);
            }
        }
        for (file, parse) in parsed {
            if program.info(*file).is_test {
                self.check_test_top_level(*file, &parse.syntax_node());
            }
        }
        // `skate run` fills a parameter a script's `main` leaves out by
        // its default, calling the function that computes it: lowered
        // here, as no call in the program may need it.
        for (id, def) in &defs {
            let info = program.info(def.file);
            if def.name == "main"
                && def.exported
                && def.kind == DefKind::Function
                && !info.is_std
                && !info.is_test
                && let Some(function) = self.function_type(*id)
            {
                for (index, param) in function.params.iter().enumerate() {
                    if param.has_default {
                        self.default_function(*id, index);
                    }
                }
            }
        }
    }
}

impl Checker<'_> {
    /// Shows the aliases a definition writes by the names it writes
    /// them with, while it's checked.
    fn enter_site(&mut self, def: &crate::Def) {
        let names: Vec<_> = self
            .sig
            .alias_sites
            .iter()
            .filter(|site| site.file == def.file && def.range.contains(&site.at))
            .map(|site| (site.ty, site.name.clone()))
            .collect();
        self.sig.types.enter_site(names);
    }

    fn add_function(&mut self, function: Function) -> FunctionId {
        let id = FunctionId(self.module.functions.len() as u32);
        self.module.functions.push(function);
        id
    }

    fn span(&mut self, file: FileId, range: Range<usize>) -> SpanId {
        let id = SpanId(self.module.spans.len() as u32);
        self.module.spans.push((file, range));
        id
    }

    fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("checking a body")
    }

    fn file(&self) -> FileId {
        self.frames.last().expect("checking a body").file
    }

    fn function_ret(&mut self, id: DefId) -> TypeId {
        let ty = self.sig.functions[&id].ty;
        match self.sig.types.kind(ty) {
            TypeKind::Function(function) => function.ret,
            _ => self.sig.types.error,
        }
    }

    fn function_type(&self, id: DefId) -> Option<FnType> {
        let ty = self.sig.functions.get(&id)?.ty;
        match self.sig.types.kind(ty) {
            TypeKind::Function(function) => Some(function.clone()),
            _ => None,
        }
    }

    fn decl(&self, def: &crate::Def) -> Option<SyntaxNode> {
        self.decl_at(def.file, def.range.start)
    }

    /// The tree of `file`, when it declares something at the top level
    /// (a binding, or a getter or setter in a record type's body).
    fn declaring_root(&self, file: FileId) -> Option<SyntaxNode> {
        let (_, parse) = self.parsed.iter().find(|(f, _)| *f == file)?;
        let root = parse.syntax_node();
        let declares = root.children().any(|item| {
            item.kind() == BINDING_DECL
                || item.kind() == TYPE_DECL
                    && item
                        .children()
                        .filter(|c| c.kind() == RECORD_TYPE)
                        .flat_map(|body| body.children())
                        .any(|c| matches!(c.kind(), RECORD_TYPE_GETTER | RECORD_TYPE_SETTER))
        });
        declares.then_some(root)
    }

    /// The top-level declaration starting at `start` in `file`: a
    /// binding, or a getter or setter in a record type's body (which
    /// declares one). Found from where it is, the first time it's asked
    /// for, rather than collected for every file up front: most of the
    /// standard library's are never asked for again once its own bodies
    /// are checked.
    fn decl_at(&self, file: FileId, start: usize) -> Option<SyntaxNode> {
        if let Some(found) = self.decls.borrow().get(&(file, start)) {
            return found.clone();
        }
        let top_level = |node: &SyntaxNode| node.parent().is_some_and(|p| p.parent().is_none());
        let found = crate::collect::find_node(self.parsed, file, start, |node| {
            let declares = match node.kind() {
                BINDING_DECL => top_level(node),
                RECORD_TYPE_GETTER | RECORD_TYPE_SETTER => node
                    .parent()
                    .filter(|body| body.kind() == RECORD_TYPE)
                    .and_then(|body| body.parent())
                    .is_some_and(|decl| decl.kind() == TYPE_DECL && top_level(&decl)),
                _ => false,
            };
            declares && trimmed_range(node).start == start
        });
        self.decls.borrow_mut().insert((file, start), found.clone());
        found
    }

    /// Whether a definition's body is `native`, read from the source as
    /// `check_function` reads it, so a call site doesn't depend on
    /// whether the callee has been checked yet.
    fn is_native(&self, def: &crate::Def) -> bool {
        self.decl(def)
            .and_then(|decl| decl.children().find(|c| c.kind() == LAMBDA_EXPR))
            .and_then(|lambda| lambda.children().filter(|c| is_expr(c.kind())).last())
            .is_some_and(|body| body.text() == "native")
    }

    // ---- functions and globals ----

    fn check_function(&mut self, id: DefId, def: &crate::Def) {
        let Some(decl) = self.decl(def) else {
            return;
        };
        let Some(lambda) = decl.children().find(|c| c.kind() == LAMBDA_EXPR) else {
            return;
        };
        // A `$Row: type` parameter's default, checked where it's written
        // whether or not a call leaves the parameter out.
        if let Some(function) = self.function_type(id) {
            for (i, param) in function.params.iter().enumerate() {
                if param.has_default
                    && matches!(self.sig.types.kind(param.ty), TypeKind::TypeArg(_))
                {
                    self.type_default(id, i);
                }
            }
        }
        let fid = self.functions[&id];
        let body = lambda.children().filter(|c| is_expr(c.kind())).last();
        if body.as_ref().is_some_and(|b| b.text() == "native") {
            // The parameters, for the backends: how many, and whether
            // `self` is `mutable` (its final value goes back).
            let signature = &self.sig.functions[&id];
            let mutable_self = signature.mutable_self;
            let params = match self.sig.types.kind(signature.ty) {
                TypeKind::Function(f) => f.params.clone(),
                _ => Vec::new(),
            };
            // A native that writes a value out is handed the value's
            // type after the declared parameters: see `wire_types`,
            // which decides the same list at every call site.
            let signature = signature.clone();
            let types: Vec<(String, TypeId)> = match self.function_type(id) {
                Some(function) => self
                    .wire_types(&function, &signature.vars)
                    .into_iter()
                    .map(|var| {
                        let shown = self.sig.types.intern(TypeKind::Param(var));
                        let name = self.sig.types.display(shown);
                        (name, self.sig.types.intern(TypeKind::TypeArg(var)))
                    })
                    .collect(),
                None => Vec::new(),
            };
            let function = &mut self.module.functions[fid.0 as usize];
            function.native = true;
            for (i, param) in params.into_iter().enumerate() {
                function.params.push(LocalId(function.locals.len() as u32));
                function.locals.push(Local {
                    name: param.name,
                    ty: param.ty,
                    mutable: i == 0 && mutable_self,
                });
            }
            for (name, ty) in types {
                function.params.push(LocalId(function.locals.len() as u32));
                function.locals.push(Local {
                    name,
                    ty,
                    mutable: false,
                });
            }
            return;
        }
        let signature = self.sig.functions[&id].clone();
        let function = self.function_type(id);
        self.check_return_only(def, &lambda, &signature);
        self.expr_types
            .push((def.file, def.name_range.clone(), signature.ty));
        // Top-level functions are fully annotated. A getter's types are
        // its entry's: `self` is the record, and its type is written after
        // its name.
        let file = def.file;
        if decl.kind() == RECORD_TYPE_GETTER {
            self.check_getter_lambda(def.file, &def.name, &decl, &lambda);
        } else if decl.kind() == RECORD_TYPE_SETTER {
            self.check_setter_lambda(id, def, &decl, &lambda);
        } else if let Some(list) = lambda.children().find(|c| c.kind() == PARAM_LIST) {
            // One error for the function, however much it leaves out:
            // each missing type is the same mistake, and one fix.
            let params: Vec<(String, Range<usize>)> = list
                .children()
                .filter(|c| c.kind() == PARAM)
                .filter(|param| !param.children().any(|c| c.kind() == TYPE_ANNOTATION))
                .map(|param| (crate::collect::spelled(&param), trimmed_range(&param)))
                .collect();
            let ret = !lambda.children().any(|c| c.kind() == RET_TYPE);
            if !params.is_empty() || ret {
                self.analysis.diagnostics.push(errors::needs_annotation(
                    file,
                    &def.name,
                    &params,
                    trimmed_range(&list),
                    ret,
                ));
            }
        }
        let mut vars = TypeVars {
            names: HashMap::new(),
            open: false,
            owner: None,
        };
        for &var in &signature.vars {
            let ty = self.sig.types.intern(TypeKind::Param(var));
            vars.names.insert(self.sig.types.display(ty), var);
        }
        let ret = function.as_ref().map(|f| f.ret);
        let ret_at = ret_type_range(&lambda);
        // This is another body, so what tests narrowed at the place it was
        // reached from doesn't hold in it.
        let outer_narrowing = std::mem::take(&mut self.narrowed);
        self.frames.push(Frame {
            file,
            name: def.name.clone(),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret,
            returned: Vec::new(),
            vars,
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: false,
            def: Some(id),
            poisoned: false,
            lambdas: 0,
            ret_at,
            expecting: None,
        });
        let params = self.declare_params(&lambda, function.as_ref().map(|f| &f.params[..]));
        if decl.kind() == RECORD_TYPE_SETTER
            && signature.mutable_self
            && let Some(&first) = params.first()
        {
            self.frame().locals[first.0 as usize].mutable = true;
        }
        let body = match body {
            Some(body) => self.function_body(&body),
            None => Block::default(),
        };
        let frame = self.frames.pop().expect("pushed above");
        self.narrowed = outer_narrowing;
        // The hidden type parameters, after the written ones: the types
        // the body needs when it runs that no `$X: type` parameter
        // carries (see `Signature::hidden`). Every call passes them.
        let mut params = params;
        let mut locals = frame.locals;
        for &var in &signature.hidden {
            let shown = self.sig.types.intern(TypeKind::Param(var));
            let name = self.sig.types.display(shown);
            let ty = self.sig.types.intern(TypeKind::TypeArg(var));
            params.push(LocalId(locals.len() as u32));
            locals.push(Local {
                name,
                ty,
                mutable: false,
            });
        }
        let function = &mut self.module.functions[fid.0 as usize];
        function.params = params;
        function.locals = locals;
        function.body = body;
        function.poisoned = frame.poisoned;
    }

    /// Declares a lambda's parameters as locals of the current frame;
    /// `types` are the parameter types already worked out.
    fn declare_params(&mut self, lambda: &SyntaxNode, types: Option<&[FnParam]>) -> Vec<LocalId> {
        let mut params = Vec::new();
        let Some(list) = lambda.children().find(|c| c.kind() == PARAM_LIST) else {
            return params;
        };
        for (i, param) in list.children().filter(|c| c.kind() == PARAM).enumerate() {
            let ty = types
                .and_then(|t| t.get(i))
                .map(|p| p.ty)
                .unwrap_or(self.sig.types.error);
            let pattern = param.children().find(|c| c.kind().is_declaration_pattern());
            let name = pattern
                .as_ref()
                .and_then(|p| p.children().find(|c| c.kind() == NAME))
                .or_else(|| {
                    param
                        .children()
                        .find(|c| c.kind() == RENAME)
                        .and_then(|r| r.children().find(|c| c.kind() == NAME))
                });
            let mutable = param
                .children()
                .find(|c| c.kind() == TYPE_ANNOTATION)
                .is_some_and(|a| a.children_with_tokens().any(|e| e.kind() == MUTABLE_KW));
            match (pattern, name) {
                (Some(pattern), Some(name)) if pattern.kind() == IDENT_PAT => {
                    let local = self.new_local(&name_text(&name), ty, mutable);
                    self.bind_name(&name, local);
                    params.push(local);
                }
                (Some(pattern), _) => {
                    // A destructured parameter: one local for the value,
                    // then its parts.
                    let local = self.new_local("param", ty, false);
                    params.push(local);
                    let file = self.file();
                    let span = self.span(file, trimmed_range(&pattern));
                    let value = Expr {
                        kind: ExprKind::Local(local),
                        ty,
                        span,
                    };
                    let mut stmts = Vec::new();
                    self.destructure(&pattern, value, false, &mut stmts);
                    self.frame().prelude.extend(stmts);
                }
                _ => {
                    let local = self.new_local("param", ty, false);
                    params.push(local);
                }
            }
        }
        self.frame().handler_request = self.handler_request(&list, types);
        params
    }

    /// The name of a handler's own `Request` when `node` is it, or a
    /// chain of calls on it (`request.setHeader(…)`): the request this
    /// function, or one it's written inside, was handed.
    fn handlers_request(&self, node: &SyntaxNode) -> Option<String> {
        let mut node = node.clone();
        while node.kind() == CALL_EXPR {
            let callee = node.children().next()?;
            if callee.kind() != FIELD_EXPR {
                return None;
            }
            node = callee.children().next()?;
        }
        if node.kind() != NAME_REF {
            return None;
        }
        let at = name_range(&node);
        let Some(Resolution::Local { range, .. }) = self.analysis.resolution(self.file(), at.start)
        else {
            return None;
        };
        self.frames
            .iter()
            .any(|f| f.handler_request == Some(range.start))
            .then(|| node.text().to_string())
    }

    /// Where the `Request` parameter's name is declared, when the
    /// parameters are a handler's: `@skate.http`'s `Request` and
    /// `Response` both among them.
    fn handler_request(&self, list: &SyntaxNode, types: Option<&[FnParam]>) -> Option<usize> {
        let types = types?;
        let http = |ty: TypeId, name: &str| match self.sig.types.kind(ty) {
            TypeKind::Named(decl, _) => {
                let decl = self.sig.types.decl(*decl);
                decl.name == name && self.program.info(decl.file).is_std
            }
            _ => false,
        };
        if !types.iter().any(|p| http(p.ty, "Response")) {
            return None;
        }
        let at = types.iter().position(|p| http(p.ty, "Request"))?;
        let param = list.children().filter(|c| c.kind() == PARAM).nth(at)?;
        let pattern = param.children().find(|c| c.kind() == IDENT_PAT)?;
        let name = pattern.children().find(|c| c.kind() == NAME)?;
        Some(name_range(&name).start)
    }

    fn function_body(&mut self, body: &SyntaxNode) -> Block {
        let prelude = std::mem::take(&mut self.frame().prelude);
        let mut block = Block { stmts: prelude };
        if body.kind() == BLOCK_EXPR {
            let inner = self.block(body);
            block.stmts.extend(inner.stmts);
            return block;
        }
        // An expression body: its value is returned.
        let expected = self.frames.last().and_then(|f| f.ret);
        let value = match expected {
            Some(ret) if ret == self.sig.types.void => {
                let value = self.infer(body);
                block.stmts.push(Stmt::Expr(value));
                return block;
            }
            Some(ret) => self.check_returned(body, ret),
            None => {
                let value = self.infer(body);
                self.frame().returned.push(value.ty);
                value
            }
        };
        block.stmts.push(Stmt::Return(Some(value)));
        block
    }

    /// The type of a top-level constant, checking its initialiser the first
    /// time it's needed.
    fn global_type(&mut self, id: DefId) -> TypeId {
        match self.global_states.get(&id).copied() {
            Some(GlobalState::Done(ty)) => return ty,
            // Read while its initialiser is checked: a cycle through a
            // function value, which loading reports (or, without one, a
            // direct cycle the cycle check reported). The annotation says
            // what it is.
            Some(GlobalState::InProgress) => {
                let def = self.analysis.def(id).clone();
                let file = def.file;
                let annotation = self.decl(&def).and_then(|decl| {
                    let annotation = decl.children().find(|c| c.kind() == TYPE_ANNOTATION)?;
                    let ty = annotation.children().find(|c| c.kind().is_type())?;
                    let mut vars = TypeVars::default();
                    Some(self.sig.lower(self.analysis, file, &ty, &mut vars))
                });
                return annotation.unwrap_or(self.sig.types.error);
            }
            None => return self.sig.types.error,
            Some(GlobalState::Pending) => {}
        }
        self.global_states.insert(id, GlobalState::InProgress);
        let def = self.analysis.def(id).clone();
        self.enter_site(&def);
        let ty = self.check_global(id, &def).unwrap_or(self.sig.types.error);
        self.sig.types.leave_site();
        self.global_states.insert(id, GlobalState::Done(ty));
        ty
    }

    /// A test file's top-level statements (its `describe` and `test` calls),
    /// in order, as one function; its declarations are hoisted as in any
    /// file.
    fn check_test_top_level(&mut self, file: FileId, root: &SyntaxNode) {
        let saved = std::mem::take(&mut self.frames);
        let void = self.sig.types.void;
        // This is another body, so what tests narrowed at the place it was
        // reached from doesn't hold in it.
        let outer_narrowing = std::mem::take(&mut self.narrowed);
        self.frames.push(Frame {
            file,
            name: "top level".to_string(),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret: Some(void),
            returned: Vec::new(),
            vars: TypeVars::default(),
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: true,
            def: None,
            poisoned: false,
            lambdas: 0,
            ret_at: None,
            expecting: None,
        });
        let mut stmts = Vec::new();
        for item in root.children() {
            if !matches!(item.kind(), BINDING_DECL | TYPE_DECL | IMPORT_DECL) {
                self.stmt(&item, &mut stmts);
            }
        }
        let frame = self.frames.pop().expect("pushed above");
        self.narrowed = outer_narrowing;
        self.frames = saved;
        let fid = self.add_function(Function {
            name: "top level".to_string(),
            file,
            def: None,
            params: Vec::new(),
            locals: frame.locals,
            captures: Vec::new(),
            ret: void,
            body: Block { stmts },
            native: false,
            poisoned: frame.poisoned,
        });
        self.module.test_top_levels.push((file, fid));
    }

    fn check_global(&mut self, id: DefId, def: &crate::Def) -> Option<TypeId> {
        let decl = self.decl(def)?;
        let pattern = decl
            .children()
            .find(|c| c.kind().is_declaration_pattern())?;
        let value = decl.children().filter(|c| is_expr(c.kind())).last()?;
        // Destructuring at the top level is lowered later.
        let simple = matches!(pattern.kind(), IDENT_PAT | ASSOC_PAT);
        let saved = std::mem::take(&mut self.frames);
        // This is another body, so what tests narrowed at the place it was
        // reached from doesn't hold in it.
        let outer_narrowing = std::mem::take(&mut self.narrowed);
        self.frames.push(Frame {
            file: def.file,
            name: def.name.clone(),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret: None,
            returned: Vec::new(),
            vars: TypeVars::default(),
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: true,
            def: Some(id),
            poisoned: false,
            lambdas: 0,
            ret_at: None,
            expecting: None,
        });
        let annotation = self.annotation(&decl);
        let lowered = match annotation {
            Some(ty) => self.check_annotated(&decl, &value, ty),
            None => self.infer(&value),
        };
        let ty = match annotation {
            Some(ty) => ty,
            None => self.binding_type(&value, lowered.ty),
        };
        let mut frame = self.frames.pop().expect("pushed above");
        self.narrowed = outer_narrowing;
        self.frames = saved;
        if !simple {
            let file = def.file;
            self.analysis.diagnostics.push(errors::unsupported(
                file,
                trimmed_range(&pattern),
                "destructuring at the top level",
                "this pattern can't be compiled yet",
                Some("bind the whole value here and destructure it inside a function".to_string()),
            ));
            frame.poisoned = true;
        }
        let fid = self.add_function(Function {
            name: def.name.clone(),
            file: def.file,
            def: Some(id),
            params: Vec::new(),
            locals: frame.locals,
            captures: Vec::new(),
            ret: ty,
            body: Block {
                stmts: vec![Stmt::Return(Some(lowered))],
            },
            native: false,
            poisoned: frame.poisoned,
        });
        self.expr_types.push((def.file, def.name_range.clone(), ty));
        let global = Global {
            name: def.name.clone(),
            def: id,
            ty,
            init: fid,
        };
        match self.globals.get(&id) {
            // Reserved when it was read during its own initialiser.
            Some(&gid) => self.module.globals[gid.0 as usize] = global,
            None => {
                let gid = GlobalId(self.module.globals.len() as u32);
                self.module.globals.push(global);
                self.globals.insert(id, gid);
            }
        }
        Some(ty)
    }

    /// The type a binding without an annotation gets: a literal's type
    /// widens, any other value keeps its own, and a `void` value is an
    /// error.
    fn binding_type(&mut self, value: &SyntaxNode, ty: TypeId) -> TypeId {
        if ty == self.sig.types.void {
            let file = self.file();
            self.analysis.diagnostics.push(errors::void_value(
                file,
                trimmed_range(value),
                self.at_top_level(),
            ));
            return self.sig.types.error;
        }
        self.inferred_type(value, ty)
    }

    /// The type a value written without an annotation is held as: a
    /// literal's widens to its primitive, so `mutable label = 'none'`
    /// can later hold any `string`; a value with a type of its own, such
    /// as a call's `Ordering`, keeps it.
    fn inferred_type(&mut self, value: &SyntaxNode, ty: TypeId) -> TypeId {
        if literal_made(value) {
            self.sig.types.widen(ty)
        } else {
            ty
        }
    }

    /// The type an annotation (`: Type`) on a declaration gives.
    fn annotation(&mut self, node: &SyntaxNode) -> Option<TypeId> {
        let ty = node
            .children()
            .find(|c| c.kind() == TYPE_ANNOTATION)?
            .children()
            .find(|c| c.kind().is_type())?;
        Some(self.lower_type(&ty))
    }

    fn lower_type(&mut self, ty: &SyntaxNode) -> TypeId {
        let file = self.file();
        let mut vars = self
            .frames
            .last()
            .map(|f| f.vars.clone())
            .unwrap_or_default();
        vars.open = false;
        self.sig.lower(self.analysis, file, ty, &mut vars)
    }

    // ---- locals and frames ----

    fn new_local(&mut self, name: &str, ty: TypeId, mutable: bool) -> LocalId {
        let frame = self.frame();
        let id = LocalId(frame.locals.len() as u32);
        frame.locals.push(Local {
            name: name.to_string(),
            ty,
            mutable,
        });
        id
    }

    /// Makes `name` refer to `local`, and records its type for hover.
    fn bind_name(&mut self, name: &SyntaxNode, local: LocalId) {
        let range = name_range(name);
        let file = self.file();
        let frame = self.frame();
        frame.by_decl.insert(range.start, local);
        let ty = frame.locals[local.0 as usize].ty;
        self.expr_types.push((file, range, ty));
    }

    /// The local declared at `decl` in the current function, capturing it
    /// from enclosing lambdas' frames when needed.
    fn local(&mut self, decl: usize) -> Option<(LocalId, TypeId, bool)> {
        let depth = self.frames.len();
        let found = (0..depth)
            .rev()
            .find(|&i| self.frames[i].by_decl.contains_key(&decl))?;
        let mut id = self.frames[found].by_decl[&decl];
        for level in found + 1..depth {
            let local = self.frames[level - 1].locals[id.0 as usize].clone();
            let frame = &mut self.frames[level];
            let inner = LocalId(frame.locals.len() as u32);
            frame.locals.push(Local {
                name: local.name,
                ty: local.ty,
                mutable: false,
            });
            frame.by_decl.insert(decl, inner);
            frame.captures.push((inner, decl));
            id = inner;
        }
        let local = &self.frames[depth - 1].locals[id.0 as usize];
        // Captured just now, or by an earlier use in this lambda.
        let captured = self.frames[depth - 1]
            .captures
            .iter()
            .any(|&(_, d)| d == decl);
        Some((id, local.ty, captured))
    }

    /// Whether the code being checked is a top-level constant's initialiser,
    /// where only declarations stand: no statements.
    fn at_top_level(&self) -> bool {
        self.frames.last().is_some_and(|frame| frame.top_level)
    }

    fn poison(&mut self) {
        if let Some(frame) = self.frames.last_mut() {
            frame.poisoned = true;
        }
    }

    /// Report a gap in lowering and poison the function. `skate check`
    /// never passes code the compiler can't run, so an unfinished
    /// feature is an error here instead of a refusal when it runs.
    fn unsupported(
        &mut self,
        node: &SyntaxNode,
        what: &str,
        detail: &str,
        instead: Option<String>,
    ) {
        let file = self.file();
        self.analysis.diagnostics.push(errors::unsupported(
            file,
            trimmed_range(node),
            what,
            detail,
            instead,
        ));
        self.poison();
    }

    fn error_expr(&mut self, node: &SyntaxNode) -> Expr {
        self.poison();
        let file = self.file();
        Expr {
            kind: ExprKind::Error,
            ty: self.sig.types.error,
            span: self.span(file, trimmed_range(node)),
        }
    }

    fn make(&mut self, node: &SyntaxNode, kind: ExprKind, ty: TypeId) -> Expr {
        let file = self.file();
        let range = trimmed_range(node);
        self.expr_types.push((file, range.clone(), ty));
        let span = self.span(file, range);
        let call = matches!(
            kind,
            ExprKind::Call { .. }
                | ExprKind::CallMutating { .. }
                | ExprKind::CallRequired { .. }
                | ExprKind::CallValue { .. }
        );
        if call && let Some(name) = find_call_name(node) {
            let name = self.span(file, name_range(&name));
            self.module.call_names.push((span, name));
        }
        Expr { kind, ty, span }
    }

    // ---- statements ----

    fn block(&mut self, block: &SyntaxNode) -> Block {
        let mut out = Block::default();
        // Types declared in the block are known throughout it.
        for decl in block.children().filter(|c| c.kind() == TYPE_DECL) {
            let file = self.file();
            let vars = self
                .frames
                .last()
                .map(|f| f.vars.clone())
                .unwrap_or_default();
            self.sig.declare_local(self.analysis, file, &decl, &vars);
        }
        // What an early exit proves holds to the end of the block.
        self.with_facts(Vec::new(), |checker| {
            for stmt in block.children() {
                checker.stmt(&stmt, &mut out.stmts);
            }
        });
        out
    }

    fn stmt(&mut self, stmt: &SyntaxNode, out: &mut Vec<Stmt>) {
        match stmt.kind() {
            BINDING_DECL => self.binding(stmt, out),
            EXPR_STMT => self.expr_stmt(stmt, out),
            ASSIGN_STMT => self.assign(stmt, out),
            DEFER_STMT => self.defer_stmt(stmt, out),
            IF_STMT => {
                let (lowered, after) = self.if_stmt(stmt);
                out.push(lowered);
                self.hold_for_rest(after);
            }
            WHILE_STMT => {
                let condition = stmt.children().find(|c| c.kind() == CONDITION);
                let cond = condition.as_ref().map(|c| self.condition(c));
                let facts = condition
                    .as_ref()
                    .map(|c| self.condition_facts(c))
                    .unwrap_or_default();
                let body = self.with_facts(facts.when_true, |checker| {
                    stmt.children()
                        .find(|c| c.kind() == BLOCK_EXPR)
                        .map(|b| checker.block(&b))
                        .unwrap_or_default()
                });
                let mut loop_body = Block::default();
                if let Some(cond) = cond {
                    loop_body.stmts.push(Stmt::If(
                        cond,
                        Block::default(),
                        Block {
                            stmts: vec![Stmt::Break],
                        },
                    ));
                }
                loop_body.stmts.extend(body.stmts);
                out.push(Stmt::Loop(loop_body));
            }
            FOR_STMT => self.for_stmt(stmt, out),
            // Local types were declared with the block; their getters
            // are functions made where the type is declared.
            TYPE_DECL => self.local_getters(stmt, out),
            _ => {}
        }
    }

    fn binding(&mut self, decl: &SyntaxNode, out: &mut Vec<Stmt>) {
        let Some(pattern) = decl.children().find(|c| c.kind().is_declaration_pattern()) else {
            return;
        };
        let keyword = decl
            .children_with_tokens()
            .find(|e| matches!(e.kind(), CONSTANT_KW | MUTABLE_KW));
        let mutable = keyword.as_ref().is_some_and(|k| k.kind() == MUTABLE_KW);
        let annotation = self.annotation(decl);
        let Some(value) = decl.children().filter(|c| is_expr(c.kind())).last() else {
            return;
        };
        let lowered = match annotation {
            Some(ty) => self.check_annotated(decl, &value, ty),
            None => self.infer(&value),
        };
        self.hold_after(&value);
        let ty = match annotation {
            Some(ty) => ty,
            None => self.binding_type(&value, lowered.ty),
        };
        if mutable && matches!(self.sig.types.kind(ty), TypeKind::Function(_)) {
            let file = self.file();
            let keyword = keyword
                .map(|k| k.text_range().into())
                .unwrap_or_else(|| trimmed_range(decl));
            self.analysis.diagnostics.push(errors::mutable_function(
                file,
                trimmed_range(&value),
                keyword,
            ));
        }
        let lowered = Expr { ty, ..lowered };
        if pattern.kind() == IDENT_PAT {
            if let Some(name) = pattern.children().find(|c| c.kind() == NAME) {
                let local = self.new_local(&name_text(&name), ty, mutable);
                self.bind_name(&name, local);
                out.push(Stmt::Let(local, lowered));
                // A local type's `self` function.
                if let TypeKind::Function(function) = self.sig.types.kind(ty).clone()
                    && crate::collect::self_type(&value).is_some()
                    && let Some(first) = function.params.first()
                    && let TypeKind::Named(decl, _) = *self.sig.types.kind(first.ty)
                    && self.sig.types.decl(decl).local
                {
                    self.local_members
                        .insert((decl, name_text(&name)), name_range(&name));
                }
            }
            return;
        }
        if pattern.kind() == ASSOC_PAT {
            // `constant Row.empty = …` for a local type.
            let type_ref = pattern.children().find(|c| c.kind() == NAME_REF);
            let name = pattern.children().find(|c| c.kind() == NAME);
            if let (Some(type_ref), Some(name)) = (type_ref, name) {
                let owner = self.lower_type_name(&type_ref);
                let member = name_text(&name);
                let local =
                    self.new_local(&format!("{}.{member}", name_text(&type_ref)), ty, false);
                self.bind_name(&name, local);
                out.push(Stmt::Let(local, lowered));
                if let TypeKind::Named(decl, _) = *self.sig.types.kind(owner) {
                    self.local_members.insert((decl, member), name_range(&name));
                }
            }
            return;
        }
        self.destructure(&pattern, lowered, mutable, out);
    }

    /// `constant { id, email as address } = user;`: a local for the
    /// value, then one per part.
    fn destructure(
        &mut self,
        pattern: &SyntaxNode,
        value: Expr,
        mutable: bool,
        out: &mut Vec<Stmt>,
    ) {
        let ty = value.ty;
        let whole = self.new_local("value", ty, false);
        let span = value.span;
        out.push(Stmt::Let(whole, value));
        let source = Expr {
            kind: ExprKind::Local(whole),
            ty,
            span,
        };
        match pattern.kind() {
            RECORD_PAT => {
                self.check_private_copy(pattern, ty, Some(pattern));
                let fields = self.sig.types.fields(ty);
                let mut taken = Vec::new();
                for field in pattern.children().filter(|c| c.kind() == RECORD_PAT_FIELD) {
                    if let Some(rest) = field.children().find(|c| c.kind() == REST_PAT) {
                        let remaining: Vec<Field> = fields
                            .clone()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|f| !taken.contains(&f.name))
                            .collect();
                        let rest_ty = match &fields {
                            Some(_) => self.sig.types.intern(TypeKind::Record(remaining.clone())),
                            None => self.sig.types.error,
                        };
                        let all = fields.clone().unwrap_or_default();
                        let parts: Vec<Expr> = {
                            let mut sorted = remaining.clone();
                            sorted.sort_by(|a, b| a.name.cmp(&b.name));
                            sorted
                                .iter()
                                .map(|f| {
                                    let index =
                                        all.iter().position(|a| a.name == f.name).unwrap_or(0);
                                    Expr {
                                        kind: ExprKind::GetField(
                                            Box::new(source.clone()),
                                            FieldRef {
                                                index: index as u32,
                                                name: f.name.clone(),
                                            },
                                        ),
                                        ty: f.ty,
                                        span,
                                    }
                                })
                                .collect()
                        };
                        if let Some(name) = rest.children().find(|c| c.kind() == NAME) {
                            let local = self.new_local(&name_text(&name), rest_ty, mutable);
                            self.bind_name(&name, local);
                            out.push(Stmt::Let(
                                local,
                                Expr {
                                    kind: ExprKind::MakeRecord {
                                        tag: None,
                                        fields: parts,
                                    },
                                    ty: rest_ty,
                                    span,
                                },
                            ));
                        }
                        continue;
                    }
                    let Some(key) = field.children().find(|c| c.kind() == NAME_REF) else {
                        continue;
                    };
                    let key_name = name_text(&key);
                    taken.push(key_name.clone());
                    let name_node = field
                        .children()
                        .find(|c| c.kind() == RENAME)
                        .and_then(|r| r.children().find(|c| c.kind() == NAME))
                        .unwrap_or(key.clone());
                    let (index, field_ty) = match &fields {
                        Some(all) => match all.iter().position(|f| f.name == key_name) {
                            Some(i) => (i, all[i].ty),
                            None => {
                                self.unknown_field_error(&key, ty, &key_name);
                                (0, self.sig.types.error)
                            }
                        },
                        None => (0, self.sig.types.error),
                    };
                    let local = self.new_local(&name_text(&name_node), field_ty, mutable);
                    self.frame()
                        .by_decl
                        .insert(name_range(&name_node).start, local);
                    out.push(Stmt::Let(
                        local,
                        Expr {
                            kind: ExprKind::GetField(
                                Box::new(source.clone()),
                                FieldRef {
                                    index: index as u32,
                                    name: key_name,
                                },
                            ),
                            ty: field_ty,
                            span,
                        },
                    ));
                }
            }
            ARRAY_PAT => {
                // Nothing is destructured by position: an array has no
                // length until it runs, so there is no saying what
                // `[x, y]` would bind, and a `match` arm is where its
                // shape is tested first.
                let file = self.file();
                let found = self.sig.types.display(ty);
                // The positions, and the rest's own name (`...others`),
                // which the suggested arm keeps.
                let names: Vec<String> = pattern
                    .children()
                    .filter(|p| p.kind() != REST_PAT)
                    .filter_map(|p| p.children().find(|c| c.kind() == NAME))
                    .map(|name| name_text(&name))
                    .collect();
                let rest = pattern
                    .children()
                    .filter(|p| p.kind() == REST_PAT)
                    .find_map(|p| p.children().find(|c| c.kind() == NAME))
                    .map(|name| name_text(&name));
                // The value as it's written, for the `match` to suggest:
                // a declaration's initialiser.
                let written = pattern
                    .parent()
                    .filter(|p| p.kind() == BINDING_DECL)
                    .and_then(|decl| decl.children().filter(|c| is_expr(c.kind())).last())
                    .map(|value| value.text().to_string().trim().to_string());
                // `for (constant [i, x] in lines)`, Go's or Python's index
                // and item: the loop over the array as it's written, and
                // whether each item could itself be taken apart.
                let looped = pattern
                    .parent()
                    .filter(|p| p.kind() == FOR_STMT)
                    .and_then(|stmt| stmt.children().find(|c| is_expr(c.kind())))
                    .filter(|items| {
                        let at = trimmed_range(items);
                        self.expr_types
                            .iter()
                            .rev()
                            .find(|(f, range, _)| *f == file && *range == at)
                            .is_some_and(|(_, _, ty)| {
                                matches!(self.sig.types.kind(*ty), TypeKind::Array(_))
                            })
                    });
                let diagnostic = match looped {
                    Some(items) => errors::array_destructured_in_loop(
                        file,
                        trimmed_range(pattern),
                        &found,
                        &names,
                        rest.is_some(),
                        (
                            trimmed_range(&items),
                            &enumerated(&items),
                            matches!(self.sig.types.kind(ty), TypeKind::Array(_)),
                        ),
                    ),
                    None => errors::array_destructured(
                        file,
                        trimmed_range(pattern),
                        &found,
                        &names,
                        written.as_deref(),
                        rest.as_deref(),
                    ),
                };
                self.analysis.diagnostics.push(diagnostic);
                self.poison();
                for part in pattern.children() {
                    let Some(name) = part.children().find(|c| c.kind() == NAME) else {
                        continue;
                    };
                    let error = self.sig.types.error;
                    let local = self.new_local(&name_text(&name), error, mutable);
                    self.bind_name(&name, local);
                }
            }
            _ => self.poison(),
        }
    }

    /// `defer <statement>`: lowered as it is, to run when the block ends.
    /// It can't leave (nothing can be propagated out of it), and a
    /// declaration in it would be gone at once.
    fn defer_stmt(&mut self, stmt: &SyntaxNode, out: &mut Vec<Stmt>) {
        let Some(inner) = stmt.children().next() else {
            return;
        };
        let file = self.file();
        if matches!(inner.kind(), BINDING_DECL | TYPE_DECL | IMPORT_DECL) {
            self.analysis
                .diagnostics
                .push(errors::deferred_declaration(file, trimmed_range(&inner)));
            return;
        }
        for (at, word) in leaving_inside(&inner) {
            self.analysis
                .diagnostics
                .push(errors::leaves_defer(file, at, &word));
        }
        // Its own block: what it declares, and what its tests narrow,
        // stay inside it.
        let mut body = Vec::new();
        self.with_facts(Vec::new(), |checker| checker.stmt(&inner, &mut body));
        out.push(Stmt::Defer(Block { stmts: body }));
    }

    fn expr_stmt(&mut self, stmt: &SyntaxNode, out: &mut Vec<Stmt>) {
        let Some(value) = stmt.children().find(|c| is_expr(c.kind())) else {
            return;
        };
        let guard = stmt.children().find(|c| c.kind() == POSTFIX_IF);
        if value.kind() == MATCH_EXPR && guard.is_none() {
            let _ = self.match_expr(&value, None, Some(out));
            self.hold_after(&value);
            return;
        }
        let Some(guard) = guard else {
            let lowered = self.statement_expr(&value);
            out.push(lowered);
            self.hold_after(&value);
            return;
        };
        // The condition first: the statement runs only when it passed,
        // and the rest of the block only when it didn't.
        let condition = guard.children().find(|c| c.kind() == CONDITION);
        let cond = condition.as_ref().map(|c| self.condition(c));
        let facts = condition
            .as_ref()
            .map(|c| self.condition_facts(c))
            .unwrap_or_default();
        let lowered = self.with_facts(facts.when_true, |checker| checker.statement_expr(&value));
        let guarded = matches!(
            value.kind(),
            RETURN_EXPR | FAIL_EXPR | BREAK_EXPR | CONTINUE_EXPR
        ) || match &lowered {
            Stmt::Expr(e) => e.ty == self.sig.types.never || self.sig.types.is_error(e.ty),
            _ => true,
        };
        if guarded {
            // Past a statement that leaves, the condition failed.
            self.hold_for_rest(facts.when_false);
        } else {
            self.unguardable(stmt, &guard, value.text().to_string().trim());
        }
        match cond {
            Some(cond) => out.push(Stmt::If(
                cond,
                Block {
                    stmts: vec![lowered],
                },
                Block::default(),
            )),
            None => out.push(lowered),
        }
    }

    /// An expression used as a statement: control flow becomes a
    /// statement; anything else is evaluated for what it does.
    fn statement_expr(&mut self, value: &SyntaxNode) -> Stmt {
        match value.kind() {
            RETURN_EXPR => self.return_stmt(value),
            BREAK_EXPR => Stmt::Break,
            CONTINUE_EXPR => Stmt::Continue,
            _ => {
                let lowered = self.infer(value);
                self.check_unused(value, lowered.ty);
                Stmt::Expr(lowered)
            }
        }
    }

    fn return_stmt(&mut self, node: &SyntaxNode) -> Stmt {
        let value = node.children().find(|c| is_expr(c.kind()));
        let ret = self.frames.last().and_then(|f| f.ret);
        let file = self.file();
        let void = self.sig.types.void;
        match (value, ret) {
            (None, Some(ret)) if ret != void && !self.sig.types.involves_error(ret) => {
                let ty = self.sig.types.display(ret);
                self.analysis.diagnostics.push(errors::return_without_value(
                    file,
                    trimmed_range(node),
                    &ty,
                ));
                Stmt::Return(None)
            }
            (None, _) => Stmt::Return(None),
            (Some(value), Some(ret)) if ret == void => {
                // `return f();` of a `void` call is allowed.
                let lowered = self.infer(&value);
                if lowered.ty != void && !self.sig.types.involves_error(lowered.ty) {
                    self.analysis
                        .diagnostics
                        .push(errors::return_in_void(file, trimmed_range(&value)));
                }
                Stmt::Return(Some(lowered))
            }
            (Some(value), Some(ret)) => Stmt::Return(Some(self.check_returned(&value, ret))),
            (Some(value), None) => {
                let lowered = self.infer(&value);
                self.frame().returned.push(lowered.ty);
                Stmt::Return(Some(lowered))
            }
        }
    }

    /// E0503: a postfix `if` on a statement that isn't control flow,
    /// with the `if` block it should be; `body` is the statement's text
    /// without the guard.
    fn unguardable(&mut self, stmt: &SyntaxNode, guard: &SyntaxNode, body: &str) {
        let file = self.file();
        let rewrite = guard.children().find(|c| c.kind() == CONDITION).map(|c| {
            let cond_text = c.text().to_string();
            (
                trimmed_range(stmt),
                format!("if {} {{ {body}; }}", cond_text.trim()),
            )
        });
        self.analysis
            .diagnostics
            .push(errors::postfix_if(file, trimmed_range(guard), rewrite));
    }

    fn assign(&mut self, stmt: &SyntaxNode, out: &mut Vec<Stmt>) {
        let Some(guard) = stmt.children().find(|c| c.kind() == POSTFIX_IF) else {
            self.assign_unguarded(stmt, out);
            return;
        };
        // An assignment can't be guarded; it's checked as the `if` block
        // it should be.
        let start = trimmed_range(stmt).start;
        let end = trimmed_range(&guard).start;
        let body = stmt.text().to_string();
        let offset = usize::from(stmt.text_range().start());
        let body = body[start - offset..end - offset].trim().to_string();
        self.unguardable(stmt, &guard, &body);
        let cond = guard
            .children()
            .find(|c| c.kind() == CONDITION)
            .map(|c| self.condition(&c));
        let mut inner = Vec::new();
        self.assign_unguarded(stmt, &mut inner);
        match cond {
            Some(cond) => out.push(Stmt::If(cond, Block { stmts: inner }, Block::default())),
            None => out.extend(inner),
        }
    }

    fn assign_unguarded(&mut self, stmt: &SyntaxNode, out: &mut Vec<Stmt>) {
        let mut exprs = stmt.children().filter(|c| is_expr(c.kind()));
        let (Some(target), Some(value)) = (exprs.next(), exprs.next()) else {
            return;
        };
        let op = stmt
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| {
                matches!(
                    t.kind(),
                    EQ | PLUSEQ | MINUSEQ | STAREQ | SLASHEQ | PERCENTEQ
                )
            });
        if op.as_ref().is_some_and(|t| t.kind() == SLASHEQ) {
            let current = self.infer(&target);
            let _ = self.infer(&value);
            self.no_slash_eq(stmt, &target, &value, current.ty);
            self.poison();
            return;
        }
        if target.kind() == INDEX_EXPR {
            let op = op
                .as_ref()
                .map(|t| t.kind())
                .filter(|&k| k != EQ)
                .map(|k| match k {
                    PLUSEQ => PLUS,
                    MINUSEQ => MINUS,
                    STAREQ => STAR,
                    _ => PERCENT,
                });
            self.index_assign(stmt, &target, &value, op, out);
            return;
        }
        let Some((place, ty)) = self.place(&target) else {
            // Already reported.
            let _ = self.infer(&value);
            self.poison();
            return;
        };
        let placed = self.placed.take();
        let computed = self.placed_setter.take();
        let inferred = match target.kind() {
            NAME_REF => match self
                .analysis
                .resolution(self.file(), name_range(&target).start)
            {
                Some(Resolution::Local { range, .. }) => self.unannotated_binding(range.start),
                _ => None,
            },
            _ => None,
        };
        let lowered = match op.as_ref().map(|t| t.kind()) {
            Some(EQ) | None => match inferred {
                Some(at) => {
                    let origin = Origin::Inferred(at, name_text(&target));
                    self.expecting(ty, origin, |c| c.check(&value, ty))
                }
                None => self.check(&value, ty),
            },
            Some(kind) => {
                let op = match kind {
                    PLUSEQ => PLUS,
                    MINUSEQ => MINUS,
                    STAREQ => STAR,
                    _ => PERCENT,
                };
                let current = self.infer(&target);
                let combined = self.arithmetic(stmt, op, current, &value, Some(ty));
                self.coerce(combined, ty, &value)
            }
        };
        // `price = …` on a getter with a setter: the setter changes the
        // record.
        if let Some((setter, ty)) = computed {
            let Some(&callee) = self.functions.get(&setter) else {
                return;
            };
            let lowered = self.as_wider(lowered, ty);
            // The record changed is the call's first argument, read from
            // the place it's written back to.
            let Some(base) = target.children().find(|c| is_expr(c.kind())) else {
                return;
            };
            let receiver = self.infer(&base);
            let void = self.sig.types.void;
            let call = self.make(
                stmt,
                ExprKind::CallMutating {
                    callee,
                    place,
                    args: vec![receiver, lowered],
                },
                void,
            );
            out.push(Stmt::Expr(call));
            return;
        }
        // A stored field with a setter: the value goes through it.
        let setter = placed.and_then(|(decl, name)| self.field_setter(decl, &name));
        let lowered = match setter {
            Some(setter) => self.through_field_setter(setter, lowered, ty),
            None => lowered,
        };
        out.push(Stmt::Assign(place, lowered));
    }

    /// E0347: `x /= y`. Skate has no `/=`, and the fix depends on what
    /// `x` is: whole numbers divide into a `decimal`, so the truncating
    /// `divideWhole` is what `x /= y` was meant to do, while a `decimal` or
    /// `float` divides into its own type and can just be reassigned.
    fn no_slash_eq(
        &mut self,
        stmt: &SyntaxNode,
        target: &SyntaxNode,
        value: &SyntaxNode,
        ty: TypeId,
    ) {
        let file = self.file();
        let left = target.text().to_string().trim().to_string();
        let right = value.text().to_string().trim().to_string();
        // An element read gives `T | null`, which is about the absent
        // element, not about `/=`.
        let null = self.sig.types.null;
        let members = self.sig.types.order_members(ty);
        let element = members.contains(&null);
        let ty = self
            .sig
            .types
            .union(members.into_iter().filter(|&m| m != null));
        let found = self.sig.types.display(ty);
        let rewrite = match self.sig.types.kind(ty) {
            // An element has to say what an absent one divides to first,
            // so there is no one rewrite for it.
            _ if element => None,
            TypeKind::Int(IntKind::S64) => Some(format!("{left} = {left}.divideWhole({right})")),
            // `divideWhole` is `integer`'s; a narrower width goes through the
            // explicit conversion, which returns a `Result`.
            TypeKind::Int(_) => Some(format!("{left} = try {found}({left} / {right})")),
            TypeKind::Decimal | TypeKind::Float(_) => Some(format!("{left} = {left} / {right}")),
            _ => None,
        };
        let semicolon = stmt.children_with_tokens().any(|e| e.kind() == SEMICOLON);
        self.analysis.diagnostics.push(errors::no_slash_eq(
            file,
            trimmed_range(stmt),
            &found,
            rewrite,
            semicolon,
            element,
        ));
    }

    /// Where an assignment writes, and the type it holds. `placed` (or
    /// `placed_setter`) says afterwards what member it ends in.
    fn place(&mut self, target: &SyntaxNode) -> Option<(Place, TypeId)> {
        self.placed = None;
        self.placed_setter = None;
        let file = self.file();
        match target.kind() {
            NAME_REF => {
                let at = name_range(target);
                match self.analysis.resolution(file, at.start).cloned() {
                    Some(Resolution::Local { range, .. }) => {
                        let (id, ty, captured) = self.local(range.start)?;
                        let mutable = self.frames[..]
                            .iter()
                            .rev()
                            .find_map(|f| {
                                f.by_decl
                                    .get(&range.start)
                                    .map(|&l| f.locals[l.0 as usize].mutable)
                                    .filter(|_| !f.captures.iter().any(|(_, d)| *d == range.start))
                            })
                            .unwrap_or(false);
                        let name = name_text(target);
                        if captured {
                            if mutable {
                                self.analysis
                                    .diagnostics
                                    .push(errors::captured_mutation(file, at, &name, range));
                            } else {
                                self.analysis.diagnostics.push(errors::not_assignable(
                                    file,
                                    at,
                                    self.changed_by.as_deref(),
                                    &name,
                                    Some((file, range)),
                                    None,
                                ));
                            }
                            return None;
                        }
                        if !mutable {
                            let keyword = self.binding_keyword(range.start);
                            self.analysis.diagnostics.push(errors::not_assignable(
                                file,
                                at,
                                self.changed_by.as_deref(),
                                &name,
                                Some((file, range)),
                                keyword.map(|k| (file, k)),
                            ));
                            return None;
                        }
                        Some((Place::Local(id), ty))
                    }
                    Some(Resolution::Def(def)) => {
                        let def = self.analysis.def(def).clone();
                        self.analysis.diagnostics.push(errors::not_assignable(
                            file,
                            at,
                            self.changed_by.as_deref(),
                            &def.name,
                            Some((def.file, def.name_range)),
                            None,
                        ));
                        None
                    }
                    _ => None,
                }
            }
            FIELD_EXPR => {
                let mut children = target.children();
                let base = children.next()?;
                let field = target
                    .children()
                    .find(|c| c.kind() == NAME_REF && *c != base)?;
                let (place, base_ty) = self.place(&base)?;
                // Writing into part of a member with a setter would skip
                // the setter.
                if self.placed_setter.take().is_some() {
                    self.refuse_computed_part(&base);
                    return None;
                }
                if !self.refuse_partial_write(&base) {
                    return None;
                }
                let name = name_text(&field);
                if !self.check_private_write(&field, base_ty) {
                    return None;
                }
                let fields = self.sig.types.fields(base_ty);
                let index = fields
                    .as_ref()
                    .and_then(|fields| fields.iter().position(|f| f.name == name));
                match (index, fields) {
                    (Some(index), Some(fields)) => {
                        self.placed = self.named_decl(base_ty).map(|decl| (decl, name.clone()));
                        Some((
                            Place::Field(
                                Box::new(place),
                                FieldRef {
                                    index: index as u32,
                                    name,
                                },
                            ),
                            fields[index].ty,
                        ))
                    }
                    _ => {
                        let setter = self
                            .named_decl(base_ty)
                            .and_then(|decl| self.computed_setter(decl, &name));
                        match self.find_self_function(base_ty, &name) {
                            Some(def)
                                if self.is_property(def)
                                    && let Some(setter) = setter =>
                            {
                                let ty = self.property_type_on(def, base_ty);
                                self.placed_setter = Some((setter, ty));
                                return Some((place, ty));
                            }
                            Some(def) if self.is_property(def) => {
                                let file = self.file();
                                // A getter in a record type's body can be
                                // given a setter; a top-level property can't.
                                let info = self.analysis.def(def).clone();
                                let getter = self
                                    .decl(&info)
                                    .is_some_and(|d| d.kind() == RECORD_TYPE_GETTER);
                                self.analysis.diagnostics.push(errors::property_assigned(
                                    file,
                                    name_range(&field),
                                    &name,
                                    getter,
                                ));
                            }
                            _ => self.unknown_member_error(&field, base_ty, &name),
                        }
                        None
                    }
                }
            }
            PAREN_EXPR => {
                let inner = target.children().find(|c| is_expr(c.kind()))?;
                self.place(&inner)
            }
            // `grid[row][column] = …`, `rows[0].name = …`: arrays, maps and
            // literal keys. (A record type's `@set` only works at the end.)
            INDEX_EXPR => {
                let mut parts = target.children().filter(|c| is_expr(c.kind()));
                let (base, key) = (parts.next()?, parts.next()?);
                let (place, base_ty) = self.place(&base)?;
                if self.placed_setter.take().is_some() {
                    self.refuse_computed_part(&base);
                    return None;
                }
                if !self.refuse_partial_write(&base) {
                    return None;
                }
                match self.sig.types.kind(base_ty) {
                    TypeKind::Array(item) | TypeKind::Map(_, item) => {
                        let item = *item;
                        let access = self.access(base_ty)?;
                        let key = self.check(&key, access.key);
                        Some((Place::Index(Box::new(place), Box::new(key)), item))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The range of the `constant` keyword of the local declared at
    /// `decl`, for the "declare it `mutable`" fix.
    fn binding_keyword(&self, decl: usize) -> Option<Range<usize>> {
        let file = self.file();
        let parse_root = self.declaring_root(file)?;
        let token = parse_root
            .token_at_offset((decl as u32).into())
            .right_biased()?;
        // The binding's own construct: a parameter has no keyword to
        // change, and the enclosing declaration's isn't this binding's.
        let binding = token
            .parent_ancestors()
            .find(|n| matches!(n.kind(), BINDING_DECL | FOR_STMT | PARAM | LAMBDA_EXPR))?;
        if !matches!(binding.kind(), BINDING_DECL | FOR_STMT) {
            return None;
        }
        binding
            .children_with_tokens()
            .find(|e| e.kind() == CONSTANT_KW)
            .map(|e| e.text_range().into())
    }

    /// The name of the binding declared at `decl` when it's a single
    /// name with no annotation, so its type came from its value.
    fn unannotated_binding(&self, decl: usize) -> Option<Range<usize>> {
        let file = self.file();
        let parse_root = self.declaring_root(file)?;
        let token = parse_root
            .token_at_offset((decl as u32).into())
            .right_biased()?;
        let binding = token
            .parent_ancestors()
            .find(|n| matches!(n.kind(), BINDING_DECL | FOR_STMT | PARAM | LAMBDA_EXPR))?;
        if binding.kind() != BINDING_DECL || binding.children().any(|c| c.kind() == TYPE_ANNOTATION)
        {
            return None;
        }
        let pattern = binding.children().find(|c| c.kind() == IDENT_PAT)?;
        Some(trimmed_range(&pattern))
    }

    /// An `if`, and what's known after it: when one side always leaves,
    /// the other side's facts, including what an `else if` chain proved.
    /// The caller holds them, so a chain's are held once, at the top.
    fn if_stmt(&mut self, stmt: &SyntaxNode) -> (Stmt, Vec<narrowing::Narrow>) {
        let condition = stmt.children().find(|c| c.kind() == CONDITION);
        let cond = match &condition {
            Some(c) => self.condition(c),
            None => self.error_expr(stmt),
        };
        let facts = condition
            .as_ref()
            .map(|c| self.condition_facts(c))
            .unwrap_or_default();
        let then = self.with_facts(facts.when_true.clone(), |checker| {
            stmt.children()
                .find(|c| c.kind() == BLOCK_EXPR)
                .map(|b| checker.block(&b))
                .unwrap_or_default()
        });
        let (otherwise, chained) = self.with_facts(facts.when_false.clone(), |checker| match stmt
            .children()
            .find(|c| c.kind() == ELSE_BRANCH)
        {
            Some(branch) => match branch
                .children()
                .find(|c| matches!(c.kind(), IF_STMT | BLOCK_EXPR))
            {
                Some(inner) if inner.kind() == IF_STMT => {
                    let (lowered, after) = checker.if_stmt(&inner);
                    (
                        Block {
                            stmts: vec![lowered],
                        },
                        after,
                    )
                }
                Some(block) => (checker.block(&block), Vec::new()),
                None => (Block::default(), Vec::new()),
            },
            None => (Block::default(), Vec::new()),
        });
        // A branch that always leaves proves the other side's facts for
        // the rest of the block.
        let never = self.sig.types.never;
        let then_leaves = crate::returns::diverges(&then, never);
        let else_leaves = crate::returns::diverges(&otherwise, never);
        // The `else if`'s own facts were found under this one's failing
        // side, so they come after it and are the narrower.
        let after = if then_leaves && !else_leaves {
            let mut after = facts.when_false;
            after.extend(chained);
            after
        } else if else_leaves && !then_leaves {
            facts.when_true
        } else {
            Vec::new()
        };
        (Stmt::If(cond, then, otherwise), after)
    }

    /// What a `CONDITION` node's expression proves.
    fn condition_facts(&self, cond: &SyntaxNode) -> narrowing::Facts {
        cond.children()
            .find(|c| is_expr(c.kind()))
            .map(|value| self.facts(&value))
            .unwrap_or_default()
    }

    /// `for (constant item in items) { … }`: arrays by index, other
    /// iterables through an `Iterator`.
    fn for_stmt(&mut self, stmt: &SyntaxNode, out: &mut Vec<Stmt>) {
        let mutable = stmt.children_with_tokens().any(|e| e.kind() == MUTABLE_KW);
        let iterable = stmt.children().find(|c| is_expr(c.kind())).map(|node| {
            let value = self.infer(&node);
            (node, value)
        });
        let source = iterable.map(|(node, value)| {
            let iteration = self.iteration(&node, value.ty);
            (value, iteration)
        });
        let item_ty = match &source {
            Some((_, Some(iteration))) => iteration.item(),
            _ => self.sig.types.error,
        };
        let integer = self.sig.types.integer;
        let boolean = self.sig.types.boolean;
        let file = self.file();
        let at = self.span(file, trimmed_range(stmt));
        let expr = |kind: ExprKind, ty: TypeId| Expr { kind, ty, span: at };
        // Before the body: stop when there's nothing left, else the next
        // item.
        let mut head = Vec::new();
        let mut before = Vec::new();
        let next = match source {
            Some((value, Some(Iteration::Array(item)))) => {
                let array_ty = value.ty;
                let items = self.new_local("items", array_ty, false);
                let index = self.new_local("index", integer, true);
                before.push(Stmt::Let(items, value));
                before.push(Stmt::Let(
                    index,
                    expr(
                        ExprKind::Const(Const::Int {
                            negative: false,
                            magnitude: 0,
                        }),
                        integer,
                    ),
                ));
                let length = expr(
                    ExprKind::PrimOp(PrimOp::Length, vec![expr(ExprKind::Local(items), array_ty)]),
                    integer,
                );
                let done = expr(
                    ExprKind::PrimOp(
                        PrimOp::GreaterEqual,
                        vec![expr(ExprKind::Local(index), integer), length],
                    ),
                    boolean,
                );
                head.push(Stmt::If(
                    done,
                    Block {
                        stmts: vec![Stmt::Break],
                    },
                    Block::default(),
                ));
                let element = expr(
                    ExprKind::PrimOp(
                        PrimOp::Element,
                        vec![
                            expr(ExprKind::Local(items), array_ty),
                            expr(ExprKind::Local(index), integer),
                        ],
                    ),
                    item,
                );
                let one = expr(
                    ExprKind::Const(Const::Int {
                        negative: false,
                        magnitude: 1,
                    }),
                    integer,
                );
                let step = expr(
                    ExprKind::PrimOp(
                        PrimOp::Add,
                        vec![expr(ExprKind::Local(index), integer), one],
                    ),
                    integer,
                );
                Some((element, Some(Stmt::Assign(Place::Local(index), step))))
            }
            Some((value, Some(iteration))) => {
                let item = iteration.item();
                let iterator_ty = self.sig.types.intern(TypeKind::Iterator(item));
                let made = match iteration {
                    Iteration::Iterator(_) => value,
                    Iteration::Hook(callee, _) => expr(
                        ExprKind::Call {
                            callee,
                            args: vec![value],
                        },
                        iterator_ty,
                    ),
                    // A map's entries are built as records, so the
                    // iterator is given the record's type.
                    Iteration::Map(entry) => expr(
                        ExprKind::PrimOp(
                            PrimOp::MapEntries,
                            vec![value, expr(ExprKind::TypeArg(entry), entry)],
                        ),
                        iterator_ty,
                    ),
                    _ => expr(ExprKind::PrimOp(PrimOp::Iterate, vec![value]), iterator_ty),
                };
                let iterator = self.new_local("iterator", iterator_ty, false);
                before.push(Stmt::Let(iterator, made));
                let done = expr(
                    ExprKind::PrimOp(
                        PrimOp::IteratorDone,
                        vec![expr(ExprKind::Local(iterator), iterator_ty)],
                    ),
                    boolean,
                );
                head.push(Stmt::If(
                    done,
                    Block {
                        stmts: vec![Stmt::Break],
                    },
                    Block::default(),
                ));
                let next = expr(
                    ExprKind::PrimOp(
                        PrimOp::IteratorNext,
                        vec![expr(ExprKind::Local(iterator), iterator_ty)],
                    ),
                    item,
                );
                Some((next, None))
            }
            _ => {
                self.poison();
                None
            }
        };
        let (next, step) = match next {
            Some((next, step)) => (next, step),
            None => (expr(ExprKind::Error, item_ty), None),
        };
        if let Some(pattern) = stmt.children().find(|c| c.kind().is_declaration_pattern()) {
            if let Some(name) = pattern.children().find(|c| c.kind() == NAME)
                && pattern.kind() == IDENT_PAT
            {
                let local = self.new_local(&name_text(&name), item_ty, mutable);
                self.bind_name(&name, local);
                head.push(Stmt::Let(local, next));
            } else {
                self.destructure(&pattern, next, mutable, &mut head);
            }
        }
        head.extend(step);
        if let Some(body) = stmt.children().find(|c| c.kind() == BLOCK_EXPR) {
            head.extend(self.block(&body).stmts);
        }
        out.extend(before);
        out.push(Stmt::Loop(Block { stmts: head }));
    }

    /// The `{ key, value }` record a map's entries iterate as. Fields
    /// of an anonymous record are interned in name order, so `key` comes
    /// first and the shape is the same one everywhere.
    pub(super) fn entry_type(&mut self, key: TypeId, value: TypeId) -> TypeId {
        self.sig.types.intern(TypeKind::Record(vec![
            Field {
                name: "key".to_string(),
                ty: key,
                default: None,
            },
            Field {
                name: "value".to_string(),
                ty: value,
                default: None,
            },
        ]))
    }

    /// How a `for` loop goes through a value of type `ty`, or `None`
    /// (reported) when it can't.
    fn iteration(&mut self, node: &SyntaxNode, ty: TypeId) -> Option<Iteration> {
        match self.sig.types.kind(ty).clone() {
            TypeKind::Array(item) => Some(Iteration::Array(item)),
            TypeKind::Set(item) => Some(Iteration::Set(item)),
            TypeKind::Iterator(item) => Some(Iteration::Iterator(item)),
            TypeKind::Map(key, value) => Some(Iteration::Map(self.entry_type(key, value))),
            TypeKind::Error => None,
            TypeKind::Named(..) if self.iterate_hook(ty).is_some() => {
                let (function, item) = self.iterate_hook(ty)?;
                Some(Iteration::Hook(function, item))
            }
            _ => {
                if !self.sig.types.involves_error(ty) {
                    let file = self.file();
                    let found = self.sig.types.display(ty);
                    let hookable = match self.sig.types.kind(ty) {
                        TypeKind::Named(decl, _) => {
                            let decl = self.sig.types.decl(*decl);
                            !decl.native && !self.program.info(decl.file).is_std
                        }
                        _ => false,
                    };
                    self.analysis.diagnostics.push(errors::not_iterable(
                        file,
                        trimmed_range(node),
                        &found,
                        hookable,
                    ));
                }
                None
            }
        }
    }

    fn condition(&mut self, cond: &SyntaxNode) -> Expr {
        let Some(value) = cond.children().find(|c| is_expr(c.kind())) else {
            return self.error_expr(cond);
        };
        let lowered = self.infer(&value);
        let boolean = self.sig.types.boolean;
        if !self.sig.types.fits(lowered.ty, boolean) && !self.sig.types.involves_error(lowered.ty) {
            let file = self.file();
            let found = self.sig.types.display(lowered.ty);
            let hint = self.condition_hint(&value, lowered.ty);
            self.analysis.diagnostics.push(errors::condition(
                file,
                trimmed_range(&value),
                &found,
                hint,
            ));
        }
        lowered
    }

    /// A concrete comparison for a truthiness habit.
    fn condition_hint(&mut self, value: &SyntaxNode, ty: TypeId) -> Option<String> {
        let text = value.text().to_string();
        let types = &self.sig.types;
        let members = types.members(ty);
        if members.contains(&types.null) {
            return Some(format!("test for `null` explicitly: `{text} != null`"));
        }
        match types.kind(ty) {
            TypeKind::Text(_) => Some(format!(
                "test for an empty string explicitly: `{text} != ''`"
            )),
            TypeKind::Int(_) | TypeKind::Float(_) | TypeKind::Decimal => Some(format!(
                "compare it explicitly: `{text} > 0` or `{text} != 0`"
            )),
            TypeKind::Array(_) => Some(format!("test its length: `{text}.length() > 0`")),
            _ => None,
        }
    }

    // ---- expressions ----

    /// Checks `node` against `expected`, adding a `Coerce` where a
    /// subtype is used, or reporting the mismatch.
    fn check(&mut self, node: &SyntaxNode, expected: TypeId) -> Expr {
        let lowered = self.expr(node, Some(expected));
        self.coerce(lowered, expected, node)
    }

    fn infer(&mut self, node: &SyntaxNode) -> Expr {
        self.expr(node, None)
    }

    /// Runs `f` while `expected` is known to come from `origin`, so a
    /// mismatch can say where.
    fn expecting<T>(
        &mut self,
        expected: TypeId,
        origin: Origin,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let saved = self.frame().expecting.replace((expected, origin));
        let result = f(self);
        self.frame().expecting = saved;
        result
    }

    /// A returned value, checked against the declared return type.
    fn check_returned(&mut self, node: &SyntaxNode, ret: TypeId) -> Expr {
        let at = self.frames.last().and_then(|f| f.ret_at.clone());
        self.expecting(ret, Origin::Return(at), |c| c.check(node, ret))
    }

    /// A binding's value, checked against its annotation.
    fn check_annotated(&mut self, decl: &SyntaxNode, value: &SyntaxNode, ty: TypeId) -> Expr {
        match annotation_range(decl) {
            Some(at) => self.expecting(ty, Origin::Annotation(at), |c| c.check(value, ty)),
            None => self.check(value, ty),
        }
    }

    fn coerce(&mut self, value: Expr, expected: TypeId, node: &SyntaxNode) -> Expr {
        if value.ty == expected {
            return value;
        }
        let types = &mut self.sig.types;
        if types.involves_error(value.ty) || types.involves_error(expected) {
            return Expr {
                ty: expected,
                ..value
            };
        }
        if value.ty == types.void && expected != types.void {
            let file = self.file();
            self.analysis.diagnostics.push(errors::void_value(
                file,
                trimmed_range(node),
                self.at_top_level(),
            ));
            return Expr {
                ty: self.sig.types.error,
                ..value
            };
        }
        // The file that declares an opaque type can use a value of it as
        // the value it holds (`toEpochMillis = (self: Timestamp): s64 =>
        // self`). The other direction is never implicit: the code always
        // writes `Timestamp(n)` to make one.
        if let Some(representation) = self.opaque_view(value.ty)
            && self.sig.types.fits(representation, expected)
        {
            let span = value.span;
            return Expr {
                kind: ExprKind::Coerce(Box::new(value)),
                ty: expected,
                span,
            };
        }
        if self.sig.types.fits(value.ty, expected) {
            let span = value.span;
            return Expr {
                kind: ExprKind::Coerce(Box::new(value)),
                ty: expected,
                span,
            };
        }
        if !self.bare_value(node, value.ty, expected) && !self.unrendered(node, value.ty, expected)
        {
            self.report_mismatch(node, value.ty, expected);
        }
        Expr {
            ty: self.sig.types.error,
            ..value
        }
    }

    fn report_mismatch(&mut self, node: &SyntaxNode, found: TypeId, expected: TypeId) {
        if let Some(diagnostic) = self.generic_default_mismatch(node, found, expected) {
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        if let Some(diagnostic) = self.context_order_mismatch(node, found, expected) {
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        if let Some(diagnostic) = self.hook_mismatch(node, found, expected) {
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        if let Some(diagnostic) = self.pipeline_mismatch(node, found, expected) {
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        if let Some(diagnostic) = self.subscriber_mismatch(node, found, expected) {
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        if let Some(diagnostic) = self.message_kind_mismatch(node, found, expected) {
            self.analysis.diagnostics.push(diagnostic);
            return;
        }
        let file = self.file();
        let at = trimmed_range(node);
        let types = &self.sig.types;
        let (expected_text, found_text) = (types.display(expected), types.display(found));
        let numeric =
            |k: &TypeKind| matches!(k, TypeKind::Int(_) | TypeKind::Float(_) | TypeKind::Decimal);
        let expected_named = types
            .members(expected)
            .into_iter()
            .find(|&m| matches!(types.kind(m), TypeKind::Named(..)));
        let fraction_literal = is_number_literal(node)
            && node
                .descendants_with_tokens()
                .any(|e| e.kind() == FRACTION_NUMBER);
        let diagnostic = if fraction_literal && matches!(types.kind(expected), TypeKind::Int(_)) {
            errors::fraction_for_integer(file, at, &expected_text)
        } else if numeric(types.kind(found)) && numeric(types.kind(expected)) {
            errors::number_mismatch(file, at, &expected_text, &found_text)
        } else if let (TypeKind::Record(_), Some(named)) = (types.kind(found), expected_named)
            && {
                let shape = self.shape_for(named, found);
                self.sig.types.fits(found, shape)
            }
        {
            let name = self.sig.types.display(named);
            errors::anonymous_for_named(file, at, &name, node.text().to_string().trim())
        } else {
            let because = self.because(found, expected);
            let mut expectation = self.expectation(expected);
            // A narrowed name's type comes from the test, so it isn't one
            // to write into a signature.
            if self.narrowed_by(node).is_some() {
                expectation.change = None;
            }
            let shape = self.shape(node, found, expected);
            errors::mismatch(
                file,
                at,
                &expected_text,
                &found_text,
                because,
                &expectation,
                shape,
            )
        };
        // `expected (value: $V) => string, found (value: $V) => string`:
        // two variables that print alike.
        let diagnostic = match self.sig.types.same_named_params(expected, found) {
            Some(note) => diagnostic.note(note),
            None => diagnostic,
        };
        // An alias names a function or record type without showing it,
        // and the difference is inside: say what it stands for.
        let mut diagnostic = diagnostic;
        for ty in [expected, found] {
            if let Some(note) = self.alias_expansion(ty) {
                diagnostic = diagnostic.note(note);
            }
        }
        self.analysis.diagnostics.push(diagnostic);
        self.point_to_narrowing(node);
    }

    /// "`Step<string>` is `(context: string) => integer`.", for a
    /// function or record type a message shows by an alias's name.
    fn alias_expansion(&self, ty: TypeId) -> Option<String> {
        let types = &self.sig.types;
        let alias = types.alias_name(ty)?;
        if !matches!(types.kind(ty), TypeKind::Function(_) | TypeKind::Record(_)) {
            return None;
        }
        Some(format!(
            "`{}` is `{}`.",
            types.display_alias(alias),
            types.display_expanded(ty)
        ))
    }

    /// A function given to `Application.create` as its `onRequest` or
    /// `onStart` that doesn't fit (decisions: *Application value*). The
    /// mismatch would show a function type the reader never wrote, with
    /// the context's type where `$Context` was: this names the hook, the
    /// function and the two context types instead.
    fn hook_mismatch(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> Option<skate_diagnostics::Diagnostic> {
        let hook = match self.frames.last()?.expecting.clone()? {
            (
                ty,
                Origin::Argument {
                    function,
                    param,
                    std: true,
                    ..
                },
            ) if ty == expected
                && function == "Application.create"
                && (param == "onRequest" || param == "onStart") =>
            {
                param
            }
            _ => return None,
        };
        let TypeKind::Function(wanted) = self.sig.types.kind(expected).clone() else {
            return None;
        };
        let TypeKind::Function(given) = self.sig.types.kind(found).clone() else {
            return None;
        };
        // A function may leave off the context, or more.
        if given.params.len() > wanted.params.len() || wanted.params.is_empty() {
            return None;
        }
        let file = self.file();
        let at = trimmed_range(node);
        let text = node.text().to_string();
        let text = text.trim().to_string();
        let named = !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        let function = named.then_some(text.as_str());
        // The last parameter is the context, which `$Context` is inferred as
        // by the `context` argument.
        let last = wanted.params.len() - 1;
        let rest_fit = (0..last.min(given.params.len()))
            .all(|i| self.sig.types.fits(wanted.params[i].ty, given.params[i].ty));
        if given.params.len() == wanted.params.len()
            && !self
                .sig
                .types
                .fits(wanted.params[last].ty, given.params[last].ty)
        {
            let (context, takes) = (wanted.params[last].ty, given.params[last].ty);
            if !rest_fit {
                return None;
            }
            let argument = context_argument(node);
            // `context = { … }` for a `Context`: the literal's own record
            // type decided `$Context`, where the reader meant their type.
            let named_type = matches!(self.sig.types.kind(takes), TypeKind::Named(..));
            let shape = self.shape_of(takes);
            let literal_fits = self.sig.types.fits(context, shape);
            let wrap = argument.as_ref().and_then(|argument| {
                (named_type && literal_fits && argument.kind() == OBJECT_EXPR)
                    .then(|| (trimmed_range(argument), argument.text().to_string()))
            });
            let (takes, context) = (
                self.sig.types.display(takes),
                self.sig.types.display(context),
            );
            return Some(errors::hook_context(
                file,
                at,
                &hook,
                function,
                &takes,
                &context,
                argument.map(|argument| trimmed_range(&argument)),
                wrap,
            ));
        }
        let returns = given.ret;
        if hook == "onRequest"
            && rest_fit
            && let TypeKind::Result(value, _) = *self.sig.types.kind(returns)
            && self.sig.types.fits(value, wanted.ret)
        {
            let names: Vec<String> = given.params.iter().map(|p| p.name.clone()).collect();
            let names = if names.len() >= 2 && names.iter().all(|n| !n.is_empty()) {
                names
            } else {
                vec!["request".into(), "response".into()]
            };
            let returns = self.sig.types.display(returns);
            return Some(errors::on_request_result(
                file, at, function, &returns, &names,
            ));
        }
        None
    }

    /// A function given to a channel's `subscribe` as its `onMessage` or
    /// `onMissed` that takes what the function was probably written for
    /// rather than what it's given (decisions: *WebSockets and pub/sub*,
    /// 22): the message's text alone, or its bytes, where a
    /// `ChannelMessage` comes; the context alone where the channel's name
    /// comes too. Each is fixed by a lambda that hands the function what
    /// it takes.
    fn subscriber_mismatch(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> Option<skate_diagnostics::Diagnostic> {
        let param = match self.frames.last()?.expecting.clone()? {
            (
                ty,
                Origin::Argument {
                    function,
                    param,
                    std: true,
                    ..
                },
            ) if ty == expected
                && (function == "subscribe" || function.ends_with(".subscribe"))
                && (param == "onMessage" || param == "onMissed") =>
            {
                param
            }
            _ => return None,
        };
        let TypeKind::Function(wanted) = self.sig.types.kind(expected).clone() else {
            return None;
        };
        let TypeKind::Function(given) = self.sig.types.kind(found).clone() else {
            return None;
        };
        // The context comes last, and a function may leave it off.
        if wanted.params.len() != 2
            || given.params.is_empty()
            || given.params.len() > 2
            || (given.params.len() == 2
                && !self.sig.types.fits(wanted.params[1].ty, given.params[1].ty))
            || !self.sig.types.fits(given.ret, wanted.ret)
        {
            return None;
        }
        let text = node.text().to_string();
        let function = text.trim();
        let named = !function.is_empty()
            && function
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        if !named {
            return None;
        }
        let file = self.file();
        let at = trimmed_range(node);
        let context = self.unused_name(&["context", "given", "held"]);
        match (param.as_str(), given.params.len()) {
            ("onMessage", count) => {
                let takes = given.params[0].ty;
                let (string, bytes) = (self.sig.types.string, self.sig.types.bytes);
                let shape = if takes == string {
                    errors::Received::Text
                } else if takes == bytes {
                    errors::Received::Bytes
                } else {
                    return None;
                };
                let message = self.unused_name(&["message", "arrived", "received"]);
                let context = (count == 2).then_some(context.as_str());
                Some(errors::subscriber_message(
                    file, at, function, shape, context, &message,
                ))
            }
            ("onMissed", 1) if self.sig.types.fits(wanted.params[1].ty, given.params[0].ty) => {
                let channel = self.unused_name(&["channel", "lost", "silent"]);
                Some(errors::subscriber_missed(
                    file, at, function, &context, &channel,
                ))
            }
            _ => None,
        }
    }

    /// Text where a WebSocket sends or takes bytes, or bytes where it
    /// sends or takes text (decisions: *WebSockets and pub/sub*, 11: one
    /// verb per kind): `socket.sendText(data)` is fixed by `sendBytes`,
    /// and a function taking a `string` given as `onBinaryMessage` by
    /// giving it as `onTextMessage`, and the other way round.
    fn message_kind_mismatch(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> Option<skate_diagnostics::Diagnostic> {
        let Some((
            ty,
            Origin::Argument {
                function,
                param,
                std: true,
                owner,
                ..
            },
        )) = self.frames.last()?.expecting.clone()
        else {
            return None;
        };
        if ty != expected {
            return None;
        }
        let (string, bytes) = (self.sig.types.string, self.sig.types.bytes);
        let text = node.text().to_string();
        let written = text.trim();
        let named = !written.is_empty()
            && written
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        let shown = named.then_some(written);
        let file = self.file();
        let at = trimmed_range(node);
        let sends = matches!(owner.as_deref(), Some("WebSocket" | "WebSocketClient"));
        match (function.as_str(), param.as_str()) {
            ("sendText", "text") | ("sendBytes", "data") if sends => {
                let to_bytes = function == "sendText";
                let (wanted, given) = if to_bytes {
                    (string, bytes)
                } else {
                    (bytes, string)
                };
                if expected != wanted || found != given {
                    return None;
                }
                let method = called_name(node);
                Some(errors::message_kind_send(
                    file, at, &function, to_bytes, shown, method,
                ))
            }
            ("WebSocketHandler.create", "onTextMessage" | "onBinaryMessage") => {
                let wanted = self
                    .sig
                    .types
                    .members(expected)
                    .into_iter()
                    .find(|&m| matches!(self.sig.types.kind(m), TypeKind::Function(_)))?;
                let TypeKind::Function(wanted) = self.sig.types.kind(wanted).clone() else {
                    return None;
                };
                let TypeKind::Function(given) = self.sig.types.kind(found).clone() else {
                    return None;
                };
                let binary = param == "onBinaryMessage";
                let (is, takes) = if binary {
                    (bytes, string)
                } else {
                    (string, bytes)
                };
                // The message comes third, before the context, which a
                // function may leave off.
                if wanted.params.len() != 4
                    || !(3..=4).contains(&given.params.len())
                    || wanted.params[2].ty != is
                    || given.params[2].ty != takes
                    || !(0..given.params.len()).filter(|&i| i != 2).all(|i| {
                        !self.sig.types.params_in(wanted.params[i].ty).is_empty()
                            || self.sig.types.fits(wanted.params[i].ty, given.params[i].ty)
                    })
                    || !self.sig.types.fits(given.ret, wanted.ret)
                {
                    return None;
                }
                let other = if binary {
                    "onTextMessage"
                } else {
                    "onBinaryMessage"
                };
                let label = node
                    .parent()
                    .filter(|parent| parent.kind() == NAMED_ARG)
                    .and_then(|named| {
                        let taken = named.parent().is_some_and(|list| {
                            list.children()
                                .filter(|arg| arg.kind() == NAMED_ARG)
                                .filter_map(|arg| arg.children().find(|c| c.kind() == NAME_REF))
                                .any(|name| name_text(&name) == other)
                        });
                        let name = named.children().find(|c| c.kind() == NAME_REF)?;
                        (!taken).then(|| name_range(&name))
                    });
                Some(errors::message_kind_handler(
                    file, at, &param, other, binary, shown, label,
                ))
            }
            _ => None,
        }
    }

    /// The first of `names` that neither a local in scope nor a top-level
    /// declaration of this file has taken: a suggested lambda's parameter
    /// can't shadow one.
    fn unused_name(&self, names: &[&'static str]) -> String {
        let file = self.file();
        names
            .iter()
            .find(|name| {
                let local = self
                    .frames
                    .iter()
                    .any(|frame| frame.locals.iter().any(|local| local.name == **name));
                let top = self
                    .analysis
                    .defs_named(name)
                    .any(|(_, def)| def.file == file);
                !local && !top
            })
            .copied()
            .unwrap_or(names[names.len() - 1])
            .to_string()
    }

    /// Where `expected` comes from, when the value being checked is
    /// checked against it, as a mismatch shows it.
    fn expectation(&mut self, expected: TypeId) -> errors::Expectation {
        let file = self.file();
        let origin = self
            .frames
            .last()
            .and_then(|f| f.expecting.clone())
            .filter(|(ty, _)| *ty == expected)
            .map(|(_, origin)| origin);
        let shown = self.sig.types.display(expected);
        match origin {
            Some(Origin::Return(at)) => errors::Expectation {
                change: at.as_ref().map(|_| String::from("the return type")),
                origin: at.map(|at| (file, at, format!("the return type is `{shown}`"))),
                verb: "return",
                next: None,
                called: None,
                annotate: None,
            },
            Some(Origin::Argument {
                function,
                param,
                declared,
                next,
                ..
            }) => errors::Expectation {
                next: next.map(|next| self.sig.types.display(next)),
                called: Some(function.clone()),
                change: declared
                    .as_ref()
                    .map(|_| format!("the type of `{function}`'s parameter `{param}`")),
                origin: declared.map(|(declared_file, at)| {
                    (
                        declared_file,
                        at,
                        format!("`{function}` takes `{param}: {shown}` here"),
                    )
                }),
                verb: "pass",
                annotate: None,
            },
            Some(Origin::Annotation(at)) => errors::Expectation {
                origin: Some((file, at, format!("declared as `{shown}` here"))),
                verb: "make this",
                change: Some(String::from("the annotation")),
                next: None,
                called: None,
                annotate: None,
            },
            Some(Origin::Inferred(at, name)) => {
                let wider = self.sig.types.widen(expected);
                let annotate = (wider != expected)
                    .then(|| (file, at.end, name, self.sig.types.display(wider)));
                errors::Expectation {
                    origin: Some((
                        file,
                        at,
                        format!(
                            "{}, the type of the value it was made with",
                            errors::a_value(&shown)
                        ),
                    )),
                    annotate,
                    ..errors::Expectation::default()
                }
            }
            None => errors::Expectation::default(),
        }
    }

    /// What a mismatch can say from the shapes of the two types.
    fn shape(&mut self, node: &SyntaxNode, found: TypeId, expected: TypeId) -> errors::Shape {
        if let TypeKind::Param(variable) = *self.sig.types.kind(expected)
            && !self.sig.types.members(found).contains(&self.sig.types.null)
        {
            let bound = self.sig.types.bounds.get(&variable).copied();
            return errors::Shape::TypeVariable {
                bound: bound.map(|bound| self.sig.types.display(bound)),
            };
        }
        let text = short_text(node);
        // A test narrows only a name that can't change; anything else is
        // tested by naming the value.
        let narrows = self.narrowable(node).is_some();
        let types = &mut self.sig.types;
        let null = types.null;
        let members = types.order_members(found);
        if members.contains(&null) {
            let rest: Vec<TypeId> = members.iter().copied().filter(|&m| m != null).collect();
            let only_null = rest.is_empty();
            let rest = types.union(rest);
            if only_null || types.fits(rest, expected) {
                let binding = (!narrows).then(|| {
                    let name = text
                        .rsplit('.')
                        .next()
                        .filter(|last| {
                            *last != text
                                && last.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        })
                        .unwrap_or("value")
                        .to_string();
                    (name, types.display(rest))
                });
                let widen = match self.frames.last().and_then(|f| f.expecting.clone()) {
                    Some((ty, Origin::Return(Some(at)))) if ty == expected => {
                        Some((self.file(), at))
                    }
                    _ => None,
                };
                return errors::Shape::Nullable {
                    text,
                    only_null,
                    widen,
                    binding,
                };
            }
        }
        let types = &mut self.sig.types;
        let numeric = matches!(
            types.kind(found),
            TypeKind::Int(_)
                | TypeKind::Float(_)
                | TypeKind::Decimal
                | TypeKind::Literal(Lit::Int { .. })
        );
        if numeric && expected == types.ordering() {
            let fix = (node.kind() == BIN_EXPR
                && operator_token(node).map(|t| t.kind()) == Some(MINUS))
            .then(|| {
                let operands: Vec<String> = node
                    .children()
                    .filter(|c| is_expr(c.kind()))
                    .map(|c| c.text().to_string().trim().to_string())
                    .collect();
                match operands.as_slice() {
                    // `(x + 1).compare(y)`, but `a.price.compare(b.price)`.
                    [x, y]
                        if x.chars()
                            .all(|c| c.is_alphanumeric() || c == '.' || c == '_') =>
                    {
                        Some(format!("{x}.compare({y})"))
                    }
                    [x, y] => Some(format!("({x}).compare({y})")),
                    _ => None,
                }
            })
            .flatten();
            return errors::Shape::Ordering { fix };
        }
        if let Some(shape) = self.related_shape(&text, found, expected) {
            return shape;
        }
        let types = &mut self.sig.types;
        // A function of more parameters than are passed, where one is
        // expected or may be `null` (a handler's optional function), or
        // of fewer, one of which isn't the type's at its place.
        let wanted = types
            .members(expected)
            .into_iter()
            .find_map(|m| match types.kind(m) {
                TypeKind::Function(want) => Some(want.clone()),
                _ => None,
            });
        if let (TypeKind::Function(have), Some(wanted)) = (types.kind(found).clone(), wanted) {
            if have.params.len() > wanted.params.len() {
                return errors::Shape::Params {
                    found: have.params.len(),
                    expected: wanted.params.len(),
                    defaulted: have.params[wanted.params.len()..]
                        .iter()
                        .all(|p| p.has_default),
                };
            }
            if have.params.len() < wanted.params.len()
                && let Some(at) = (0..have.params.len()).find(|&i| {
                    // A variable still open isn't the mismatch.
                    types.params_in(wanted.params[i].ty).is_empty()
                        && !types.fits(wanted.params[i].ty, have.params[i].ty)
                })
            {
                let show = |types: &crate::types::Types, p: &FnParam| {
                    if p.name.is_empty() {
                        types.display(p.ty)
                    } else {
                        format!("{}: {}", p.name, types.display(p.ty))
                    }
                };
                return errors::Shape::ParamsInOrder {
                    found: have.params.len(),
                    expected: wanted.params.len(),
                    takes: show(types, &have.params[at]),
                    given: show(types, &wanted.params[at]),
                };
            }
        }
        match (types.kind(found).clone(), types.kind(expected).clone()) {
            (TypeKind::Result(value, _), _) if types.fits(value, expected) => {
                errors::Shape::Result { text }
            }
            (TypeKind::Int(_) | TypeKind::Float(_) | TypeKind::Decimal | TypeKind::Bool, _)
                if expected == types.string =>
            {
                errors::Shape::ToText {
                    text,
                    literal: is_number_literal(node),
                }
            }
            // A page where text is wanted: a text template shows its
            // markup.
            (TypeKind::Html(params) | TypeKind::Xml(params), _)
                if expected == types.string && params == types.empty_record =>
            {
                errors::Shape::MarkupToText {
                    text,
                    label: markup_label(types.kind(found)),
                }
            }
            // Text where markup is wanted: never markup, but escaped in an
            // `html` or `xml` template.
            (TypeKind::Literal(Lit::String(_)), TypeKind::Html(params) | TypeKind::Xml(params))
                if params == types.empty_record =>
            {
                errors::Shape::TextToMarkup {
                    text,
                    literal: node.kind() == LITERAL,
                    label: markup_label(types.kind(expected)),
                }
            }
            (_, TypeKind::Html(params) | TypeKind::Xml(params))
                if found == types.string && params == types.empty_record =>
            {
                errors::Shape::TextToMarkup {
                    text,
                    literal: node.kind() == LITERAL,
                    label: markup_label(types.kind(expected)),
                }
            }
            // A number written where only text values fit: another
            // library's habit, such as a compression level.
            _ if is_number_literal(node) && {
                let members = types.members(expected);
                !members.is_empty()
                    && members
                        .iter()
                        .all(|&m| matches!(types.kind(m), TypeKind::Literal(Lit::String(_))))
            } =>
            {
                let cases = types
                    .members(expected)
                    .into_iter()
                    .map(|m| types.display(m))
                    .collect();
                errors::Shape::NumberForLiterals { text, cases }
            }
            _ if found == types.string => {
                let cases: Vec<String> = types
                    .members(expected)
                    .into_iter()
                    .filter(|&m| matches!(types.kind(m), TypeKind::Literal(Lit::String(_))))
                    .map(|m| types.display(m))
                    .collect();
                if !cases.is_empty() && cases.len() == types.members(expected).len() {
                    let literal = node.kind() == LITERAL
                        && first_token(node).is_some_and(|t| t.kind() == STRING);
                    return errors::Shape::Literals {
                        text,
                        cases,
                        literal,
                    };
                }
                match types.kind(expected) {
                    TypeKind::Int(_) => errors::Shape::ToNumber {
                        text,
                        method: "integer.parse",
                    },
                    TypeKind::Decimal => errors::Shape::ToNumber {
                        text,
                        method: "decimal.parse",
                    },
                    _ => errors::Shape::Other,
                }
            }
            _ => errors::Shape::Other,
        }
    }

    /// A mismatch between types that are related, or that look as if they
    /// should be: a value and a list of it, a parent and a child, two
    /// record types, a record and one of its fields, an opaque type and
    /// what it holds. These are the ones a new reader can't see past from
    /// the two names alone.
    fn related_shape(
        &mut self,
        text: &str,
        found: TypeId,
        expected: TypeId,
    ) -> Option<errors::Shape> {
        if let Some(shape) = self.unfinished_shape(text, found, expected) {
            return Some(shape);
        }
        let held = self.opaque_view(found);
        let types = &mut self.sig.types;
        let (found_kind, expected_kind) = (types.kind(found).clone(), types.kind(expected).clone());
        let opaque = |types: &crate::types::Types, kind: &TypeKind| match kind {
            TypeKind::Named(decl, _) if types.decl(*decl).opaque.is_some() => {
                Some(types.decl(*decl).name.clone())
            }
            _ => None,
        };
        if let Some(name) = opaque(types, &found_kind) {
            let held = held.map(|held| types.display(held));
            return Some(errors::Shape::Opaque {
                name,
                found: true,
                held,
            });
        }
        if let Some(name) = opaque(types, &expected_kind) {
            return Some(errors::Shape::Opaque {
                name,
                found: false,
                held: None,
            });
        }
        if let TypeKind::Array(item) = expected_kind
            && types.fits(found, item)
        {
            return Some(errors::Shape::ToList {
                text: text.to_string(),
            });
        }
        if let TypeKind::Array(item) = found_kind
            && types.fits(item, expected)
        {
            return Some(errors::Shape::FromList {
                text: text.to_string(),
                joins: item == types.string && expected == types.string,
            });
        }
        if let (TypeKind::Named(have, _), TypeKind::Named(want, _)) = (&found_kind, &expected_kind)
            && have == want
        {
            let decl = types.decl(*have).clone();
            let vars: Vec<String> = decl
                .params
                .iter()
                .map(|&p| {
                    let ty = types.intern(TypeKind::Param(p));
                    types.display(ty)
                })
                .collect();
            let parent = decl.parents.first().map(|&p| types.display(p));
            return Some(errors::Shape::OtherArguments {
                generic: format!("{}<{}>", decl.name, vars.join(", ")),
                parent,
            });
        }
        if let (TypeKind::Named(have, _), TypeKind::Named(want, _)) = (&found_kind, &expected_kind)
        {
            let want = types.decl(*want).clone();
            // A standard-library type made by its own `create`
            // (`EventStreamHandler.create`): that is how to make one, and
            // a program can't make a library's type extend another.
            let made_by = self.program.info(want.file).is_std.then(|| {
                let create = format!("{}.create", want.name);
                self.analysis
                    .defs
                    .iter()
                    .any(|def| {
                        def.file == want.file
                            && def.name == create
                            && matches!(def.kind, DefKind::Associated { .. })
                    })
                    .then_some(create)
            });
            return Some(if want.ancestors.contains(have) {
                errors::Shape::ParentForChild {
                    text: text.to_string(),
                }
            } else {
                errors::Shape::SeparateTypes {
                    buildable: !want.native && made_by.is_none(),
                    made_by: made_by.flatten(),
                }
            });
        }
        if let TypeKind::Named(decl, _) = found_kind
            && !types.decl(decl).native
        {
            let fields: Vec<String> = types
                .fields(found)
                .unwrap_or_default()
                .into_iter()
                .filter(|field| types.fits(field.ty, expected))
                .map(|field| format!("{text}.{}", field.name))
                .collect();
            if !fields.is_empty() {
                return Some(errors::Shape::FieldOf { fields });
            }
        }
        None
    }

    /// Where a declared function's parameter is written, when it's in
    /// the project (a std function's isn't worth showing).
    fn param_range(&self, def: &crate::Def, index: usize) -> Option<(FileId, Range<usize>)> {
        if self.program.info(def.file).is_std {
            return None;
        }
        let decl = self.decl(def)?;
        let lambda = decl.children().find(|c| c.kind() == LAMBDA_EXPR)?;
        let list = lambda.children().find(|c| c.kind() == PARAM_LIST)?;
        let param = list.children().filter(|c| c.kind() == PARAM).nth(index)?;
        Some((def.file, trimmed_range(&param)))
    }

    /// The anonymous shape of a named type's fields.
    fn shape_of(&mut self, named: TypeId) -> TypeId {
        let fields = self.sig.types.fields(named).unwrap_or_default();
        let fields = fields
            .into_iter()
            .map(|f| Field::new(f.name, f.ty))
            .collect();
        self.sig.types.intern(TypeKind::Record(fields))
    }

    /// The shape a record value of type `found` must have to build a
    /// `named` from it: every field, apart from those with a default
    /// that `found` hasn't got, which take their default.
    fn shape_for(&mut self, named: TypeId, found: TypeId) -> TypeId {
        let have = self.sig.types.fields(found).unwrap_or_default();
        let fields = self
            .sig
            .types
            .fields(named)
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.default.is_none() || have.iter().any(|h| h.name == f.name))
            .map(|f| Field::new(f.name, f.ty))
            .collect();
        self.sig.types.intern(TypeKind::Record(fields))
    }

    /// Why two record types don't fit: the first field that's missing or
    /// has another type.
    fn because(&mut self, found: TypeId, expected: TypeId) -> Option<String> {
        let wanted = self.sig.types.fields(expected)?;
        let have = self.sig.types.fields(found)?;
        for field in wanted {
            match have.iter().find(|h| h.name == field.name) {
                // A field with a default may be left out.
                None if field.default.is_some() => {}
                None => return Some(format!("It has no field `{}`.", field.name)),
                Some(h) if !self.sig.types.fits(h.ty, field.ty) => {
                    return Some(format!(
                        "Its field `{}` is `{}`, where `{}` is expected.",
                        field.name,
                        self.sig.types.display(h.ty),
                        self.sig.types.display(field.ty)
                    ));
                }
                _ => {}
            }
        }
        None
    }

    fn expr(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        match node.kind() {
            LITERAL => self.literal(node, expected, false),
            PAREN_EXPR => match node.children().find(|c| is_expr(c.kind())) {
                Some(inner) => self.expr(&inner, expected),
                None => self.error_expr(node),
            },
            NAME_REF => self.name(node, expected),
            PREFIX_EXPR => self.prefix(node, expected),
            BIN_EXPR => self.binary(node, expected),
            TERNARY_EXPR => self.ternary(node, expected),
            CALL_EXPR => self.call(node, expected),
            FIELD_EXPR => self.field(node),
            INDEX_EXPR => self.index(node),
            LAMBDA_EXPR => self.lambda(node, expected),
            OBJECT_EXPR => self.object(node, expected),
            ARRAY_EXPR => self.array(node, expected),
            TEMPLATE_LITERAL => self.template(node),
            IS_EXPR => self.is_test(node),
            MATCH_EXPR => self.match_expr(node, expected, None),
            RETURN_EXPR => {
                let stmt = self.return_stmt(node);
                self.diverge(node, stmt)
            }
            BREAK_EXPR => self.diverge(node, Stmt::Break),
            CONTINUE_EXPR => self.diverge(node, Stmt::Continue),
            // Types as arguments are a later stage's.
            FAIL_EXPR => self.fail_expr(node),
            TYPE_ARG_EXPR => {
                self.type_for_value(node, "", "");
                self.error_expr(node)
            }
            _ => self.error_expr(node),
        }
    }

    /// Control flow used as a value: a block that never produces one.
    fn diverge(&mut self, node: &SyntaxNode, stmt: Stmt) -> Expr {
        let never = self.sig.types.never;
        let unreachable = self.make(node, ExprKind::Null, never);
        self.make(
            node,
            ExprKind::Block(Block { stmts: vec![stmt] }, Box::new(unreachable)),
            never,
        )
    }

    fn literal(&mut self, node: &SyntaxNode, expected: Option<TypeId>, negative: bool) -> Expr {
        let Some(token) = first_token(node) else {
            return self.error_expr(node);
        };
        let file = self.file();
        let text = token.text().to_string();
        match token.kind() {
            INT_NUMBER => {
                let Some(Lit::Int { magnitude, .. }) = int_value(&text) else {
                    return self.error_expr(node);
                };
                let negative = negative && magnitude != 0;
                let lit = Lit::Int {
                    negative,
                    magnitude,
                };
                let ty = self.number_target(expected, Some(&lit));
                if let TypeKind::Int(kind) = *self.sig.types.kind(ty) {
                    let (min, max) = kind.range();
                    let fits = if negative {
                        magnitude <= min.unsigned_abs()
                    } else {
                        magnitude <= max
                    };
                    if !fits {
                        let name = self.sig.types.display(ty);
                        self.analysis.diagnostics.push(errors::out_of_range(
                            file,
                            trimmed_range(node),
                            &name,
                            min,
                            max,
                        ));
                    }
                }
                self.make(
                    node,
                    ExprKind::Const(Const::Int {
                        negative,
                        magnitude,
                    }),
                    ty,
                )
            }
            FRACTION_NUMBER => {
                // A fraction where a whole number is expected is reported
                // by the check it's in, once.
                let ty = self.number_target(expected, None);
                let mut value = text.replace('_', "");
                if negative {
                    value.insert(0, '-');
                }
                let ty = match self.sig.types.kind(ty) {
                    TypeKind::Float(_) | TypeKind::Decimal => ty,
                    _ => self.sig.types.decimal,
                };
                self.make(node, ExprKind::Const(Const::Fraction(value)), ty)
            }
            STRING => {
                let value = string_value(&text).unwrap_or_default();
                let lit = self
                    .sig
                    .types
                    .intern(TypeKind::Literal(Lit::String(value.clone())));
                let ty = if expected.is_some_and(|e| self.sig.types.members(e).contains(&lit)) {
                    lit
                } else {
                    self.sig.types.string
                };
                self.make(node, ExprKind::Const(Const::String(value)), ty)
            }
            TRUE_KW | FALSE_KW => {
                let value = token.kind() == TRUE_KW;
                let lit = self.sig.types.intern(TypeKind::Literal(Lit::Bool(value)));
                let ty = if expected.is_some_and(|e| self.sig.types.members(e).contains(&lit)) {
                    lit
                } else {
                    self.sig.types.boolean
                };
                self.make(node, ExprKind::Const(Const::Bool(value)), ty)
            }
            NULL_KW => {
                let null = self.sig.types.null;
                self.make(node, ExprKind::Null, null)
            }
            _ => self.error_expr(node),
        }
    }

    /// The type a number literal takes from what's expected: the one
    /// number type (or matching literal) in it, else `integer` or
    /// `decimal`.
    fn number_target(&mut self, expected: Option<TypeId>, lit: Option<&Lit>) -> TypeId {
        let default = if lit.is_some() {
            self.sig.types.integer
        } else {
            self.sig.types.decimal
        };
        let Some(expected) = expected else {
            return default;
        };
        let members = self.sig.types.members(expected);
        if let Some(lit) = lit {
            let literal = self.sig.types.intern(TypeKind::Literal(lit.clone()));
            if members.contains(&literal) {
                return literal;
            }
        }
        members
            .into_iter()
            .find(|&m| {
                matches!(
                    self.sig.types.kind(m),
                    TypeKind::Int(_) | TypeKind::Float(_) | TypeKind::Decimal
                )
            })
            .unwrap_or(default)
    }

    /// A name read as a value. `expected` is what it's wanted as, which
    /// a generic function takes its types from (`[1, 2].map(show)`).
    fn name(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let file = self.file();
        let at = name_range(node);
        match self.analysis.resolution(file, at.start).cloned() {
            Some(Resolution::Local { range, .. }) => match self.local(range.start) {
                Some((id, ty, _)) => self.read_local(node, id, ty, range.start),
                None => {
                    // A local type used as a value.
                    if self.sig.entries.contains_key(&(file, range.start)) {
                        self.type_for_value(node, "", "");
                    }
                    self.error_expr(node)
                }
            },
            Some(Resolution::Def(def)) => {
                let kind = self.analysis.def(def).kind.clone();
                match kind {
                    DefKind::Function => {
                        let fid = self.functions[&def];
                        let ty = self.sig.functions[&def].ty;
                        let embeds = if self.is_embed_file(def) {
                            Some((
                                "the file's path",
                                "An embedded file is read when the program is compiled and becomes part of it, so the compiler has to see which file in each call.",
                                "the file is",
                                "assets/site.css",
                            ))
                        } else if self.is_embed_files(def) {
                            Some((
                                "its pattern",
                                "Embedded files are read when the program is compiled and become part of it, so the compiler has to see which files in each call.",
                                "the files are",
                                "assets/*.css",
                            ))
                        } else {
                            None
                        };
                        if let Some((what, note, needed, example)) = embeds {
                            let file = self.file();
                            let shown = node.text().to_string().trim().to_string();
                            self.analysis.diagnostics.push(
                                skate_diagnostics::Diagnostic::error(
                                    "E0650",
                                    format!("`{shown}` can only be called, with {what} written in quotes"),
                                )
                                .primary(crate::collect::span(file, trimmed_range(node)), "used as a value")
                                .note(note)
                                .help(format!("call it where {needed} needed: `{shown}('{example}')`")),
                            );
                            return self.error_expr(node);
                        }
                        if self.takes_types(ty) {
                            let file = self.file();
                            let shown = self.analysis.def(def).name.clone();
                            self.analysis.diagnostics.push(errors::type_taking_value(
                                file,
                                trimmed_range(node),
                                &shown,
                            ));
                            return self.error_expr(node);
                        }
                        if let Some(&var) = self.sig.functions[&def].hidden.first() {
                            let file = self.file();
                            let shown = self.analysis.def(def).name.clone();
                            let var = self.sig.types.intern(TypeKind::Param(var));
                            let var = self.sig.types.display(var);
                            self.analysis.diagnostics.push(errors::hidden_type_value(
                                file,
                                trimmed_range(node),
                                &shown,
                                &var,
                                false,
                            ));
                            return self.error_expr(node);
                        }
                        if !self.sig.functions[&def].vars.is_empty() {
                            return self.generic_function_value(node, def, fid, expected);
                        }
                        self.make(node, ExprKind::Function(fid), ty)
                    }
                    DefKind::Type => {
                        self.type_for_value(node, "", "");
                        self.error_expr(node)
                    }
                    DefKind::Value => {
                        let ty = self.global_type(def);
                        // Read during its own initialiser (through a
                        // function value): its id is reserved now and
                        // filled when its check finishes.
                        if matches!(self.global_states.get(&def), Some(GlobalState::InProgress))
                            && !self.globals.contains_key(&def)
                            && !self.sig.types.is_error(ty)
                        {
                            let gid = GlobalId(self.module.globals.len() as u32);
                            let name = self.analysis.def(def).name.clone();
                            self.module.globals.push(Global {
                                name,
                                def,
                                ty,
                                init: FunctionId(u32::MAX),
                            });
                            self.globals.insert(def, gid);
                        }
                        match self.globals.get(&def) {
                            Some(&gid) => self.read_global(node, gid, ty, def),
                            None => {
                                let mut e = self.error_expr(node);
                                e.ty = ty;
                                e
                            }
                        }
                    }
                    _ => self.error_expr(node),
                }
            }
            // A built-in type's name where a value belongs: `constant x
            // = integer;`, or a record of them passed to a `$Name: type`
            // parameter. Without this the function is poisoned with
            // nothing reported, and the only output is E0800's "report a
            // compiler bug". A name that didn't resolve at all was
            // reported by name resolution, so it stays quiet here.
            Some(Resolution::Builtin)
                if crate::builtins::TYPES.contains(&name_text(node).as_str()) =>
            {
                self.type_for_value(node, "", "");
                self.error_expr(node)
            }
            _ => self.error_expr(node),
        }
    }

    fn prefix(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let op = first_token(node).map(|t| t.kind());
        let Some(operand) = node.children().find(|c| is_expr(c.kind())) else {
            return self.error_expr(node);
        };
        match op {
            Some(MINUS) => {
                if operand.kind() == LITERAL {
                    let lowered = self.literal(&operand, expected, true);
                    return Expr {
                        span: lowered.span,
                        ..lowered
                    };
                }
                let value = match expected {
                    Some(e) => self.expr(&operand, Some(e)),
                    None => self.infer(&operand),
                };
                let ty = value.ty;
                if matches!(self.sig.types.kind(ty), TypeKind::Param(_)) {
                    if let Some(call) =
                        self.generic_operator(node, "@negate", vec![value.clone()], ty)
                    {
                        return call;
                    }
                    self.unconstrained_operator(node, "@negate", "-", ty, ty);
                    let error = self.sig.types.error;
                    return self.make(node, ExprKind::PrimOp(PrimOp::Negate, vec![value]), error);
                }
                if matches!(self.sig.types.kind(ty), TypeKind::Named(..)) {
                    if let Some(found) = self.operator_hook("@negate", &[ty]) {
                        return self.call_operator(node, &found, vec![value]);
                    }
                    self.missing_hook(node, "@negate", "-", &[ty]);
                    let error = self.sig.types.error;
                    return self.make(node, ExprKind::PrimOp(PrimOp::Negate, vec![value]), error);
                }
                if !is_number(self.sig.types.kind(ty)) && !self.sig.types.involves_error(ty) {
                    let file = self.file();
                    let found = self.sig.types.display(ty);
                    self.analysis.diagnostics.push(errors::operator(
                        file,
                        trimmed_range(node),
                        "-",
                        "",
                        &found,
                        "Negation works on numbers.",
                        "negate a number",
                        None,
                    ));
                }
                self.make(node, ExprKind::PrimOp(PrimOp::Negate, vec![value]), ty)
            }
            Some(TRY_KW) => self.try_expr(node, &operand),
            _ => {
                let _ = self.infer(&operand);
                self.error_expr(node)
            }
        }
    }

    fn binary(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let Some(op) = operator_token(node) else {
            return self.error_expr(node);
        };
        let mut operands = node.children().filter(|c| is_expr(c.kind()));
        let (Some(left), Some(right)) = (operands.next(), operands.next()) else {
            return self.error_expr(node);
        };
        match op.kind() {
            PLUS | MINUS | STAR | SLASH | PERCENT => {
                let left_value = self.operand(&left, &right, expected);
                self.arithmetic(node, op.kind(), left_value, &right, expected)
            }
            LT | LTEQ | GT | GTEQ => {
                let left_value = self.operand(&left, &right, None);
                let hint = self
                    .hook_partner("@compare", left_value.ty, true)
                    .unwrap_or(left_value.ty);
                let right_value = self.expr(&right, Some(hint));
                let (lt, rt) = (left_value.ty, right_value.ty);
                let named = |types: &crate::types::Types, t: TypeId| {
                    matches!(types.kind(t), TypeKind::Named(..))
                };
                let param = |types: &crate::types::Types, t: TypeId| {
                    matches!(types.kind(t), TypeKind::Param(_))
                };
                if param(&self.sig.types, lt) || param(&self.sig.types, rt) {
                    let operands = vec![left_value, right_value];
                    let ordering = self.ordering_type();
                    if let Some(call) =
                        self.generic_operator(node, "@compare", operands.clone(), ordering)
                    {
                        return self.compare_ordering(node, op.kind(), call, false);
                    }
                    self.unconstrained_operator(node, "@compare", op.text(), lt, rt);
                    let boolean = self.sig.types.boolean;
                    return self.make(node, ExprKind::PrimOp(PrimOp::Less, operands), boolean);
                }
                if (named(&self.sig.types, lt) || named(&self.sig.types, rt))
                    && !self.sig.types.involves_error(lt)
                    && !self.sig.types.involves_error(rt)
                {
                    if let Some(found) = self.operator_hook("@compare", &[lt, rt]) {
                        return self.compare_through_hook(
                            node,
                            op.kind(),
                            &found,
                            vec![left_value, right_value],
                        );
                    }
                    self.missing_hook(node, "@compare", op.text(), &[lt, rt]);
                    let boolean = self.sig.types.boolean;
                    return self.make(
                        node,
                        ExprKind::PrimOp(PrimOp::Less, vec![left_value, right_value]),
                        boolean,
                    );
                }
                let ordered = |k: &TypeKind| is_number(k) || matches!(k, TypeKind::Text(_));
                let file = self.file();
                let types = &mut self.sig.types;
                let (wl, wr) = (types.widen(lt), types.widen(rt));
                if !types.involves_error(lt)
                    && !types.involves_error(rt)
                    && !(wl == wr && ordered(types.kind(wl)))
                {
                    let (l, r) = (types.display(lt), types.display(rt));
                    let help = if is_number(types.kind(wl)) && is_number(types.kind(wr)) {
                        format!("convert one side explicitly, such as `{l}(…)` or `{r}(…)`")
                    } else {
                        String::from("compare two numbers of the same type, or two strings")
                    };
                    self.analysis.diagnostics.push(errors::operator(
                        file,
                        trimmed_range(node),
                        op.text(),
                        &l,
                        &r,
                        "Ordering compares two numbers of the same type, or two strings.",
                        &help,
                        None,
                    ));
                }
                let prim = match op.kind() {
                    LT => PrimOp::Less,
                    LTEQ => PrimOp::LessEqual,
                    GT => PrimOp::Greater,
                    _ => PrimOp::GreaterEqual,
                };
                let boolean = self.sig.types.boolean;
                self.make(
                    node,
                    ExprKind::PrimOp(prim, vec![left_value, right_value]),
                    boolean,
                )
            }
            EQ2 | NEQ => {
                let left_value = self.operand(&left, &right, None);
                let right_value = self.expr(&right, Some(left_value.ty));
                let (lt, rt) = (left_value.ty, right_value.ty);
                let reported = self.analysis.diagnostics.len();
                let file = self.file();
                let types = &mut self.sig.types;
                let related = types.fits(lt, rt) || types.fits(rt, lt) || {
                    let (wl, wr) = (types.widen(lt), types.widen(rt));
                    types.fits(wl, wr) || types.fits(wr, wl)
                };
                let incomparable = types
                    .incomparable_value(lt)
                    .or_else(|| types.incomparable_value(rt));
                // Two sets of literals with none in common (`role ==
                // 'admn'` for `'admin' | 'member'`): related once widened
                // to `string`, but never equal.
                // A literal outside the other side's union is typed as
                // its kind (`string`); its value is what's compared.
                let literals = |types: &mut crate::types::Types,
                                value: &Expr|
                 -> Option<Vec<TypeId>> {
                    if let ExprKind::Const(Const::String(text)) = &value.kind {
                        return Some(vec![
                            types.intern(TypeKind::Literal(Lit::String(text.clone()))),
                        ]);
                    }
                    let members = types.members(value.ty);
                    members
                        .iter()
                        .all(|&m| matches!(types.kind(m), TypeKind::Literal(_) | TypeKind::Null))
                        .then_some(members)
                };
                let disjoint = match (literals(types, &left_value), literals(types, &right_value)) {
                    (Some(l), Some(r)) => !l.iter().any(|m| r.contains(m)),
                    _ => false,
                };
                if disjoint && related {
                    // Point at the literal side: `'admn'` in `role == 'admn'`.
                    let (narrow, wide, at) = if matches!(right_value.kind, ExprKind::Const(_)) {
                        (&right, lt, trimmed_range(&right))
                    } else {
                        (&left, rt, trimmed_range(&left))
                    };
                    let (pattern, found) = (
                        narrow.text().to_string().trim().to_string(),
                        types.display(wide),
                    );
                    self.analysis
                        .diagnostics
                        .push(errors::impossible_test(file, at, &pattern, &found));
                } else if let Some(secret) = incomparable
                    .filter(|&part| {
                        related
                            && lt != types.null
                            && rt != types.null
                            && matches!(*types.kind(part), TypeKind::Named(decl, _) if Some(decl) == types.secret_decl)
                    })
                {
                    let text = matches!(types.kind(secret), TypeKind::Named(_, args) if args.first() == Some(&types.string));
                    let side = |n: &SyntaxNode| n.text().to_string().trim().to_string();
                    self.analysis.diagnostics.push(errors::secret_compared(
                        file,
                        trimmed_range(node),
                        op.text(),
                        &side(&left),
                        &side(&right),
                        text,
                    ));
                } else if let Some(part) = incomparable.filter(|&part| {
                    // A secret is held apart from `==` for timing, not
                    // because it can't be compared: testing `key != null`
                    // tells nothing about it, so it's allowed.
                    let secret = matches!(*types.kind(part), TypeKind::Named(decl, _) if Some(decl) == types.secret_decl);
                    related && !(secret && (lt == types.null || rt == types.null))
                }) {
                    let (whole, part) = (types.display(lt), types.display(part));
                    // `callback == null`: the value can't be compared, but
                    // it can be tested.
                    let null = types.null;
                    let tested = if rt == null {
                        Some(left.text().to_string().trim().to_string())
                    } else if lt == null {
                        Some(right.text().to_string().trim().to_string())
                    } else {
                        None
                    };
                    self.analysis.diagnostics.push(errors::not_comparable(
                        file,
                        trimmed_range(node),
                        op.text(),
                        &whole,
                        &part,
                        tested.as_deref(),
                    ));
                } else if !related && !types.involves_error(lt) && !types.involves_error(rt) {
                    let (l, r) = (types.display(lt), types.display(rt));
                    let (wl, wr) = (types.widen(lt), types.widen(rt));
                    let (kl, kr) = (types.kind(wl).clone(), types.kind(wr).clone());
                    let text = |n: &SyntaxNode| n.text().to_string().trim().to_string();
                    let help = match (&kl, &kr) {
                        (TypeKind::Text(_), k) if is_number(k) => format!(
                            "convert one side, such as `integer.parse({})` or `` `{{{}}}` ``",
                            text(&left),
                            text(&right)
                        ),
                        (k, TypeKind::Text(_)) if is_number(k) => format!(
                            "convert one side, such as `` `{{{}}}` `` or `integer.parse({})`",
                            text(&left),
                            text(&right)
                        ),
                        _ => String::from("compare values of the same type"),
                    };
                    self.analysis.diagnostics.push(errors::operator(
                        file,
                        trimmed_range(node),
                        op.text(),
                        &l,
                        &r,
                        "Values of unrelated types are never equal, so this comparison would always give the same answer.",
                        &help,
                        None,
                    ));
                }
                if self.analysis.diagnostics.len() == reported {
                    self.lint_record_equality(op.text(), [(&left, lt), (&right, rt)]);
                }
                // `x == null` and `x != null` narrow `x`; one on a name a test
                // already narrowed says which test.
                let null = self.sig.types.null;
                let tested = if rt == null {
                    Some((&left, lt))
                } else if lt == null {
                    Some((&right, rt))
                } else {
                    None
                };
                if let Some((subject, subject_ty)) = tested {
                    if self.analysis.diagnostics.len() > reported {
                        self.point_to_narrowing(subject);
                    }
                    self.record_test(node, subject, subject_ty, null, op.kind() == NEQ);
                }
                let prim = if op.kind() == EQ2 {
                    PrimOp::Equal
                } else {
                    PrimOp::NotEqual
                };
                let boolean = self.sig.types.boolean;
                self.make(
                    node,
                    ExprKind::PrimOp(prim, vec![left_value, right_value]),
                    boolean,
                )
            }
            AMP2 | PIPE2 => {
                let boolean = self.sig.types.boolean;
                let l = self.check(&left, boolean);
                // The right runs only when the left passed (`&&`) or
                // failed (`||`).
                let facts = self.facts(&left);
                let holding = if op.kind() == AMP2 {
                    facts.when_true
                } else {
                    facts.when_false
                };
                let r = self.with_facts(holding, |checker| checker.check(&right, boolean));
                let prim = if op.kind() == AMP2 {
                    PrimOp::And
                } else {
                    PrimOp::Or
                };
                self.make(node, ExprKind::PrimOp(prim, vec![l, r]), boolean)
            }
            QUESTION2 => self.or_else(node, &left, &right, expected),
            _ => self.error_expr(node),
        }
    }

    /// The left operand of a binary operator: a literal on the left takes
    /// its type from the right (`2 * count`).
    fn operand(&mut self, left: &SyntaxNode, right: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let literal_left = is_number_literal(left);
        if literal_left && !is_number_literal(right) {
            let hint = self.peek_type(right).map(|right_ty| {
                let op = operator_token(left.parent().as_ref().unwrap_or(left)).map(|t| t.kind());
                op.and_then(operators::hook_name)
                    .and_then(|name| self.hook_partner(name, right_ty, false))
                    .unwrap_or(right_ty)
            });
            return self.expr(left, hint.or(expected));
        }
        self.expr(left, expected)
    }

    /// The type of an expression whose lowering is thrown away: used to
    /// type a literal from its neighbour. Its spans are kept: the peek
    /// can lower functions that stay (a parameter default, a global's
    /// initializer), and a span id cut back here would be reused by later
    /// code, locating those functions somewhere else.
    fn peek_type(&mut self, node: &SyntaxNode) -> Option<TypeId> {
        let diagnostics = self.analysis.diagnostics.len();
        let hover = self.expr_types.len();
        let poisoned = self.frames.last().map(|f| f.poisoned);
        let locals = self.frames.last().map(|f| f.locals.len());
        let value = self.infer(node);
        self.analysis.diagnostics.truncate(diagnostics);
        self.expr_types.truncate(hover);
        if let (Some(frame), Some(poisoned), Some(locals)) =
            (self.frames.last_mut(), poisoned, locals)
        {
            frame.poisoned = poisoned;
            // The locals the peek declared or captured go, and so does
            // every way of finding them, or a later read of a name it
            // captured would find a local that isn't there.
            frame.locals.truncate(locals);
            frame.by_decl.retain(|_, id| (id.0 as usize) < locals);
            frame.captures.retain(|(id, _)| (id.0 as usize) < locals);
        }
        (!self.sig.types.involves_error(value.ty)).then_some(value.ty)
    }

    fn arithmetic(
        &mut self,
        node: &SyntaxNode,
        op: SyntaxKind,
        left_value: Expr,
        right: &SyntaxNode,
        expected: Option<TypeId>,
    ) -> Expr {
        let lt = self.sig.types.widen(left_value.ty);
        let hint = operators::hook_name(op)
            .and_then(|name| self.hook_partner(name, lt, true))
            .unwrap_or(lt);
        let right_value = self.expr(right, Some(hint).or(expected));
        let rt = self.sig.types.widen(right_value.ty);
        let types = &self.sig.types;
        let prim = match op {
            PLUS => PrimOp::Add,
            MINUS => PrimOp::Subtract,
            STAR => PrimOp::Multiply,
            SLASH => PrimOp::Divide,
            _ => PrimOp::Remainder,
        };
        if types.involves_error(lt) || types.involves_error(rt) {
            let error = types.error;
            return self.make(
                node,
                ExprKind::PrimOp(prim, vec![left_value, right_value]),
                error,
            );
        }
        // `+` on templates of one language with unfilled placeholders joins
        // them, merging the placeholders by name.
        let languages = (
            templates::Language::of(types, lt).map(|(l, _)| l),
            templates::Language::of(types, rt).map(|(l, _)| l),
        );
        if prim == PrimOp::Add
            && languages.0.is_some()
            && languages.0 == languages.1
            && (languages.0 == Some(templates::Language::Sql)
                || self.open_placeholders(lt).is_some()
                || self.open_placeholders(rt).is_some())
        {
            return self.join_templates(node, left_value, right_value, right);
        }
        let types = &self.sig.types;
        // An operand that never produces a value (`return`, `panic(…)`):
        // the operation never happens, and that's reported where it is.
        if lt == types.never || rt == types.never {
            let never = types.never;
            return self.make(
                node,
                ExprKind::PrimOp(prim, vec![left_value, right_value]),
                never,
            );
        }
        let symbol = match op {
            PLUS => "+",
            MINUS => "-",
            STAR => "*",
            SLASH => "/",
            _ => "%",
        };
        // Values of a type variable: the hook its constraint names.
        if matches!(types.kind(lt), TypeKind::Param(_))
            || matches!(types.kind(rt), TypeKind::Param(_))
        {
            let name = operators::hook_name(op).unwrap_or("@add");
            let operands = vec![left_value, right_value];
            if let Some(call) = self.generic_operator(node, name, operands.clone(), lt) {
                return call;
            }
            self.unconstrained_operator(node, name, symbol, lt, rt);
            let error = self.sig.types.error;
            return self.make(node, ExprKind::PrimOp(prim, operands), error);
        }
        // Operators on user types go through their hooks.
        if matches!(types.kind(lt), TypeKind::Named(..))
            || matches!(types.kind(rt), TypeKind::Named(..))
        {
            let name = operators::hook_name(op).unwrap_or("@add");
            return match self.operator_hook(name, &[lt, rt]) {
                Some(found) => self.call_operator(node, &found, vec![left_value, right_value]),
                None => {
                    self.missing_hook(node, name, symbol, &[lt, rt]);
                    let error = self.sig.types.error;
                    self.make(
                        node,
                        ExprKind::PrimOp(prim, vec![left_value, right_value]),
                        error,
                    )
                }
            };
        }
        let ty = if lt == rt && is_number(types.kind(lt)) {
            // Whole numbers divide exactly: `7 / 2` is `3.5`.
            if op == SLASH && matches!(types.kind(lt), TypeKind::Int(_)) {
                types.decimal
            } else {
                lt
            }
        } else if lt == rt
            && op == PLUS
            && matches!(
                types.kind(lt),
                TypeKind::Text(_) | TypeKind::Html(_) | TypeKind::Xml(_) | TypeKind::Bytes
            )
        {
            lt
        } else {
            let file = self.file();
            let (l, r) = (types.display(lt), types.display(rt));
            // `reduce(…, 0)` over decimals: the `0` made the total an
            // `integer`, so the fix is there, not in the lambda.
            let started = |total: TypeId, item: TypeId| {
                matches!(types.kind(total), TypeKind::Int(_))
                    && (item == types.decimal || item == types.float)
            };
            let side = if started(lt, rt) {
                node.children().find(|c| is_expr(c.kind()))
            } else if started(rt, lt) {
                Some(right.clone())
            } else {
                None
            };
            if let Some((initial, total)) = side.and_then(|side| reduce_start(&side)) {
                let item = if started(lt, rt) {
                    r.clone()
                } else {
                    l.clone()
                };
                self.analysis.diagnostics.push(errors::reduce_start(
                    file,
                    trimmed_range(node),
                    symbol,
                    (&l, &r),
                    (trimmed_range(&initial), &initial.text().to_string()),
                    (&total, &item),
                ));
                let error = self.sig.types.error;
                return self.make(
                    node,
                    ExprKind::PrimOp(prim, vec![left_value, right_value]),
                    error,
                );
            }
            let mut rewrite = None;
            let (note, help) = if is_number(types.kind(lt)) && is_number(types.kind(rt)) {
                (
                    "Numbers of different types never mix implicitly, so nothing is rounded or overflows unnoticed.".to_string(),
                    format!("convert one side explicitly, such as `{l}(…)` or `{r}(…)`"),
                )
            } else if op == PLUS
                && (matches!(types.kind(lt), TypeKind::Text(_))
                    || matches!(types.kind(rt), TypeKind::Text(_)))
            {
                rewrite = as_template(node);
                (
                    "`+` joins two strings. Other values go into a template.".to_string(),
                    match rewrite {
                        Some(_) => "write a template".to_string(),
                        None => "write a template: `` `total: {count}` ``".to_string(),
                    },
                )
            } else {
                (
                    format!("`{symbol}` works on two numbers of the same type."),
                    "use numbers of the same type on both sides".to_string(),
                )
            };
            self.analysis.diagnostics.push(errors::operator(
                file,
                trimmed_range(node),
                symbol,
                &l,
                &r,
                &note,
                &help,
                rewrite,
            ));
            self.sig.types.error
        };
        self.make(
            node,
            ExprKind::PrimOp(prim, vec![left_value, right_value]),
            ty,
        )
    }

    /// `a ?? b` on a nullable value.
    fn or_else(
        &mut self,
        node: &SyntaxNode,
        left: &SyntaxNode,
        right: &SyntaxNode,
        expected: Option<TypeId>,
    ) -> Expr {
        let value = self.infer(left);
        if matches!(self.sig.types.kind(value.ty), TypeKind::Result(..)) {
            return self.result_or_else(node, value, right);
        }
        let file = self.file();
        let types = &mut self.sig.types;
        if types.involves_error(value.ty) {
            let _ = self.infer(right);
            return self.error_expr(node);
        }
        let members = types.order_members(value.ty);
        if !members.contains(&types.null) {
            let found = types.display(value.ty);
            self.analysis
                .diagnostics
                .push(errors::never_null(file, trimmed_range(left), &found));
            self.point_to_narrowing(left);
            let _ = self.infer(right);
            return self.error_expr(node);
        }
        let null = types.null;
        let present = types.union(members.into_iter().filter(|&m| m != null));
        // The value when it isn't `null` is the result too, so it must fit
        // where the result goes: `x ?? 0` can't be a `string` because the
        // fallback is checked against that type and `x` wasn't.
        if let Some(expected) = expected
            && !self.sig.types.fits(present, expected)
        {
            let _ = self.expr(right, Some(expected));
            // On the whole `a ?? b`, so a fix wraps all of it.
            self.report_mismatch(node, present, expected);
            return self.error_expr(node);
        }
        let fallback = self.expr(right, expected.or(Some(present)));
        // `x ?? return 0`: past it, `x` wasn't `null`.
        if fallback.ty == self.sig.types.never
            && let Some(key) = self.narrowable(left)
        {
            let test = trimmed_range(node);
            self.record_after(
                node,
                vec![narrowing::Narrow {
                    key,
                    ty: present,
                    test,
                }],
            );
        }
        let ty = match expected {
            Some(e) => e,
            None => self.join(right, present, fallback.ty, Joined::Branches),
        };
        self.make(
            node,
            ExprKind::OrElse(Box::new(value), Box::new(fallback)),
            ty,
        )
    }

    fn ternary(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let parts: Vec<SyntaxNode> = node.children().filter(|c| is_expr(c.kind())).collect();
        let [cond, then, otherwise] = parts.as_slice() else {
            return self.error_expr(node);
        };
        let boolean = self.sig.types.boolean;
        let cond_value = match cond.kind() {
            PAREN_EXPR => {
                let value = self.infer(cond);
                self.coerce_condition(value, cond)
            }
            _ => self.check(cond, boolean),
        };
        let facts = self.facts(cond);
        let (yes, no) = (facts.when_true, facts.when_false);
        let (after_yes, after_no) = (yes.clone(), no.clone());
        let (a, b, ty) = match expected {
            Some(e) => (
                self.with_facts(yes, |checker| checker.check(then, e)),
                self.with_facts(no, |checker| checker.check(otherwise, e)),
                e,
            ),
            None => {
                let a = self.with_facts(yes, |checker| checker.infer(then));
                let b = self.with_facts(no, |checker| checker.infer(otherwise));
                let ty = self.join(otherwise, a.ty, b.ty, Joined::Branches);
                (a, b, ty)
            }
        };
        // `(x == null) ? return 0 : x.a`: past it, the branch that
        // leaves wasn't taken.
        let never = self.sig.types.never;
        if a.ty == never && b.ty != never {
            self.record_after(node, after_no);
        } else if b.ty == never && a.ty != never {
            self.record_after(node, after_yes);
        }
        self.make(
            node,
            ExprKind::If(Box::new(cond_value), Box::new(a), Box::new(b)),
            ty,
        )
    }

    fn coerce_condition(&mut self, value: Expr, node: &SyntaxNode) -> Expr {
        let boolean = self.sig.types.boolean;
        if !self.sig.types.fits(value.ty, boolean) && !self.sig.types.involves_error(value.ty) {
            let file = self.file();
            let found = self.sig.types.display(value.ty);
            let hint = self.condition_hint(node, value.ty);
            self.analysis.diagnostics.push(errors::condition(
                file,
                trimmed_range(node),
                &found,
                hint,
            ));
        }
        value
    }

    /// The type of two branches together: equal, one fitting the other,
    /// literals widened, `T` and `null` giving `T | null`, named types a
    /// union.
    fn join(&mut self, at: &SyntaxNode, a: TypeId, b: TypeId, what: Joined) -> TypeId {
        let file = self.file();
        let types = &mut self.sig.types;
        if a == b {
            return a;
        }
        if types.fits(a, b) {
            return b;
        }
        if types.fits(b, a) {
            return a;
        }
        let (wa, wb) = (types.widen(a), types.widen(b));
        if wa == wb {
            return wa;
        }
        let named_or_null = |t: TypeId, types: &crate::types::Types| {
            types
                .members(t)
                .iter()
                .all(|&m| m == types.null || matches!(types.kind(m), TypeKind::Named(..)))
        };
        if a == types.null
            || b == types.null
            || (named_or_null(wa, types) && named_or_null(wb, types))
        {
            return types.union([wa, wb]);
        }
        let (first, second) = (types.display(wa), types.display(wb));
        self.analysis.diagnostics.push(errors::branches(
            file,
            trimmed_range(at),
            &first,
            &second,
            what,
        ));
        self.sig.types.error
    }

    fn template(&mut self, node: &SyntaxNode) -> Expr {
        let Some(label) = node.children().find(|c| c.kind() == NAME_REF) else {
            return self.text_template(node);
        };
        if let Some(language) = self.find_markup_label(&label) {
            return self.markup_template(node, language);
        }
        if self.is_sql_label(&label) {
            return self.sql_template(node);
        }
        if self.is_regex_label(&label) {
            return self.regex_template(node);
        }
        if self.is_redis_label(&label) {
            return self.redis_template(node);
        }
        // Another name as a label: the resolver reported it; the
        // interpolations' expressions are still checked.
        for interpolation in node
            .children()
            .filter(|c| c.kind() == TEMPLATE_INTERPOLATION)
        {
            if let Some(value) = templates::read_interpolation_value(&interpolation) {
                let _ = self.infer(&value);
            }
        }
        self.error_expr(node)
    }

    fn field(&mut self, node: &SyntaxNode) -> Expr {
        let mut children = node.children();
        let Some(base) = children.next() else {
            return self.error_expr(node);
        };
        let Some(name_node) = node
            .children()
            .filter(|c| c.kind() == NAME_REF)
            .last()
            .filter(|n| *n != base)
        else {
            return self.error_expr(node);
        };
        if self.is_type_name(&base) {
            return self.associated_field(node, &base, &name_node);
        }
        let null_safe = node
            .children_with_tokens()
            .any(|e| e.kind() == QUESTION_DOT);
        let value = self.infer(&base);
        let name = name_text(&name_node);
        self.note_message_use(value.ty, &name, &name_node);
        let mut base_ty = value.ty;
        let types = &mut self.sig.types;
        if types.involves_error(base_ty) {
            return self.error_expr(node);
        }
        let mut nullable = false;
        if null_safe {
            let members = types.order_members(base_ty);
            if members.contains(&types.null) {
                nullable = true;
                let null = types.null;
                base_ty = types.union(members.into_iter().filter(|&m| m != null));
            }
        }
        // A `never` value can't exist: anything read from it is code
        // that never runs.
        if base_ty == types.never {
            let never = types.never;
            return self.make(node, ExprKind::Unreachable, never);
        }
        // In the file that declares an opaque type, `.` reaches the
        // fields of what it holds (`self.storedPath`). A member can't
        // share a field's name there (E0215), so the field is the only
        // thing the name can mean. Anywhere else, nothing looks through.
        let mut value = value;
        if let Some(representation) = self.opaque_view(base_ty)
            && self
                .sig
                .types
                .fields(representation)
                .is_some_and(|fields| fields.iter().any(|f| f.name == name))
        {
            let ty = if nullable {
                self.sig.types.nullable(representation)
            } else {
                representation
            };
            let span = value.span;
            value = Expr {
                kind: ExprKind::Coerce(Box::new(value)),
                ty,
                span,
            };
            base_ty = representation;
        }
        let types = &mut self.sig.types;
        let fields = types.fields(base_ty);
        let index = fields
            .as_ref()
            .and_then(|fields| fields.iter().position(|f| f.name == name));
        // Not a field: a property, a `self` function missing its `()`, or
        // nothing.
        let Some(index) = index else {
            if let Some(read) =
                self.local_getter_read(node, &name_node, value.clone(), nullable, base_ty)
            {
                return read;
            }
            match self.find_self_function(base_ty, &name) {
                Some(def) if self.is_property(def) => {
                    self.check_visible(&name_node, def);
                    self.check_private_read(&name_node, base_ty);
                    return self.property_read(node, &base, value, def, nullable, base_ty);
                }
                None if let Some((decl, requirement)) = self.required_member(base_ty, &name) => {
                    if requirement.getter {
                        return self.required_read(
                            node,
                            value,
                            decl,
                            requirement,
                            nullable,
                            base_ty,
                        );
                    }
                    // `shape.area` for a required `self` function: it's
                    // called, not read.
                    let file = self.file();
                    self.analysis
                        .diagnostics
                        .push(errors::function_without_call(
                            file,
                            name_range(&name_node),
                            &name,
                        ));
                }
                None if self.sig.types.members(base_ty).len() > 1 => {
                    return self.union_read(node, &base, &name_node, value, nullable, base_ty);
                }
                Some(_) => {
                    let file = self.file();
                    self.analysis
                        .diagnostics
                        .push(errors::function_without_call(
                            file,
                            name_range(&name_node),
                            &name,
                        ));
                }
                None => self.unknown_member_error(&name_node, base_ty, &name),
            }
            return self.error_expr(node);
        };
        let fields = fields.unwrap_or_default();
        let field_ty = fields[index].ty;
        self.check_private_read(&name_node, base_ty);
        let field = FieldRef {
            index: index as u32,
            name,
        };
        if !nullable {
            let get = ExprKind::GetField(Box::new(value), field);
            return self.make(node, get, field_ty);
        }
        // `a?.b`: `null` when `a` is, else `a`'s field.
        let ty = self.sig.types.nullable(field_ty);
        let span = value.span;
        let nullable_ty = value.ty;
        let temp = self.new_local("value", nullable_ty, false);
        let local = Expr {
            kind: ExprKind::Local(temp),
            ty: nullable_ty,
            span,
        };
        let boolean = self.sig.types.boolean;
        let null = self.sig.types.null;
        let is_null = Expr {
            kind: ExprKind::TypeTest(Box::new(local.clone()), crate::ir::Test::Null),
            ty: boolean,
            span,
        };
        let present = Expr {
            kind: ExprKind::Downcast(Box::new(local)),
            ty: base_ty,
            span,
        };
        let get = Expr {
            kind: ExprKind::GetField(Box::new(present), field),
            ty: field_ty,
            span,
        };
        let get = if field_ty == ty {
            get
        } else {
            Expr {
                kind: ExprKind::Coerce(Box::new(get)),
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
            kind: ExprKind::If(Box::new(is_null), Box::new(none), Box::new(get)),
            ty,
            span,
        };
        let get = ExprKind::Block(
            Block {
                stmts: vec![Stmt::Let(temp, value)],
            },
            Box::new(choose),
        );
        self.make(node, get, ty)
    }

    fn is_type_name(&self, node: &SyntaxNode) -> bool {
        if node.kind() != NAME_REF {
            return false;
        }
        let file = self.file();
        match self.analysis.resolution(file, name_range(node).start) {
            Some(Resolution::Def(def)) => self.analysis.def(*def).kind == DefKind::Type,
            Some(Resolution::Builtin) => crate::builtins::TYPES.contains(&name_text(node).as_str()),
            Some(Resolution::Local { range, .. }) => {
                self.sig.entries.contains_key(&(file, range.start))
            }
            None => false,
        }
    }

    fn lambda(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        // An optional function (`((a: T) => U) | null`) types the lambda too.
        let expected_fn = expected.and_then(|e| match self.sig.types.kind(e) {
            TypeKind::Function(f) => Some(f.clone()),
            TypeKind::Union(members) => {
                let mut functions = members
                    .iter()
                    .filter_map(|&m| match self.sig.types.kind(m) {
                        TypeKind::Function(f) => Some(f.clone()),
                        _ => None,
                    });
                match (functions.next(), functions.next()) {
                    (Some(f), None) => Some(f),
                    _ => None,
                }
            }
            _ => None,
        });
        let file = self.file();
        let outer_vars = self
            .frames
            .last()
            .map(|f| f.vars.clone())
            .unwrap_or_default();
        // Written in the old order, the context first: reported, and its
        // parameters typed as the new order would have them.
        let reordered = expected_fn
            .as_ref()
            .and_then(|f| self.context_first_lambda(node, f));
        let mut params = Vec::new();
        if let Some(list) = node.children().find(|c| c.kind() == PARAM_LIST) {
            for (i, param) in list.children().filter(|c| c.kind() == PARAM).enumerate() {
                let annotated = param
                    .children()
                    .find(|c| c.kind() == TYPE_ANNOTATION)
                    .and_then(|a| a.children().find(|c| c.kind().is_type()))
                    .map(|t| self.lower_type(&t));
                let from_context = match &reordered {
                    Some(types) => types.get(i).copied(),
                    None => expected_fn
                        .as_ref()
                        .and_then(|f| f.params.get(i))
                        .map(|p| p.ty),
                };
                let ty = match (annotated, from_context) {
                    (Some(ty), _) => ty,
                    (None, Some(ty)) => ty,
                    (None, None) => {
                        let name = param
                            .children()
                            .find(|c| c.kind().is_declaration_pattern())
                            .map(|p| crate::collect::spelled(&p))
                            .unwrap_or_default();
                        self.analysis.diagnostics.push(errors::untyped_parameter(
                            file,
                            trimmed_range(&param),
                            &name,
                        ));
                        self.sig.types.error
                    }
                };
                let name = param
                    .children()
                    .find(|c| c.kind().is_declaration_pattern())
                    .map(|p| crate::collect::spelled(&p))
                    .unwrap_or_default();
                params.push(FnParam {
                    name,
                    ty,
                    has_default: false,
                });
            }
        }
        let declared_ret = node
            .children()
            .find(|c| c.kind() == RET_TYPE)
            .and_then(|r| r.children().find(|c| c.kind().is_type()))
            .map(|t| self.lower_type(&t));
        let ret_at = declared_ret.and(ret_type_range(node));
        let ret = declared_ret.or(expected_fn
            .as_ref()
            .map(|f| f.ret)
            .filter(|&r| !matches!(self.sig.types.kind(r), TypeKind::Infer(_))));
        let index = {
            let frame = self.frame();
            frame.lambdas += 1;
            frame.lambdas
        };
        let name = format!(
            "{}#{index}",
            self.frames
                .last()
                .map(|f| f.name.clone())
                .unwrap_or_default()
        );
        self.frames.push(Frame {
            file,
            name: name.clone(),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret,
            returned: Vec::new(),
            vars: outer_vars,
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: false,
            def: None,
            poisoned: false,
            lambdas: 0,
            ret_at,
            expecting: None,
        });
        let param_ids = self.declare_params(node, Some(&params));
        let body = node.children().filter(|c| is_expr(c.kind())).last();
        let block = match &body {
            Some(body) => self.function_body(body),
            None => Block::default(),
        };
        let frame = self.frames.pop().expect("pushed above");
        let ret = match frame.ret {
            Some(ret) => ret,
            None => {
                let mut ty = None;
                for returned in frame.returned.clone() {
                    ty = Some(match ty {
                        None => returned,
                        Some(previous) => match &body {
                            Some(b) => self.join(b, previous, returned, Joined::Returns),
                            None => previous,
                        },
                    });
                }
                let value = ty.unwrap_or(self.sig.types.void);
                if frame.errors.is_empty() {
                    value
                } else {
                    // `fail` and `try` make it a `Result`; its returns
                    // aren't wrapped in `ok` in the IR yet.
                    let error = self.sig.types.union(frame.errors.clone());
                    self.unsupported(
                        node,
                        "a lambda that fails without a declared return type",
                        "this lambda's `Result` return can't be compiled yet",
                        Some(
                            "declare its return type, or move the body into a named function"
                                .to_string(),
                        ),
                    );
                    self.sig.types.intern(TypeKind::Result(value, error))
                }
            }
        };
        let captures: Vec<Expr> = frame
            .captures
            .iter()
            .map(|&(_, decl)| {
                let (id, ty, _) = self.local(decl).expect("captured from an enclosing frame");
                let span = self.span(file, trimmed_range(node));
                Expr {
                    kind: ExprKind::Local(id),
                    ty,
                    span,
                }
            })
            .collect();
        let poisoned = frame.poisoned;
        let fid = self.add_function(Function {
            name,
            file,
            def: None,
            params: param_ids,
            locals: frame.locals,
            captures: frame.captures.iter().map(|&(id, _)| id).collect(),
            ret,
            body: block,
            native: false,
            poisoned,
        });
        // Reported already: its type would be a second mistake.
        let ty = if reordered.is_some() {
            self.sig.types.error
        } else {
            self.sig
                .types
                .intern(TypeKind::Function(FnType { params, ret }))
        };
        if poisoned {
            self.poison();
        }
        self.make(
            node,
            ExprKind::MakeClosure {
                function: fid,
                captures,
            },
            ty,
        )
    }

    fn object(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        // The record type the literal is for: an expected named or
        // anonymous record, or the one record member of an expected union.
        let target = expected.and_then(|e| {
            let types = &self.sig.types;
            let records: Vec<TypeId> = types
                .members(e)
                .into_iter()
                .filter(|&m| matches!(types.kind(m), TypeKind::Named(..) | TypeKind::Record(_)))
                .collect();
            (records.len() == 1).then(|| records[0])
        });
        let file = self.file();
        let mut given: Vec<(String, Expr, Range<usize>)> = Vec::new();
        let mut spreads: Vec<(Expr, SyntaxNode)> = Vec::new();
        // The parts in the order they're written, so a field can come
        // from the last part that supplies it and every part is read
        // once, in that order.
        let mut order: Vec<Piece> = Vec::new();
        let target_fields = target.and_then(|t| self.sig.types.fields(t));
        for field in node.children() {
            // A spread is written as a field, and the parser keeps it
            // inside the `OBJECT_FIELD` wrapper.
            let spread = match field.kind() {
                SPREAD_EXPR => Some(field.clone()),
                OBJECT_FIELD => field.children().find(|c| c.kind() == SPREAD_EXPR),
                _ => None,
            };
            if let Some(spread) = spread {
                if let Some(source) = spread.children().find(|c| is_expr(c.kind())) {
                    let value = self.infer(&source);
                    self.check_private_copy(&spread, value.ty, None);
                    order.push(Piece::Spread(spreads.len()));
                    spreads.push((value, spread));
                }
                continue;
            }
            if field.kind() != OBJECT_FIELD {
                continue;
            }
            let Some((name, key_range)) = object_key(&field) else {
                continue;
            };
            let field_ty = target_fields
                .as_ref()
                .and_then(|fields| fields.iter().find(|f| f.name == name))
                .map(|f| f.ty);
            let value_node = field.children().filter(|c| is_expr(c.kind())).last();
            let shorthand = !field.children_with_tokens().any(|e| e.kind() == COLON);
            let value = match (shorthand, value_node) {
                (true, _) => {
                    let key = field.children().find(|c| c.kind() == NAME_REF);
                    match key {
                        Some(key) => {
                            // `{ show }` gives `show` the field's type, as
                            // `{ show: show }` would.
                            let v = self.name(&key, field_ty);
                            match field_ty {
                                Some(ty) => self.coerce(v, ty, &key),
                                None => v,
                            }
                        }
                        None => self.error_expr(&field),
                    }
                }
                (false, Some(value)) => match field_ty {
                    Some(ty) => self.check(&value, ty),
                    None => {
                        let v = self.infer(&value);
                        let held = self.inferred_type(&value, v.ty);
                        Expr { ty: held, ..v }
                    }
                },
                (false, None) => self.error_expr(&field),
            };
            if let Some((_, _, first)) = given.iter().find(|(n, _, _)| *n == name) {
                let first = first.clone();
                self.analysis.diagnostics.push(errors::duplicate_argument(
                    file,
                    key_range.clone(),
                    &name,
                    first,
                ));
            }
            order.push(Piece::Field(given.len()));
            given.push((name, value, key_range));
        }
        let Some(target) = target else {
            // No record type expected: the literal's own anonymous type,
            // with the fields its spreads bring. A part later in the
            // literal replaces an earlier part's field, type and all.
            for (spread, spread_node) in spreads.clone() {
                self.check_spread_source(&spread_node, spread.ty, None, &[]);
            }
            let mut fields: Vec<Field> = Vec::new();
            for piece in &order {
                let supplied: Vec<Field> = match *piece {
                    Piece::Field(i) => vec![Field {
                        name: given[i].0.clone(),
                        ty: given[i].1.ty,
                        default: None,
                    }],
                    // A record with no name made from a spread has no
                    // defaults: they belong to the type that declares them.
                    Piece::Spread(i) => self
                        .sig
                        .types
                        .fields(spreads[i].0.ty)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|f| Field::new(f.name, f.ty))
                        .collect(),
                };
                for field in supplied {
                    match fields.iter_mut().find(|f| f.name == field.name) {
                        Some(known) => known.ty = field.ty,
                        None => fields.push(field),
                    }
                }
            }
            let ty = self.sig.types.intern(TypeKind::Record(fields));
            let shape = self.sig.types.fields(ty).unwrap_or_default();
            let parts = Parts {
                given: &given,
                spreads: &spreads,
                order: &order,
            };
            return self.record_value(node, None, ty, &shape, &parts);
        };
        let fields = target_fields.unwrap_or_default();
        let type_name = self.sig.types.display(target);
        // Unknown fields. One that's a field spelled another way (a
        // quoted key composed differently, or with look-alike letters)
        // is reported as that, and the field isn't also missing.
        let mut meant: Vec<String> = Vec::new();
        for (name, _, range) in &given {
            if !fields.iter().any(|f| f.name == *name) {
                let composed = skate_syntax::names::normalized(name);
                let field_names = fields.iter().map(|f| f.name.as_str());
                if let Some(field) = fields
                    .iter()
                    .find(|f| f.name == composed)
                    .map(|f| f.name.as_str())
                    .or_else(|| crate::lookalikes::lookalike(name, field_names))
                {
                    meant.push(field.to_string());
                }
                // A getter is computed from the stored fields, never given.
                if self
                    .find_self_function(target, name)
                    .is_some_and(|def| self.is_property(def))
                {
                    self.analysis.diagnostics.push(errors::getter_given(
                        file,
                        range.clone(),
                        &type_name,
                        name,
                    ));
                    continue;
                }
                let known: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
                let similar = known.iter().find(|k| close_enough(k, name)).cloned();
                self.analysis.diagnostics.push(errors::unknown_field(
                    file,
                    range.clone(),
                    &type_name,
                    name,
                    similar.as_deref(),
                    &known,
                ));
            }
        }
        // Spreads must fit the type field by field; their fields fill
        // whatever the literal doesn't write out.
        for i in 0..spreads.len() {
            let (spread, spread_node) = spreads[i].clone();
            // What a later part supplies, the spread doesn't: those
            // fields of it are never read.
            let after: Vec<String> = order
                .iter()
                .skip_while(|piece| !matches!(piece, Piece::Spread(j) if *j == i))
                .skip(1)
                .flat_map(|piece| match *piece {
                    Piece::Field(j) => vec![given[j].0.clone()],
                    Piece::Spread(j) => self
                        .sig
                        .types
                        .fields(spreads[j].0.ty)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|f| f.name)
                        .collect(),
                })
                .collect();
            self.check_spread_source(&spread_node, spread.ty, Some(target), &after);
        }
        let spread_fields: Vec<String> = spreads
            .iter()
            .flat_map(|(s, _)| self.sig.types.fields(s.ty).unwrap_or_default())
            .map(|f| f.name)
            .collect();
        let missing: Vec<(String, String)> = fields
            .iter()
            .filter(|f| {
                !given.iter().any(|(n, _, _)| *n == f.name)
                    && !spread_fields.contains(&f.name)
                    && !meant.contains(&f.name)
                    && f.default.is_none()
            })
            .map(|f| (f.name.clone(), self.sig.types.display(f.ty)))
            .collect();
        let defaulted: Vec<String> = fields
            .iter()
            .filter(|f| f.default.is_some())
            .map(|f| f.name.clone())
            .collect();
        // A spread that was itself reported says nothing about which
        // fields are missing: whatever it would have supplied is
        // unknown, so the fields are left for the fixed literal.
        let unknown = spreads.iter().any(|(s, _)| {
            self.sig.types.involves_error(s.ty) || self.sig.types.fields(s.ty).is_none()
        });
        if !missing.is_empty() && !unknown {
            let range = trimmed_range(node);
            let (insert_at, leading_comma) = match node
                .children()
                .filter(|c| matches!(c.kind(), OBJECT_FIELD | SPREAD_EXPR))
                .last()
            {
                Some(last) => (trimmed_range(&last).end, true),
                None => (range.start + 1, false),
            };
            // A record type written in a signature has no name of its
            // own, so the function the literal is given to is named
            // instead: `page.finish` needs `title`.
            let subject = match (self.sig.types.kind(target), argument_of(node)) {
                (TypeKind::Record(_), Some(callee)) => callee,
                _ => type_name.clone(),
            };
            self.analysis.diagnostics.push(errors::missing_fields(
                file,
                range,
                &subject,
                &missing,
                &defaulted,
                insert_at,
                leading_comma,
            ));
        }
        let tag = match self.sig.types.kind(target) {
            TypeKind::Named(decl, _) => Some(*decl),
            _ => None,
        };
        if !self.check_concrete(node, target) {
            return self.error_expr(node);
        }
        let parts = Parts {
            given: &given,
            spreads: &spreads,
            order: &order,
        };
        self.record_value(node, tag, target, &fields, &parts)
    }

    /// What a spread brings to a record literal: a record's fields, and
    /// no field the record being built hasn't got.
    ///
    /// A spread of a subtype is refused rather than quietly narrowed:
    /// `{ ...admin, email }` typed as a `User` would drop the fields
    /// that make it an `Admin`, and an `Admin` is what the value still
    /// is everywhere else in the program.
    fn check_spread_source(
        &mut self,
        spread: &SyntaxNode,
        source: TypeId,
        target: Option<TypeId>,
        overridden: &[String],
    ) {
        if self.sig.types.involves_error(source) {
            return;
        }
        let file = self.file();
        let Some(brought) = self.sig.types.fields(source) else {
            let found = self.sig.types.display(source);
            self.analysis
                .diagnostics
                .push(errors::spread_not_spreadable(
                    file,
                    trimmed_range(spread),
                    &found,
                    true,
                ));
            return;
        };
        let Some(target) = target else {
            return;
        };
        let wanted = self.sig.types.fields(target).unwrap_or_default();
        let shared = brought
            .iter()
            .filter(|f| wanted.iter().any(|w| w.name == f.name))
            .count();
        // A value with nothing in common with the record is the wrong
        // type altogether, not a spread that drops a field or two.
        if shared == 0 && !wanted.is_empty() {
            self.report_mismatch(spread, source, target);
            return;
        }
        let dropped: Vec<String> = brought
            .iter()
            .filter(|f| !wanted.iter().any(|w| w.name == f.name))
            .map(|f| f.name.clone())
            .collect();
        if !dropped.is_empty() {
            let found = self.sig.types.display(source);
            let into = self.sig.types.display(target);
            let name = spread
                .children()
                .find(|c| is_expr(c.kind()))
                .map(|e| e.text().to_string().trim().to_string())
                .unwrap_or_else(|| "value".to_string());
            self.analysis.diagnostics.push(errors::spread_drops_fields(
                file,
                trimmed_range(spread),
                &name,
                &found,
                &into,
                &dropped,
            ));
        }
        for field in &brought {
            let Some(want) = wanted.iter().find(|w| w.name == field.name) else {
                continue;
            };
            if self.sig.types.fits(field.ty, want.ty) || overridden.contains(&field.name) {
                continue;
            }
            let (found, expected) = (
                self.sig.types.display(field.ty),
                self.sig.types.display(want.ty),
            );
            self.analysis.diagnostics.push(errors::spread_field_type(
                file,
                trimmed_range(spread),
                &field.name,
                &found,
                &expected,
            ));
        }
    }

    /// A record from an object literal's parts: the fields in the
    /// record type's order, each from the last part that supplies it.
    ///
    /// With a spread, every part goes into a temporary first, in the
    /// order it's written: a spread source may be a call, and it is read
    /// once, before the parts after it.
    fn record_value(
        &mut self,
        node: &SyntaxNode,
        tag: Option<TypeDeclId>,
        ty: TypeId,
        fields: &[Field],
        parts: &Parts<'_>,
    ) -> Expr {
        let (given, spreads, order) = (parts.given, parts.spreads, parts.order);
        let missing = |ty: TypeId| Expr {
            kind: ExprKind::Error,
            ty,
            span: SpanId(0),
        };
        if spreads.is_empty() {
            // Each field by its place in the type, in the order written.
            // A name given twice was reported, and the first one counts.
            let mut written: Vec<(usize, Expr)> = Vec::new();
            for (name, value, _) in given {
                let Some(at) = fields.iter().position(|f| f.name == *name) else {
                    continue;
                };
                if !written.iter().any(|(seen, _)| *seen == at) {
                    written.push((at, value.clone()));
                }
            }
            // A field left out takes its default, worked out after every
            // field written, in the type's declared order.
            let defaulted: Vec<usize> = (0..fields.len())
                .filter(|&at| {
                    fields[at].default.is_some() && !written.iter().any(|(slot, _)| *slot == at)
                })
                .collect();
            let (mut stmts, mut placed) = if defaulted.is_empty() {
                self.evaluated_as_written(written)
            } else {
                self.evaluated_first(written)
            };
            let file = self.file();
            let span = self.span(file, trimmed_range(node));
            for at in defaulted {
                let value = self.default_value(&fields[at], span);
                let value = self.temporary("default", value, &mut stmts);
                placed.push((at, value));
            }
            let values: Vec<Expr> = fields
                .iter()
                .enumerate()
                .map(|(at, f)| {
                    placed
                        .iter()
                        .position(|(slot, _)| *slot == at)
                        .map(|i| placed.swap_remove(i).1)
                        .unwrap_or_else(|| missing(f.ty))
                })
                .collect();
            if let Some(decl) = tag {
                self.check_private_construction(node, decl);
            }
            let values = self.through_field_setters(tag, values);
            let record = self.make(
                node,
                ExprKind::MakeRecord {
                    tag,
                    fields: values,
                },
                ty,
            );
            if stmts.is_empty() {
                return record;
            }
            let span = record.span;
            return Expr {
                kind: ExprKind::Block(Block { stmts }, Box::new(record)),
                ty,
                span,
            };
        }
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        let mut stmts: Vec<Stmt> = Vec::new();
        // The temporary holding each part, by its place in `order`.
        let mut parts: Vec<(LocalId, TypeId)> = Vec::new();
        for piece in order {
            let (name, value) = match *piece {
                Piece::Spread(i) => ("spread", spreads[i].0.clone()),
                Piece::Field(i) => (given[i].0.as_str(), given[i].1.clone()),
            };
            let part_ty = value.ty;
            let local = self.new_local(name, part_ty, false);
            stmts.push(Stmt::Let(local, value));
            parts.push((local, part_ty));
        }
        let mut values: Vec<Expr> = Vec::new();
        for field in fields {
            let mut value = None;
            for (at, piece) in order.iter().enumerate().rev() {
                let (local, part_ty) = parts[at];
                let part = Expr {
                    kind: ExprKind::Local(local),
                    ty: part_ty,
                    span,
                };
                match *piece {
                    Piece::Field(i) if given[i].0 == field.name => {
                        value = Some(part);
                    }
                    Piece::Spread(i) => {
                        let brought = self.sig.types.fields(spreads[i].0.ty).unwrap_or_default();
                        let found = brought.iter().position(|f| f.name == field.name);
                        if let Some(index) = found {
                            value = Some(Expr {
                                kind: ExprKind::GetField(
                                    Box::new(part),
                                    FieldRef {
                                        index: index as u32,
                                        name: field.name.clone(),
                                    },
                                ),
                                ty: brought[index].ty,
                                span,
                            });
                        }
                    }
                    _ => {}
                }
                if value.is_some() {
                    break;
                }
            }
            let value = match value {
                Some(value) => value,
                // Left out by every part: its default, after the parts.
                None if field.default.is_some() => {
                    let value = self.default_value(field, span);
                    self.temporary("default", value, &mut stmts)
                }
                None => missing(field.ty),
            };
            values.push(self.as_wider(value, field.ty));
        }
        if let Some(decl) = tag {
            self.check_private_construction(node, decl);
        }
        let values = self.through_field_setters(tag, values);
        let record = Expr {
            kind: ExprKind::MakeRecord {
                tag,
                fields: values,
            },
            ty,
            span,
        };
        self.make(node, ExprKind::Block(Block { stmts }, Box::new(record)), ty)
    }

    /// Values written in one order and used in another -- a record's
    /// fields, kept in its type's order; named arguments, in the
    /// parameters' -- made to run in the order written. Each is given
    /// with its place in the order it's used in, and comes back with
    /// it. Where they are already in that order, they're left in place;
    /// otherwise every value whose running could be seen goes into a
    /// temporary first, in written order, and the place reads the
    /// temporary.
    fn evaluated_as_written(
        &mut self,
        written: Vec<(usize, Expr)>,
    ) -> (Vec<Stmt>, Vec<(usize, Expr)>) {
        let places: Vec<usize> = written
            .iter()
            .filter(|(_, value)| !settled(value))
            .map(|(at, _)| *at)
            .collect();
        if places.is_sorted() {
            return (Vec::new(), written);
        }
        let mut stmts = Vec::new();
        let placed = written
            .into_iter()
            .map(|(at, value)| {
                if settled(&value) {
                    return (at, value);
                }
                (at, self.temporary("written", value, &mut stmts))
            })
            .collect();
        (stmts, placed)
    }

    /// Values written in one order and used in another, each run in the
    /// order written before anything else is: what a record with
    /// defaults needs, since its defaults run after every field written.
    fn evaluated_first(&mut self, written: Vec<(usize, Expr)>) -> (Vec<Stmt>, Vec<(usize, Expr)>) {
        let mut stmts = Vec::new();
        let placed = written
            .into_iter()
            .map(|(at, value)| {
                if settled(&value) {
                    return (at, value);
                }
                (at, self.temporary("written", value, &mut stmts))
            })
            .collect();
        (stmts, placed)
    }

    /// `value` put in a new temporary by a statement added to `stmts`,
    /// and the read of it that stands for it.
    fn temporary(&mut self, name: &str, value: Expr, stmts: &mut Vec<Stmt>) -> Expr {
        let (ty, span) = (value.ty, value.span);
        let local = self.new_local(name, ty, false);
        stmts.push(Stmt::Let(local, value));
        Expr {
            kind: ExprKind::Local(local),
            ty,
            span,
        }
    }

    /// A value as a record's field: an explicit `Coerce` where the
    /// field's type is the wider one. A type that doesn't fit at all was
    /// reported where it was found, and stands as it is.
    fn as_wider(&mut self, value: Expr, ty: TypeId) -> Expr {
        if value.ty == ty || !self.sig.types.fits(value.ty, ty) {
            return value;
        }
        let span = value.span;
        Expr {
            kind: ExprKind::Coerce(Box::new(value)),
            ty,
            span,
        }
    }

    fn array(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let elements: Vec<SyntaxNode> = node.children().filter(|c| is_expr(c.kind())).collect();
        let expected_kind = expected.map(|e| self.sig.types.kind(e).clone());
        let item_expected = match expected_kind {
            Some(TypeKind::Array(item)) => Some(item),
            _ => None,
        };
        // The parts in the order they're written: an item, or a spread's
        // whole array.
        let mut values: Vec<(bool, Expr)> = Vec::new();
        let mut item_ty: Option<TypeId> = item_expected;
        for element in &elements {
            if element.kind() == SPREAD_EXPR {
                // The source is an array; its items join the ones the
                // literal writes out.
                let Some(source) = element.children().find(|c| is_expr(c.kind())) else {
                    continue;
                };
                let value = match item_expected {
                    Some(t) => {
                        let wanted = self.sig.types.array(t);
                        self.check(&source, wanted)
                    }
                    None => self.infer(&source),
                };
                match *self.sig.types.kind(value.ty) {
                    TypeKind::Array(inner) => {
                        item_ty = Some(match item_ty {
                            None => inner,
                            Some(previous) if previous == inner => previous,
                            Some(previous) => {
                                let widened = self.sig.types.widen(inner);
                                self.join(&source, previous, widened, Joined::Elements)
                            }
                        });
                    }
                    _ if !self.sig.types.involves_error(value.ty) => {
                        let file = self.file();
                        let found = self.sig.types.display(value.ty);
                        self.analysis
                            .diagnostics
                            .push(errors::spread_not_spreadable(
                                file,
                                trimmed_range(element),
                                &found,
                                false,
                            ));
                    }
                    _ => {}
                }
                values.push((true, value));
                continue;
            }
            let value = match (item_expected, item_ty) {
                (Some(t), _) => self.check(element, t),
                (None, Some(previous)) => {
                    let v = self.expr(element, Some(previous));
                    let widened = self.sig.types.widen(v.ty);
                    let joined = self.join(element, previous, widened, Joined::Elements);
                    item_ty = Some(joined);
                    v
                }
                (None, None) => {
                    let v = self.infer(element);
                    item_ty = Some(self.sig.types.widen(v.ty));
                    v
                }
            };
            values.push((false, value));
        }
        let item = item_ty.unwrap_or(self.sig.types.never);
        let ty = self.sig.types.array(item);
        if !values.iter().any(|(spread, _)| *spread) {
            let items = values.into_iter().map(|(_, value)| value).collect();
            return self.make(node, ExprKind::MakeArray(items), ty);
        }
        self.array_value(node, ty, item, values)
    }

    /// An array from a literal with a spread: an empty array, then every
    /// part added in the order it's written — a spread's items one by
    /// one, since how many there are is only known when it runs.
    fn array_value(
        &mut self,
        node: &SyntaxNode,
        ty: TypeId,
        item: TypeId,
        values: Vec<(bool, Expr)>,
    ) -> Expr {
        let file = self.file();
        let span = self.span(file, trimmed_range(node));
        let expr = |kind: ExprKind, ty: TypeId| Expr { kind, ty, span };
        let Some(push) = self
            .find_self_function(ty, "push")
            .and_then(|def| self.functions.get(&def).copied())
        else {
            // `push` is the standard library's, and it is always there.
            self.poison();
            return expr(ExprKind::Error, ty);
        };
        let (integer, boolean) = (self.sig.types.integer, self.sig.types.boolean);
        let out = self.new_local("items", ty, true);
        let mut stmts = vec![Stmt::Let(out, expr(ExprKind::MakeArray(Vec::new()), ty))];
        let zero = || {
            ExprKind::Const(Const::Int {
                negative: false,
                magnitude: 0,
            })
        };
        for (spread, value) in values {
            let items = expr(ExprKind::Local(out), ty);
            if !spread {
                let value = self.as_wider(value, item);
                stmts.push(Stmt::Expr(expr(
                    ExprKind::CallMutating {
                        callee: push,
                        place: Place::Local(out),
                        args: vec![items, value],
                    },
                    self.sig.types.void,
                )));
                continue;
            }
            // The source once, then its items by index: the same shape a
            // `for` loop over an array lowers to.
            let source_ty = value.ty;
            let source = self.new_local("spread", source_ty, false);
            let index = self.new_local("index", integer, true);
            stmts.push(Stmt::Let(source, value));
            stmts.push(Stmt::Let(index, expr(zero(), integer)));
            let length = expr(
                ExprKind::PrimOp(
                    PrimOp::Length,
                    vec![expr(ExprKind::Local(source), source_ty)],
                ),
                integer,
            );
            let done = expr(
                ExprKind::PrimOp(
                    PrimOp::GreaterEqual,
                    vec![expr(ExprKind::Local(index), integer), length],
                ),
                boolean,
            );
            let element_ty = match *self.sig.types.kind(source_ty) {
                TypeKind::Array(inner) => inner,
                _ => item,
            };
            let element = expr(
                ExprKind::PrimOp(
                    PrimOp::Element,
                    vec![
                        expr(ExprKind::Local(source), source_ty),
                        expr(ExprKind::Local(index), integer),
                    ],
                ),
                element_ty,
            );
            let element = self.as_wider(element, item);
            let step = expr(
                ExprKind::PrimOp(
                    PrimOp::Add,
                    vec![
                        expr(ExprKind::Local(index), integer),
                        expr(
                            ExprKind::Const(Const::Int {
                                negative: false,
                                magnitude: 1,
                            }),
                            integer,
                        ),
                    ],
                ),
                integer,
            );
            stmts.push(Stmt::Loop(Block {
                stmts: vec![
                    Stmt::If(
                        done,
                        Block {
                            stmts: vec![Stmt::Break],
                        },
                        Block::default(),
                    ),
                    Stmt::Expr(expr(
                        ExprKind::CallMutating {
                            callee: push,
                            place: Place::Local(out),
                            args: vec![items, element],
                        },
                        self.sig.types.void,
                    )),
                    Stmt::Assign(Place::Local(index), step),
                ],
            }));
        }
        self.make(
            node,
            ExprKind::Block(Block { stmts }, Box::new(expr(ExprKind::Local(out), ty))),
            ty,
        )
    }

    // ---- calls ----

    fn call(&mut self, node: &SyntaxNode, expected: Option<TypeId>) -> Expr {
        let Some(callee) = node.children().find(|c| is_expr(c.kind())) else {
            return self.error_expr(node);
        };
        let args: Vec<SyntaxNode> = node
            .children()
            .find(|c| c.kind() == ARG_LIST)
            .map(|list| list.children().filter(|c| is_expr(c.kind())).collect())
            .unwrap_or_default();
        let file = self.file();
        if callee.kind() == NAME_REF {
            match self
                .analysis
                .resolution(file, name_range(&callee).start)
                .cloned()
            {
                Some(Resolution::Def(def)) => {
                    let kind = self.analysis.def(def).kind.clone();
                    match kind {
                        DefKind::Function => return self.direct_call(node, def, &args, expected),
                        DefKind::Type => {
                            return self.construct(node, &callee, &args, expected);
                        }
                        _ => {}
                    }
                }
                Some(Resolution::Local { range, .. })
                    if self.sig.entries.contains_key(&(file, range.start)) =>
                {
                    return self.construct(node, &callee, &args, expected);
                }
                Some(Resolution::Builtin) => {
                    let name = name_text(&callee);
                    if name == "ok" {
                        return self.ok_call(node, &args, expected);
                    }
                    if name == "failure" {
                        return self.failure_call(node, &args, expected);
                    }
                    if name == "panic" && args.len() == 1 && args[0].kind() != NAMED_ARG {
                        let string = self.sig.types.string;
                        let message = self.check(&args[0], string);
                        let never = self.sig.types.never;
                        return self.make(node, ExprKind::Panic(Box::new(message), None), never);
                    }
                    if crate::builtins::TYPES.contains(&name.as_str()) {
                        return self.conversion(node, &name, &args, expected);
                    }
                    for arg in &args {
                        let value = match arg.kind() {
                            NAMED_ARG => arg
                                .children()
                                .filter(|c| is_expr(c.kind()))
                                .last()
                                .unwrap_or(arg.clone()),
                            _ => arg.clone(),
                        };
                        if value.kind() != TYPE_ARG_EXPR {
                            let _ = self.infer(&value);
                        }
                    }
                    return self.error_expr(node);
                }
                _ => {}
            }
        }
        if callee.kind() == FIELD_EXPR {
            return self.member_call(node, &callee, &args, expected);
        }
        // A call through a function value.
        let callee_value = self.infer(&callee);
        self.call_value(node, &callee, callee_value, &args)
    }

    fn direct_call(
        &mut self,
        node: &SyntaxNode,
        def: DefId,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        self.call_with(node, def, None, args, expected)
    }

    /// For a call to the standard library's `sort`: the item type, the
    /// part of it that has no order, and the first field that does, when
    /// the array cannot be sorted by the comparison the call supplies.
    ///
    /// `items.sort()` leaves the parameter to its default, and
    /// `items.sort(null)` writes that default out; both mean "order the
    /// items by themselves", which only numbers and strings can do. So
    /// does any comparison whose type allows `null`, which is the
    /// parameter's own declared type. Counting the arguments caught only
    /// the first of the three, and the other two type-checked and then
    /// trapped in the VM with "sorted items with no built-in order (a
    /// compiler bug)".
    ///
    /// This runs after the arguments are checked because it needs the
    /// comparison's own type, which is read back through the coercion to
    /// the parameter's type -- that coercion would otherwise make every
    /// comparison look nullable, since the parameter allows `null`.
    fn sorted_without_order(
        &mut self,
        callee: &crate::Def,
        name: &str,
        receiver_ty: Option<TypeId>,
        values: &[Option<Expr>],
    ) -> Option<(String, String, Option<String>)> {
        if name != "sort" || !self.program.info(callee.file).is_std {
            return None;
        }
        let TypeKind::Array(item) = *self.sig.types.kind(receiver_ty?) else {
            return None;
        };
        // The comparison is the one parameter after the receiver.
        let usable = match values.get(1) {
            // Left out, so the parameter's default `null` stands.
            Some(None) | None => false,
            Some(Some(comparison)) => {
                // Written as the parameter's type where it had to be
                // widened to fit, so the value's own type is inside.
                let ty = match &comparison.kind {
                    ExprKind::Coerce(inner) => inner.ty,
                    _ => comparison.ty,
                };
                let types = &self.sig.types;
                !types.members(ty).contains(&types.null)
            }
        };
        if usable {
            return None;
        }
        let part = self.sig.types.unorderable_part(item)?;
        // The fix compares by the first field that has an order.
        let fields = self.sig.types.fields(item).unwrap_or_default();
        let field = fields
            .iter()
            .find(|f| self.sig.types.unorderable_part(f.ty).is_none())
            .map(|f| f.name.clone());
        let (item, part) = (self.sig.types.display(item), self.sig.types.display(part));
        Some((item, part, field))
    }

    /// A call to a declared function; `receiver` is the value a `self`
    /// function is called on (its first argument), with its node and, for
    /// a `mutable self` function, the place it's written back to.
    fn call_with(
        &mut self,
        node: &SyntaxNode,
        def: DefId,
        receiver: Option<(Expr, SyntaxNode, Option<Place>)>,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let Some(function) = self.function_type(def) else {
            return self.error_expr(node);
        };
        let callee_def = self.analysis.def(def).clone();
        let declared = Some((callee_def.file, callee_def.name_range.clone()));
        let name = callee_def.name.clone();
        let here = Some((file, trimmed_range(node)));
        if self.translator_call_at != here
            && let Some(kind) = self.i18n_call(def)
        {
            let receiver_node = receiver.as_ref().map(|(_, node, _)| node.clone());
            let outer = std::mem::replace(&mut self.translator_call_at, here);
            let call = self.call_with(node, def, receiver, args, expected);
            self.translator_call_at = outer;
            return self.translator_call(kind, node, call, receiver_node.as_ref());
        }
        if receiver.is_none()
            && self.is_embed_file(def)
            && let Some(embedded) = self.embed_file(node, args, function.ret)
        {
            return embedded;
        }
        if receiver.is_none()
            && self.is_embed_files(def)
            && let Some(embedded) = self.embed_files(node, args, function.ret)
        {
            return embedded;
        }
        if name == "bytes.fromHex"
            && self.program.info(callee_def.file).is_std
            && let [literal] = args
            && literal.kind() == LITERAL
        {
            let text = literal.text().to_string();
            // An escape would put the quoted text and the value out of
            // step, so the span couldn't point at the character.
            if !text.contains('\\')
                && let Some(value) = string_value(text.trim())
            {
                let quoted = trimmed_range(literal);
                let inner = quoted.start + 1..quoted.end - 1;
                if let Some(lint) = crate::check_lints::hex_separators(file, inner, &value) {
                    self.analysis.lints.push(lint);
                }
            }
        }
        if name == "Database.configure"
            && self.program.info(callee_def.file).is_std
            && !self.program.info(file).is_std
            && let Some(literal) = args.first()
            && literal.kind() == LITERAL
            && !literal.text().to_string().contains('\\')
            && let Some(text) = string_value(literal.text().to_string().trim())
        {
            self.analysis.database_urls.push(crate::ClientDestination {
                text,
                file,
                range: trimmed_range(literal),
            });
        }
        // What each path argument is used for: `File.move` and
        // `File.copy` take two.
        let file_uses: &[crate::FileUse] = match name.as_str() {
            "FileReader.open" | "File.read" => &[crate::FileUse::Read],
            "FileWriter.open" | "File.write" => &[crate::FileUse::Write],
            "File.remove" => &[crate::FileUse::Remove],
            "File.inspect" => &[crate::FileUse::Inspect],
            "File.createFolder" | "File.createTemporaryFolder" => &[crate::FileUse::CreateFolder],
            "File.list" => &[crate::FileUse::List],
            "File.move" => &[crate::FileUse::Remove, crate::FileUse::Write],
            "File.copy" => &[crate::FileUse::Read, crate::FileUse::Write],
            _ => &[],
        };
        if !file_uses.is_empty()
            && self.program.info(callee_def.file).module == "@skate.io"
            && !self.program.info(file).is_std
        {
            for (literal, file_use) in args.iter().zip(file_uses) {
                if literal.kind() == LITERAL
                    && !literal.text().to_string().contains('\\')
                    && let Some(text) = string_value(literal.text().to_string().trim())
                {
                    self.analysis.file_paths.push((
                        crate::ClientDestination {
                            text,
                            file,
                            range: trimmed_range(literal),
                        },
                        *file_use,
                    ));
                }
            }
        }
        // A channel named `''` is refused every time it's configured, so
        // a literal one is refused here (decisions: *WebSockets and
        // pub/sub*, 22).
        if name == "Channel.configure"
            && self.program.info(callee_def.file).module == "@skate.channel"
            && let Some(literal) = args.get(1).map(|arg| {
                if arg.kind() == NAMED_ARG {
                    arg.children().last().unwrap_or_else(|| arg.clone())
                } else {
                    arg.clone()
                }
            })
            && literal.kind() == LITERAL
            && string_value(literal.text().to_string().trim()).is_some_and(|text| text.is_empty())
        {
            self.analysis
                .diagnostics
                .push(errors::empty_channel_name(file, trimmed_range(&literal)));
        }
        if name == "HttpClient.configure"
            && self.program.info(callee_def.file).is_std
            && !self.program.info(file).is_std
            && let Some(literal) = args.first()
            && literal.kind() == LITERAL
            && !literal.text().to_string().contains('\\')
            && let Some(text) = string_value(literal.text().to_string().trim())
        {
            self.analysis
                .client_destinations
                .push(crate::ClientDestination {
                    text,
                    file,
                    range: trimmed_range(literal),
                });
        }
        if name == "Command.configure"
            && self.program.info(callee_def.file).module == "@skate.command"
            && !self.program.info(file).is_std
            && let Some(literal) = args.first()
            && literal.kind() == LITERAL
            && !literal.text().to_string().contains('\\')
            && let Some(text) = string_value(literal.text().to_string().trim())
        {
            self.analysis
                .command_programs
                .push(crate::ClientDestination {
                    text,
                    file,
                    range: trimmed_range(literal),
                });
        }
        // A Redis server's host and port, without the user, password or
        // database the URL may also hold; a socket is a file, and any
        // other form the runtime's to refuse.
        if name == "Redis.configure"
            && self.program.info(callee_def.file).is_std
            && !self.program.info(file).is_std
            && let Some(literal) = args.first()
            && literal.kind() == LITERAL
            && !literal.text().to_string().contains('\\')
            && let Some(text) = string_value(literal.text().to_string().trim())
            && let Some((scheme, rest)) = text.split_once("://")
            && matches!(scheme, "redis" | "rediss")
        {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let host = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            self.analysis
                .client_destinations
                .push(crate::ClientDestination {
                    text: format!("{scheme}://{host}"),
                    file,
                    range: trimmed_range(literal),
                });
        }
        if name == "send"
            && matches!(&callee_def.kind, DefKind::SelfFunction { type_name, .. } if type_name == "HttpClient")
            && self.program.info(callee_def.file).is_std
            && let [request] = args
            && let Some(root) = self.handlers_request(request)
        {
            let client = receiver
                .as_ref()
                .map_or("client".to_string(), |(_, node, _)| node.text().to_string());
            self.analysis
                .lints
                .push(crate::check_lints::forwarded_request(
                    file,
                    trimmed_range(request),
                    &client,
                    &root,
                ));
        }
        let offset = usize::from(receiver.is_some());
        let signature = errors::Signature {
            named: true,
            declared: declared.clone(),
            ..self.signature(&name, &function.params[offset..], node)
        };
        // Match arguments to parameters: positional first, then by name.
        let mut slots: Vec<Option<SyntaxNode>> = vec![None; function.params.len()];
        let mut given_at: Vec<Option<Range<usize>>> = vec![None; function.params.len()];
        let mut ok = true;
        let mut positional = offset;
        // The parameters given values, in the order the values are
        // written: the receiver, then the arguments.
        let mut written: Vec<usize> = Vec::new();
        if let Some((_, receiver_node, _)) = &receiver {
            given_at[0] = Some(trimmed_range(receiver_node));
            written.push(0);
        }
        for arg in args {
            if arg.kind() == NAMED_ARG {
                let Some(key) = arg.children().find(|c| c.kind() == NAME_REF) else {
                    continue;
                };
                let key_name = name_text(&key);
                let value = arg.children().filter(|c| is_expr(c.kind())).last();
                match function.params.iter().position(|p| p.name == key_name) {
                    Some(i) => {
                        if let Some(first) = given_at[i].clone() {
                            self.analysis.diagnostics.push(errors::duplicate_argument(
                                file,
                                trimmed_range(arg),
                                &key_name,
                                first,
                            ));
                            ok = false;
                        } else {
                            slots[i] = value;
                            given_at[i] = Some(trimmed_range(arg));
                            written.push(i);
                        }
                    }
                    None => {
                        let params: Vec<String> =
                            function.params.iter().map(|p| p.name.clone()).collect();
                        let similar = params.iter().find(|p| close_enough(p, &key_name)).cloned();
                        self.analysis.diagnostics.push(errors::unknown_argument(
                            file,
                            name_range(&key),
                            &name,
                            &key_name,
                            similar.as_deref(),
                            &params,
                        ));
                        ok = false;
                    }
                }
                continue;
            }
            if positional >= function.params.len() {
                self.analysis.diagnostics.push(errors::arity(
                    file,
                    trimmed_range(arg),
                    &signature,
                    args.iter().filter(|a| a.kind() != NAMED_ARG).count(),
                    &[],
                ));
                ok = false;
                break;
            }
            slots[positional] = Some(arg.clone());
            given_at[positional] = Some(trimmed_range(arg));
            written.push(positional);
            positional += 1;
        }
        if ok && self.missing_type_argument(node, &function, &slots, &name) {
            return self.error_expr(node);
        }
        let missing: Vec<usize> = (offset..function.params.len())
            .filter(|&i| {
                slots[i].is_none() && !function.params[i].has_default && given_at[i].is_none()
            })
            .map(|i| i - offset)
            .collect();
        // A channel's `subscribe` without `onMissed`: the fix writes the
        // one that does nothing, where a reader can see the choice
        // (decisions: *WebSockets and pub/sub*, 24).
        let missed_left_out = name == "subscribe"
            && self.program.info(callee_def.file).module == "@skate.channel"
            && missing
                .iter()
                .all(|&i| function.params[i + offset].name == "onMissed");
        if !missing.is_empty() && missed_left_out {
            let close = node
                .children()
                .find(|c| c.kind() == ARG_LIST)
                .and_then(|list| list.last_token())
                .filter(|token| token.text() == ")")
                .map(|token| usize::from(token.text_range().start()));
            self.analysis.diagnostics.push(errors::no_on_missed(
                file,
                trimmed_range(node),
                close,
                !args.is_empty(),
            ));
            ok = false;
        } else if !missing.is_empty() {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &signature,
                args.iter().filter(|a| a.kind() != NAMED_ARG).count(),
                &missing,
            ));
            ok = false;
        }
        if !ok {
            for slot in slots.iter().flatten() {
                if slot.kind() != LAMBDA_EXPR {
                    let _ = self.infer(slot);
                }
            }
            return self.error_expr(node);
        }
        // Type variables: inferred from the non-lambda arguments, then
        // the lambdas are checked against the result.
        let vars = self.sig.functions[&def].vars.clone();
        let mut bound: HashMap<TypeParamId, TypeId> = HashMap::new();
        // A `$Row: type` parameter left out is its default, as if
        // written (`Routes.create()` passes `type {}`). One with a
        // mistake in it was reported where it's declared.
        for (i, param) in function.params.iter().enumerate() {
            if let TypeKind::TypeArg(var) = *self.sig.types.kind(param.ty)
                && param.has_default
                && slots.get(i).is_some_and(Option::is_none)
            {
                let Some(ty) = self.type_default(def, i) else {
                    return self.error_expr(node);
                };
                bound.insert(var, ty);
            }
        }
        let mut values: Vec<Option<Expr>> = vec![None; slots.len()];
        // An argument whose own type has an error in it, before it was
        // fitted to its parameter: a function whose missing annotations
        // were reported can't fix a variable, and isn't why.
        let mut erroneous_argument = false;
        let mut mutating = None;
        let receiver_ty = receiver.as_ref().map(|(value, _, _)| value.ty);
        let receiver_syntax = receiver.as_ref().map(|(_, node, _)| node.clone());
        // `cache.sendPipeline(Type, { name: command, … })`: the commands
        // named in a record written in the call, which is lowered to
        // `sendNamedPipeline` with the names beside the commands.
        let pipeline = name == "sendPipeline"
            && matches!(&callee_def.kind, DefKind::SelfFunction { type_name, .. } if type_name == "Redis")
            && self.program.info(callee_def.file).module == "@skate.redis";
        let mut named_commands: Option<redis::NamedCommands> = None;
        if let Some((value, receiver_node, place)) = receiver {
            let param_ty = function.params[0].ty;
            if self.mentions_vars(param_ty, &vars) {
                let actual = self.sig.types.widen(value.ty);
                self.bind(param_ty, actual, &mut bound);
            }
            let wanted = self.sig.types.substitute(param_ty, &bound);
            values[0] = Some(self.coerce(value, wanted, &receiver_node));
            mutating = place;
        }
        // Arguments in the old order, the context first.
        if !self.program.info(file).is_std {
            let params: Vec<FnParam> = function.params[offset..]
                .iter()
                .map(|p| FnParam {
                    ty: self.sig.types.substitute(p.ty, &bound),
                    ..p.clone()
                })
                .collect();
            if self.context_first_call(&name, &params, args) {
                return self.error_expr(node);
            }
        }
        for phase in [false, true] {
            if phase {
                // Before the lambdas: a variable only an omitted default
                // fixes, so a lambda's unannotated parameters take it.
                self.bind_omitted_defaults(def, &function, &slots, &vars, &mut bound, true);
            }
            for (i, slot) in slots.iter().enumerate() {
                let Some(arg) = slot else { continue };
                // A lambda, or a generic function passed bare, waits until
                // the other arguments have fixed what they can: both take
                // their types from what's wanted.
                let deferred = arg.kind() == LAMBDA_EXPR || self.generic_function_ref(arg);
                if deferred != phase {
                    continue;
                }
                let param_ty = function.params[i].ty;
                if let TypeKind::TypeArg(var) = *self.sig.types.kind(param_ty) {
                    let Some(value) = self.type_argument(arg, var, &function.params[i].name, &name)
                    else {
                        return self.error_expr(node);
                    };
                    if let ExprKind::TypeArg(ty) = value.kind {
                        bound.insert(var, ty);
                    }
                    values[i] = Some(value);
                    continue;
                }
                if self.is_type_argument(arg) {
                    self.type_for_value(arg, &function.params[i].name, &name);
                    return self.error_expr(node);
                }
                // What the replies are read as, given before the commands.
                let replies = match values.get(1).and_then(Option::as_ref) {
                    Some(Expr {
                        kind: ExprKind::TypeArg(ty),
                        ..
                    }) if pipeline => Some(*ty),
                    _ => None,
                };
                if pipeline && i == 2 && arg.kind() == OBJECT_EXPR {
                    let (value, named) = self.named_commands(arg, replies);
                    if named.names.is_empty() {
                        return self.error_expr(node);
                    }
                    named_commands = Some(named);
                    values[i] = Some(value);
                    continue;
                }
                let wanted = self.sig.types.substitute(param_ty, &bound);
                if pipeline && i == 2 && arg.kind() != ARRAY_EXPR {
                    let value = self.infer(arg);
                    if self.named_commands_stored(arg, value.ty, replies) {
                        return self.error_expr(node);
                    }
                    values[i] = Some(self.coerce(value, wanted, arg));
                    continue;
                }
                let next = (arg.parent().is_some_and(|p| p.kind() != NAMED_ARG)
                    && given_at.get(i + 1).is_some_and(Option::is_none))
                .then(|| self.sig.types.substitute(function.params[i + 1].ty, &bound));
                let origin = Origin::Argument {
                    function: name.clone(),
                    param: function.params[i].name.clone(),
                    std: self.program.info(callee_def.file).is_std,
                    owner: match &callee_def.kind {
                        DefKind::SelfFunction { type_name, .. } => Some(type_name.clone()),
                        _ => None,
                    },
                    declared: self.param_range(&callee_def, i),
                    next,
                };
                let value = if vars.is_empty() || !self.mentions_vars(wanted, &vars) {
                    self.expecting(wanted, origin, |c| c.check(arg, wanted))
                } else {
                    // Variables not yet known can't guide an argument's
                    // own inference (`[1, 2]` for `$Item[]`); a lambda
                    // still gets its parameter types from what's bound.
                    let value = if phase && arg.kind() != LAMBDA_EXPR {
                        // A generic function takes what's known (`$Item`
                        // of `map`) and gives back the rest (`$Result`).
                        self.expr(arg, Some(wanted))
                    } else if phase {
                        // What the lambda returns is worked out from its
                        // body when it shows a variable (`$Result` of
                        // `map`).
                        let lambda_type = self.infer_unbound_return(wanted, &vars, &bound);
                        self.expr(arg, Some(lambda_type))
                    } else {
                        self.infer(arg)
                    };
                    let actual = self.sig.types.widen(value.ty);
                    erroneous_argument |= self.sig.types.involves_error(actual);
                    self.bind(wanted, actual, &mut bound);
                    let wanted = self.sig.types.substitute(param_ty, &bound);
                    self.expecting(wanted, origin, |c| c.coerce(value, wanted, arg))
                };
                values[i] = Some(value);
            }
        }
        // Sorting without a usable comparison orders numbers and
        // strings only, and the comparison has to be checked before this
        // can be told: see `sorted_without_order`.
        if let Some((item, part, field)) =
            self.sorted_without_order(&callee_def, &name, receiver_ty, &values)
        {
            let comparison = slots.get(1).and_then(Option::as_ref).map(trimmed_range);
            self.analysis.diagnostics.push(errors::sort_unorderable(
                file,
                trimmed_range(node),
                &item,
                &part,
                field.as_deref(),
                comparison,
            ));
            return self.error_expr(node);
        }
        // What's still open after the lambdas, from the defaults: a
        // lambda that could have shown a variable and didn't.
        self.bind_omitted_defaults(def, &function, &slots, &vars, &mut bound, false);
        // A variable only the expected type determines.
        let ret_generic = self.sig.types.substitute(function.ret, &bound);
        if let Some(expected) = expected
            && self.mentions_vars(ret_generic, &vars)
        {
            self.bind(ret_generic, expected, &mut bound);
        }
        // Last, a variable not inferred from the call, from the default
        // its place in the result's type has.
        self.bind_result_defaults(&function, &vars, &mut bound);
        for &var in &vars {
            let param_ty = self.sig.types.intern(TypeKind::Param(var));
            // A variable only the return type mentions is reported where
            // the function is declared.
            let used = function
                .params
                .iter()
                .any(|p| self.mentions(p.ty, param_ty));
            let unknown = match bound.get(&var) {
                None => true,
                // Bound only to itself, by an unannotated lambda.
                Some(&ty) => self.mentions_param(ty, var),
            };
            // An argument that couldn't be checked (an unknown name,
            // already reported) is why the variable wasn't inferred.
            let file_now = self.file();
            let argument_failed = erroneous_argument
                || values
                    .iter()
                    .flatten()
                    .any(|value| self.sig.types.involves_error(value.ty))
                || slots.iter().flatten().any(|slot| {
                    slot.kind() == NAME_REF
                        && self
                            .analysis
                            .resolution(file_now, name_range(slot).start)
                            .is_none()
                });
            if used && unknown && argument_failed {
                return self.error_expr(node);
            }
            if used && unknown {
                if let Some(lambda) =
                    self.unannotated_lambda_param(&function.params, &slots, var, &bound)
                {
                    self.analysis
                        .diagnostics
                        .push(errors::cannot_infer_lambda_param(file, &name, lambda));
                    return self.error_expr(node);
                }
                let var_name = self.sig.types.display(param_ty);
                self.analysis.diagnostics.push(errors::cannot_infer(
                    file,
                    trimmed_range(node),
                    &var_name,
                    &name,
                ));
                return self.error_expr(node);
            }
        }
        for &var in &vars {
            let Some(&actual) = bound.get(&var) else {
                continue;
            };
            if let Some(problem) = self.unsatisfied(var, actual, def) {
                let param_ty = self.sig.types.intern(TypeKind::Param(var));
                let (var_name, shown) = (
                    self.sig.types.display(param_ty),
                    self.sig.types.display(actual),
                );
                let constraint = self
                    .sig
                    .types
                    .bounds
                    .get(&var)
                    .map(|&b| self.sig.types.display(b))
                    .unwrap_or_default();
                self.analysis.diagnostics.push(errors::unsatisfied(
                    file,
                    trimmed_range(node),
                    &shown,
                    &var_name,
                    &constraint,
                    &problem,
                    &name,
                ));
                return self.error_expr(node);
            }
            if let Some(refused) = self.not_a_variable(actual, def) {
                self.analysis.diagnostics.push(errors::not_a_variable(
                    file,
                    args.first()
                        .map_or_else(|| trimmed_range(node), trimmed_range),
                    refused,
                ));
                return self.error_expr(node);
            }
            self.note_profile_decode(actual, def, file, args.first());
        }
        // A route pattern written as a literal, checked now rather than
        // when the program loads.
        // `add` is `Routes`' only: a group's `add` takes a group's name.
        let routes = matches!(&callee_def.kind, DefKind::SelfFunction { type_name, .. } if type_name == "Routes");
        if (matches!(name.as_str(), "Route.create" | "Request.create")
            || (routes && matches!(name.as_str(), "add" | "addFile")))
            && self.program.info(callee_def.file).module == "@skate.http"
        {
            let params = vars
                .iter()
                .find(|&&var| {
                    let ty = self.sig.types.intern(TypeKind::Param(var));
                    self.sig.types.display(ty) == "$Params"
                })
                .and_then(|var| bound.get(var).copied());
            self.check_route_call(&name, &slots, params);
        }
        // `file.toHashedPath(prefix)`: its prefix and the file's name.
        if name == "toHashedPath"
            && matches!(&callee_def.kind, DefKind::SelfFunction { type_name, .. } if type_name == "EmbeddedFile")
            && self.program.info(callee_def.file).module == "@skate.embed"
            && let Some(receiver_node) = &receiver_syntax
        {
            self.check_hashed_path_call(receiver_node, &slots);
        }
        // `response.setFile(file, request)`: E0693 as for `addFile`.
        if name == "setFile"
            && matches!(&callee_def.kind, DefKind::SelfFunction { type_name, .. } if type_name == "Response")
            && self.program.info(callee_def.file).module == "@skate.http"
        {
            self.check_file_type("setFile", &slots);
        }
        if routes
            && name == "addRoutes"
            && self.program.info(callee_def.file).module == "@skate.http"
        {
            self.check_group_call(node, &slots);
        }
        if routes
            && name == "addFiles"
            && self.program.info(callee_def.file).module == "@skate.http"
        {
            self.check_files_call(&slots);
        }
        if pipeline {
            let replies = vars
                .iter()
                .find(|&&var| {
                    let ty = self.sig.types.intern(TypeKind::Param(var));
                    self.sig.types.display(ty) == "$Replies"
                })
                .and_then(|var| bound.get(var).copied());
            self.check_pipeline_call(&slots, replies, named_commands.as_ref());
        }
        // Where a close's code is among the arguments, `self` first.
        let close_code_at = match (
            name.as_str(),
            &callee_def.kind,
            self.program.info(callee_def.file).module.as_str(),
        ) {
            ("close", DefKind::SelfFunction { type_name, .. }, "@skate.http.websocket")
                if type_name == "WebSocket" =>
            {
                Some(1)
            }
            ("close", DefKind::SelfFunction { type_name, .. }, "@skate.test")
                if type_name == "WebSocketClient" =>
            {
                Some(1)
            }
            ("close", DefKind::SelfFunction { type_name, .. }, "@skate.http.groups")
                if type_name == "ConnectionGroups" =>
            {
                Some(2)
            }
            ("closeAll", DefKind::SelfFunction { type_name, .. }, "@skate.http.groups")
                if type_name == "ConnectionGroups" =>
            {
                Some(1)
            }
            _ => None,
        };
        if let Some(code_at) = close_code_at {
            self.check_close_call(&slots, code_at);
        }
        let ret = self.sig.types.substitute(function.ret, &bound);
        // The arguments run in the order they're written, whatever the
        // parameters' order. Any left out then take their defaults, in
        // the parameters' order: a call to the default's function with
        // the earlier arguments, so each argument goes into a temporary
        // first and is evaluated once.
        let written: Vec<(usize, Expr)> = written
            .into_iter()
            .chain(0..values.len())
            .filter_map(|i| values[i].take().map(|value| (i, value)))
            .collect();
        let mut temps: Vec<Stmt> = Vec::new();
        let mut final_args: Vec<Expr> = Vec::new();
        if written.len() == values.len() {
            let (stmts, mut placed) = self.evaluated_as_written(written);
            placed.sort_by_key(|(i, _)| *i);
            temps = stmts;
            final_args = placed.into_iter().map(|(_, value)| value).collect();
        } else {
            // What the defaults' functions are given: each argument in
            // its temporary. The call itself is given a type as written,
            // which the compiler reads to make the callee for that type;
            // from a temporary it reached the generic one, which can't
            // use the type when it runs.
            let mut defaults_args: Vec<Expr> = Vec::new();
            let mut held: Vec<Option<(Expr, Expr)>> = vec![None; values.len()];
            for (i, value) in written {
                let read = self.temporary(&format!("arg{i}"), value.clone(), &mut temps);
                held[i] = Some(match value.kind {
                    ExprKind::TypeArg(_) => (value, read),
                    _ => (read.clone(), read),
                });
            }
            for (i, read) in held.into_iter().enumerate() {
                if let Some((given, read)) = read {
                    final_args.push(given);
                    defaults_args.push(read);
                    continue;
                }
                if let TypeKind::TypeArg(var) = *self.sig.types.kind(function.params[i].ty) {
                    let ty = bound.get(&var).copied().unwrap_or(self.sig.types.error);
                    let span = self.span(file, trimmed_range(node));
                    let value = Expr {
                        kind: ExprKind::TypeArg(ty),
                        ty,
                        span,
                    };
                    defaults_args.push(self.temporary(
                        &format!("arg{i}"),
                        value.clone(),
                        &mut temps,
                    ));
                    final_args.push(value);
                    continue;
                }
                let value = match self.default_function(def, i) {
                    Some(default) => {
                        let ty = self.sig.types.substitute(function.params[i].ty, &bound);
                        // A generic parameter's default has its own type,
                        // which has to fit what this call bound.
                        // One that uses an earlier parameter has that
                        // one's type in this call: `$First` is the type of
                        // the `first` given.
                        let default_ty = self.functions_ret(default);
                        let default_ty = self.sig.types.substitute(default_ty, &bound);
                        if !self.sig.types.params_in(function.params[i].ty).is_empty()
                            && !self.sig.types.fits(default_ty, ty)
                            && !self.sig.types.involves_error(ty)
                        {
                            let (have, want) = (
                                self.sig.types.display(default_ty),
                                self.sig.types.display(ty),
                            );
                            let diagnostic = match self.dispatch_written(node, &callee_def, &name) {
                                Some((routes, written)) => errors::dispatch_without_context(
                                    file,
                                    trimmed_range(node),
                                    &routes,
                                    &written,
                                    &want,
                                ),
                                None => errors::default_doesnt_fit(
                                    file,
                                    trimmed_range(node),
                                    &name,
                                    &function.params[i].name,
                                    &have,
                                    &want,
                                ),
                            };
                            self.analysis.diagnostics.push(diagnostic);
                        }
                        let span = self.span(file, trimmed_range(node));
                        Expr {
                            kind: ExprKind::Call {
                                callee: default,
                                args: defaults_args.clone(),
                            },
                            ty,
                            span,
                        }
                    }
                    None => self.error_expr(node),
                };
                let read = self.temporary(&format!("arg{i}"), value, &mut temps);
                final_args.push(read.clone());
                defaults_args.push(read);
            }
        }
        // The type of each value a native writes out, after the
        // arguments the program wrote: see `wire_types`. The callee's
        // own parameter list gets the same entries, so the two agree on
        // how many arguments arrive.
        if self.is_native(&callee_def) {
            for var in self.wire_types(&function, &vars) {
                let ty = bound.get(&var).copied().unwrap_or(self.sig.types.error);
                let arg = self.make(node, ExprKind::TypeArg(ty), ty);
                final_args.push(arg);
            }
        } else {
            // A Skate function that needs a type when it runs gets it as
            // a hidden argument, from what the call bound it to.
            for var in self.sig.functions[&def].hidden.clone() {
                let ty = bound.get(&var).copied().unwrap_or(self.sig.types.error);
                self.check_type_available(node, ty);
                let arg = self.make(node, ExprKind::TypeArg(ty), ty);
                final_args.push(arg);
            }
        }
        let mut fid = self.functions[&def];
        // Named commands go to `sendNamedPipeline`, their names after
        // the commands: `(cache, Type, commands, names, atomic)`.
        if let Some(named) = &named_commands {
            let Some(named_fid) = self.redis_function("sendNamedPipeline") else {
                return self.error_expr(node);
            };
            let names: Vec<Expr> = named
                .names
                .iter()
                .map(|(name, _)| {
                    let span = self.span(file, trimmed_range(node));
                    self.string_const(name.clone(), span)
                })
                .collect();
            let string = self.sig.types.string;
            let array = self.sig.types.intern(TypeKind::Array(string));
            let names = self.make(node, ExprKind::MakeArray(names), array);
            final_args.insert(3, names);
            fid = named_fid;
        }
        let kind = match mutating {
            Some(place) => ExprKind::CallMutating {
                callee: fid,
                place,
                args: final_args,
            },
            None => ExprKind::Call {
                callee: fid,
                args: final_args,
            },
        };
        let call = self.make(node, kind, ret);
        if temps.is_empty() {
            return call;
        }
        let span = call.span;
        Expr {
            kind: ExprKind::Block(Block { stmts: temps }, Box::new(call)),
            ty: ret,
            span,
        }
    }

    /// The type of a parameter's default, inferred in the callee's file
    /// with no expected type, for binding a type variable only the
    /// default fixes. Defaults holding a lambda aren't inferred here (a
    /// lambda would be lowered as a stray function); their variables are
    /// left to the other arguments, as before.
    fn default_type(
        &mut self,
        def: DefId,
        index: usize,
        bound: &HashMap<TypeParamId, TypeId>,
    ) -> Option<TypeId> {
        let callee = self.analysis.def(def).clone();
        let decl = self.decl(&callee)?;
        let lambda = decl.children().find(|c| c.kind() == LAMBDA_EXPR)?;
        let list = lambda.children().find(|c| c.kind() == PARAM_LIST)?;
        let params: Vec<SyntaxNode> = list.children().filter(|c| c.kind() == PARAM).collect();
        let default = params
            .get(index)?
            .children()
            .find(|c| c.kind() == DEFAULT)?
            .children()
            .find(|c| is_expr(c.kind()))?;
        if default.descendants().any(|d| d.kind() == LAMBDA_EXPR) {
            return None;
        }
        let function = self.function_type(def)?;
        let saved = std::mem::take(&mut self.frames);
        let outer_narrowing = std::mem::take(&mut self.narrowed);
        let diagnostics = self.analysis.diagnostics.len();
        self.frames.push(Frame {
            file: callee.file,
            name: format!(
                "{}#default-type.{}",
                callee.name, function.params[index].name
            ),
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
        for (i, param) in params.iter().take(index).enumerate() {
            let name = param
                .children()
                .find(|c| c.kind().is_declaration_pattern())
                .and_then(|p| p.children().find(|c| c.kind() == NAME));
            // An earlier parameter is what the call gave it: `$Other`
            // in `(first: $Item, second: $Other = first)` is the type of
            // the `first` given.
            let ty = self.sig.types.substitute(function.params[i].ty, bound);
            let local = self.new_local(&function.params[i].name, ty, false);
            if let Some(name) = name {
                self.bind_name(&name, local);
            }
        }
        let ty = self.infer(&default).ty;
        self.frames.pop();
        self.narrowed = outer_narrowing;
        self.frames = saved;
        // Inferring only: the default is checked, and reports, when it's
        // lowered.
        self.analysis.diagnostics.truncate(diagnostics);
        (!self.sig.types.involves_error(ty)).then_some(ty)
    }

    /// For a call to `Router`'s `dispatch`, the routes as written and the
    /// arguments given, for the message when the context is left out.
    fn dispatch_written(
        &self,
        node: &SyntaxNode,
        callee: &crate::Def,
        name: &str,
    ) -> Option<(String, Vec<String>)> {
        let on_routes = matches!(&callee.kind, DefKind::SelfFunction { type_name, .. } if type_name == "Router");
        if !on_routes
            || name != "dispatch"
            || self.program.info(callee.file).module != "@skate.http"
        {
            return None;
        }
        let (base, _) = routes::method_parts(node)?;
        let written = node
            .children()
            .find(|c| c.kind() == ARG_LIST)?
            .children()
            .filter(|c| is_expr(c.kind()) || c.kind() == NAMED_ARG)
            .map(|arg| arg.text().to_string().trim().to_string())
            .collect();
        Some((base.text().to_string().trim().to_string(), written))
    }

    /// The function computing a parameter's default from the earlier
    /// parameters, lowered in the callee's file the first time it's used.
    fn default_function(&mut self, def: DefId, index: usize) -> Option<FunctionId> {
        if let Some(&id) = self.defaults.get(&(def, index)) {
            return Some(id);
        }
        let callee = self.analysis.def(def).clone();
        let decl = self.decl(&callee)?;
        let lambda = decl.children().find(|c| c.kind() == LAMBDA_EXPR)?;
        let function = self.function_type(def)?;
        let list = lambda.children().find(|c| c.kind() == PARAM_LIST)?;
        let params: Vec<SyntaxNode> = list.children().filter(|c| c.kind() == PARAM).collect();
        let default = params
            .get(index)?
            .children()
            .find(|c| c.kind() == DEFAULT)?
            .children()
            .find(|c| is_expr(c.kind()))?;
        let saved = std::mem::take(&mut self.frames);
        let vars = TypeVars {
            names: HashMap::new(),
            open: false,
            owner: None,
        };
        // This is another body, so what tests narrowed at the place it was
        // reached from doesn't hold in it.
        let outer_narrowing = std::mem::take(&mut self.narrowed);
        self.frames.push(Frame {
            file: callee.file,
            name: format!("{}#default.{}", callee.name, function.params[index].name),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret: Some(function.params[index].ty),
            returned: Vec::new(),
            vars,
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: false,
            def: None,
            poisoned: false,
            lambdas: 0,
            ret_at: None,
            expecting: None,
        });
        let mut ids = Vec::new();
        for (i, param) in params.iter().take(index).enumerate() {
            let name = param
                .children()
                .find(|c| c.kind().is_declaration_pattern())
                .and_then(|p| p.children().find(|c| c.kind() == NAME));
            let local = self.new_local(&function.params[i].name, function.params[i].ty, false);
            if let Some(name) = name {
                self.bind_name(&name, local);
            }
            ids.push(local);
        }
        // A default for a parameter whose type is generic is a value of
        // its own type (`{}` for `item: $Item = {}`): the call binds the
        // variable from it, or checks it fits what the other arguments
        // bound.
        let generic = !self
            .sig
            .types
            .params_in(function.params[index].ty)
            .is_empty();
        let value = if generic {
            self.infer(&default)
        } else {
            self.check(&default, function.params[index].ty)
        };
        let ret = if generic {
            value.ty
        } else {
            function.params[index].ty
        };
        let frame = self.frames.pop().expect("pushed above");
        self.narrowed = outer_narrowing;
        self.frames = saved;
        let id = self.add_function(Function {
            name: frame.name,
            file: callee.file,
            def: None,
            params: ids,
            locals: frame.locals,
            captures: Vec::new(),
            ret,
            body: Block {
                stmts: vec![Stmt::Return(Some(value))],
            },
            native: false,
            poisoned: frame.poisoned,
        });
        self.defaults.insert((def, index), id);
        Some(id)
    }

    /// What a lowered function returns.
    fn functions_ret(&self, id: FunctionId) -> TypeId {
        self.module.functions[id.0 as usize].ret
    }

    fn mentions_vars(&self, ty: TypeId, vars: &[TypeParamId]) -> bool {
        vars.iter().any(|&v| {
            self.sig
                .types
                .members(ty)
                .iter()
                .any(|&m| self.mentions_param(m, v))
        })
    }

    fn mentions(&self, ty: TypeId, param: TypeId) -> bool {
        match self.sig.types.kind(param) {
            TypeKind::Param(p) => self.mentions_param(ty, *p),
            _ => false,
        }
    }

    /// Refuses a type argument naming a type variable the function being
    /// checked won't have when it runs: one that's neither a `$X: type`
    /// parameter nor written as a type argument in its body (which makes
    /// it a hidden one, see `Signature::hidden`). Without this the check
    /// passed and the program failed when the type was needed (E0354).
    pub(super) fn check_type_available(&mut self, node: &SyntaxNode, ty: TypeId) {
        if self.sig.types.involves_error(ty) {
            return;
        }
        let in_scope: Vec<TypeParamId> = self
            .frames
            .iter()
            .flat_map(|f| f.vars.names.values().copied())
            .collect();
        let def = self.frames.iter().rev().find_map(|f| f.def);
        let available: Vec<TypeParamId> = def
            .and_then(|def| self.sig.functions.get(&def))
            .map(|sig| {
                sig.vars
                    .iter()
                    .copied()
                    .filter(|v| self.sig.types.type_args.contains(v) || sig.hidden.contains(v))
                    .collect()
            })
            .unwrap_or_default();
        let Some(missing) = in_scope
            .into_iter()
            .find(|&v| !available.contains(&v) && self.mentions_param(ty, v))
        else {
            return;
        };
        let shown = self.sig.types.intern(TypeKind::Param(missing));
        let var = self.sig.types.display(shown);
        let function = self
            .frames
            .iter()
            .rev()
            .find(|f| f.def.is_some())
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let file = self.file();
        self.analysis.diagnostics.push(errors::type_not_available(
            file,
            trimmed_range(node),
            &var,
            &function,
        ));
        self.poison();
    }

    /// The lambda parameter whose annotation would have said what `var`
    /// is, when the lambda leaves it out: `request` in `add('GET', '/',
    /// (request, response, context) => …)`, whose `Request<$Params>`
    /// is the only place `$Params` appears. With the annotation to
    /// suggest when the variable has a default there (`Request`, for
    /// `Request<$Params = {}>`), so the fix is code that checks.
    fn unannotated_lambda_param(
        &mut self,
        params: &[FnParam],
        slots: &[Option<SyntaxNode>],
        var: TypeParamId,
        bound: &HashMap<TypeParamId, TypeId>,
    ) -> Option<errors::LambdaParam> {
        let var_ty = self.sig.types.intern(TypeKind::Param(var));
        for (param, slot) in params.iter().zip(slots) {
            let Some(lambda) = slot.as_ref().filter(|s| s.kind() == LAMBDA_EXPR) else {
                continue;
            };
            let TypeKind::Function(wanted) = self.sig.types.kind(param.ty).clone() else {
                continue;
            };
            let written: Vec<SyntaxNode> = lambda
                .children()
                .find(|c| c.kind() == PARAM_LIST)
                .map(|list| list.children().filter(|c| c.kind() == PARAM).collect())
                .unwrap_or_default();
            for (wanted, written) in wanted.params.iter().zip(&written) {
                if !self.mentions(wanted.ty, var_ty)
                    || written.children().any(|c| c.kind() == TYPE_ANNOTATION)
                {
                    continue;
                }
                let Some(pattern) = written
                    .children()
                    .find(|c| c.kind().is_declaration_pattern())
                else {
                    continue;
                };
                let annotation = self.defaulted(wanted.ty, var, bound);
                return Some(errors::LambdaParam {
                    name: crate::collect::spelled(&pattern),
                    at: trimmed_range(&pattern),
                    annotation,
                });
            }
        }
        None
    }

    /// A variable only an omitted parameter's default determines:
    /// `wrap('a')` for `(label: string, item: $Item = {})` takes `$Item`
    /// from `{}`. Arguments given always win, so before the lambdas are
    /// checked (`before_lambdas`) a variable is left to any lambda or bare
    /// generic function that can fix it: one whose annotated parameter or
    /// result mentions it. A lambda whose parameters say nothing about it
    /// (`Application.create(onRequest = (request, response) =>
    /// …)`) takes it from the default instead.
    fn bind_omitted_defaults(
        &mut self,
        def: DefId,
        function: &FnType,
        slots: &[Option<SyntaxNode>],
        vars: &[TypeParamId],
        bound: &mut HashMap<TypeParamId, TypeId>,
        before_lambdas: bool,
    ) {
        for (i, param) in function.params.iter().enumerate() {
            if slots.get(i).is_some_and(|slot| slot.is_some())
                || !param.has_default
                || matches!(self.sig.types.kind(param.ty), TypeKind::TypeArg(_))
            {
                continue;
            }
            if !self.mentions_vars(param.ty, vars) {
                continue;
            }
            let mut open: Vec<TypeParamId> = vars
                .iter()
                .copied()
                .filter(|&v| self.mentions_param(param.ty, v) && !bound.contains_key(&v))
                .collect();
            if before_lambdas {
                open.retain(|&v| {
                    !function.params.iter().zip(slots).any(|(other, slot)| {
                        slot.as_ref().is_some_and(|arg| {
                            (arg.kind() == LAMBDA_EXPR || self.generic_function_ref(arg))
                                && self.argument_fixes(arg, other.ty, v)
                        })
                    })
                });
            }
            if open.is_empty() {
                continue;
            }
            if let Some(default_ty) = self.default_type(def, i, bound) {
                // Only the open variables: what's bound already stays,
                // and one the default leaves open (an earlier parameter
                // nothing fixed) stays open.
                let mut found = HashMap::new();
                self.bind(param.ty, default_ty, &mut found);
                for v in open {
                    if let Some(&ty) = found.get(&v)
                        && self.sig.types.param_inside(ty).is_none()
                    {
                        bound.insert(v, ty);
                    }
                }
            }
        }
    }

    /// A variable that can't be inferred from the call (no argument, no
    /// left-out parameter's default, not the type the result is expected
    /// to have), standing for a type variable with a default in the
    /// function's result type, takes that default:
    /// `WebSocketHandler.create(onTextMessage = echo)`, where `echo`
    /// leaves off the context, makes `$Context` the `{}` that
    /// `WebSocketHandler<$Context = {}, …>` gives it. One bound to itself
    /// by a lambda's unannotated parameter isn't open: that parameter
    /// still needs its type written.
    fn bind_result_defaults(
        &mut self,
        function: &FnType,
        vars: &[TypeParamId],
        bound: &mut HashMap<TypeParamId, TypeId>,
    ) {
        let TypeKind::Named(decl, args) = self.sig.types.kind(function.ret).clone() else {
            return;
        };
        let declared = self.sig.types.decl(decl);
        let (params, defaults) = (declared.params.clone(), declared.defaults.clone());
        for (at, &arg) in args.iter().enumerate() {
            let TypeKind::Param(var) = *self.sig.types.kind(arg) else {
                continue;
            };
            if !vars.contains(&var) || bound.contains_key(&var) {
                continue;
            }
            let Some(Some(default)) = defaults.get(at).copied() else {
                continue;
            };
            // A default names the type's own earlier variables
            // (`Routes<$Given, $Inner = $Given>`): each is what the call
            // has for it.
            let map: HashMap<TypeParamId, TypeId> = params
                .iter()
                .zip(&args)
                .map(|(&param, &arg)| (param, self.sig.types.substitute(arg, bound)))
                .collect();
            let ty = self.sig.types.substitute(default, &map);
            if self.sig.types.param_inside(ty).is_none() {
                bound.insert(var, ty);
            }
        }
    }

    /// Whether a lambda (or a generic function passed bare) given for a
    /// parameter of type `param_ty` can fix `var`: a lambda through a
    /// parameter it annotates, or through what it returns. A lambda that
    /// leaves out a parameter, or its annotation, says nothing about it.
    fn argument_fixes(&self, arg: &SyntaxNode, param_ty: TypeId, var: TypeParamId) -> bool {
        if !self.mentions_param(param_ty, var) {
            return false;
        }
        if arg.kind() != LAMBDA_EXPR {
            return true;
        }
        let wanted: Vec<FnType> = std::iter::once(param_ty)
            .chain(self.sig.types.members(param_ty))
            .filter_map(|ty| match self.sig.types.kind(ty) {
                TypeKind::Function(function) => Some(function.clone()),
                _ => None,
            })
            .collect();
        if wanted.is_empty() {
            return true;
        }
        let written: Vec<SyntaxNode> = arg
            .children()
            .find(|c| c.kind() == PARAM_LIST)
            .map(|list| list.children().filter(|c| c.kind() == PARAM).collect())
            .unwrap_or_default();
        wanted.iter().any(|function| {
            self.mentions_param(function.ret, var)
                || function
                    .params
                    .iter()
                    .zip(&written)
                    .any(|(wanted, written)| {
                        self.mentions_param(wanted.ty, var)
                            && written.children().any(|c| c.kind() == TYPE_ANNOTATION)
                    })
        })
    }

    /// `ty` written out with `var` as the default its type gives it
    /// (`Request<$Params>` is `Request`), when that leaves nothing to
    /// work out: what an annotation in place of `ty` would say.
    fn defaulted(
        &mut self,
        ty: TypeId,
        var: TypeParamId,
        bound: &HashMap<TypeParamId, TypeId>,
    ) -> Option<String> {
        let TypeKind::Named(decl, args) = self.sig.types.kind(ty).clone() else {
            return None;
        };
        let defaults = self.sig.types.decl(decl).defaults.clone();
        let mut map: HashMap<TypeParamId, TypeId> = bound
            .iter()
            .filter(|&(_, &to)| !self.mentions_param(to, var))
            .map(|(&from, &to)| (from, to))
            .collect();
        let at = args
            .iter()
            .position(|&arg| matches!(self.sig.types.kind(arg), TypeKind::Param(p) if *p == var))?;
        map.insert(var, defaults.get(at).copied().flatten()?);
        let written = self.sig.types.substitute(ty, &map);
        let open = self.sig.types.involves_error(written)
            || self.sig.types.param_inside(written).is_some();
        (!open).then(|| self.sig.types.display(written))
    }

    fn mentions_param(&self, ty: TypeId, param: TypeParamId) -> bool {
        match self.sig.types.kind(ty) {
            TypeKind::Param(p) | TypeKind::TypeArg(p) => *p == param,
            TypeKind::Text(t)
            | TypeKind::Html(t)
            | TypeKind::Xml(t)
            | TypeKind::Sql(t)
            | TypeKind::Array(t)
            | TypeKind::Set(t)
            | TypeKind::Iterator(t) => self.mentions_param(*t, param),
            TypeKind::Map(k, v) | TypeKind::Result(k, v) => {
                self.mentions_param(*k, param) || self.mentions_param(*v, param)
            }
            TypeKind::Union(items) | TypeKind::Named(_, items) => {
                items.iter().any(|&t| self.mentions_param(t, param))
            }
            TypeKind::Record(fields) => fields.iter().any(|f| self.mentions_param(f.ty, param)),
            TypeKind::Function(f) => {
                self.mentions_param(f.ret, param)
                    || f.params.iter().any(|p| self.mentions_param(p.ty, param))
            }
            _ => false,
        }
    }

    /// A function type whose return still mentions unbound variables,
    /// with that return left to be inferred.
    fn infer_unbound_return(
        &mut self,
        wanted: TypeId,
        vars: &[TypeParamId],
        bound: &HashMap<TypeParamId, TypeId>,
    ) -> TypeId {
        let TypeKind::Function(function) = self.sig.types.kind(wanted).clone() else {
            return wanted;
        };
        let unbound: Vec<TypeParamId> = vars
            .iter()
            .copied()
            .filter(|v| !bound.contains_key(v))
            .collect();
        if !self.mentions_vars(function.ret, &unbound) {
            return wanted;
        }
        let ret = self.sig.types.intern(TypeKind::Infer(0));
        self.sig
            .types
            .intern(TypeKind::Function(FnType { ret, ..function }))
    }

    /// A function as an arity error shows it: its parameters (after any
    /// `self`) with their types and defaults, and the callee as `call`
    /// writes it.
    pub(super) fn signature(
        &self,
        name: &str,
        params: &[FnParam],
        call: &SyntaxNode,
    ) -> errors::Signature {
        errors::Signature {
            name: name.to_string(),
            callee: callee_text(call, name),
            params: params
                .iter()
                .map(|p| (p.name.clone(), self.sig.types.display(p.ty), p.has_default))
                .collect(),
            named: false,
            declared: None,
        }
    }

    /// Whether `node` names a generic top-level function, used as a value.
    fn generic_function_ref(&self, node: &SyntaxNode) -> bool {
        if node.kind() != NAME_REF {
            return false;
        }
        let file = self.file();
        match self.analysis.resolution(file, name_range(node).start) {
            Some(Resolution::Def(def)) => {
                self.analysis.def(*def).kind == DefKind::Function
                    && self
                        .sig
                        .functions
                        .get(def)
                        .is_some_and(|signature| !signature.vars.is_empty())
            }
            _ => false,
        }
    }

    /// A generic function used as a value: its types come from where it
    /// goes, as a direct call's come from its arguments. `[1, 2].map(show)`
    /// uses `show` with `$V = integer`, since `map` wants an `(item:
    /// integer) =>
    /// …`. A variable that can't be inferred is an error (E0432): Skate has no values that stay generic and choose their types at each call.
    fn generic_function_value(
        &mut self,
        node: &SyntaxNode,
        def: DefId,
        fid: FunctionId,
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        let name = self.analysis.def(def).name.clone();
        let signature = self.sig.functions[&def].clone();
        let wanted = expected.and_then(|e| {
            let functions: Vec<TypeId> = self
                .sig
                .types
                .members(e)
                .into_iter()
                .filter(|&m| matches!(self.sig.types.kind(m), TypeKind::Function(_)))
                .collect();
            match functions.as_slice() {
                [one] => Some(*one),
                _ => None,
            }
        });
        let mut bound: HashMap<TypeParamId, TypeId> = HashMap::new();
        if let Some(wanted) = wanted {
            self.bind(signature.ty, wanted, &mut bound);
        }
        let unfixed: Vec<String> = signature
            .vars
            .iter()
            .filter(|var| !bound.contains_key(var))
            .map(|&var| {
                let ty = self.sig.types.intern(TypeKind::Param(var));
                self.sig.types.display(ty)
            })
            .collect();
        if !unfixed.is_empty() {
            // Written in the old order, the context first.
            if let Some(wanted) = wanted
                && let Some(diagnostic) = self.context_first_generic(node, signature.ty, wanted)
            {
                self.analysis.diagnostics.push(diagnostic);
                return self.error_expr(node);
            }
            let shown = self.sig.types.display(signature.ty);
            self.analysis
                .diagnostics
                .push(errors::generic_value_unfixed(
                    file,
                    trimmed_range(node),
                    &name,
                    &unfixed,
                    &shown,
                ));
            return self.error_expr(node);
        }
        for &var in &signature.vars {
            let actual = bound[&var];
            if let Some(problem) = self.unsatisfied(var, actual, def) {
                let param_ty = self.sig.types.intern(TypeKind::Param(var));
                let (var_name, shown) = (
                    self.sig.types.display(param_ty),
                    self.sig.types.display(actual),
                );
                let constraint = self
                    .sig
                    .types
                    .bounds
                    .get(&var)
                    .map(|&b| self.sig.types.display(b))
                    .unwrap_or_default();
                self.analysis.diagnostics.push(errors::unsatisfied(
                    file,
                    trimmed_range(node),
                    &shown,
                    &var_name,
                    &constraint,
                    &problem,
                    &name,
                ));
                return self.error_expr(node);
            }
        }
        let ty = self.sig.types.substitute(signature.ty, &bound);
        self.make(node, ExprKind::Function(fid), ty)
    }

    /// Binds the type variables in `pattern` from the matching parts of
    /// `actual`, first assignment winning.
    fn bind(&mut self, pattern: TypeId, actual: TypeId, bound: &mut HashMap<TypeParamId, TypeId>) {
        let (pk, ak) = (
            self.sig.types.kind(pattern).clone(),
            self.sig.types.kind(actual).clone(),
        );
        match (pk, ak) {
            // The first binding wins, except that a variable still open
            // where the function goes (`$Next` of `addMiddleware`) gives way to
            // a type: a middleware's `next` comes before its context.
            (TypeKind::Param(p), _) => {
                let open = |ty: TypeId| matches!(self.sig.types.kind(ty), TypeKind::Param(_));
                match bound.get(&p) {
                    Some(&held) if open(held) && !open(actual) => {
                        bound.insert(p, actual);
                    }
                    Some(_) => {}
                    None => {
                        bound.insert(p, actual);
                    }
                }
            }
            (TypeKind::Array(p), TypeKind::Array(a))
            | (TypeKind::Set(p), TypeKind::Set(a))
            | (TypeKind::Iterator(p), TypeKind::Iterator(a))
            | (TypeKind::Text(p), TypeKind::Text(a))
            | (TypeKind::Html(p), TypeKind::Html(a))
            | (TypeKind::Xml(p), TypeKind::Xml(a))
            | (TypeKind::Sql(p), TypeKind::Sql(a)) => self.bind(p, a, bound),
            (TypeKind::Map(pk, pv), TypeKind::Map(ak, av))
            | (TypeKind::Result(pk, pv), TypeKind::Result(ak, av)) => {
                self.bind(pk, ak, bound);
                self.bind(pv, av, bound);
            }
            (TypeKind::Named(_, ps), TypeKind::Named(_, as_)) => {
                for (p, a) in ps.into_iter().zip(as_) {
                    self.bind(p, a, bound);
                }
            }
            (TypeKind::Record(ps), _) => {
                if let Some(fields) = self.sig.types.fields(actual) {
                    for p in ps {
                        if let Some(a) = fields.iter().find(|f| f.name == p.name) {
                            self.bind(p.ty, a.ty, bound);
                        }
                    }
                }
            }
            // A function may take fewer parameters than the type passes,
            // each the type's at its place; one that takes more doesn't
            // fit, and pairing its parameters by place would bind the
            // variables to what the mismatch shifted into them. So would
            // one that left off the wrong one, which a parameter of a
            // fixed type that doesn't fit gives away, and one whose first
            // parameter is the `context` the type passes last, written in
            // the old order (E0772).
            (TypeKind::Function(pf), TypeKind::Function(af))
                if (af.params.len() == pf.params.len()
                    || (af.params.len() < pf.params.len()
                        && pf.params.iter().zip(&af.params).all(|(p, a)| {
                            !self.sig.types.params_in(p.ty).is_empty()
                                || self.sig.types.fits(p.ty, a.ty)
                        })))
                    && !context_order::takes_context_first(&af, &pf) =>
            {
                for (p, a) in pf.params.iter().zip(&af.params) {
                    self.bind(p.ty, a.ty, bound);
                }
                self.bind(pf.ret, af.ret, bound);
            }
            (TypeKind::Union(ps), _) => {
                // `$Item | null` against `User | null`: bind the variable
                // to what's left once the other members are removed.
                let actual_members = self.sig.types.order_members(actual);
                let fixed: Vec<TypeId> = ps
                    .iter()
                    .copied()
                    .filter(|&p| !matches!(self.sig.types.kind(p), TypeKind::Param(_)))
                    .collect();
                let rest: Vec<TypeId> = actual_members
                    .into_iter()
                    .filter(|a| !fixed.contains(a))
                    .collect();
                if let Some(&var) = ps
                    .iter()
                    .find(|&&p| matches!(self.sig.types.kind(p), TypeKind::Param(_)))
                {
                    let rest = self.sig.types.union(rest);
                    self.bind(var, rest, bound);
                } else {
                    // `((state: $State) => …) | null` against a function:
                    // its variables are bound through the member of the
                    // same kind, as they would be without the `null`.
                    for p in ps {
                        if self.sig.types.params_in(p).is_empty() {
                            continue;
                        }
                        for &a in &rest {
                            let same = matches!(
                                (self.sig.types.kind(p), self.sig.types.kind(a)),
                                (TypeKind::Function(_), TypeKind::Function(_))
                            );
                            if same {
                                self.bind(p, a, bound);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// `User(value)`: builds a value of a named record type from a record
    /// of its shape. An alias checks the value against the type it names.
    fn construct(
        &mut self,
        node: &SyntaxNode,
        callee: &SyntaxNode,
        args: &[SyntaxNode],
        expected: Option<TypeId>,
    ) -> Expr {
        let file = self.file();
        // `Step(value)` for `type Step<$Context> = …`: the alias doesn't
        // name a type without its arguments, and a call has no place for
        // them.
        if let Some(TypeEntry::GenericAlias(alias)) = self.type_entry_at(callee) {
            for arg in args {
                let _ = self.infer(arg);
            }
            let count = self.sig.generic_aliases[alias].params.len();
            self.analysis.diagnostics.push(errors::generic_alias_called(
                file,
                trimmed_range(callee),
                &name_text(callee),
                count,
            ));
            return self.error_expr(node);
        }
        let mut ty = self.lower_type_name(callee);
        // A generic record type: `lower_type_name` has no arguments to
        // give it, and they come from the value below.
        let generic = match self.type_entry_at(callee) {
            Some(TypeEntry::Decl(decl)) if !self.sig.types.decl(decl).params.is_empty() => {
                Some(decl)
            }
            _ => None,
        };
        if generic.is_none() && self.sig.types.involves_error(ty) {
            for arg in args {
                let _ = self.infer(arg);
            }
            return self.error_expr(node);
        }
        let type_name = match generic {
            Some(decl) => self.sig.types.decl(decl).name.clone(),
            None => self.sig.types.display(ty),
        };
        if args.len() != 1 || args[0].kind() == NAMED_ARG {
            self.analysis.diagnostics.push(errors::arity(
                file,
                trimmed_range(node),
                &errors::Signature::new(&type_name, &[("fields", "{ … }")]),
                args.len(),
                &[],
            ));
            return self.error_expr(node);
        }
        let arg = &args[0];
        if let Some(decl) = generic {
            match self.constructed_type(node, callee, decl, arg, expected) {
                Some(resolved) => ty = resolved,
                None => return self.error_expr(node),
            }
        }
        let type_name = self.sig.types.display(ty);
        let TypeKind::Named(decl, _) = self.sig.types.kind(ty).clone() else {
            // An alias: the value is checked against the type it names.
            return self.check(arg, ty);
        };
        if self.sig.types.decl(decl).native {
            // `Headers({ … })` and `Query({ … })` are conversions the
            // compiler knows, as `Map(record)` is: a native multi-map
            // would otherwise be unwritable from Skate, which a test
            // and an HTTP client both need. The record's fields become
            // the entries.
            if let Some(converted) = self.multi_map(node, decl, arg, &type_name) {
                return converted;
            }
            let _ = self.infer(arg);
            self.analysis.diagnostics.push(errors::native_construction(
                file,
                trimmed_range(node),
                &type_name,
            ));
            return self.error_expr(node);
        }
        if let Some(representation) = self.sig.types.representation(ty) {
            // `Timestamp(millis)`: only the file that declares the type can
            // see what it holds, so only that file can build one --
            // anywhere else, the call would name the representation.
            //
            // At runtime the value *is* the representation: no tag, no
            // wrapper, nothing to unwrap. So construction lowers to the
            // checked argument unchanged, which is also why `==` and
            // encoding follow the representation without any code of their
            // own.
            if self.file() != self.sig.types.decl(decl).file {
                let _ = self.infer(arg);
                let declared = self.sig.types.decl(decl).name.clone();
                // The functions declared with it that a file elsewhere
                // can call: how to make one (`Routes.create`).
                let prefix = format!("{declared}.");
                let declared_in = self.sig.types.decl(decl).file;
                let mut makers: Vec<String> = self
                    .analysis
                    .defs
                    .iter()
                    .filter(|def| {
                        def.file == declared_in
                            && def.exported
                            && def.name.starts_with(&prefix)
                            && matches!(def.kind, DefKind::Associated { .. })
                    })
                    .map(|def| def.name.clone())
                    .collect();
                makers.sort();
                self.analysis.diagnostics.push(errors::opaque_construction(
                    file,
                    trimmed_range(node),
                    &type_name,
                    &declared,
                    &makers,
                ));
                return self.error_expr(node);
            }
            let value = self.check(arg, representation);
            return Expr { ty, ..value };
        }
        if arg.kind() == OBJECT_EXPR {
            self.check_diagnostic_code(decl, arg);
            return self.check(arg, ty);
        }
        if !self.check_concrete(node, ty) {
            return self.error_expr(node);
        }
        let value = self.infer(arg);
        if self.sig.types.involves_error(value.ty) {
            return self.error_expr(node);
        }
        if self.sig.types.fits(value.ty, ty) {
            let text = arg.text().to_string();
            self.analysis.diagnostics.push(errors::already_type(
                file,
                trimmed_range(arg),
                text.trim(),
                &type_name,
                trimmed_range(node),
            ));
            return Expr { ty, ..value };
        }
        let shape = self.shape_for(ty, value.ty);
        if matches!(self.sig.types.kind(value.ty), TypeKind::Record(_))
            && self.sig.types.fits(value.ty, shape)
        {
            // Copy the fields into a tagged record; one the value lacks
            // takes its default, after the value is read.
            let fields = self.sig.types.fields(ty).unwrap_or_default();
            let source_fields = self.sig.types.fields(value.ty).unwrap_or_default();
            let temp = self.new_local("value", value.ty, false);
            let span = value.span;
            let source_ty = value.ty;
            let mut stmts = Vec::new();
            let values = fields
                .iter()
                .map(|f| {
                    let Some(index) = source_fields.iter().position(|s| s.name == f.name) else {
                        let value = self.default_value(f, span);
                        return self.temporary("default", value, &mut stmts);
                    };
                    let get = Expr {
                        kind: ExprKind::GetField(
                            Box::new(Expr {
                                kind: ExprKind::Local(temp),
                                ty: source_ty,
                                span,
                            }),
                            FieldRef {
                                index: index as u32,
                                name: f.name.clone(),
                            },
                        ),
                        ty: source_fields[index].ty,
                        span,
                    };
                    if get.ty == f.ty {
                        get
                    } else {
                        Expr {
                            kind: ExprKind::Coerce(Box::new(get)),
                            ty: f.ty,
                            span,
                        }
                    }
                })
                .collect();
            self.check_private_construction(node, decl);
            let values = self.through_field_setters(Some(decl), values);
            let record = self.make(
                node,
                ExprKind::MakeRecord {
                    tag: Some(decl),
                    fields: values,
                },
                ty,
            );
            stmts.insert(0, Stmt::Let(temp, value));
            return Expr {
                kind: ExprKind::Block(Block { stmts }, Box::new(record.clone())),
                ..record
            };
        }
        let because = self.because(value.ty, ty);
        let found = self.sig.types.display(value.ty);
        self.analysis.diagnostics.push(errors::cannot_construct(
            file,
            trimmed_range(arg),
            &type_name,
            &found,
            because,
        ));
        self.error_expr(node)
    }

    /// A value still being built where what it builds is expected: a type
    /// whose `finish()`, given nothing, makes the expected one (a
    /// `Routes` where a `Router` is). Any library's builder that ends
    /// that way gets the fix.
    fn unfinished_shape(
        &mut self,
        text: &str,
        found: TypeId,
        expected: TypeId,
    ) -> Option<errors::Shape> {
        let TypeKind::Named(building, _) = *self.sig.types.kind(found) else {
            return None;
        };
        let TypeKind::Named(made, _) = *self.sig.types.kind(expected) else {
            return None;
        };
        let finish = self.find_self_function(found, "finish")?;
        let TypeKind::Function(function) = self.sig.types.kind(self.sig.functions[&finish].ty)
        else {
            return None;
        };
        let finishes = function.params.len() == 1
            && matches!(*self.sig.types.kind(function.ret), TypeKind::Named(ret, _) if ret == made);
        finishes.then(|| errors::Shape::Unfinished {
            text: text.to_string(),
            building: self.sig.types.decl(building).name.clone(),
            made: self.sig.types.decl(made).name.clone(),
        })
    }

    /// What an opaque type holds, with the type's arguments in it, when
    /// this file is the one that declares it and may therefore see.
    fn opaque_view(&mut self, ty: TypeId) -> Option<TypeId> {
        let TypeKind::Named(decl, _) = *self.sig.types.kind(ty) else {
            return None;
        };
        if self.sig.types.decl(decl).file != self.file() {
            return None;
        }
        self.sig.types.representation(ty)
    }

    /// The type a name in callee position stands for.
    fn lower_type_name(&mut self, callee: &SyntaxNode) -> TypeId {
        match self.type_entry_at(callee) {
            Some(TypeEntry::Decl(decl)) if self.sig.types.decl(decl).params.is_empty() => {
                self.sig.types.intern(TypeKind::Named(decl, Vec::new()))
            }
            Some(TypeEntry::Alias(ty)) => ty,
            _ => self.sig.types.error,
        }
    }

    /// The type a name in value position refers to. A path type node
    /// isn't there in value position, so the name is looked up directly.
    fn type_entry_at(&mut self, callee: &SyntaxNode) -> Option<TypeEntry> {
        let file = self.file();
        match self
            .analysis
            .resolution(file, name_range(callee).start)
            .cloned()
        {
            Some(Resolution::Def(def)) => {
                let def = self.analysis.def(def).clone();
                self.sig
                    .entry(self.analysis, (def.file, def.name_range.start))
            }
            Some(Resolution::Local {
                file: decl_file,
                range,
            }) => self.sig.entry(self.analysis, (decl_file, range.start)),
            _ => None,
        }
    }

    /// The type arguments of `decl` for `TypeName(value)`, inferred
    /// from the value's own fields: `Page({ items: [1], total: 1 })` is a
    /// `Page<integer>` because `items` is an `integer[]` where the
    /// declaration has `$Item[]`. An expected type naming the same
    /// declaration gives them first, which is what says `$Item` is an
    /// `integer` in `constant page: Page<integer> = Page({ items: [], … })`.
    fn constructed_type(
        &mut self,
        node: &SyntaxNode,
        callee: &SyntaxNode,
        decl: TypeDeclId,
        arg: &SyntaxNode,
        expected: Option<TypeId>,
    ) -> Option<TypeId> {
        let params = self.sig.types.decl(decl).params.clone();
        let mut bound: HashMap<TypeParamId, TypeId> = HashMap::new();
        // The expected type may be the type itself or, since there is no
        // `T?`, one member of a union with `null`. A union of two
        // instantiations (`Page<User> | Page<Order>`) doesn't say which
        // this is, so the value's own fields do.
        if let Some(expected) = expected {
            let members = self.sig.types.members(expected);
            let same: Vec<Vec<TypeId>> = members
                .into_iter()
                .filter_map(|m| match self.sig.types.kind(m).clone() {
                    TypeKind::Named(wanted, args) if wanted == decl => Some(args),
                    _ => None,
                })
                .collect();
            if let [args] = same.as_slice() {
                let args = args.clone();
                for (&param, arg) in params.iter().zip(args) {
                    bound.insert(param, arg);
                }
            }
        }
        if bound.len() < params.len() {
            // The value's type, without keeping its lowering: it is
            // checked again once the arguments are known.
            let Some(found) = self.peek_type(arg) else {
                let _ = self.infer(arg);
                return None;
            };
            let open: Vec<TypeId> = params
                .iter()
                .map(|&p| self.sig.types.intern(TypeKind::Param(p)))
                .collect();
            let open_ty = self.sig.types.intern(TypeKind::Named(decl, open));
            // An opaque type is built from what it holds, so that is
            // where its arguments are found: `Box(5)` is a `Box<integer>`.
            let shape = match self.sig.types.representation(open_ty) {
                Some(representation) => representation,
                None => self.shape_of(open_ty),
            };
            self.bind(shape, found, &mut bound);
        }
        let mut args = Vec::with_capacity(params.len());
        for &param in &params {
            match bound.get(&param) {
                Some(&ty) if !self.mentions_param(ty, param) => {
                    let widened = self.sig.types.widen(ty);
                    args.push(widened);
                }
                _ => {
                    let file = self.file();
                    let param_ty = self.sig.types.intern(TypeKind::Param(param));
                    let (var, name) = (
                        self.sig.types.display(param_ty),
                        self.sig.types.decl(decl).name.clone(),
                    );
                    let declared = self.sig.types.decl(decl).fields.clone();
                    let fields: Vec<String> = declared
                        .iter()
                        .filter(|f| self.mentions(f.ty, param_ty))
                        .map(|f| f.name.clone())
                        .collect();
                    self.analysis
                        .diagnostics
                        .push(errors::cannot_infer_argument(
                            file,
                            trimmed_range(callee),
                            &var,
                            &name,
                            &fields,
                        ));
                    let _ = self.infer(arg);
                    let _ = node;
                    return None;
                }
            }
        }
        Some(self.sig.types.intern(TypeKind::Named(decl, args)))
    }
}

/// What a join combines, for its error message.
#[derive(Clone, Copy)]
pub(crate) enum Joined {
    Branches,
    Elements,
    Returns,
    MapValues,
}

/// A part of an object literal, in the order it is written: a spread, or
/// a field, by its place in the literal's own list. The last part that
/// supplies a field is the one the record takes it from.
#[derive(Clone, Copy)]
enum Piece {
    Spread(usize),
    Field(usize),
}

/// An object literal's parts: its fields, its spreads, and the order
/// they are written in.
struct Parts<'a> {
    given: &'a [(String, Expr, Range<usize>)],
    spreads: &'a [(Expr, SyntaxNode)],
    order: &'a [Piece],
}

/// What a `for` loop iterates over, with the item type.
enum Iteration {
    Array(TypeId),
    Set(TypeId),
    /// A `Map`'s entries, `{ key, value }` records.
    Map(TypeId),
    Iterator(TypeId),
    /// A record type's `@iterate` hook, returning an `Iterator`.
    Hook(FunctionId, TypeId),
}

impl Iteration {
    fn item(&self) -> TypeId {
        match *self {
            Iteration::Array(item)
            | Iteration::Set(item)
            | Iteration::Map(item)
            | Iteration::Iterator(item)
            | Iteration::Hook(_, item) => item,
        }
    }
}

/// `'n=' + x` written as a template, `` `n={x}` ``: literal text inlined
/// (numbers too) and the other operands in interpolations. `None` when an
/// operand doesn't fit on one line or the text needs escapes a template
/// can't write. `items.enumerate()` for the array `items` as written, in
/// parentheses when a call on it would otherwise bind to its last part.
fn enumerated(items: &SyntaxNode) -> String {
    let written = items.text().to_string().trim().to_string();
    if matches!(
        items.kind(),
        NAME_REF | CALL_EXPR | FIELD_EXPR | INDEX_EXPR | PAREN_EXPR | ARRAY_EXPR
    ) {
        format!("{written}.enumerate()")
    } else {
        format!("({written}).enumerate()")
    }
}

/// When `operand` is the total of a `reduce` lambda started from a whole
/// number literal, `items.reduce((total, item) => total + item, 0)`:
/// that literal, and the total's name.
fn reduce_start(operand: &SyntaxNode) -> Option<(SyntaxNode, String)> {
    if operand.kind() != NAME_REF {
        return None;
    }
    let lambda = operand.ancestors().find(|a| a.kind() == LAMBDA_EXPR)?;
    let total = lambda
        .children()
        .find(|c| c.kind() == PARAM_LIST)?
        .children()
        .find(|c| c.kind() == PARAM)?;
    let total = total
        .children()
        .find(|c| c.kind() == IDENT_PAT)?
        .children()
        .find(|c| c.kind() == NAME)?;
    let name = total.text().to_string().trim().to_string();
    if operand.text().to_string().trim() != name {
        return None;
    }
    let arguments = lambda.parent().filter(|p| p.kind() == ARG_LIST)?;
    let call = arguments.parent().filter(|p| p.kind() == CALL_EXPR)?;
    let callee = call.children().find(|c| c.kind() == FIELD_EXPR)?;
    let member = callee.children().filter(|c| c.kind() == NAME_REF).last()?;
    if member.text() != "reduce" {
        return None;
    }
    let values: Vec<SyntaxNode> = arguments.children().filter(|c| is_expr(c.kind())).collect();
    let [first, initial] = values.as_slice() else {
        return None;
    };
    let whole = initial.kind() == LITERAL
        && initial
            .children_with_tokens()
            .any(|e| e.kind() == INT_NUMBER);
    (*first == lambda && whole).then(|| (initial.clone(), name))
}

fn as_template(node: &SyntaxNode) -> Option<String> {
    let mut out = String::from("`");
    for part in node.children().filter(|c| is_expr(c.kind())) {
        let text = part.text().to_string();
        let text = text.trim();
        if part.kind() == LITERAL
            && let Some(value) = string_value(text)
        {
            if value.chars().any(char::is_control) {
                return None;
            }
            for c in value.chars() {
                if matches!(c, '`' | '{' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
        } else if is_number_literal(&part) && !text.starts_with('-') {
            out.push_str(text);
        } else if part.kind() == TEMPLATE_LITERAL && !part.children().any(|c| c.kind() == NAME_REF)
        {
            out.push_str(text.strip_prefix('`')?.strip_suffix('`')?);
        } else {
            if text.contains('\n') {
                return None;
            }
            out.push('{');
            out.push_str(text);
            out.push('}');
        }
    }
    out.push('`');
    Some(out)
}

/// Where a lambda's declared return type is written.
fn ret_type_range(lambda: &SyntaxNode) -> Option<Range<usize>> {
    let ty = lambda
        .children()
        .find(|c| c.kind() == RET_TYPE)?
        .children()
        .find(|c| c.kind().is_type())?;
    Some(trimmed_range(&ty))
}

/// Where a binding's type annotation is written.
fn annotation_range(decl: &SyntaxNode) -> Option<Range<usize>> {
    let ty = decl
        .children()
        .find(|c| c.kind() == TYPE_ANNOTATION)?
        .children()
        .find(|c| c.kind().is_type())?;
    Some(trimmed_range(&ty))
}

/// A value's text for a fix, or `value` when it's long or spans lines.
fn short_text(node: &SyntaxNode) -> String {
    let text = node.text().to_string();
    let text = text.trim();
    if text.chars().count() <= 30 && !text.contains('\n') {
        text.to_string()
    } else {
        String::from("value")
    }
}

/// Where the name of the function called is written, when `node` is an
/// argument to a method: `sendText` in `socket.sendText(data)`.
fn called_name(node: &SyntaxNode) -> Option<Range<usize>> {
    let mut list = node.parent()?;
    if list.kind() == NAMED_ARG {
        list = list.parent()?;
    }
    if list.kind() != ARG_LIST {
        return None;
    }
    let call = list.parent().filter(|call| call.kind() == CALL_EXPR)?;
    let callee = call.children().find(|c| c.kind() == FIELD_EXPR)?;
    let name = callee.children().filter(|c| c.kind() == NAME_REF).last()?;
    Some(name_range(&name))
}

/// The `context` argument of the call `node` is an argument to: named,
/// or the first given in its place.
fn context_argument(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut list = node.parent()?;
    if list.kind() == NAMED_ARG {
        list = list.parent()?;
    }
    if list.kind() != ARG_LIST {
        return None;
    }
    let named = list.children().find_map(|arg| {
        (arg.kind() == NAMED_ARG
            && arg
                .children()
                .find(|c| c.kind() == NAME_REF)
                .is_some_and(|key| name_text(&key) == "context"))
        .then(|| arg.children().filter(|c| is_expr(c.kind())).last())
        .flatten()
    });
    named.or_else(|| {
        list.children()
            .find(|arg| arg.kind() != NAMED_ARG && is_expr(arg.kind()))
    })
}

/// The function `node` is an argument to, as it's written
/// (`page.finish`), when it's short enough to name in a headline.
fn argument_of(node: &SyntaxNode) -> Option<String> {
    let list = node.parent().filter(|p| p.kind() == ARG_LIST)?;
    let call = list.parent().filter(|p| p.kind() == CALL_EXPR)?;
    let text = call
        .children()
        .find(|c| is_expr(c.kind()))?
        .text()
        .to_string();
    let text = text.trim();
    (text.chars().count() <= 40 && !text.contains(char::is_whitespace)).then(|| text.to_string())
}

/// The callee of `call` as it's written (`items.map`), for a fix that
/// rewrites the call; a long or multi-line receiver is shortened to `…`,
/// and anything else falls back to `name`.
pub(super) fn callee_text(call: &SyntaxNode, name: &str) -> String {
    let Some(callee) = call.children().find(|c| is_expr(c.kind())) else {
        return name.to_string();
    };
    let text = callee.text().to_string();
    let text = text.trim();
    if text.chars().count() <= 40 && !text.contains('\n') {
        return text.to_string();
    }
    if callee.kind() == FIELD_EXPR {
        return format!("….{name}");
    }
    name.to_string()
}

/// The name a call is written with: `f` in `f(x)`, `c` in `a.b.c(x)`
/// and in the property read `a.b.c`. `None` for a call through any
/// other expression (`handlers[0](x)`) and for one that isn't written
/// as a call (an operator, a template's conversion), which are located
/// where the expression starts.
fn find_call_name(node: &SyntaxNode) -> Option<SyntaxNode> {
    let field = match node.kind() {
        CALL_EXPR => {
            let callee = node.children().find(|c| is_expr(c.kind()))?;
            match callee.kind() {
                NAME_REF => return Some(callee),
                FIELD_EXPR => callee,
                _ => return None,
            }
        }
        FIELD_EXPR => node.clone(),
        _ => return None,
    };
    // The name after the `.`, never the receiver when that is a name.
    field.children().skip(1).find(|c| c.kind() == NAME_REF)
}

fn is_expr(kind: SyntaxKind) -> bool {
    ast::Expr::can_cast(kind)
}

fn is_number(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Int(_) | TypeKind::Float(_) | TypeKind::Decimal
    )
}

/// Whether a value's type can come from a literal written in it: a
/// literal, or an expression one of whose results or operands is
/// (`done ? 'yes' : 'no'`, `name ?? 'guest'`). Such a type widens
/// where nothing says what it should be.
fn literal_made(node: &SyntaxNode) -> bool {
    let mut parts = node.children().filter(|c| is_expr(c.kind()));
    match node.kind() {
        LITERAL => true,
        PAREN_EXPR | PREFIX_EXPR | BIN_EXPR => parts.any(|c| literal_made(&c)),
        // The condition is a `boolean`, never the result.
        TERNARY_EXPR => parts.skip(1).any(|c| literal_made(&c)),
        MATCH_EXPR => node
            .children()
            .filter(|c| c.kind() == MATCH_ARM)
            .any(|arm| {
                arm.children()
                    .filter(|c| is_expr(c.kind()))
                    .last()
                    .is_some_and(|body| literal_made(&body))
            }),
        _ => false,
    }
}

fn is_number_literal(node: &SyntaxNode) -> bool {
    match node.kind() {
        LITERAL => {
            first_token(node).is_some_and(|t| matches!(t.kind(), INT_NUMBER | FRACTION_NUMBER))
        }
        PREFIX_EXPR => node
            .children()
            .next()
            .is_some_and(|c| is_number_literal(&c)),
        PAREN_EXPR => node
            .children()
            .next()
            .is_some_and(|c| is_number_literal(&c)),
        _ => false,
    }
}

fn first_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
}

fn operator_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
}

/// An object literal field's name, and the range of its key.
pub(crate) fn object_key(field: &SyntaxNode) -> Option<(String, Range<usize>)> {
    let key = field
        .children()
        .find(|c| matches!(c.kind(), NAME_REF | LITERAL))?;
    let range = trimmed_range(&key);
    if key.kind() == NAME_REF {
        return Some((name_text(&key), range));
    }
    let text = key.text().to_string();
    Some((string_value(text.trim())?, range))
}

/// The value of a plain string literal, `'it\'s'` or `"it's"` → `it's`:
/// the two quotes mean the same.
pub(crate) fn string_value(text: &str) -> Option<String> {
    let quote = text.chars().next().filter(|&c| c == '\'' || c == '"')?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    let mut value = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            value.push(c);
            continue;
        }
        match chars.next()? {
            'n' => value.push('\n'),
            't' => value.push('\t'),
            'r' => value.push('\r'),
            'u' => {
                let rest: String = chars.by_ref().take_while(|&c| c != '}').collect();
                let digits = rest.strip_prefix('{')?;
                value.push(char::from_u32(u32::from_str_radix(digits, 16).ok()?)?);
            }
            other => value.push(other),
        }
    }
    Some(value)
}

/// The value of a whole-number literal: `42`, `-1`, `0xFF`, `1_000`.
pub(crate) fn int_value(text: &str) -> Option<Lit> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let digits = digits.replace('_', "");
    let (radix, digits) = match digits.get(..2) {
        Some("0x") => (16, &digits[2..]),
        Some("0o") => (8, &digits[2..]),
        Some("0b") => (2, &digits[2..]),
        _ => (10, digits.as_str()),
    };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    Some(Lit::Int {
        negative: negative && magnitude != 0,
        magnitude,
    })
}

/// The ways `node` could leave a `defer` it's in: `return`, `fail` and
/// `try` leave the function, and `break` and `continue` a loop around the
/// `defer`. Inside a lambda they're the lambda's own; a `break` or
/// `continue` inside a loop the `defer` holds is that loop's.
fn leaving_inside(node: &SyntaxNode) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    for element in node.descendants_with_tokens() {
        let (kind, at, word) = match &element {
            rowan::NodeOrToken::Node(n) => match n.kind() {
                RETURN_EXPR => (RETURN_EXPR, trimmed_range(n), "return"),
                FAIL_EXPR => (FAIL_EXPR, trimmed_range(n), "fail"),
                BREAK_EXPR => (BREAK_EXPR, trimmed_range(n), "break"),
                CONTINUE_EXPR => (CONTINUE_EXPR, trimmed_range(n), "continue"),
                _ => continue,
            },
            rowan::NodeOrToken::Token(t) if t.kind() == TRY_KW => {
                let start = usize::from(t.text_range().start());
                (TRY_KW, start..start + 3, "try")
            }
            _ => continue,
        };
        let parent = match &element {
            rowan::NodeOrToken::Node(n) => n.parent(),
            rowan::NodeOrToken::Token(t) => t.parent(),
        };
        let mut owned = false;
        let mut current = parent;
        // Up to and including the deferred statement itself, which may be
        // the loop a `break` belongs to (`defer for (…) { break; }`).
        while let Some(ancestor) = current {
            match ancestor.kind() {
                LAMBDA_EXPR => {
                    owned = true;
                    break;
                }
                FOR_STMT | WHILE_STMT if matches!(kind, BREAK_EXPR | CONTINUE_EXPR) => {
                    owned = true;
                    break;
                }
                _ => {}
            }
            if ancestor == *node {
                break;
            }
            current = ancestor.parent();
        }
        if !owned {
            found.push((at, word.to_string()));
        }
    }
    found
}

/// A value that's the same whenever it's read and does nothing else, so
/// reading it later than it's written can't be seen. A local doesn't
/// count: a later value may be a `mutable self` call that changes it.
fn settled(value: &Expr) -> bool {
    matches!(
        value.kind,
        ExprKind::Const(_)
            | ExprKind::Null
            | ExprKind::Global(_)
            | ExprKind::Function(_)
            | ExprKind::TypeArg(_)
            | ExprKind::EmbeddedFile(_)
    )
}

/// The label of the template that makes a markup type: `xml` for `Xml`,
/// `html` otherwise.
fn markup_label(kind: &TypeKind) -> &'static str {
    if matches!(kind, TypeKind::Xml(_)) {
        "xml"
    } else {
        "html"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_values() {
        assert_eq!(string_value(r"'it\'s'").as_deref(), Some("it's"));
        assert_eq!(string_value(r"'a\nb'").as_deref(), Some("a\nb"));
        assert_eq!(string_value(r"'\u{1F600}'").as_deref(), Some("😀"));
        // Double quotes mean the same, an apostrophe inside included: this
        // read as the empty string before.
        assert_eq!(string_value(r#""can't""#).as_deref(), Some("can't"));
        assert_eq!(
            string_value(r##""say \"hi\"""##).as_deref(),
            Some(r#"say "hi""#)
        );
        assert_eq!(
            int_value("0xFF"),
            Some(Lit::Int {
                negative: false,
                magnitude: 255
            })
        );
        assert_eq!(
            int_value("-1_000"),
            Some(Lit::Int {
                negative: true,
                magnitude: 1000
            })
        );
        assert_eq!(int_value("1.5"), None);
    }
}
