//! Documentation: every item a doc comment can document, its doc
//! comment's Markdown, and the links in it resolved.
//!
//! Each item is named by an **id** that stays the same from one version
//! to the next, so a page about it, a link to it and a release's record of
//! its signature can all be found by it: the file's import path, then the
//! item's path inside the file, joined with dots. A file's own id is its
//! import path then `.sk8`, so it can't be an item's: `lib/users/admin.sk8`
//! is `lib.users.admin.sk8`, and an item `admin` that `lib/users.sk8`
//! exports is `lib.users.admin`. No top-level name can be `sk8`, exported
//! or not (E0234), for the same reason.
//!
//! | item | id |
//! |---|---|
//! | a file | `@skate.http.sk8` |
//! | a type, constant or function | `@skate.http.Request`, `lib.money.add` |
//! | an associated declaration | `@skate.timestamp.Duration.fromMinutes` |
//! | a `self` function or getter | `@skate.timestamp.Duration.toIso` |
//! | a field | `lib.money.Money.cents` |
//! | a setter | `lib.money.Money.cents.setter` |
//! | a union member | `@skate.http.BodyFormat.'json'` |
//! | a hook | `@skate.timestamp.@add(Duration,Duration)` |
//!
//! A `self` function is named under its `self` type, since a file may
//! declare one name for several types. A generic one, `self: $M extends
//! Message`, is named under its constraint (`Message.setHeader`), and a
//! structural one under the type as written without spaces
//! (`$Item[].map`). A hook is named by its operand types, since one file
//! declares `@add` for several pairs of them. A setter is a part of its
//! member, so it's named under it.
//!
//! The id is the one place this naming is decided ([`item_id`] and
//! [`file_id`]); links,
//! hover and the JSON all go through it.

use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{BrokenLink, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use skate_diagnostics::FileId;
use skate_syntax::SyntaxKind::*;
use skate_syntax::docs::{DocComment, DocTarget, doc_comments};
use skate_syntax::{Parse, SyntaxNode, SyntaxToken, trimmed_range};

use crate::collect::{Tables, close_enough, declaration_key, name_text};
use crate::{Analysis, Def, DefKind, Program};

/// The documentation of a program: one entry per file, in program order.
#[derive(Debug, Default, Clone)]
pub struct Docs {
    pub files: Vec<FileDocs>,
    /// Item ids to (file index, item index).
    pub(crate) index: HashMap<String, (usize, usize)>,
    /// The constants whose signature has no type yet, by (file index,
    /// item index), and how many expressions had a type when it was
    /// collected: a standard-library constant's type is known once
    /// something reads it, which may be the program's own code.
    untyped: Vec<(usize, usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct FileDocs {
    pub file: FileId,
    /// Its import path; its id is [`file_id`] of it.
    pub module: String,
    /// The `//!` comment.
    pub doc: Option<DocText>,
    /// Every item that can be documented, documented or not, in the order
    /// they're declared.
    pub items: Vec<Item>,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    /// The path inside the file: `["Duration", "toIso"]`.
    pub path: Vec<String>,
    pub kind: ItemKind,
    /// Whether code in other files can use it: an exported declaration,
    /// or a member of an exported type that isn't `private`.
    pub exported: bool,
    /// The declaration without its body, on one line:
    /// `constant add = (a: Money, b: Money): Money`.
    pub signature: String,
    pub doc: Option<DocText>,
    /// Where its name is in its file.
    pub name_range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Type,
    /// A constant whose value isn't a function.
    Constant,
    Function,
    SelfFunction,
    /// A `self` function declared with `property`, read without `()`.
    Property,
    Associated,
    Hook,
    Field,
    Getter,
    Setter,
    Alternative,
}

impl ItemKind {
    /// The name the JSON uses.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Type => "type",
            ItemKind::Constant => "constant",
            ItemKind::Function => "function",
            ItemKind::SelfFunction => "selfFunction",
            ItemKind::Property => "property",
            ItemKind::Associated => "associated",
            ItemKind::Hook => "hook",
            ItemKind::Field => "field",
            ItemKind::Getter => "getter",
            ItemKind::Setter => "setter",
            ItemKind::Alternative => "alternative",
        }
    }
}

/// A doc comment's text.
#[derive(Debug, Clone)]
pub struct DocText {
    /// Markdown: the comment's lines without their markers.
    pub markdown: String,
    pub links: Vec<Link>,
    /// Fenced code blocks, in order.
    pub examples: Vec<Example>,
    /// The comment in its file, from the first marker to the end.
    pub range: Range<usize>,
    /// Each line: where it starts in `markdown`, where in the file, and
    /// how long it is.
    lines: Vec<(usize, usize, usize)>,
}

/// `[Name]` in a doc comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The name as written between the brackets.
    pub text: String,
    /// Where it is in the Markdown, brackets included.
    pub range: Range<usize>,
    /// The id it names, or `None` when it names nothing (a warning).
    pub target: Option<String>,
}

