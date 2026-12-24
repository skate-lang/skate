//! `@skate.i18n`'s translator, worked out when the program is compiled:
//! `Translator.create('en', ['en', 'fr']).addMessages('i18n/pages')`.
//!
//! `create`'s arguments and each prefix are written out, so the checker
//! reads the chain itself, from the syntax: which languages are
//! complete, and which message files each `addMessages` adds
//! (`crate::i18n` reads them). The bound translator's type follows from
//! them, a record of the messages by key with `locale`, and is what
//! `Translator<$Messages>` carries along the chain.
//!
//! Each call is checked as declared, then becomes a call to one of
//! `@skate.i18n`'s private natives with what was read: `create` becomes
//! `make`, `addMessages` becomes `addMessageFiles` with every message built
//! as a template, and `matchLocale` becomes `bindLocale` with the bound
//! translator's type, to put the messages in its fields.

use std::rc::Rc;

use super::*;
use crate::collect::span;
use crate::i18n::{self, Kind, ParsedMessageFile, Typed};
use skate_diagnostics::Diagnostic;

/// The calls the checker works out itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum I18nCall {
    Create,
    AddMessages,
    MatchLocale,
}

/// A translator as its chain built it.
#[derive(Debug, Clone)]
pub(super) struct TranslatorInfo {
    pub default: String,
    pub complete: Vec<String>,
    pub fallback: Vec<(String, String)>,
    /// What each `addMessages` added, in order.
    pub groups: Vec<Rc<Group>>,
    /// Where `Translator.create` is called, and its `fallback` argument.
    pub at: (FileId, Range<usize>),
    pub fallback_at: Option<Range<usize>>,
}

/// What the editor shows of a translator's messages, by path: the
/// default message file's key, text and note, and the languages that have the
/// message and lack it.
#[derive(Debug, Default)]
pub(super) struct MessageView {
    /// Each message's path, its key's place, and hover's text.
    #[allow(clippy::type_complexity)]
    pub messages: Vec<(Vec<String>, (FileId, Range<usize>), String)>,
}

/// The message files one prefix reads, typed by the complete ones.
#[derive(Debug)]
pub(super) struct Group {
    pub prefix: String,
    pub message_files: Vec<ParsedMessageFile>,
    pub typed: Vec<Typed>,
    /// Reported where `addMessages` is called.
    pub diagnostics: Vec<Diagnostic>,
    /// The warnings that need only the group: a placeholder in some
    /// complete message files (L0015), a plural category missing (L0017).
    pub lints: Vec<Diagnostic>,
}

