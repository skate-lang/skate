//! A standard-library file's documentation as one Markdown page: what
//! `skate doc` prints, and what `make docs` writes to
//! `docs/<minor>/std/<file>.md` (`std/http/status.md` for a nested file,
//! `packages/skate/http/status.sk8`).
//!
//! Every file's page has the same shape:
//!
//! - its title, the file's import path, and the line that imports it
//!   ("Built in: never imported." for a file whose names are built in);
//! - the first paragraph of its `//!`, then what's on the page and every
//!   name on it, alphabetically, then the rest of the `//!` up to its
//!   first heading;
//! - **Recipes**: the `//!` from its first heading on, each heading one
//!   recipe;
//! - **Types**, in source order, each with its signature and `///`, its
//!   members, and beneath it the associated functions that make one and
//!   then its `self` functions and hooks, each in source order;
//! - **Functions and constants**: everything else the file exports;
//! - **Errors**: the types that extend `Error`, and unions of them, laid
//!   out as types are;
//! - where its source is.
//!
//! Every heading has a written id, `{#Redis.call}`: an item's is its path
//! in the file, the tail of its stable id (`@skate.redis.Redis.call`), and
//! a heading in a doc comment has to be written with one. A field, getter,
//! setter or union alternative is shown in its type's signature, so a
//! link to one goes to its type. A `[Name]` link is written as a link to
//! the page and heading that name has: `#Redis.call` on the same page,
//! `http.md#Message.setHeader` on another file's (relative to this
//! page, so `../http.md#…` from `std/http/status.md`), or `http.md`
//! while that file has no `//!` and its page is written by hand. A link
//! to a whole file (`[@skate.http.sk8]`) goes to its page.

use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag};
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Files, Level, Span};
use skate_semantics::docs::file_id;
use skate_semantics::docs::{DocText, FileDocs, Item, ItemKind, Link};
use skate_semantics::{Analysis, NEVER_IMPORTED, Program, STD_FILES, locate_std_file};

/// The deepest heading Markdown has: `######`.
const DEEPEST: usize = 6;

/// The page's own sections, by heading and id.
const RECIPES: (&str, &str) = ("Recipes", "recipes");
const TYPES: (&str, &str) = ("Types", "types");
const FUNCTIONS: (&str, &str) = ("Functions and constants", "functions-and-constants");
const ERRORS: (&str, &str) = ("Errors", "errors");

/// Why `skate doc` wrote no page.
#[derive(Debug)]
pub enum Refusal {
    /// The name given isn't a standard-library file's: the message, with
    /// what to write instead.
    UnknownName(String),
    /// The file, or its documentation, has problems, each said where.
    Problems {
        files: Files,
        diagnostics: Vec<Diagnostic>,
    },
}

/// The page of the standard-library file imported as `name`, from
/// `source`, its text, read from `path`. Its title is a heading of level
/// `top_heading` (1 to 6), and every heading below it is shifted by as
/// much, stopping at `######`.
pub fn render_page(
    name: &str,
    path: &str,
    source: &str,
    top_heading: usize,
) -> Result<String, Refusal> {
    if !STD_FILES.iter().any(|(module, _)| *module == name) {
        return Err(Refusal::UnknownName(describe_unknown_name(name)));
    }
    let (program, file) = build_program(name, path, source);
    let parse = skate_syntax::parse(source);
    if !parse.errors().is_empty() {
        return Err(Refusal::Problems {
            diagnostics: parse.to_diagnostics(file),
            files: program.files,
        });
    }
    let analysis = skate_semantics::analyze(&program);
    let mut errors: Vec<Diagnostic> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == Level::Error)
        .cloned()
        .collect();
    // The examples are checked against the file, so only once it has no
    // errors of its own, as `skate check` does.
    if errors.is_empty() {
        errors = skate_semantics::examples::check(&program, &analysis, &[file]);
    }
    if !errors.is_empty() {
        return Err(Refusal::Problems {
            files: program.files,
            diagnostics: errors,
        });
    }
    let docs = analysis
        .docs
        .file(file)
        .expect("every file of the program has its documentation");
    let mut writer = PageWriter::new(&analysis, docs, top_heading.clamp(1, DEEPEST));
    let page = writer.write_page();
    if !writer.problems.is_empty() {
        return Err(Refusal::Problems {
            files: program.files,
            diagnostics: writer.problems,
        });
    }
    Ok(page)
}