/// A fenced code block in a doc comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    /// The fence's language (`sk8`, `toml`), empty when it names none.
    pub language: String,
    pub code: String,
    /// Where the code starts in the Markdown.
    pub start: usize,
    /// Where each piece of `code` starts, in `code` and in the Markdown.
    pieces: Vec<(usize, usize)>,
}

impl Example {
    /// The offset in the Markdown of offset `at` in the code.
    pub fn markdown_offset(&self, at: usize) -> usize {
        match self.pieces.iter().rev().find(|(code, _)| *code <= at) {
            Some((code, markdown)) => markdown + (at - code),
            None => self.start,
        }
    }
}

impl DocText {
    fn new(doc: &DocComment) -> DocText {
        let mut lines = Vec::new();
        let mut markdown = String::new();
        for (i, (line, source)) in doc.content().into_iter().enumerate() {
            if i > 0 {
                markdown.push('\n');
            }
            lines.push((markdown.len(), source, line.len()));
            markdown.push_str(&line);
        }
        let (links, examples) = read_markdown(&markdown);
        DocText {
            markdown,
            links,
            examples,
            range: doc.range(),
            lines,
        }
    }

    /// The offset in the file of offset `at` in the Markdown.
    pub fn source_offset(&self, at: usize) -> usize {
        let line = self
            .lines
            .iter()
            .rev()
            .find(|(start, _, _)| *start <= at)
            .or(self.lines.first());
        match line {
            Some((start, source, len)) => source + (at.saturating_sub(*start)).min(*len),
            None => self.range.start,
        }
    }
}

/// The links and code blocks of some Markdown. A link is `[Name]` or
/// `[Name][]` that no `[Name]: url` line defines, whose text could be a
/// name (`[0]` in prose is just brackets).
fn read_markdown(markdown: &str) -> (Vec<Link>, Vec<Example>) {
    let mut links = Vec::new();
    let mut found = |broken: BrokenLink<'_>| {
        if matches!(broken.link_type, LinkType::Shortcut | LinkType::Collapsed)
            && looks_like_a_name(&broken.reference)
        {
            links.push(Link {
                text: broken.reference.to_string(),
                range: broken.span.clone(),
                target: None,
            });
        }
        None
    };
    let parser =
        Parser::new_with_broken_link_callback(markdown, Options::empty(), Some(&mut found));
    let mut examples = Vec::new();
    let mut open: Option<Example> = None;
    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => continue,
                };
                open = Some(Example {
                    language,
                    code: String::new(),
                    start: usize::MAX,
                    pieces: Vec::new(),
                });
            }
            Event::Text(text) => {
                if let Some(example) = &mut open {
                    example.start = example.start.min(range.start);
                    example.pieces.push((example.code.len(), range.start));
                    example.code.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(mut example) = open.take() {
                    if example.start == usize::MAX {
                        example.start = range.end;
                    }
                    examples.push(example);
                }
            }
            _ => {}
        }
    }
    links.sort_by_key(|link| link.range.start);
    (links, examples)
}