impl Checker<'_> {
    /// Which of the translator's calls `def` is, if any.
    pub(super) fn i18n_call(&self, def: DefId) -> Option<I18nCall> {
        let def = self.analysis.def(def);
        if self.program.info(def.file).module != "@skate.i18n" {
            return None;
        }
        match (def.name.as_str(), &def.kind) {
            ("Translator.create", _) => Some(I18nCall::Create),
            ("addMessages", DefKind::SelfFunction { .. }) => Some(I18nCall::AddMessages),
            ("matchLocale", DefKind::SelfFunction { .. }) => Some(I18nCall::MatchLocale),
            _ => None,
        }
    }

    /// A private function of `@skate.i18n`'s, by name.
    fn i18n_function(&self, name: &str) -> Option<FunctionId> {
        let (def, _) = self
            .analysis
            .defs_named(name)
            .find(|(_, def)| self.program.info(def.file).module == "@skate.i18n")?;
        self.functions.get(&def).copied()
    }

    /// A translator call, checked as declared and then lowered to the
    /// native that does its work with what the checker read.
    pub(super) fn translator_call(
        &mut self,
        kind: I18nCall,
        node: &SyntaxNode,
        call: Expr,
        receiver: Option<&SyntaxNode>,
    ) -> Expr {
        if matches!(call.kind, ExprKind::Error) {
            return call;
        }
        match kind {
            I18nCall::Create => self.lower_create(node, call),
            I18nCall::AddMessages => self.lower_add_messages(node, call, receiver),
            I18nCall::MatchLocale => self.lower_match_locale(node, call, receiver),
        }
    }

    /// `Translator.create(…)`: its arguments read, checked, and passed
    /// to `make`.
    fn lower_create(&mut self, node: &SyntaxNode, call: Expr) -> Expr {
        let file = self.file();
        let info = match self.read_create(file, node) {
            Ok(info) => info,
            Err(diagnostic) => {
                self.analysis.diagnostics.push(*diagnostic);
                return self.error_expr(node);
            }
        };
        self.check_create(node, &info);
        self.check_fallback_cycle(&info);
        let Some(make) = self.i18n_function("make") else {
            return call;
        };
        let span = call.span;
        let strings = |checker: &mut Self, values: Vec<String>| {
            let string = checker.sig.types.string;
            let array = checker.sig.types.intern(TypeKind::Array(string));
            Expr {
                kind: ExprKind::MakeArray(
                    values
                        .into_iter()
                        .map(|value| checker.string_const(value, span))
                        .collect(),
                ),
                ty: array,
                span,
            }
        };
        let from = strings(
            self,
            info.fallback.iter().map(|(from, _)| from.clone()).collect(),
        );
        let to = strings(
            self,
            info.fallback.iter().map(|(_, to)| to.clone()).collect(),
        );
        let default = self.string_const(info.default.clone(), span);
        Expr {
            kind: ExprKind::Call {
                callee: make,
                args: vec![default, from, to],
            },
            ty: call.ty,
            span,
        }
    }

    /// What a `Translator.create(…)` call says, each argument written
    /// out; E0756 when one isn't.
    fn read_create(
        &self,
        file: FileId,
        node: &SyntaxNode,
    ) -> Result<TranslatorInfo, Box<Diagnostic>> {
        let mut slots: [Option<SyntaxNode>; 3] = [None, None, None];
        let names = ["default", "complete", "fallback"];
        let list = node.children().find(|c| c.kind() == ARG_LIST);
        let mut positional = 0;
        for arg in list
            .iter()
            .flat_map(|l| l.children())
            .filter(|c| is_expr(c.kind()) || c.kind() == NAMED_ARG)
        {
            if arg.kind() == NAMED_ARG {
                let key = arg
                    .children()
                    .find(|c| c.kind() == NAME_REF)
                    .map(|k| name_text(&k));
                let value = arg.children().filter(|c| is_expr(c.kind())).last();
                if let (Some(i), Some(value)) =
                    (key.and_then(|k| names.iter().position(|n| *n == k)), value)
                {
                    slots[i] = Some(value);
                }
            } else if positional < 3 {
                slots[positional] = Some(arg);
                positional += 1;
            }
        }
        let not_written = |at: &SyntaxNode, what: &str| Box::new(not_written_out(file, at, what));
        let default = match &slots[0] {
            Some(value) => literal_string(value)
                .ok_or_else(|| not_written(value, "`default`, a language tag in quotes"))?,
            None => return Err(not_written(node, "`default`")),
        };
        let complete = match &slots[1] {
            Some(value) => literal_strings(value).ok_or_else(|| {
                not_written(value, "`complete`, a list of language tags in quotes")
            })?,
            None => return Err(not_written(node, "`complete`")),
        };
        let fallback = match &slots[2] {
            Some(value) => literal_pairs(value).ok_or_else(|| {
                not_written(value, "`fallback`, a record of language tags in quotes")
            })?,
            None => Vec::new(),
        };
        Ok(TranslatorInfo {
            default,
            complete,
            fallback,
            groups: Vec::new(),
            at: (file, trimmed_range(node)),
            fallback_at: slots[2].as_ref().map(trimmed_range),
        })
    }

    /// `create`'s own rules: `default` is in `complete` (E0754), and
    /// `complete` names languages, not regions (E0755).
    fn check_create(&mut self, node: &SyntaxNode, info: &TranslatorInfo) {
        let file = self.file();
        let at = trimmed_range(node);
        if !info
            .complete
            .iter()
            .any(|c| i18n::same_locale(c, &info.default))
        {
            let mut list = info.complete.clone();
            list.push(info.default.clone());
            let shown = list
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.analysis.diagnostics.push(
                Diagnostic::error("E0754", format!("the default language, `{}`, isn't in `complete`", info.default))
                    .primary(span(file, at.clone()), "`default` must be one of `complete`")
                    .note("A visitor whose language isn't served gets the default language, which also supplies every missing message. So its message files must hold every message.")
                    .help(format!("add it to `complete`: `[{shown}]`")),
            );
        }
        for tag in &info.complete {
            if let Some(language) = region_of(tag) {
                self.analysis.diagnostics.push(
                    Diagnostic::error("E0755", format!("`complete` names a region, `{tag}`"))
                        .primary(span(file, at.clone()), format!("list `{language}` instead"))
                        .note(format!(
                            "A regional message file (`{tag}.mf2`) is served when it exists, and takes what it lacks from `{language}`, so `complete` lists languages (and scripts, `zh-Hant`), never regions."
                        ))
                        .help(format!("write `'{language}'` in `complete`, and keep `{tag}.mf2` beside it")),
                );
            }
        }
    }

    /// The translator a chain builds, read from the syntax: a
    /// `Translator.create(…)` call, an `addMessages` call on one, or a
    /// name bound to either. `None` when it can't be read.
    fn translator_info(&mut self, file: FileId, node: &SyntaxNode) -> Option<TranslatorInfo> {
        match node.kind() {
            PAREN_EXPR => {
                let inner = node.children().find(|c| is_expr(c.kind()))?;
                self.translator_info(file, &inner)
            }
            NAME_REF => {
                let (decl_file, value) = self.bound_value(file, node)?;
                self.translator_info(decl_file, &value)
            }
            CALL_EXPR => {
                let callee = node.children().find(|c| c.kind() == FIELD_EXPR)?;
                let name = callee
                    .children()
                    .filter(|c| c.kind() == NAME_REF)
                    .last()
                    .map(|n| name_text(&n))?;
                let target = callee.children().find(|c| is_expr(c.kind()))?;
                match name.as_str() {
                    "create" => self.read_create(file, node).ok(),
                    "addMessages" => {
                        let mut info = self.translator_info(file, &target)?;
                        let prefix = node
                            .children()
                            .find(|c| c.kind() == ARG_LIST)
                            .and_then(|list| list.children().find(|c| is_expr(c.kind())))
                            .and_then(|arg| literal_string(&arg))?;
                        let group = self.read_group(file, &prefix, &info.complete)?;
                        info.groups.push(group);
                        Some(info)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The message files `prefix` reads for a file, typed by `complete`: read
    /// once per folder, prefix and list.
    fn read_group(&mut self, file: FileId, prefix: &str, complete: &[String]) -> Option<Rc<Group>> {
        let root = self.program.embed_root(file)?.to_path_buf();
        let key = (root.clone(), prefix.to_string(), complete.to_vec());
        if let Some(found) = self.groups.get(&key) {
            return Some(found.clone());
        }
        let mut diagnostics = Vec::new();
        let mut message_files = Vec::new();
        for found in self.program.find_message_files(&root, prefix) {
            let source = self.program.files.get(found.id);
            let (message_file, mut problems) =
                i18n::read_message_file(found.id, &source.name, &source.text, &found.locale);
            diagnostics.append(&mut problems);
            message_files.push(message_file);
        }
        let (typed, mut problems) = i18n::type_messages(&message_files, complete);
        diagnostics.append(&mut problems);
        diagnostics.extend(i18n::find_missing_message_files(
            &message_files,
            complete,
            prefix,
        ));
        let mut lints = i18n::find_partial_placeholders(&message_files, complete);
        for message_file in &message_files {
            lints.extend(i18n::find_missing_categories(message_file));
        }
        let group = Rc::new(Group {
            prefix: prefix.to_string(),
            message_files,
            typed,
            diagnostics,
            lints,
        });
        self.groups.insert(key, group.clone());
        Some(group)
    }

    /// `translator.addMessages('i18n/pages')`: the group read and
    /// checked, its messages built, and the translator's type grown by
    /// them.
    fn lower_add_messages(
        &mut self,
        node: &SyntaxNode,
        call: Expr,
        receiver: Option<&SyntaxNode>,
    ) -> Expr {
        let file = self.file();
        let prefix_arg = node
            .children()
            .find(|c| c.kind() == ARG_LIST)
            .and_then(|list| {
                list.children()
                    .find(|c| is_expr(c.kind()) || c.kind() == NAMED_ARG)
            })
            .map(|arg| {
                if arg.kind() == NAMED_ARG {
                    arg.children()
                        .filter(|c| is_expr(c.kind()))
                        .last()
                        .unwrap_or(arg)
                } else {
                    arg
                }
            });
        let Some(prefix_arg) = prefix_arg else {
            return call;
        };
        let Some(prefix) = literal_string(&prefix_arg) else {
            self.analysis.diagnostics.push(not_written_out(
                file,
                &prefix_arg,
                "the prefix of the message files' names, in quotes",
            ));
            return self.error_expr(node);
        };
        if self.program.embed_root(file).is_none() {
            self.analysis.diagnostics.push(
                Diagnostic::error("E0757", format!("there's no project folder to find `{prefix}.<locale>.mf2` in"))
                    .primary(span(file, trimmed_range(&prefix_arg)), "read from the folder holding `skate.toml`")
                    .note("Message files are found from the folder holding the project's `skate.toml`, and this file isn't in a project.")
                    .help("put the file in a project: `skate init` makes one, with `skate.toml` beside `src/`"),
            );
            return self.error_expr(node);
        }
        let Some(receiver) = receiver else {
            return call;
        };
        let Some(mut info) = self.translator_info(file, receiver) else {
            self.analysis.diagnostics.push(
                Diagnostic::error("E0756", "the compiler can't see how the translator that `addMessages` adds to is built")
                    .primary(span(file, trimmed_range(receiver)), "not a `Translator.create(…)` chain")
                    .note("The messages are read when the program is compiled, and their types depend on which languages are complete. So call `addMessages` on `Translator.create(…)`, on another `addMessages`, or on a constant holding one.")
                    .help("build the translator once, as a top-level constant: `constant translator = Translator.create('en', ['en']).addMessages('i18n/pages');`"),
            );
            return self.error_expr(node);
        };
        let Some(group) = self.read_group(file, &prefix, &info.complete) else {
            return call;
        };
        for diagnostic in &group.diagnostics {
            self.analysis.diagnostics.push(diagnostic.clone());
        }
        self.analysis.lints.extend(group.lints.iter().cloned());
        if group.message_files.is_empty() {
            self.analysis.diagnostics.push(no_message_files(
                file,
                &prefix_arg,
                &prefix,
                self.program.embed_root(file),
            ));
            return self.error_expr(node);
        }
        // A message another group already has.
        for typed in &group.typed {
            for earlier in &info.groups {
                if let Some(other) = earlier.typed.iter().find(|t| {
                    t.path == typed.path
                        || t.path.starts_with(&typed.path)
                        || typed.path.starts_with(&t.path)
                }) {
                    let place = |group: &Group, written: &str| {
                        group.message_files.iter().find_map(|c| {
                            c.find(written).map(|m| span(c.file, m.key_range.clone()))
                        })
                    };
                    let mut diagnostic = Diagnostic::error(
                        "E0747",
                        format!(
                            "`{}` from `{}` and `{}` from `{}` can't both be read in code",
                            other.written, earlier.prefix, typed.written, group.prefix
                        ),
                    );
                    if let Some(at) = place(&group, &typed.written) {
                        diagnostic = diagnostic.primary(at, "this key");
                    }
                    if let Some(at) = place(earlier, &other.written) {
                        diagnostic = diagnostic.secondary(at, "and this one");
                    }
                    self.analysis.diagnostics.push(
                        diagnostic
                            .note(format!(
                                "Every group's messages are read from one translator, `t.{}`, so two groups can't use one name.",
                                typed.path.join(".")
                            ))
                            .help(format!(
                                "rename one of them in its group's message files, or put one group's messages in a section: `[{}]`",
                                group.prefix.rsplit('/').next().unwrap_or(&group.prefix)
                            )),
                    );
                }
            }
        }
        // A message file's errors are reported in the message file, and the
        // call still gives the translator its type, so code reading the
        // messages is checked as well; a program with errors never runs.
        info.groups.push(group.clone());
        self.report_translator(&info);
        let messages = self.messages_type(&info);
        let view = std::rc::Rc::new(self.view_messages(&info));
        self.register_view(messages, &view, Vec::new());
        let ty = match self.sig.types.kind(call.ty).clone() {
            TypeKind::Named(decl, _) => {
                self.sig.types.intern(TypeKind::Named(decl, vec![messages]))
            }
            _ => return call,
        };
        let Some(add) = self.i18n_function("addMessageFiles") else {
            return call;
        };
        let span_id = call.span;
        let ExprKind::Call { args, .. } = call.kind else {
            return call;
        };
        let Some(translator) = args.into_iter().next() else {
            return self.error_expr(node);
        };
        let string = self.sig.types.string;
        let strings = self.sig.types.intern(TypeKind::Array(string));
        let nested = self.sig.types.intern(TypeKind::Array(strings));
        let mut locales = Vec::new();
        let mut keys = Vec::new();
        let mut values = Vec::new();
        // Each message file's messages are texts and templates, and the
        // arrays holding them have their types: a message with
        // placeholders is a template, not a `string`.
        let mut message_file_types = Vec::new();
        for message_file in &group.message_files {
            locales.push(self.string_const(message_file.locale.clone(), span_id));
            let mut message_file_keys = Vec::new();
            let mut message_file_values = Vec::new();
            for message in &message_file.messages {
                let Some(typed) = group.typed.iter().find(|t| t.written == message.written) else {
                    continue;
                };
                let Some(pieces) = &message.pieces else {
                    continue;
                };
                let html = typed.is_html();
                let ty = self.message_type(typed);
                let parts = i18n::build_parts(pieces, &message_file.locale, html);
                let open = !typed.placeholders.is_empty();
                let value = if open {
                    Expr {
                        kind: ExprKind::Template(parts),
                        ty,
                        span: span_id,
                    }
                } else {
                    let text: String = parts
                        .into_iter()
                        .map(|part| match part {
                            crate::ir::TemplatePart::Text(text) => text,
                            _ => String::new(),
                        })
                        .collect();
                    self.string_const(text, span_id)
                };
                message_file_keys.push(self.string_const(typed.path.join("."), span_id));
                message_file_values.push(value);
            }
            keys.push(Expr {
                kind: ExprKind::MakeArray(message_file_keys),
                ty: strings,
                span: span_id,
            });
            let item = self
                .sig
                .types
                .union(message_file_values.iter().map(|v| v.ty));
            let ty = self.sig.types.intern(TypeKind::Array(item));
            message_file_types.push(ty);
            values.push(Expr {
                kind: ExprKind::MakeArray(message_file_values),
                ty,
                span: span_id,
            });
        }
        let message_file = self.sig.types.union(message_file_types);
        let message_files = self.sig.types.intern(TypeKind::Array(message_file));
        let args = vec![
            translator,
            Expr {
                kind: ExprKind::MakeArray(locales),
                ty: strings,
                span: span_id,
            },
            Expr {
                kind: ExprKind::MakeArray(keys),
                ty: nested,
                span: span_id,
            },
            Expr {
                kind: ExprKind::MakeArray(values),
                ty: message_files,
                span: span_id,
            },
        ];
        self.make(node, ExprKind::Call { callee: add, args }, ty)
    }

    /// `Html<{ content: Html }>`: what a markup element is filled with.
    pub(super) fn wrapping_type(&mut self) -> TypeId {
        let html = self
            .sig
            .types
            .intern(TypeKind::Html(self.sig.types.empty_record));
        let record = self.sig.types.intern(TypeKind::Record(vec![Field {
            name: "content".to_string(),
            ty: html,
            default: None,
        }]));
        self.sig.types.intern(TypeKind::Html(record))
    }

    /// `translator.matchLocale(…)`: `bindLocale`, given the bound
    /// translator's type.
    fn lower_match_locale(
        &mut self,
        node: &SyntaxNode,
        call: Expr,
        receiver: Option<&SyntaxNode>,
    ) -> Expr {
        let file = self.file();
        if let Some(info) = receiver.and_then(|r| self.translator_info(file, r)) {
            self.check_translator(&info);
        }
        let Some(bind) = self.i18n_function("bindLocale") else {
            return call;
        };
        let ty = call.ty;
        let (block, inner) = match call.kind {
            ExprKind::Block(block, inner) => (Some(block), *inner),
            other => (
                None,
                Expr {
                    kind: other,
                    ty,
                    span: call.span,
                },
            ),
        };
        let ExprKind::Call { mut args, .. } = inner.kind else {
            return self.error_expr(node);
        };
        let type_arg = self.make(node, ExprKind::TypeArg(ty), ty);
        args.push(type_arg);
        let lowered = Expr {
            kind: ExprKind::Call { callee: bind, args },
            ty,
            span: inner.span,
        };
        match block {
            Some(block) => Expr {
                kind: ExprKind::Block(block, Box::new(lowered)),
                ty,
                span: call.span,
            },
            None => lowered,
        }
    }

    /// The bound translator's type: `locale`, and every group's messages
    /// by their paths, a section as a record of its own.
    fn messages_type(&mut self, info: &TranslatorInfo) -> TypeId {
        let mut entries: Vec<(Vec<String>, TypeId)> = Vec::new();
        for group in &info.groups {
            for typed in &group.typed {
                let ty = self.message_type(typed);
                entries.push((typed.path.clone(), ty));
            }
        }
        let string = self.sig.types.string;
        entries.push((vec!["locale".to_string()], string));
        self.nest(&entries)
    }

    /// Records nested by the first name of each path.
    fn nest(&mut self, entries: &[(Vec<String>, TypeId)]) -> TypeId {
        let mut names: Vec<String> = entries
            .iter()
            .filter_map(|(p, _)| p.first().cloned())
            .collect();
        names.sort();
        names.dedup();
        let mut fields = Vec::new();
        for name in names {
            let inner: Vec<(Vec<String>, TypeId)> = entries
                .iter()
                .filter(|(path, _)| path.first() == Some(&name))
                .map(|(path, ty)| (path[1..].to_vec(), *ty))
                .collect();
            let ty = match inner.as_slice() {
                [(rest, ty)] if rest.is_empty() => *ty,
                _ => {
                    let deeper: Vec<(Vec<String>, TypeId)> = inner
                        .into_iter()
                        .filter(|(rest, _)| !rest.is_empty())
                        .collect();
                    self.nest(&deeper)
                }
            };
            fields.push(Field {
                name,
                ty,
                default: None,
            });
        }
        self.sig.types.intern(TypeKind::Record(fields))
    }

    /// One message's type: a `Text` template of its placeholders, or
    /// an `Html` one when it has markup, each markup element taking an
    /// `Html<{ content: Html }>`.
    fn message_type(&mut self, typed: &Typed) -> TypeId {
        let fields: Vec<Field> = typed
            .placeholders
            .iter()
            .map(|(name, kind)| Field {
                name: name.clone(),
                ty: match kind {
                    Kind::String => self.sig.types.string,
                    Kind::Integer => self.sig.types.integer,
                    Kind::Decimal => self.sig.types.decimal,
                    Kind::Markup => self.wrapping_type(),
                },
                default: None,
            })
            .collect();
        let record = self.sig.types.intern(TypeKind::Record(fields));
        if typed.is_html() {
            self.sig.types.intern(TypeKind::Html(record))
        } else {
            self.sig.types.intern(TypeKind::Text(record))
        }
    }
}

/// E0756: an argument the compiler has to read, not written out.
fn not_written_out(file: FileId, at: &SyntaxNode, what: &str) -> Diagnostic {
    Diagnostic::error("E0756", format!("this needs {what}, written out here"))
        .primary(span(file, trimmed_range(at)), "not written out")
        .note("A translator's languages and message files are read when the program is compiled, to check every message and give each its type. So the compiler has to see them in the call.")
        .help("write the value itself in the call: `Translator.create('en', ['en', 'fr']).addMessages('i18n/pages')`")
}

/// E0757: a prefix no message file's name starts with.
fn no_message_files(
    file: FileId,
    at: &SyntaxNode,
    prefix: &str,
    root: Option<&std::path::Path>,
) -> Diagnostic {
    let base = prefix.rsplit('/').next().unwrap_or(prefix);
    let folder = prefix.rsplit_once('/').map_or("", |(folder, _)| folder);
    let nearby: Vec<String> = root
        .and_then(|root| std::fs::read_dir(root.join(folder)).ok())
        .map(|entries| {
            let mut names: Vec<String> = entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".mf2"))
                .collect();
            names.sort();
            names
        })
        .unwrap_or_default();
    let shown = if folder.is_empty() {
        "the project's folder".to_string()
    } else {
        format!("`{folder}/`")
    };
    let diagnostic = Diagnostic::error("E0757", format!("no message files are named `{prefix}.<locale>.mf2`"))
        .primary(span(file, trimmed_range(at)), "nothing found")
        .note(format!(
            "`addMessages('{prefix}')` reads every `{base}.<locale>.mf2` in {shown}, from the folder holding `skate.toml`."
        ));
    match nearby.first() {
        Some(_) => diagnostic.help(format!(
            "{shown} holds {}: give the prefix those names start with",
            nearby.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
        )),
        None => diagnostic.help(format!(
            "write the default language's messages in `{prefix}.en.mf2` (with `@locale en` and `---` at its top), or give the prefix of message files that exist"
        )),
    }
}

/// A string literal's value.
fn literal_string(node: &SyntaxNode) -> Option<String> {
    (node.kind() == LITERAL)
        .then(|| string_value(node.text().to_string().trim()))
        .flatten()
}

/// `['en', 'fr']`: each a string literal.
fn literal_strings(node: &SyntaxNode) -> Option<Vec<String>> {
    if node.kind() != ARRAY_EXPR {
        return None;
    }
    node.children()
        .filter(|c| c.kind() != COMMENT)
        .map(|item| literal_string(&item))
        .collect()
}

/// `{ gsw: 'de', 'de-CH': 'fr' }`: each key a name or a string, each
/// value a string literal.
fn literal_pairs(node: &SyntaxNode) -> Option<Vec<(String, String)>> {
    if node.kind() != OBJECT_EXPR {
        return None;
    }
    node.children()
        .filter(|c| c.kind() != COMMENT)
        .map(|field| {
            if field.kind() != OBJECT_FIELD {
                return None;
            }
            let mut parts = field
                .children()
                .filter(|c| is_expr(c.kind()) || c.kind() == NAME_REF || c.kind() == NAME);
            let key_node = parts.next()?;
            let key = match key_node.kind() {
                LITERAL => literal_string(&key_node)?,
                _ => name_text(&key_node),
            };
            let value = field.children().filter(|c| is_expr(c.kind())).last()?;
            if value == key_node {
                return None;
            }
            Some((key, literal_string(&value)?))
        })
        .collect()
}

/// The language of a tag with a region: `fr` for `fr-CA`, `es` for
/// `es-419`. A script (`zh-Hant`) isn't a region.
fn region_of(tag: &str) -> Option<String> {
    let mut parts = tag.split(['-', '_']);
    let language = parts.next()?;
    for part in parts {
        let region = (part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
            || (part.len() == 3 && part.chars().all(|c| c.is_ascii_digit()));
        if region {
            return Some(language.to_string());
        }
    }
    None
}

/// E0756: `Translator.create` used as a value, which the compiler
/// couldn't read the languages of.
pub(super) fn create_as_value(file: FileId, at: Range<usize>) -> Diagnostic {
    Diagnostic::error("E0756", "`Translator.create` can only be called, with its languages written out")
        .primary(span(file, at), "used as a value")
        .note("A translator's languages are read when the program is compiled, so the compiler has to see them in each call.")
        .help("call it where the translator is built: `Translator.create('en', ['en', 'fr'])`")
}

impl Checker<'_> {
    /// What a whole translator is checked for, once its every group is
    /// known: where it's bound with `matchLocale`. Once per chain.
    ///
    /// - a `fallback` target that isn't served (E0759), and an entry that
    ///   changes nothing (L0018);
    /// - each served language not in `complete` whose gaps fall through
    ///   to the default without a `fallback` entry saying so: each gap a
    ///   missing translation (L0016), and the language announced when
    ///   the program starts.
    pub(super) fn check_translator(&mut self, info: &TranslatorInfo) {
        let key = (
            info.at.0,
            info.at.1.start,
            info.groups
                .iter()
                .map(|g| g.prefix.clone())
                .collect::<Vec<_>>(),
        );
        if !self.checked_translators.insert(key) {
            return;
        }
        let mut served: Vec<String> = Vec::new();
        for group in &info.groups {
            for message_file in &group.message_files {
                if !served
                    .iter()
                    .any(|s| i18n::same_locale(s, &message_file.locale))
                {
                    served.push(message_file.locale.clone());
                }
            }
        }
        let (file, at) = info.at.clone();
        let fallback_at = info.fallback_at.clone().unwrap_or(at.clone());
        let is_complete = |tag: &str| info.complete.iter().any(|c| i18n::same_locale(c, tag));
        for (from, to) in &info.fallback {
            if !served.iter().any(|s| i18n::same_locale(s, to)) {
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0759",
                        format!("`fallback` sends `{from}` to `{to}`, which isn't served"),
                    )
                    .primary(span(file, fallback_at.clone()), format!("no message file is in `{to}`"))
                    .note("A fallback entry names a language whose message files fill in for another, so it has to be one this translator serves.")
                    .help(format!(
                        "name one of the served languages: {}",
                        served.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(", ")
                    )),
                );
                continue;
            }
            let changes_nothing = if is_complete(from) {
                Some(format!(
                    "`{from}` is complete, so it has every message and never falls back"
                ))
            } else if i18n::same_locale(from, to) {
                Some(format!("`{from}` is sent to itself"))
            } else if from
                .to_ascii_lowercase()
                .starts_with(&format!("{}-", to.to_ascii_lowercase()))
            {
                Some(format!(
                    "`{from}` is a region of `{to}`, so it takes what it lacks from `{to}` anyway"
                ))
            } else {
                None
            };
            if let Some(why) = changes_nothing {
                self.analysis.lints.push(
                    Diagnostic::warning(
                        "L0018",
                        format!("the fallback entry `{from}: '{to}'` changes nothing"),
                    )
                    .primary(span(file, fallback_at.clone()), "this entry has no effect")
                    .note(format!("{why}."))
                    .help(format!(
                        "remove `{}: '{to}'` from `fallback`",
                        quote_key(from)
                    )),
                );
            }
        }
        let locales = served.clone();
        let chooser = skate_mf2::locale::Served {
            locales: &locales,
            fallback: &info.fallback,
            default: &info.default,
        };
        for group in &info.groups {
            let Some(first) = group.message_files.first() else {
                continue;
            };
            for partial in served.iter().filter(|s| !is_complete(s)) {
                let own = group
                    .message_files
                    .iter()
                    .find(|c| i18n::same_locale(&c.locale, partial));
                let chosen = chooser.list_chosen_chain(partial);
                let filled_by_choice = |written: &str| {
                    chosen.iter().skip(1).any(|locale| {
                        group.message_files.iter().any(|c| {
                            i18n::same_locale(&c.locale, locale) && c.find(written).is_some()
                        })
                    })
                };
                let gaps: Vec<&Typed> = group
                    .typed
                    .iter()
                    .filter(|t| own.is_none_or(|c| c.find(&t.written).is_none()))
                    .filter(|t| !filled_by_choice(&t.written))
                    .collect();
                if gaps.is_empty() {
                    continue;
                }
                let default_message_file = group
                    .message_files
                    .iter()
                    .find(|c| i18n::same_locale(&c.locale, &info.default));
                let file_name = format!("{}.{partial}.mf2", group.prefix);
                let language = skate_mf2::locale::name_language(partial);
                let default_language = skate_mf2::locale::name_language(&info.default);
                match own {
                    Some(message_file) => {
                        for gap in gaps
                            .iter()
                            .filter(|g| !message_file.allowed_gaps.contains(&g.written))
                        {
                            let text = default_message_file
                                .and_then(|c| c.find(&gap.written))
                                .map(|m| m.text.lines().next().unwrap_or_default().to_string())
                                .unwrap_or_default();
                            self.analysis.lints.push(
                                Diagnostic::warning(
                                    "L0016",
                                    format!("`{}` has no `{}`", message_file.name, gap.written),
                                )
                                .primary(
                                    span(message_file.file, message_file.head.clone()),
                                    format!("{language} visitors see it in {default_language}"),
                                )
                                .note(format!(
                                    "`{partial}` isn't complete, so a message it lacks is shown in the default language, {default_language}."
                                ))
                                .help(format!(
                                    "translate it into `{}`: `{} = {text}`; or name the language that should supply {language}'s missing messages, `fallback = {{ {}: '…' }}`; or acknowledge it in the file: `# allow L0016 {}: why`",
                                    message_file.name,
                                    gap.written,
                                    quote_key(partial),
                                    gap.written
                                )),
                            );
                        }
                    }
                    None => {
                        self.analysis.lints.push(
                            Diagnostic::warning(
                                "L0016",
                                format!("`{}` has no {language} message file", group.prefix),
                            )
                            .primary(
                                span(first.file, first.head.clone()),
                                format!("no `{file_name}` beside this"),
                            )
                            .note(format!(
                                "`{partial}` is served from another group's message file, so its visitors see this group's {} messages in {default_language}.",
                                group.typed.len()
                            ))
                            .help(format!(
                                "add `{file_name}`, or name the language that should supply {language}'s missing messages: `fallback = {{ {}: '…' }}`",
                                quote_key(partial)
                            )),
                        );
                    }
                }
                let total = group.typed.len().max(1);
                let translated = group.typed.len() - gaps.len();
                let percent = translated * 100 / total;
                let other = info.complete.iter().find(|c| {
                    !i18n::same_locale(c, &info.default) && !i18n::same_locale(c, partial)
                });
                let mut lines = vec![
                    format!("{language} is served with only {percent}% of its messages translated"),
                    format!(
                        "{} of {} messages in {file_name} are missing, so {language} visitors",
                        gaps.len(),
                        group.typed.len()
                    ),
                    format!("see them in {default_language} (the default) instead."),
                    "To fix it, do one of:".to_string(),
                    format!(
                        "  - translate the missing messages (`skate check --translations --locale {partial}`"
                    ),
                    format!("    lists them with the {default_language} text);"),
                ];
                if let Some(other) = other {
                    lines.push(format!(
                        "  - if another language should supply them, name it: fallback = {{ {}: '{other}' }};",
                        quote_key(partial)
                    ));
                }
                lines.push(format!(
                    "  - if {default_language} is acceptable here, say so: fallback = {{ {}: '{}' }};",
                    quote_key(partial),
                    info.default
                ));
                lines.push(format!(
                    "  - if {language} isn't ready to be served, move {file_name} out of the"
                ));
                lines.push("    folder addMessages reads.".to_string());
                if !self.module.announcements.contains(&lines) {
                    self.module.announcements.push(lines);
                }
            }
        }
    }

    /// E0758: a `fallback` map whose entries lead back to where they
    /// started. Reported once, for the first entry on the circle.
    pub(super) fn check_fallback_cycle(&mut self, info: &TranslatorInfo) {
        let (file, at) = info.at.clone();
        let at = info.fallback_at.clone().unwrap_or(at);
        let mut reported: Vec<String> = Vec::new();
        for (start, _) in &info.fallback {
            if reported.iter().any(|r| i18n::same_locale(r, start)) {
                continue;
            }
            let mut path = vec![start.clone()];
            let mut current = start.clone();
            let mut circle = false;
            while let Some((_, to)) = info
                .fallback
                .iter()
                .find(|(from, _)| i18n::same_locale(from, &current))
            {
                path.push(to.clone());
                if i18n::same_locale(to, start) {
                    circle = true;
                    break;
                }
                if path.len() > info.fallback.len() + 1 {
                    break;
                }
                current = to.clone();
            }
            if !circle {
                continue;
            }
            reported.extend(path.iter().cloned());
            self.analysis.diagnostics.push(
                Diagnostic::error(
                    "E0758",
                    format!("the entries of `fallback` form a cycle: {}", path.join(" → ")),
                )
                .primary(span(file, at.clone()), "these entries lead back to where they start")
                .note("Each fallback entry names the language that supplies another's missing messages. Every chain of entries has to end, at the default language if not before.")
                .help(format!(
                    "remove one of the entries, or point it at a complete language: `{}: '{}'`",
                    quote_key(start),
                    info.default
                )),
            );
        }
    }
}