/// Whether `source` has a `//!` comment, which is what makes `make docs`
/// write its page: a file without one keeps its hand-written page.
pub fn has_file_doc(source: &str) -> bool {
    let parse = skate_syntax::parse(source);
    skate_syntax::docs::doc_comments(&parse.syntax_node())
        .iter()
        .any(|comment| matches!(comment.target, skate_syntax::docs::DocTarget::File))
}

/// The standard library with the file `name` read from `path` instead of
/// the copy built in, its doc comments collected: the program the page
/// is written from, and that file's id.
fn build_program(name: &str, path: &str, source: &str) -> (Program, FileId) {
    let mut program = Program::new();
    let mut files = Files::new();
    let mut target = None;
    for info in &program.infos {
        let id = if info.module == name {
            let id = files.add(path, source);
            target = Some(id);
            id
        } else {
            let file = program.files.get(info.id);
            files.add(file.name.clone(), file.text.clone())
        };
        debug_assert_eq!(id, info.id, "files are added back in their order");
    }
    program.files = files;
    program.std_docs = true;
    (
        program,
        target.expect("the name is a standard-library file's"),
    )
}

/// What to say about a `--name` that isn't a standard-library file.
fn describe_unknown_name(name: &str) -> String {
    let wanted = if name.starts_with('@') {
        name.to_string()
    } else {
        format!("@skate.{name}")
    };
    let nearest = STD_FILES
        .iter()
        .map(|(module, _)| *module)
        .filter(|module| measure_distance(module, &wanted) <= 2)
        .min_by_key(|module| measure_distance(module, &wanted));
    let fix = match nearest {
        Some(module) => format!("did you mean `--name {module}`?"),
        None => "name one as it's imported, such as `--name @skate.http`; its file is \
                 `packages/skate/http.sk8`."
            .to_string(),
    };
    format!(
        "`{name}` isn't a standard-library file, and `skate doc` writes a standard-library \
         file's page: {fix}"
    )
}

/// The edits that turn `a` into `b`, counted in characters.
fn measure_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substituted = previous + usize::from(ca != *cb);
            previous = row[j + 1];
            row[j + 1] = substituted.min(previous + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// Whose heading an id is.
enum Claim {
    /// One of the page's own sections, by its heading.
    Section(&'static str),
    /// An item's, by where its name is.
    Item(Range<usize>),
    /// A heading in a doc comment, by where it is.
    Heading(Range<usize>),
}

/// An item with a heading of its own.
struct Entry<'a> {
    item: &'a Item,
    /// The heading's text: `call` for a `self` function beneath its type,
    /// `Redis.configure` for an associated one, the name otherwise.
    heading: String,
}

impl Entry<'_> {
    /// The heading's id: the item's path in its file.
    fn id(&self) -> String {
        self.item.path.join(".")
    }
}

/// A type, with what's shown beneath it.
struct TypeEntry<'a> {
    item: &'a Item,
    /// Its fields, getters and setters, or its alternatives, exported or
    /// not, in source order.
    members: Vec<&'a Item>,
    /// The associated functions, then the `self` functions.
    functions: Vec<Entry<'a>>,
}

/// Writes one file's page, collecting the problems that stop it.
struct PageWriter<'a> {
    analysis: &'a Analysis,
    docs: &'a FileDocs,
    /// The title's level.
    top: usize,
    /// Every heading id on the page, with whose heading has it.
    ids: HashMap<String, Claim>,
    problems: Vec<Diagnostic>,
}

impl<'a> PageWriter<'a> {
    fn new(analysis: &'a Analysis, docs: &'a FileDocs, top: usize) -> Self {
        PageWriter {
            analysis,
            docs,
            top,
            ids: HashMap::new(),
            problems: Vec::new(),
        }
    }