/// `Name`, `Type.member`, `@skate.http.Request`, `Kind.'circle'`.
fn looks_like_a_name(text: &str) -> bool {
    let segment = |segment: &str, first: bool| {
        if !first && segment.len() >= 2 && segment.starts_with('\'') && segment.ends_with('\'') {
            return true;
        }
        let rest = segment.strip_prefix('@').unwrap_or(segment);
        let mut chars = rest.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    text.split('.')
        .enumerate()
        .all(|(i, part)| segment(part, i == 0))
}

/// The id of the file imported as `module`: `@skate.http.sk8`.
pub fn file_id(module: &str) -> String {
    format!("{module}.{FILE_SEGMENT}")
}

/// The last segment of a file's id, which no export may be named.
pub const FILE_SEGMENT: &str = "sk8";

/// The id of the item at `path` in the file imported as `module`. A
/// file's own id is [`file_id`].
pub fn item_id(module: &str, path: &[String]) -> String {
    let mut id = module.to_string();
    for segment in path {
        id.push('.');
        id.push_str(segment);
    }
    id
}

impl Analysis {
    /// The item the name at `offset` in `file` declares or refers to,
    /// with where that name is: a declaration's own name, a name that
    /// resolves to one, or a member read from a value (`total.cents`,
    /// `span.toIso()`), found through the value's type and the types it
    /// extends.
    pub fn item_at(
        &self,
        program: &Program,
        file: FileId,
        offset: usize,
    ) -> Option<(Range<usize>, &Item)> {
        if let Some(item) = self.docs.item_named_at(file, offset) {
            return Some((item.name_range.clone(), item));
        }
        let parse = skate_syntax::parse(&program.files.get(file).text);
        let token = parse
            .syntax_node()
            .token_at_offset(u32::try_from(offset).ok()?.into())
            .find(|token| matches!(token.kind(), IDENT | HOOK_NAME))?;
        let range = skate_syntax::byte_range(token.text_range());
        if let Some((target, declared)) = self.definition_at(file, offset)
            && let Some(item) = self.docs.item_named_at(target, declared.start)
        {
            return Some((range, item));
        }
        let member = token.parent().filter(|node| node.kind() == NAME_REF)?;
        let access = member.parent().filter(|node| node.kind() == FIELD_EXPR)?;
        let receiver = access.children().next().filter(|node| node != &member)?;
        let ty = self.type_of(file, &trimmed_range(&receiver))?;
        let crate::types::TypeKind::Named(decl, _) = self.types.kind(ty) else {
            return None;
        };
        let item = self
            .types
            .decl(*decl)
            .ancestors
            .iter()
            .find_map(|ancestor| {
                let ancestor = self.types.decl(*ancestor);
                let module = &program.info(ancestor.file).module;
                let path = [
                    ancestor.name.clone(),
                    skate_syntax::names::normalized(token.text()).into_owned(),
                ];
                self.docs.item(&item_id(module, &path))
            })?;
        Some((range, item))
    }
}

impl Docs {
    /// The item with this id.
    pub fn item(&self, id: &str) -> Option<&Item> {
        self.index
            .get(id)
            .map(|(file, item)| &self.files[*file].items[*item])
    }

    /// A file's documentation.
    pub fn file(&self, file: FileId) -> Option<&FileDocs> {
        self.files.iter().find(|docs| docs.file == file)
    }

    /// The item whose name is at `offset` in `file`.
    pub fn item_named_at(&self, file: FileId, offset: usize) -> Option<&Item> {
        self.file(file)?
            .items
            .iter()
            .find(|item| item.name_range.start <= offset && offset <= item.name_range.end)
    }

    /// The item a definition declares.
    pub fn item_of(&self, program: &Program, def: &Def) -> Option<&Item> {
        let (path, _) = def_path(def, None)?;
        self.item(&item_id(&program.info(def.file).module, &path))
    }
}

/// Collects every file's items and resolves their links, reporting the
/// ones that name nothing (L0012).
/// Adds the items of the files of `parsed` to the analysis's docs,
/// after the files already there. Their links are resolved by
/// [`finish`], once every file's items are known.
pub(crate) fn collect(
    program: &Program,
    parsed: &[(FileId, Parse)],
    tables: &Tables,
    analysis: &mut Analysis,
) {
    let mut docs = std::mem::take(&mut analysis.docs);
    let first = docs.files.len();
    for (file, parse) in parsed {
        let module = program.info(*file).module.clone();
        let root = parse.syntax_node();
        // The standard library's items are always collected, since a
        // project's doc links resolve against them; their comments only
        // when asked for, since checking a program never reads them.
        let comments = if program.info(*file).is_std && !program.std_docs {
            Vec::new()
        } else {
            doc_comments(&root)
        };
        let mut by_node: HashMap<(u32, usize), &DocComment> = HashMap::new();
        let mut file_doc = None;
        for comment in &comments {
            match &comment.target {
                DocTarget::File => file_doc = Some(DocText::new(comment)),
                DocTarget::Item(node) => {
                    by_node.insert(node_key(node), comment);
                }
                DocTarget::Nothing(_) => {}
            }
        }
        let doc_of = |node: &SyntaxNode| by_node.get(&node_key(node)).map(|c| DocText::new(c));
        let mut items = Vec::new();
        for item in root.children() {
            match item.kind() {
                TYPE_DECL => type_items(&item, &doc_of, &mut items),
                BINDING_DECL => {
                    let key = declaration_key(*file, &item);
                    for id in tables.declared.get(&key).into_iter().flatten() {
                        let def = analysis.def(*id);
                        if let Some((found, typed)) = binding_item(analysis, &item, def, &doc_of) {
                            if !typed {
                                docs.untyped.push((
                                    docs.files.len(),
                                    items.len(),
                                    analysis.expr_types.len(),
                                ));
                            }
                            items.push(found);
                        }
                    }
                }
                _ => {}
            }
        }
        docs.files.push(FileDocs {
            file: *file,
            module,
            doc: file_doc,
            items,
        });
    }
    for (f, file) in docs.files.iter_mut().enumerate().skip(first) {
        for item in &mut file.items {
            item.id = item_id(&file.module, &item.path);
        }
        for (i, item) in file.items.iter().enumerate() {
            docs.index.entry(item.id.clone()).or_insert((f, i));
        }
    }
    analysis.docs = docs;
}

/// Resolves the links in every file's doc comments, and gives each
/// constant read since its item was collected its type.
pub(crate) fn finish(program: &Program, tables: &Tables, analysis: &mut Analysis) {
    let mut docs = std::mem::take(&mut analysis.docs);
    // What `Analysis::type_of` finds for each, in one pass: the last
    // type recorded at its name since it was collected.
    let mut found: HashMap<(FileId, Range<usize>), Option<crate::types::TypeId>> = docs
        .untyped
        .iter()
        .map(|&(f, i, _)| {
            (
                (
                    docs.files[f].file,
                    docs.files[f].items[i].name_range.clone(),
                ),
                None,
            )
        })
        .collect();
    let since = docs.untyped.iter().map(|&(_, _, since)| since).min();
    for (file, range, ty) in since.map_or(&[][..], |since| &analysis.expr_types[since..]) {
        if let Some(slot) = found.get_mut(&(*file, range.clone())) {
            *slot = Some(*ty);
        }
    }
    let checked = analysis.expr_types.len();
    for (f, i, since) in std::mem::take(&mut docs.untyped) {
        let file = docs.files[f].file;
        let item = &mut docs.files[f].items[i];
        let ty = found[&(file, item.name_range.clone())].filter(|ty| !analysis.types.is_error(*ty));
        match ty {
            Some(ty) => {
                item.signature = format!("{}: {}", item.signature, analysis.types.display(ty))
            }
            None => docs.untyped.push((f, i, since.max(checked))),
        }
    }
    resolve_links(program, tables, analysis, &mut docs);
    analysis.docs = docs;
}

/// What a doc comment's target is found by: its kind and where it starts.
fn node_key(node: &SyntaxNode) -> (u32, usize) {
    (node.kind() as u32, usize::from(node.text_range().start()))
}

/// A type declaration's item, and its fields' and properties', or its
/// union's members'.
fn type_items(
    decl: &SyntaxNode,
    doc_of: &dyn Fn(&SyntaxNode) -> Option<DocText>,
    items: &mut Vec<Item>,
) {
    let Some(name) = decl.children().find(|c| c.kind() == NAME) else {
        return;
    };
    let type_name = name_text(&name);
    let exported = has_token(decl, EXPORT_KW);
    let body = decl
        .children()
        .filter(|c| !matches!(c.kind(), NAME | GENERIC_PARAM_LIST | EXTENDS_CLAUSE))
        .last();
    let signature = match &body {
        Some(record) if record.kind() == RECORD_TYPE => {
            let header = code_text(
                decl_tokens(decl)
                    .take_while(|token| token.text_range().start() < record.text_range().start()),
            );
            format!("{header} {{ … }}")
        }
        _ => code_text(decl_tokens(decl).filter(|token| token.kind() != SEMICOLON)),
    };
    items.push(Item {
        id: String::new(),
        path: vec![type_name.clone()],
        kind: ItemKind::Type,
        exported,
        signature,
        doc: doc_of(decl),
        name_range: trimmed_range(&name),
    });
    let Some(body) = body else {
        return;
    };
    match body.kind() {
        RECORD_TYPE => {
            for member in body.children() {
                let kind = match member.kind() {
                    RECORD_TYPE_FIELD => ItemKind::Field,
                    RECORD_TYPE_GETTER => ItemKind::Getter,
                    RECORD_TYPE_SETTER => ItemKind::Setter,
                    _ => continue,
                };
                let Some(member_name) = member.children().find(|c| c.kind() == NAME) else {
                    continue;
                };
                let mut path = vec![type_name.clone(), name_text(&member_name)];
                if kind == ItemKind::Setter {
                    path.push("setter".to_string());
                }
                let private = member.children().any(|c| c.kind() == PRIVACY);
                let tokens = decl_tokens(&member);
                let signature = match kind {
                    ItemKind::Field => code_text(tokens),
                    _ => code_text(tokens.take_while(|token| token.kind() != EQ)),
                };
                items.push(Item {
                    id: String::new(),
                    path,
                    kind,
                    exported: exported && !private,
                    signature,
                    doc: doc_of(&member),
                    name_range: trimmed_range(&member_name),
                });
            }
        }
        UNION_TYPE => {
            for member in body
                .children()
                .filter(|c| matches!(c.kind(), PATH_TYPE | LITERAL_TYPE))
            {
                let written = code_text(decl_tokens(&member));
                items.push(Item {
                    id: String::new(),
                    path: vec![type_name.clone(), written.replace(' ', "")],
                    kind: ItemKind::Alternative,
                    exported,
                    signature: written,
                    doc: doc_of(&member),
                    name_range: trimmed_range(&member),
                });
            }
        }
        _ => {}
    }
}

/// The item a top-level binding declares for one of its definitions.
fn binding_item(
    analysis: &Analysis,
    decl: &SyntaxNode,
    def: &Def,
    doc_of: &dyn Fn(&SyntaxNode) -> Option<DocText>,
) -> Option<(Item, bool)> {
    let value = decl
        .children()
        .filter(|c| !c.kind().is_declaration_pattern() && c.kind() != TYPE_ANNOTATION)
        .last();
    let (path, kind) = def_path(def, value.as_ref())?;
    let mut typed = true;
    let signature = match &value {
        // A function: its parameters and result, without its body.
        Some(lambda) if lambda.kind() == LAMBDA_EXPR => {
            let arrow = lambda
                .children_with_tokens()
                .find(|element| element.kind() == FAT_ARROW)
                .map(|arrow| arrow.text_range().start());
            code_text(
                decl_tokens(decl)
                    .take_while(|token| arrow.is_none_or(|at| token.text_range().start() < at)),
            )
        }
        // A value: its name and type, never the value itself.
        _ => {
            let keyword = decl_tokens(decl)
                .find(|token| matches!(token.kind(), CONSTANT_KW | MUTABLE_KW))
                .map_or_else(|| "constant".to_string(), |token| token.text().to_string());
            let ty = analysis
                .type_of(def.file, &def.name_range)
                .filter(|ty| !analysis.types.is_error(*ty))
                .map(|ty| analysis.types.display(ty));
            match ty {
                Some(ty) => format!("{keyword} {}: {ty}", def.name),
                None => {
                    typed = false;
                    format!("{keyword} {}", def.name)
                }
            }
        }
    };
    let item = Item {
        id: String::new(),
        path,
        kind,
        exported: def.exported,
        signature,
        doc: doc_of(decl),
        name_range: def.name_range.clone(),
    };
    Some((item, typed))
}

/// A definition's path in its file and its kind. `value` is the
/// declaration's value, which names a hook's operand types.
fn def_path(def: &Def, value: Option<&SyntaxNode>) -> Option<(Vec<String>, ItemKind)> {
    Some(match &def.kind {
        DefKind::Type => (vec![def.name.clone()], ItemKind::Type),
        DefKind::Function => (vec![def.name.clone()], ItemKind::Function),
        DefKind::Value => (vec![def.name.clone()], ItemKind::Constant),
        DefKind::SelfFunction {
            type_name,
            property,
        } => (
            vec![self_segment(type_name), def.name.clone()],
            if *property {
                ItemKind::Property
            } else {
                ItemKind::SelfFunction
            },
        ),
        DefKind::Associated { .. } => (
            def.name.split('.').map(str::to_string).collect(),
            ItemKind::Associated,
        ),
        DefKind::Hook => {
            let operands = value.map(operand_types)?;
            (vec![format!("{}({operands})", def.name)], ItemKind::Hook)
        }
        DefKind::Setter { .. } => return None,
    })
}

/// How a `self` type names the functions declared for it.
fn self_segment(type_name: &str) -> String {
    let named = match type_name.split_once(" extends ") {
        Some((variable, bound)) if variable.starts_with('$') => bound,
        _ => type_name,
    };
    named.split_whitespace().collect()
}

/// A hook's parameter types as written, without spaces: `Duration,Duration`.
fn operand_types(lambda: &SyntaxNode) -> String {
    let Some(params) = lambda.children().find(|c| c.kind() == PARAM_LIST) else {
        return String::new();
    };
    params
        .children()
        .filter(|c| c.kind() == PARAM)
        .map(|param| {
            param
                .children()
                .find(|c| c.kind() == TYPE_ANNOTATION)
                .and_then(|annotation| annotation.children().find(|c| c.kind().is_type()))
                .map(|ty| code_text(decl_tokens(&ty)).replace(' ', ""))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn has_token(node: &SyntaxNode, kind: skate_syntax::SyntaxKind) -> bool {
    node.children_with_tokens()
        .any(|element| element.kind() == kind)
}

/// A declaration's tokens without its comments or `export`.
fn decl_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), COMMENT | EXPORT_KW))
        .skip_while(|token| token.kind() == WHITESPACE)
        .collect::<Vec<_>>()
        .into_iter()
}