/// A tag as a record key: `gsw`, or `'de-CH'` in quotes.
fn quote_key(tag: &str) -> String {
    if tag.chars().all(|c| c.is_ascii_alphanumeric()) {
        tag.to_string()
    } else {
        format!("'{tag}'")
    }
}

impl Checker<'_> {
    /// What hover and go-to-definition show of each message.
    fn view_messages(&self, info: &TranslatorInfo) -> MessageView {
        let mut view = MessageView::default();
        let mut served: Vec<String> = Vec::new();
        for group in &info.groups {
            for message_file in &group.message_files {
                if !served
                    .iter()
                    .any(|s| i18n::same_locale(s, &message_file.locale))
                {
                    served.push(message_file.locale.clone());
                }
            }
        }
        for group in &info.groups {
            for typed in &group.typed {
                let default = group
                    .message_files
                    .iter()
                    .find(|c| i18n::same_locale(&c.locale, &info.default))
                    .and_then(|c| c.find(&typed.written).map(|m| (c, m)))
                    .or_else(|| {
                        group
                            .message_files
                            .iter()
                            .find_map(|c| c.find(&typed.written).map(|m| (c, m)))
                    });
                let Some((message_file, message)) = default else {
                    continue;
                };
                let mut hover = format!(
                    "`{}` in {} ({})\n\n```mf2\n{}\n```",
                    typed.written, message_file.name, message_file.locale, message.text
                );
                if let Some(note) = &message.note {
                    hover.push_str("\n\n");
                    hover.push_str(note);
                }
                let (has, lacks): (Vec<&String>, Vec<&String>) = served
                    .iter()
                    .filter(|s| !i18n::same_locale(s, &message_file.locale))
                    .partition(|s| {
                        group.message_files.iter().any(|c| {
                            i18n::same_locale(&c.locale, s) && c.find(&typed.written).is_some()
                        })
                    });
                let join = |list: &[&String]| {
                    list.iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let mut stands = Vec::new();
                if !has.is_empty() {
                    stands.push(format!("Also in {}", join(&has)));
                }
                if !lacks.is_empty() {
                    stands.push(format!("missing in {}", join(&lacks)));
                }
                if !stands.is_empty() {
                    hover.push_str("\n\n");
                    hover.push_str(&stands.join("; "));
                }
                view.messages.push((
                    typed.path.clone(),
                    (message_file.file, message.key_range.clone()),
                    hover,
                ));
            }
        }
        view
    }

    /// Notes the record `ty` and its sections as a translator's.
    fn register_view(&mut self, ty: TypeId, view: &std::rc::Rc<MessageView>, prefix: Vec<String>) {
        self.message_views
            .insert(ty, (view.clone(), prefix.clone()));
        for field in self.sig.types.fields(ty).unwrap_or_default() {
            if matches!(self.sig.types.kind(field.ty), TypeKind::Record(_)) {
                let mut path = prefix.clone();
                path.push(field.name.clone());
                self.register_view(field.ty, view, path);
            }
        }
    }

    /// A field read on a bound translator (or a section of one) that is
    /// a message: noted for the editor.
    pub(super) fn note_message_use(&mut self, base: TypeId, name: &str, name_node: &SyntaxNode) {
        let Some((view, prefix)) = self.message_views.get(&base) else {
            return;
        };
        let mut path = prefix.clone();
        path.push(name.to_string());
        let Some((_, defined, hover)) = view.messages.iter().find(|(p, _, _)| *p == path) else {
            return;
        };
        let use_ = crate::MessageUse {
            file: self.file(),
            range: name_range(name_node),
            defined: defined.clone(),
            hover: hover.clone(),
        };
        self.analysis.messages.push(use_);
    }
}