    fn write_page(&mut self) -> String {
        let (types, functions) = self.sort_items();
        let (errors, types): (Vec<_>, Vec<_>) =
            types.into_iter().partition(|entry| self.is_error(entry));
        let doc = self.docs.doc.as_ref();
        let parts = doc.map(|doc| split_file_doc(&doc.markdown));
        let has_recipes = parts.as_ref().is_some_and(|p| p.recipes.is_some());
        let mut sections = Vec::new();
        if has_recipes {
            sections.push(RECIPES);
        }
        if !types.is_empty() {
            sections.push(TYPES);
        }
        if !functions.is_empty() {
            sections.push(FUNCTIONS);
        }
        if !errors.is_empty() {
            sections.push(ERRORS);
        }
        for (heading, id) in &sections {
            self.ids.insert(id.to_string(), Claim::Section(heading));
        }
        let mut names: Vec<(String, String)> = Vec::new();
        for entry in types.iter().chain(&errors) {
            self.claim_id(
                &entry.item.path[0],
                Claim::Item(entry.item.name_range.clone()),
            );
            names.push((entry.item.path[0].clone(), entry.item.path[0].clone()));
            for function in &entry.functions {
                self.claim_id(
                    &function.id(),
                    Claim::Item(function.item.name_range.clone()),
                );
                names.push((function.heading.clone(), function.id()));
            }
        }
        for entry in &functions {
            self.claim_id(&entry.id(), Claim::Item(entry.item.name_range.clone()));
            names.push((entry.heading.clone(), entry.id()));
        }

        let mut blocks = vec![format!("{} {}", self.hashes(0), self.docs.module)];
        blocks.push(self.write_import());
        if let (Some(doc), Some(parts)) = (doc, &parts)
            && let Some(first) = &parts.first
        {
            blocks.push(self.rewrite(doc, first.clone(), self.top + 2));
        }
        if !sections.is_empty() {
            let listed: Vec<String> = sections
                .iter()
                .map(|(heading, id)| format!("[{heading}](#{id})"))
                .collect();
            blocks.push(format!("**On this page:** {}", listed.join(" · ")));
        }
        if !names.is_empty() {
            blocks.push(format!("**All names:** {}", list_names(names).join(" · ")));
        }
        if let (Some(doc), Some(parts)) = (doc, &parts) {
            blocks.push(self.rewrite(doc, parts.rest.clone(), self.top + 2));
            if let Some(recipes) = &parts.recipes {
                blocks.push(self.write_section_heading(RECIPES));
                blocks.push(self.rewrite(doc, recipes.clone(), self.top + 2));
            }
        }
        if !types.is_empty() {
            blocks.push(self.write_section_heading(TYPES));
            for entry in &types {
                self.write_type(entry, &mut blocks);
            }
        }
        if !functions.is_empty() {
            blocks.push(self.write_section_heading(FUNCTIONS));
            for entry in &functions {
                self.write_entry(entry, self.top + 2, &mut blocks);
            }
        }
        if !errors.is_empty() {
            blocks.push(self.write_section_heading(ERRORS));
            for entry in &errors {
                self.write_type(entry, &mut blocks);
            }
        }
        let file = locate_std_file(&self.docs.module).unwrap_or_default();
        blocks.push(format!("Source: `packages/skate/{file}.sk8`"));
        let blocks: Vec<String> = blocks.into_iter().filter(|b| !b.is_empty()).collect();
        format!("{}\n", blocks.join("\n\n"))
    }