/// Code on one line, from tokens as written: every run of whitespace is
/// one space, except that a line break just inside `(`, `[` or `<` (or
/// before its closing bracket) is none, and a trailing comma before a
/// line break and a closing bracket goes.
fn code_text(tokens: impl Iterator<Item = SyntaxToken>) -> String {
    let tokens: Vec<SyntaxToken> = tokens.collect();
    let mut out = String::new();
    let mut space = false;
    let mut line_break = false;
    for (i, token) in tokens.iter().enumerate() {
        if token.kind() == WHITESPACE {
            space = true;
            line_break |= token.text().contains('\n');
            continue;
        }
        if token.kind() == COMMA {
            let next = tokens[i + 1..].iter().find(|t| t.kind() != WHITESPACE);
            let broken = tokens[i + 1..]
                .iter()
                .take_while(|t| t.kind() == WHITESPACE)
                .any(|t| t.text().contains('\n'));
            if broken && next.is_some_and(|t| matches!(t.kind(), R_PAREN | R_BRACK | R_CURLY | GT))
            {
                continue;
            }
        }
        if space && !out.is_empty() {
            let tight = line_break
                && (out.ends_with(['(', '[', '<'])
                    || matches!(token.kind(), R_PAREN | R_BRACK | GT));
            if !tight {
                out.push(' ');
            }
        }
        out.push_str(token.text());
        space = false;
        line_break = false;
    }
    out
}