impl Checker<'_> {
    /// Notes the translator a chain has built so far, for `skate check
    /// --translations`, replacing the shorter chain it extends.
    fn report_translator(&mut self, info: &TranslatorInfo) {
        let at = (info.at.0, info.at.1.start);
        let groups: Vec<i18n::GroupReport> = info
            .groups
            .iter()
            .map(|group| i18n::GroupReport {
                prefix: group.prefix.clone(),
                keys: group.typed.iter().map(|t| t.written.clone()).collect(),
                message_files: group
                    .message_files
                    .iter()
                    .map(|message_file| i18n::MessageFileReport {
                        locale: message_file.locale.clone(),
                        file: message_file.file,
                        name: message_file.name.clone(),
                        messages: message_file
                            .messages
                            .iter()
                            .map(|m| (m.written.clone(), m.text.clone(), m.key_range.start))
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        let prefixes: Vec<&str> = groups.iter().map(|g| g.prefix.as_str()).collect();
        let extends = |other: &i18n::TranslatorReport| {
            other.at == at
                && other.groups.len() < prefixes.len()
                && other
                    .groups
                    .iter()
                    .zip(&prefixes)
                    .all(|(g, p)| g.prefix == *p)
        };
        let known = self.analysis.translators.iter().any(|other| {
            other.at == at
                && other.groups.len() >= prefixes.len()
                && other
                    .groups
                    .iter()
                    .zip(&prefixes)
                    .all(|(g, p)| g.prefix == *p)
        });
        if known {
            return;
        }
        self.analysis.translators.retain(|other| !extends(other));
        self.analysis.translators.push(i18n::TranslatorReport {
            at,
            default: info.default.clone(),
            complete: info.complete.clone(),
            fallback: info.fallback.clone(),
            groups,
        });
    }
}