    /// The exported items, as types with what goes beneath each, and the
    /// rest.
    fn sort_items(&self) -> (Vec<TypeEntry<'a>>, Vec<Entry<'a>>) {
        let items: Vec<&'a Item> = self.docs.items.iter().collect();
        let mut types: Vec<TypeEntry<'a>> = items
            .iter()
            .filter(|item| item.kind == ItemKind::Type && item.exported)
            .map(|item| TypeEntry {
                item,
                members: Vec::new(),
                functions: Vec::new(),
            })
            .collect();
        let position = |types: &[TypeEntry], name: &str| {
            types.iter().position(|entry| entry.item.path[0] == name)
        };
        let mut selfs: Vec<(usize, Entry<'a>)> = Vec::new();
        let mut functions = Vec::new();
        for item in items {
            let owner = position(&types, &item.path[0]).filter(|_| item.path.len() >= 2);
            match (item.kind, owner) {
                (ItemKind::Type, _) => {}
                (
                    ItemKind::Field | ItemKind::Getter | ItemKind::Setter | ItemKind::Alternative,
                    Some(at),
                ) => types[at].members.push(item),
                _ if !item.exported => {}
                (ItemKind::Associated, Some(at)) if item.path.len() == 2 => {
                    types[at].functions.push(Entry {
                        item,
                        heading: item.path.join("."),
                    });
                }
                // A hook goes beneath the type of its first operand:
                // `@toString(RedisCommand)` beneath `RedisCommand`.
                (ItemKind::Hook, _) => {
                    let operand = item.path[0]
                        .split_once('(')
                        .map(|(_, operands)| operands.split([',', ')']).next().unwrap_or(""))
                        .unwrap_or("");
                    let entry = Entry {
                        item,
                        heading: item.path[0].clone(),
                    };
                    match position(&types, operand) {
                        Some(at) => selfs.push((at, entry)),
                        None => functions.push(entry),
                    }
                }
                (ItemKind::SelfFunction | ItemKind::Property, Some(at)) if item.path.len() == 2 => {
                    selfs.push((
                        at,
                        Entry {
                            item,
                            heading: item.path[1].clone(),
                        },
                    ));
                }
                _ => functions.push(Entry {
                    item,
                    heading: item.path.join("."),
                }),
            }
        }
        for (at, entry) in selfs {
            types[at].functions.push(entry);
        }
        (types, functions)
    }

    /// Whether a type is an error: a record type that extends `Error`, or
    /// a union of them (`RedisError = ConnectError | CommandError`).
    fn is_error(&self, entry: &TypeEntry) -> bool {
        let types = &self.analysis.types;
        let extends_error = |decl: &skate_semantics::types::TypeDecl| {
            decl.ancestors.iter().any(|ancestor| {
                let ancestor = types.decl(*ancestor);
                // `Error` is built in, declared by `@skate.result`.
                ancestor.name == "Error"
                    && self
                        .analysis
                        .docs
                        .files
                        .iter()
                        .any(|f| f.file == ancestor.file && f.module == "@skate.result")
            })
        };
        let name = &entry.item.path[0];
        if let Some((_, decl)) = types
            .decls()
            .find(|(_, decl)| decl.file == self.docs.file && &decl.name == name && !decl.local)
        {
            return extends_error(decl);
        }
        // An alternative is written as a name, which the file declares or
        // imports: a standard-library type's, so every type of that name
        // is looked at.
        let alternatives: Vec<&&Item> = entry
            .members
            .iter()
            .filter(|member| member.kind == ItemKind::Alternative)
            .collect();
        !alternatives.is_empty()
            && alternatives.iter().all(|alternative| {
                let mut named = types
                    .decls()
                    .filter(|(_, decl)| decl.name == alternative.signature && !decl.local)
                    .peekable();
                named.peek().is_some() && named.all(|(_, decl)| extends_error(decl))
            })
    }

    /// Notes that a heading has this id, reporting a second heading that
    /// has it too. The page's sections and its items claim theirs first,
    /// so a second is always a heading in a doc comment.
    fn claim_id(&mut self, id: &str, claim: Claim) {
        let Some(first) = self.ids.get(id) else {
            self.ids.insert(id.to_string(), claim);
            return;
        };
        let (Claim::Heading(range) | Claim::Item(range)) = &claim else {
            unreachable!("a section's id is claimed once");
        };
        let diagnostic = Diagnostic::error(
            "E0771",
            format!(
                "`{id}` is the id of two headings on `{}`'s page",
                self.docs.module
            ),
        )
        .primary(self.span(range.clone()), "a second heading with this id");
        let diagnostic = match first {
            Claim::Heading(first) => diagnostic
                .secondary(self.span(first.clone()), "the first")
                .help("give one of them another id"),
            Claim::Item(first) => diagnostic
                .secondary(self.span(first.clone()), "this item's heading has it")
                .help(
                    "give the heading in the doc comment another id: an item's heading has \
                     the item's name as its id",
                ),
            Claim::Section(heading) => diagnostic
                .note(format!("`{id}` is the id of the page's {heading} section."))
                .help("give the heading in the doc comment another id"),
        };
        self.problems.push(diagnostic);
    }

    fn span(&self, range: Range<usize>) -> Span {
        Span {
            file: self.docs.file,
            start: range.start,
            end: range.end,
        }
    }

    /// `#` for the title, shifted by `depth`, stopping at `######`.
    fn hashes(&self, depth: usize) -> String {
        "#".repeat((self.top + depth).min(DEEPEST))
    }

    fn write_section_heading(&self, (heading, id): (&str, &str)) -> String {
        format!("{} {heading} {{#{id}}}", self.hashes(1))
    }

    /// The line that imports the file's names, as the formatter lays it
    /// out.
    fn write_import(&self) -> String {
        let module = &self.docs.module;
        if NEVER_IMPORTED.contains(&module.as_str()) {
            return "Built in: never imported.".to_string();
        }
        let names: Vec<&str> = self
            .docs
            .items
            .iter()
            .filter(|item| item.exported && item.path.len() == 1)
            .filter(|item| {
                matches!(
                    item.kind,
                    ItemKind::Type | ItemKind::Function | ItemKind::Constant
                )
            })
            .map(|item| item.path[0].as_str())
            .collect();
        if names.is_empty() {
            return String::new();
        }
        let line = format!("import {module} [{}];\n", names.join(", "));
        let line = skate_format::format(&line).unwrap_or(line);
        format!("```sk8\n{line}```")
    }

    fn write_type(&mut self, entry: &TypeEntry<'a>, blocks: &mut Vec<String>) {
        let item = entry.item;
        let name = &item.path[0];
        blocks.push(format!("{} {name} {{#{name}}}", self.hashes(2)));
        blocks.push(format!("```sk8\n{}\n```", write_type_signature(entry)));
        if let Some(doc) = &item.doc {
            blocks.push(self.rewrite(doc, 0..doc.markdown.len(), self.top + 3));
        }
        let mut documented = Vec::new();
        for member in entry.members.iter().filter(|m| m.exported) {
            if let Some(doc) = &member.doc {
                let text = self.rewrite(doc, 0..doc.markdown.len(), self.top + 4);
                documented.push(format!(
                    "- `{}`: {}",
                    member.signature,
                    text.replace('\n', "\n  ").replace("\n  \n", "\n\n")
                ));
            }
        }
        if !documented.is_empty() {
            blocks.push(documented.join("\n"));
        }
        for function in &entry.functions {
            self.write_entry(function, self.top + 3, blocks);
        }
    }

    fn write_entry(&mut self, entry: &Entry<'a>, level: usize, blocks: &mut Vec<String>) {
        blocks.push(format!(
            "{} {} {{#{}}}",
            "#".repeat(level.min(DEEPEST)),
            entry.heading,
            entry.id()
        ));
        blocks.push(format!("```sk8\n{}\n```", entry.item.signature));
        if let Some(doc) = &entry.item.doc {
            blocks.push(self.rewrite(doc, 0..doc.markdown.len(), level + 1));
        }
    }

    /// `range` of a doc comment's Markdown as it goes on the page: each
    /// `[Name]` a link to its page and heading, and each heading shifted
    /// so that `#` is a heading of level `base`.
    fn rewrite(&mut self, doc: &DocText, range: Range<usize>, base: usize) -> String {
        let markdown = &doc.markdown;
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for link in doc
            .links
            .iter()
            .filter(|link| range.start <= link.range.start && link.range.end <= range.end)
        {
            if let Some(written) = self.write_link(doc, link) {
                edits.push((link.range.clone(), written));
            }
        }
        let parser = Parser::new_ext(markdown, Options::ENABLE_HEADING_ATTRIBUTES);
        for (event, at) in parser.into_offset_iter() {
            let Event::Start(Tag::Heading { level, id, .. }) = event else {
                continue;
            };
            if at.start < range.start || at.end > range.end {
                continue;
            }
            let heading = &markdown[at.clone()];
            let line_end = at.start + heading.find('\n').unwrap_or(heading.len());
            let line = &markdown[at.start..line_end];
            match id {
                Some(id) => {
                    let source = doc.source_offset(at.start)..doc.source_offset(line_end);
                    self.claim_id(&id, Claim::Heading(source));
                }
                None => self.report_missing_id(doc, at.start, line_end),
            }
            let hashes = "#".repeat((base + level as usize - 1).min(DEEPEST));
            let indent = line.len() - line.trim_start().len();
            let written = line[indent..].chars().take_while(|&c| c == '#').count();
            if written > 0 {
                let start = at.start + indent;
                edits.push((start..start + written, hashes));
            } else {
                // A heading underlined with `===` or `---`: the same
                // heading written with `#`, its underline dropped.
                edits.push((at.start..at.start, format!("{hashes} ")));
                let text = heading.trim_end();
                if let Some(underline) = text.rfind('\n') {
                    edits.push((at.start + underline..at.start + text.len(), String::new()));
                }
            }
        }
        edits.sort_by_key(|(at, _)| at.start);
        let mut out = String::new();
        let mut from = range.start;
        for (at, text) in edits {
            out.push_str(&markdown[from..at.start]);
            out.push_str(&text);
            from = at.end;
        }
        out.push_str(&markdown[from..range.end]);
        out.trim().to_string()
    }

    /// `[Name]` as a link to its page and heading, or `None` (and the
    /// problem noted) when there's no heading for it.
    fn write_link(&mut self, doc: &DocText, link: &Link) -> Option<String> {
        let at = doc.source_offset(link.range.start + 1);
        let span = self.span(at..doc.source_offset(link.range.end - 1));
        let Some(target) = &link.target else {
            // The checker's own report, which offers the nearest name.
            let found = self
                .analysis
                .lints
                .iter()
                .find(|d| d.code == "L0012" && d.primary_span().is_some_and(|s| s == span));
            let mut diagnostic = found.cloned().unwrap_or_else(|| {
                Diagnostic::error(
                    "L0012",
                    format!(
                        "this doc comment links to `{}`, which names nothing",
                        link.text
                    ),
                )
                .primary(span, "names nothing")
            });
            diagnostic.level = Level::Error;
            self.problems.push(diagnostic);
            return None;
        };
        match self.locate(target) {
            // A whole file's link shows what code imports it by.
            Ok(href) => {
                let shown = STD_FILES
                    .iter()
                    .find(|(module, _)| file_id(module) == *target)
                    .map_or(link.text.as_str(), |(module, _)| module);
                Some(format!("[`{shown}`]({href})"))
            }
            Err(module) => {
                self.problems.push(
                    Diagnostic::error(
                        "L0012",
                        format!(
                            "this doc comment links to `{}`, which `{module}` doesn't export, so \
                             its page has no heading for it",
                            link.text
                        ),
                    )
                    .primary(span, "not exported")
                    .note(
                        "A page shows what its file exports, and a link goes to a heading on one.",
                    )
                    .help(format!(
                        "{}, or write it as code (`` `{}` ``) instead of a link",
                        if self.is_member(target) {
                            "make it public by taking away its `private`"
                        } else {
                            "export it"
                        },
                        link.text
                    )),
                );
                None
            }
        }
    }

    /// Whether `id` names a member of a type: a field, getter, setter or
    /// alternative.
    fn is_member(&self, id: &str) -> bool {
        self.analysis.docs.item(id).is_some_and(|item| {
            matches!(
                item.kind,
                ItemKind::Field | ItemKind::Getter | ItemKind::Setter | ItemKind::Alternative
            )
        })
    }

    /// Where the item `id` names is: `#Redis.call` on this page,
    /// `http.md#Message.setHeader` on another's. A member of a type is
    /// shown in its type's signature, so it's found at its type. `Err`
    /// with its file when that file doesn't export it.
    fn locate(&self, id: &str) -> Result<String, String> {
        let module = STD_FILES
            .iter()
            .map(|(module, _)| *module)
            .filter(|module| id.starts_with(&format!("{module}.")))
            .max_by_key(|module| module.len())
            .ok_or_else(|| id.to_string())?;
        let page = self.find_page(module);
        if id == file_id(module) {
            return Ok(page);
        }
        let item = self
            .analysis
            .docs
            .item(id)
            .filter(|item| item.exported)
            .ok_or_else(|| module.to_string())?;
        let anchor = match item.kind {
            ItemKind::Field | ItemKind::Getter | ItemKind::Setter | ItemKind::Alternative => {
                item.path[0].clone()
            }
            _ => item.path.join("."),
        };
        if module == self.docs.module {
            Ok(format!("#{anchor}"))
        } else if self.is_written(module) {
            Ok(format!("{page}#{anchor}"))
        } else {
            Ok(page)
        }
    }

    /// The page of the std file `module`, from this page's folder:
    /// `redis.md` beside it, `http/status.md` below it, `../http.md` above.
    fn find_page(&self, module: &str) -> String {
        let here = locate_std_file(&self.docs.module).unwrap_or_default();
        let there = locate_std_file(module).unwrap_or_default();
        let mut folder: Vec<&str> = here.split('/').collect();
        folder.pop();
        let target: Vec<&str> = there.split('/').collect();
        let shared = folder
            .iter()
            .zip(&target)
            .take_while(|(a, b)| a == b)
            .count()
            .min(target.len() - 1);
        let mut parts: Vec<&str> = vec![".."; folder.len() - shared];
        parts.extend(&target[shared..]);
        format!("{}.md", parts.join("/"))
    }

    /// Whether `skate doc` writes the page of the std file `module`: it
    /// does for a file with a `//!` comment. A page written by hand
    /// doesn't have an item's heading ids, so a link to its item goes to
    /// the page, and to the heading once the file has its `//!` and its
    /// page is written again.
    fn is_written(&self, module: &str) -> bool {
        self.analysis
            .docs
            .files
            .iter()
            .any(|file| file.module == module && file.doc.is_some())
    }

    /// E0770: a heading in a doc comment written without an id.
    fn report_missing_id(&mut self, doc: &DocText, start: usize, end: usize) {
        let line = doc.markdown[start..end].trim();
        let text = line.trim_start_matches('#').trim();
        let id = write_id(text);
        let span = self.span(doc.source_offset(start)..doc.source_offset(end));
        let at = self.span(span.end..span.end);
        self.problems.push(
            Diagnostic::error(
                "E0770",
                format!("the heading `{text}` has no id, so nothing can link to it"),
            )
            .primary(span, "needs an id")
            .note(
                "Every heading on a page is written with an id, `{#id}` at its end, which a \
                 link and the contents find it by however its words change.",
            )
            .suggest(
                format!("give it one: `{text} {{#{id}}}`"),
                [Edit::insert(at, format!(" {{#{id}}}"))],
                Applicability::NeedsReview,
            ),
        );
    }
}

/// A type's signature as its page shows it: a record's members one to a
/// line, with `…` for those its file keeps private.
fn write_type_signature(entry: &TypeEntry) -> String {
    let signature = &entry.item.signature;
    let Some(header) = signature.strip_suffix("{ … }") else {
        return signature.clone();
    };
    let shown: Vec<&&Item> = entry
        .members
        .iter()
        .filter(|m| m.kind != ItemKind::Alternative && m.exported)
        .collect();
    if shown.is_empty() {
        return signature.clone();
    }
    let mut out = format!("{header}{{\n");
    for member in &shown {
        out.push_str(&format!("    {},\n", member.signature));
    }
    if shown.len() < entry.members.len() {
        out.push_str("    …\n");
    }
    out.push('}');
    out
}

/// The list of every name on the page, alphabetical, each a link to its
/// heading. A name two headings share says whose each is: `call (Redis)`.
fn list_names(mut names: Vec<(String, String)>) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (label, _) in &names {
        *counts.entry(label.clone()).or_default() += 1;
    }
    names.sort();
    names
        .iter()
        .map(|(label, id)| {
            let owner = id.rsplit_once('.').map(|(owner, _)| owner);
            match owner {
                Some(owner) if counts[label] > 1 => format!("[`{label}` ({owner})](#{id})"),
                _ => format!("[`{label}`](#{id})"),
            }
        })
        .collect()
}