/// Resolves every link, and reports the ones that name nothing.
fn resolve_links(program: &Program, tables: &Tables, analysis: &mut Analysis, docs: &mut Docs) {
    let mut lints = Vec::new();
    // Names a link reached through this file's scope: a use of them, as
    // code's would be, so an import only a link needs isn't unused.
    let mut uses = Vec::new();
    for f in 0..docs.files.len() {
        let file = docs.files[f].file;
        let texts: Vec<(Option<usize>, usize)> = std::iter::once((None, 0))
            .chain((0..docs.files[f].items.len()).map(|i| (Some(i), 0)))
            .collect();
        for (item, _) in texts {
            let doc = match item {
                None => docs.files[f].doc.as_ref(),
                Some(i) => docs.files[f].items[i].doc.as_ref(),
            };
            let Some(doc) = doc else {
                continue;
            };
            let mut resolved = Vec::new();
            for link in &doc.links {
                let found = resolve(program, tables, analysis, docs, file, &link.text);
                let hidden = matches!(found, Found::Hidden);
                let (target, through) = match found {
                    Found::Item(id, through) => (Some(id), through),
                    Found::Hidden | Found::Nothing => (None, None),
                };
                if let Some(def) = through {
                    let start = doc.source_offset(link.range.start + 1);
                    let first = link.text.split('.').next().unwrap_or_default();
                    uses.push((file, start..start + first.len(), def));
                }
                // A standard-library file's links are reported only when
                // its doc comments were asked for: by `skate doc`, which
                // won't write a page with a link to nowhere.
                if target.is_none() && (!program.info(file).is_std || program.std_docs) {
                    let start = doc.source_offset(link.range.start + 1);
                    let end = doc.source_offset(link.range.end - 1);
                    let closest = if hidden {
                        None
                    } else {
                        closest_name(program, tables, analysis, docs, file, &link.text)
                    };
                    lints.push(crate::check_lints::unresolved_doc_link(
                        file,
                        start..end,
                        &link.text,
                        hidden,
                        closest.as_deref(),
                    ));
                }
                resolved.push(target);
            }
            let doc = match item {
                None => docs.files[f].doc.as_mut(),
                Some(i) => docs.files[f].items[i].doc.as_mut(),
            };
            if let Some(doc) = doc {
                for (link, target) in doc.links.iter_mut().zip(resolved) {
                    link.target = target;
                }
            }
        }
    }
    analysis.lints.extend(lints);
    for (file, range, def) in uses {
        analysis.resolve(file, range, crate::Resolution::Def(def));
    }
}

/// The id a link names from `file`: a whole file (`@skate.http.sk8`), a
/// full path (`@skate.http.Request`, `lib.money.Money`), or a name this file declares or imports followed
/// by members (`Money.cents`). Another file's item must be exported.
fn resolve(
    program: &Program,
    tables: &Tables,
    analysis: &Analysis,
    docs: &Docs,
    file: FileId,
    text: &str,
) -> Found {
    let segments: Vec<String> = text.split('.').map(str::to_string).collect();
    // Whether an item exists, and whether this file may see it.
    let lookup = |id: &str| -> Option<bool> {
        let (f, i) = docs.index.get(id)?;
        let owner = docs.files[*f].file;
        Some(
            owner == file
                || docs.files[*f].items[*i].exported
                || (program.info(owner).is_std && program.info(file).is_std),
        )
    };
    // A whole file: its import path then `.sk8`.
    if let Some(module) = text.strip_suffix(&format!(".{FILE_SEGMENT}"))
        && let Some(owner) = tables.module_files.get(module)
        && (*owner == file || !program.info(*owner).is_test)
    {
        return Found::Item(file_id(module), None);
    }
    let mut hidden = false;
    for split in (1..segments.len()).rev() {
        let module = segments[..split].join(".");
        if !tables.module_files.contains_key(&module) {
            continue;
        }
        let id = item_id(&module, &segments[split..]);
        match lookup(&id) {
            Some(true) => return Found::Item(id, None),
            Some(false) => hidden = true,
            None => {}
        }
    }
    if let Some((module, mut path, def)) = scope_base(program, tables, analysis, file, &segments[0])
    {
        path.extend(segments[1..].iter().cloned());
        let id = item_id(&module, &path);
        match lookup(&id) {
            Some(true) => return Found::Item(id, Some(def)),
            Some(false) => hidden = true,
            None => {}
        }
        // A `self` function this file declares for another file's type is
        // named under this file: `[Response.upgrade]` in the file that
        // declares `upgrade` is `@skate.http.websocket.Response.upgrade`.
        let own = item_id(&program.info(file).module, &path);
        if own != id && lookup(&own).is_some() {
            return Found::Item(own, Some(def));
        }
    }
    if hidden {
        Found::Hidden
    } else {
        Found::Nothing
    }
}

/// What a link names.
enum Found {
    /// An item's id, and the definition in this file's scope the link
    /// reached it through, if it did.
    Item(String, Option<crate::DefId>),
    /// An item this file can't see: another file's, not exported.
    Hidden,
    Nothing,
}

/// What a name in `file`'s scope refers to, as a file's import path and a
/// path in that file.
fn scope_base(
    program: &Program,
    tables: &Tables,
    analysis: &Analysis,
    file: FileId,
    name: &str,
) -> Option<(String, Vec<String>, crate::DefId)> {
    let (id, _) = tables.scopes.get(&file)?.names.get(name)?;
    let def = analysis.def(*id);
    let (path, _) = def_path(def, None)?;
    Some((program.info(def.file).module.clone(), path, *id))
}