/// An id for a heading from its words: lowercase, joined by `-`.
fn write_id(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join("-")
}

/// The parts of a `//!` comment's Markdown.
struct FileDocParts {
    /// Its first block, when that's a paragraph.
    first: Option<Range<usize>>,
    /// The rest, up to its first heading.
    rest: Range<usize>,
    /// From its first heading on.
    recipes: Option<Range<usize>>,
}

fn split_file_doc(markdown: &str) -> FileDocParts {
    let mut first = None;
    let mut heading = None;
    let mut depth = 0usize;
    let mut blocks = 0usize;
    let parser = Parser::new_ext(markdown, Options::ENABLE_HEADING_ATTRIBUTES);
    for (event, at) in parser.into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    blocks += 1;
                    if matches!(tag, Tag::Heading { .. }) {
                        heading = Some(at.start);
                        break;
                    }
                    if blocks == 1 && matches!(tag, Tag::Paragraph) {
                        first = Some(at.clone());
                    }
                }
                depth += 1;
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            _ if depth == 0 => blocks += 1,
            _ => {}
        }
    }
    let end = heading.unwrap_or(markdown.len());
    let start = first.as_ref().map_or(0, |first| first.end);
    FileDocParts {
        first,
        rest: start..end.max(start),
        recipes: heading.map(|at| at..markdown.len()),
    }
}