/// The nearest name to an unresolved link: one in the file's scope, or a
/// member of what its first segment names.
fn closest_name(
    program: &Program,
    tables: &Tables,
    analysis: &Analysis,
    docs: &Docs,
    file: FileId,
    text: &str,
) -> Option<String> {
    // A file named without its `.sk8`, as links to one once were.
    if tables
        .module_files
        .get(text)
        .is_some_and(|owner| *owner == file || !program.info(*owner).is_test)
    {
        return Some(format!("{text}.{FILE_SEGMENT}"));
    }
    let mut candidates: Vec<String> = Vec::new();
    if let Some(scope) = tables.scopes.get(&file) {
        candidates.extend(scope.names.keys().cloned());
    }
    let segments: Vec<&str> = text.split('.').collect();
    if segments.len() > 1
        && let Some((module, base, _)) = scope_base(program, tables, analysis, file, segments[0])
    {
        let prefix = item_id(&module, &base);
        for item in docs.files.iter().flat_map(|f| &f.items) {
            if let Some(rest) = item.id.strip_prefix(&prefix)
                && let Some(member) = rest.strip_prefix('.')
                && !member.is_empty()
            {
                candidates.push(format!("{}.{member}", segments[0]));
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates
        .into_iter()
        .filter(|candidate| close_enough(candidate, text))
        .min_by_key(|candidate| crate::collect::edit_distance(candidate, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Analyses `files` (module, text) on top of the standard library,
    /// with no errors allowed.
    fn analysed(files: &[(&str, &str)]) -> Analysis {
        let mut program = Program::new();
        for (module, text) in files {
            let display = format!("src/{}.sk8", module.replace('.', "/"));
            program.add_file(module, &display, (*text).to_string());
        }
        let analysis = crate::analyze(&program);
        let errors: Vec<&str> = analysis
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        analysis
    }

    fn file<'a>(analysis: &'a Analysis, module: &str) -> &'a FileDocs {
        analysis
            .docs
            .files
            .iter()
            .find(|file| file.module == module)
            .expect("the file")
    }

    /// The standard library's doc comments are collected only when asked
    /// for: a check never reads them. Its items are there either way,
    /// since a project's links resolve against them, and the project's
    /// own comments are always collected.
    #[test]
    fn the_standard_library_is_documented_only_when_asked() {
        let mut program = Program::new();
        program.add_file(
            "lib.money",
            "src/lib/money.sk8",
            "/// An amount.\nexport type Money = { cents: integer };\n".to_string(),
        );
        let without = crate::analyze(&program);
        let own = without
            .docs
            .item("lib.money.Money")
            .expect("the project's item");
        assert!(own.doc.is_some());
        let std = without
            .docs
            .item("@skate.html.AllowedMetaName")
            .expect("the std item");
        assert!(std.doc.is_none());

        program.std_docs = true;
        let with = crate::analyze(&program);
        let std = with
            .docs
            .item("@skate.html.AllowedMetaName")
            .expect("the std item");
        assert!(std.doc.is_some());
    }

    /// Every kind of item, its id, whether other files see it, and its
    /// signature, which never holds a body or a value. The nearest wrong
    /// answers: a `self` function named without its type (two files'
    /// `area` would collide), a setter sharing its member's id, a
    /// private field counted as exported, a value's signature showing
    /// the value, a trailing comma kept from a broken parameter list.
    #[test]
    fn every_item_is_named_by_its_file_and_path() {
        let analysis = analysed(&[(
            "lib.shapes",
            "export type Shape = {
    kind: Kind,
    private side: integer,
    setter side = (side) => side,
    getter label: string = (self) => 'shape',
};

type Kind =
    'circle'
    | 'square';

export constant Shape.unit = (): Shape => Shape({ kind: 'square', side: 1 });

export constant area = (self: Shape): integer => self.side * self.side;

export constant @add = (left: Shape, right: Shape): Shape => left;

export constant pageSize = 20;

constant helper = (
    first: integer,
    second: integer,
): integer => first + second;
",
        )]);
        let found: Vec<(String, &str, bool, String)> = file(&analysis, "lib.shapes")
            .items
            .iter()
            .map(|item| {
                (
                    item.id.clone(),
                    item.kind.as_str(),
                    item.exported,
                    item.signature.clone(),
                )
            })
            .collect();
        let expected = [
            ("lib.shapes.Shape", "type", true, "type Shape = { … }"),
            ("lib.shapes.Shape.kind", "field", true, "kind: Kind"),
            (
                "lib.shapes.Shape.side",
                "field",
                false,
                "private side: integer",
            ),
            (
                "lib.shapes.Shape.side.setter",
                "setter",
                true,
                "setter side",
            ),
            (
                "lib.shapes.Shape.label",
                "getter",
                true,
                "getter label: string",
            ),
            (
                "lib.shapes.Kind",
                "type",
                false,
                "type Kind = 'circle' | 'square'",
            ),
            ("lib.shapes.Kind.'circle'", "alternative", false, "'circle'"),
            ("lib.shapes.Kind.'square'", "alternative", false, "'square'"),
            (
                "lib.shapes.Shape.unit",
                "associated",
                true,
                "constant Shape.unit = (): Shape",
            ),
            (
                "lib.shapes.Shape.area",
                "selfFunction",
                true,
                "constant area = (self: Shape): integer",
            ),
            (
                "lib.shapes.@add(Shape,Shape)",
                "hook",
                true,
                "constant @add = (left: Shape, right: Shape): Shape",
            ),
            (
                "lib.shapes.pageSize",
                "constant",
                true,
                "constant pageSize: integer",
            ),
            (
                "lib.shapes.helper",
                "function",
                false,
                "constant helper = (first: integer, second: integer): integer",
            ),
        ];
        let expected: Vec<(String, &str, bool, String)> = expected
            .iter()
            .map(|(id, kind, exported, signature)| {
                (id.to_string(), *kind, *exported, signature.to_string())
            })
            .collect();
        assert_eq!(found, expected);
    }

    /// The standard library's items are named the same way: a generic
    /// `self` function under its constraint, a structural one under its type
    /// as written, hooks by their operands.
    #[test]
    fn standard_library_items_have_ids_too() {
        let analysis = analysed(&[]);
        for id in [
            "@skate.http.Request",
            "@skate.http.Message.setHeader",
            "@skate.array.$Item[].map",
            "@skate.timestamp.Duration.toIso",
            "@skate.timestamp.Timestamp.toIso",
            "@skate.timestamp.Duration.fromSeconds",
            "@skate.timestamp.@add(Duration,Duration)",
            "@skate.timestamp.@add(Timestamp,Duration)",
            "@skate.http.BodyFormat.'json'",
        ] {
            assert!(analysis.docs.item(id).is_some(), "no item `{id}`");
        }
    }

    /// Each link's target, by id. The nearest wrong answers: a renamed
    /// import resolved by its new name (`index.Amount`), a link to a file
    /// resolved as an item, a file named without its `.sk8` still
    /// resolved, a member path that stops at the type.
    #[test]
    fn links_resolve_to_ids() {
        let analysis = analysed(&[
            (
                "lib.money",
                "//! See [Money].\nexport type Money = { cents: integer };\n",
            ),
            (
                "index",
                "import lib.money [Money as Amount];

/// [Amount], [Amount.cents], [lib.money.sk8], [lib.money],
/// [@skate.http.Request.method], [Request] and [helper].
export constant helper = (amount: Amount): integer => amount.cents;
",
            ),
        ]);
        let links = |module: &str, doc: Option<&DocText>| -> Vec<(String, Option<String>)> {
            doc.unwrap_or_else(|| panic!("a doc in {module}"))
                .links
                .iter()
                .map(|link| (link.text.clone(), link.target.clone()))
                .collect()
        };
        let index = file(&analysis, "index");
        let helper = index.items.iter().find(|item| item.id == "index.helper");
        assert_eq!(
            links("index", helper.and_then(|item| item.doc.as_ref())),
            [
                ("Amount".to_string(), Some("lib.money.Money".to_string())),
                (
                    "Amount.cents".to_string(),
                    Some("lib.money.Money.cents".to_string())
                ),
                (
                    "lib.money.sk8".to_string(),
                    Some("lib.money.sk8".to_string())
                ),
                ("lib.money".to_string(), None),
                (
                    "@skate.http.Request.method".to_string(),
                    Some("@skate.http.Request.method".to_string())
                ),
                ("Request".to_string(), None),
                ("helper".to_string(), Some("index.helper".to_string())),
            ]
        );
        let money = file(&analysis, "lib.money");
        assert_eq!(
            links("lib.money", money.doc.as_ref()),
            [("Money".to_string(), Some("lib.money.Money".to_string()))]
        );
    }

    /// A file and an item never share an id: `lib/users/admin.sk8` beside
    /// an `admin` that `lib/users.sk8` exports. The nearest wrong answer
    /// is both named `lib.users.admin`, one link resolving to the other.
    #[test]
    fn a_file_and_an_item_never_share_an_id() {
        let analysis = analysed(&[
            ("lib.users", "export constant admin = 'root';\n"),
            ("lib.users.admin", "export constant level = 3;\n"),
            (
                "index",
                "/// [lib.users.admin] and [lib.users.admin.sk8].\nexport constant main = (): integer => 0;\n",
            ),
        ]);
        assert_eq!(
            file_id(&file(&analysis, "lib.users.admin").module),
            "lib.users.admin.sk8"
        );
        assert!(analysis.docs.item("lib.users.admin").is_some());
        let index = file(&analysis, "index");
        let targets: Vec<Option<&str>> = index.items[0]
            .doc
            .as_ref()
            .expect("a doc")
            .links
            .iter()
            .map(|link| link.target.as_deref())
            .collect();
        assert_eq!(
            targets,
            [Some("lib.users.admin"), Some("lib.users.admin.sk8")]
        );
    }
}
