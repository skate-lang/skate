//! Runtime values.
//!
//! A `Value` is 16 bytes (asserted): scalars and decimals inline, heap
//! values behind a non-atomic `Rc`. Values are copied by sharing and
//! changed through [`heap::edit`] (`Rc::make_mut`), which changes a
//! unique value in place and copies a shared one first: Skate's value
//! semantics with no copy until one is needed. Data is a tree, so
//! reference counting is all the memory management there is. Each heap
//! payload is [`Counted`], for the memory limit.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use indexmap::{IndexMap, IndexSet};
use rust_decimal::Decimal;
use skate_bytecode::{SlotId, TypeDesc};

use crate::depth::{MAX_DEPTH, enter_comparison};
use crate::heap::{self, Counted};

/// A heap payload: shared, copied when changed while shared, counted.
pub type Shared<T> = Rc<Counted<T>>;

#[derive(Debug, Clone, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    /// Every integer type up to 64 bits, as bits: the instruction knows
    /// the width.
    Int(i64),
    /// `float`, and `f32` widened.
    Float(f64),
    Decimal(Dec),
    Str(Shared<String>),
    /// `bytes`: an immutable, compact sequence of `u8`, beside `Str`.
    Bytes(Shared<Blob>),
    Array(Shared<Vec<Value>>),
    Record(Shared<Record>),
    Map(Shared<IndexMap<Key, Value>>),
    Set(Shared<IndexSet<Key>>),
    Closure(Shared<Closure>),
    /// A failed `Result`. A successful one is its value itself, except:
    Failure(Shared<Failure>),
    /// a successful `Result` whose value is itself a `Result`.
    Ok(Shared<Value>),
    /// A lazy sequence: state that `iterator_next` advances. (Not
    /// counted: small, and its items are the counted source's.)
    Iterator(Rc<RefCell<Iter>>),
    /// A type passed as an argument, for natives that decode into it.
    /// (Not counted: from the program's constants.)
    Type(Rc<TypeDesc>),
    /// A template with unfilled placeholders. (Without any, a template is a
    /// `Str`: text, or HTML markup.)
    Template(Shared<Template>),
    /// A SQL query: text, bound values and placeholders.
    Sql(Shared<Query>),
    /// A configured service handle (`Database`): what to connect to.
    /// Immutable, so a top-level constant can hold one; connections are
    /// the natives' business, per request. Compared by identity.
    Resource(Rc<Resource>),
    /// A handle of a `native` type (`Output`): state the natives that
    /// take it share, compared by identity. (Not counted: small, and
    /// made by the host.)
    Handle(Rc<Handle>),
    /// A `Json` value (`@skate.json`): JSON text read without a type.
    Json(Shared<Json>),
    /// A `Secret<$Value>`: the value it holds, kept apart so that every
    /// rendering shows `[redacted]` and no codec writes it out.
    Secret(Shared<Hidden>),
}

/// What a `bytes` value holds: bytes made by this run, or a top-level
/// constant's, shared with every session that reads it rather than
/// copied into each (a large embedded file is read on every request).
/// `bytes` has no operation that changes one in place, so the shared
/// buffer is never written; a new value is made instead.
#[derive(Debug, Clone)]
pub enum Blob {
    Own(Vec<u8>),
    /// A frozen constant's buffer. It isn't counted against a run's
    /// memory: it's the loaded program's, there once whatever reads it.
    Frozen(Arc<[u8]>),
}

impl Default for Blob {
    fn default() -> Blob {
        Blob::Own(Vec::new())
    }
}

impl std::ops::Deref for Blob {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Blob::Own(data) => data,
            Blob::Frozen(data) => data,
        }
    }
}

/// What a `Secret` holds. Its `Debug` hides it, so no trap message or
/// fallback rendering can print it by accident.
#[derive(Clone, Default)]
pub struct Hidden(pub Value);

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

/// What a `Json` value holds. `V` is how its items are held: `Value`s
/// (each a `Value::Json`) while running, frozen values in a constant.
#[derive(Debug, Clone)]
pub enum Json<V = Value> {
    Null,
    Bool(bool),
    /// The number's text as written, so no precision is lost before a
    /// type is chosen for it.
    Number(String),
    String(String),
    Array(Vec<V>),
    /// Members in the text's order; names are unique.
    Object(IndexMap<String, V>),
}

impl<V> Json<V> {
    /// The same JSON with its items converted.
    pub fn map<W, E>(&self, mut f: impl FnMut(&V) -> Result<W, E>) -> Result<Json<W>, E> {
        Ok(match self {
            Json::Null => Json::Null,
            Json::Bool(b) => Json::Bool(*b),
            Json::Number(text) => Json::Number(text.clone()),
            Json::String(text) => Json::String(text.clone()),
            Json::Array(items) => Json::Array(items.iter().map(&mut f).collect::<Result<_, E>>()?),
            Json::Object(members) => Json::Object(
                members
                    .iter()
                    .map(|(name, v)| Ok((name.clone(), f(v)?)))
                    .collect::<Result<_, E>>()?,
            ),
        })
    }
}

/// A SQL query in parts. Values are never part of its text: each is
/// bound, so no value can change what the query does.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub pieces: Vec<SqlPiece>,
}

#[derive(Debug, Clone)]
pub enum SqlPiece {
    /// SQL text, from the program's source (or a quoted identifier).
    Text(String),
    /// A value bound as a parameter (`null` binds `NULL`), with what
    /// the compiler says it is. The type is here because the value
    /// can't say: a `Timestamp` is an `s64` at runtime, and only the
    /// driver -- which alone knows its dialect -- can turn one into a
    /// parameter. A query stays dialect-free however it is built.
    Bind(Value, TypeDesc),
    /// A placeholder, bound when the query runs.
    Placeholder(String),
    /// Something that can't be SQL, such as a sort direction other than
    /// `ASC` or `DESC`: running the query fails with this message.
    Invalid(String),
}

impl Query {
    /// Adds text, joined to text before it.
    pub fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.pieces.last_mut() {
            Some(SqlPiece::Text(last)) => last.push_str(text),
            _ => self.pieces.push(SqlPiece::Text(text.to_string())),
        }
    }

    /// Adds another query's parts.
    pub fn append(&mut self, other: &Query) {
        for piece in &other.pieces {
            match piece {
                SqlPiece::Text(text) => self.push_text(text),
                other => self.pieces.push(other.clone()),
            }
        }
    }

    /// Binds `value`, of type `ty`, to the placeholders named `name`.
    pub fn fill(&mut self, name: &str, value: &Value, ty: &TypeDesc) {
        // A query given to a placeholder is spliced in, with its own
        // values and unfilled placeholders, as an interpolation splices it.
        if let Value::Sql(other) = value {
            let pieces = std::mem::take(&mut self.pieces);
            for piece in pieces {
                match piece {
                    SqlPiece::Placeholder(n) if n == name => self.append(other),
                    SqlPiece::Text(text) => self.push_text(&text),
                    other => self.pieces.push(other),
                }
            }
            return;
        }
        for piece in &mut self.pieces {
            if matches!(piece, SqlPiece::Placeholder(n) if n == name) {
                *piece = SqlPiece::Bind(value.clone(), ty.clone());
            }
        }
    }

    /// The query as a text template shows it: the SQL with `?` for each
    /// bound value, and no value written out. No database is named, so
    /// no dialect is known and none is guessed -- a form with the values
    /// in it belongs to a driver, which is `db.preview`.
    ///
    /// Total, like a preview: an unfilled placeholder shows as it was
    /// written and an unusable piece shows why it would fail, because a
    /// query worth reading is usually one that won't run.
    pub fn parameterised(&self) -> String {
        let mut out = String::new();
        for piece in &self.pieces {
            match piece {
                SqlPiece::Text(text) => out.push_str(text),
                SqlPiece::Bind(..) => out.push('?'),
                SqlPiece::Placeholder(name) => out.push_str(&format!("{{${name}}}")),
                SqlPiece::Invalid(message) => out.push_str(&format!("{{{message}}}")),
            }
        }
        out
    }

    /// The SQL text, with `?` for each bound value, and the values in
    /// order with what each one is; or why the query can't run.
    pub fn statement(&self) -> Result<(String, Vec<(Value, TypeDesc)>), String> {
        self.statement_with(|_| "?".to_string())
    }

    /// As [`Query::statement`], with each parameter written by `marker`
    /// from its position (from 1): `$1`, `$2` for Postgres.
    pub fn statement_with(
        &self,
        marker: impl Fn(usize) -> String,
    ) -> Result<(String, Vec<(Value, TypeDesc)>), String> {
        let mut text = String::new();
        let mut values = Vec::new();
        for piece in &self.pieces {
            match piece {
                SqlPiece::Text(part) => text.push_str(part),
                SqlPiece::Bind(value, ty) => {
                    values.push((value.clone(), ty.clone()));
                    text.push_str(&marker(values.len()));
                }
                SqlPiece::Placeholder(name) => {
                    return Err(format!("the placeholder `{{${name}}}` has no value"));
                }
                SqlPiece::Invalid(message) => return Err(message.clone()),
            }
        }
        Ok((text, values))
    }
}

impl PartialEq for Query {
    fn eq(&self, other: &Query) -> bool {
        self.pieces.len() == other.pieces.len()
            && self
                .pieces
                .iter()
                .zip(&other.pieces)
                .all(|(a, b)| match (a, b) {
                    (SqlPiece::Text(a), SqlPiece::Text(b))
                    | (SqlPiece::Placeholder(a), SqlPiece::Placeholder(b))
                    | (SqlPiece::Invalid(a), SqlPiece::Invalid(b)) => a == b,
                    // Two queries binding the same value as different
                    // types bind differently, so the type is part of
                    // what a query is.
                    (SqlPiece::Bind(a, a_ty), SqlPiece::Bind(b, b_ty)) => {
                        a_ty == b_ty && equal(a, b)
                    }
                    _ => false,
                })
    }
}

/// A configured service: made once by `Type.configure(…)`, shared by
/// every request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Resource {
    /// Unique among its kind's handles in the process, which each kind
    /// numbers its own way: what a request's connection is kept by.
    pub id: u64,
    /// The service's type, `Database`.
    pub kind: String,
    /// What to connect to, as the natives read it.
    pub settings: String,
    /// A type the resource reads values into, for a resource of a
    /// generic type: a `Route<$Params>`'s parameters.
    pub ty: Option<skate_bytecode::TypeDesc>,
}

/// A native handle's state, which only its natives know the type of.
pub struct Handle {
    pub state: RefCell<Box<dyn std::any::Any>>,
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Handle")
    }
}

/// A template's parts, in order: text, and placeholders by name (in an
/// HTML template, with the slot that says how a value is written).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Template {
    pub pieces: Vec<Piece>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Piece {
    Text(String),
    Placeholder(String, SlotId),
    /// A choice between variants, made once every selector has a value:
    /// a translated message's `.match`.
    Select(Box<Selection>),
    /// A translated message's placeholder: its value written for the
    /// message's language and isolated from the text around it, as MF2
    /// does by default, before its slot writes it.
    Format(Box<Format>),
    /// A translated message's markup, `{#link}…{/link}`: filled with a
    /// template whose `{$content}` is given the words it wraps.
    Wrap(Box<Wrap>),
}

/// How a translated message shows a placeholder's value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Format {
    pub name: String,
    pub slot: SlotId,
    /// The message's language.
    pub locale: String,
    /// A number (`:integer`, `:number`), written with the language's
    /// digits and separators; else text.
    pub number: bool,
}

impl Format {
    /// `value` (as Skate shows it) as the message shows it: a number in
    /// the language's form, and isolated by MF2's default strategy. Text
    /// is of no known direction, so it's always between U+2068 FIRST
    /// STRONG ISOLATE and U+2069 POP DIRECTIONAL ISOLATE; a number is
    /// left to right, so it's isolated (U+2066 LEFT-TO-RIGHT ISOLATE)
    /// only in a right-to-left message.
    pub fn show(&self, value: &str) -> String {
        if !self.number {
            return format!("\u{2068}{value}\u{2069}");
        }
        let written = skate_mf2::locale::format_number(&self.locale, value)
            .unwrap_or_else(|| value.to_string());
        if skate_mf2::locale::is_right_to_left(&self.locale) {
            format!("\u{2066}{written}\u{2069}")
        } else {
            written
        }
    }
}

/// Markup in a translated message: the words it wraps.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Wrap {
    pub name: String,
    pub content: Template,
}

/// Variants of a template, one of which stands in its place once the
/// values it's chosen by are known: an MF2 `.match` on a plural category
/// or on a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selection {
    /// The language whose plural rules a plural selector asks: the
    /// message's own.
    pub locale: String,
    pub selectors: Vec<Selector>,
    pub variants: Vec<Variant>,
}

/// What a selection is chosen by: a placeholder's value, as text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selector {
    /// A number chosen by its plural category (and by its exact value
    /// first), rather than a string matched exactly.
    pub plural: bool,
    /// The value: a template of the placeholder until it's filled. A
    /// `fill` given a template puts that template here, so the choice
    /// waits for its placeholders too.
    pub value: Template,
}

/// One of a selection's variants: a key for each selector (`None` for
/// `*`, which takes any value) and its text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Variant {
    pub keys: Vec<Option<String>>,
    pub pattern: Template,
}

impl Template {
    /// Adds text, joined to text before it.
    pub fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.pieces.last_mut() {
            Some(Piece::Text(last)) => last.push_str(text),
            _ => self.pieces.push(Piece::Text(text.to_string())),
        }
    }

    /// Adds `other`'s pieces, its text joined to text before it.
    pub fn append(&mut self, other: &Template) {
        for piece in &other.pieces {
            match piece {
                Piece::Text(text) => self.push_text(text),
                other => self.pieces.push(other.clone()),
            }
        }
    }

    /// Adds a selection, or the variant it chooses once its selectors
    /// have their values.
    fn push_selection(&mut self, selection: Box<Selection>) {
        match selection.choose() {
            Some(index) => self.append(&selection.variants[index].pattern),
            None => self.pieces.push(Piece::Select(selection)),
        }
    }

    /// Fills the placeholders named `name`, each with what `write`
    /// writes for its slot: the value, or the text given in its place.
    /// A translated message's placeholder is given the value as the
    /// message shows it ([`Format::show`]). Inside a selection it fills
    /// the selectors and every variant, and the selection becomes its
    /// variant once every selector has a value.
    pub fn fill(&mut self, name: &str, mut write: impl FnMut(SlotId, Option<&str>, &mut String)) {
        self.fill_with(name, &mut write);
    }

    fn fill_with(&mut self, name: &str, write: &mut dyn FnMut(SlotId, Option<&str>, &mut String)) {
        let pieces = std::mem::take(&mut self.pieces);
        let mut text = String::new();
        for piece in pieces {
            match piece {
                Piece::Placeholder(n, slot) if n == name => {
                    text.clear();
                    write(slot, None, &mut text);
                    self.push_text(&text);
                }
                Piece::Format(format) if format.name == name => {
                    let mut value = String::new();
                    write(SlotId::NONE, None, &mut value);
                    let shown = format.show(&value);
                    text.clear();
                    write(format.slot, Some(&shown), &mut text);
                    self.push_text(&text);
                }
                Piece::Text(t) => self.push_text(&t),
                Piece::Select(mut selection) => {
                    for selector in &mut selection.selectors {
                        selector.value.fill_with(name, write);
                    }
                    for variant in &mut selection.variants {
                        variant.pattern.fill_with(name, write);
                    }
                    self.push_selection(selection);
                }
                Piece::Wrap(mut wrap) => {
                    wrap.content.fill_with(name, write);
                    self.pieces.push(Piece::Wrap(wrap));
                }
                other => self.pieces.push(other),
            }
        }
    }

    /// Puts `other`'s parts, its unfilled placeholders among them, where
    /// each placeholder named `name` was: a template of the same language
    /// given to `fill`, merged as an interpolation merges it. A placeholder
    /// of `other`'s with the same name stays open, not filled again.
    pub fn splice(&mut self, name: &str, other: &Template) {
        let pieces = std::mem::take(&mut self.pieces);
        for piece in pieces {
            match piece {
                Piece::Placeholder(n, _) if n == name => self.append(other),
                // A text placeholder given a template: the template, in
                // the isolates its value would have had.
                Piece::Format(format) if format.name == name => {
                    self.push_text("\u{2068}");
                    self.append(other);
                    self.push_text("\u{2069}");
                }
                // Markup given its template: the template, with the words
                // it wraps as its `content`.
                Piece::Wrap(wrap) if wrap.name == name => {
                    let mut wrapped = other.clone();
                    wrapped.splice("content", &wrap.content);
                    self.append(&wrapped);
                }
                Piece::Wrap(mut wrap) => {
                    wrap.content.splice(name, other);
                    self.pieces.push(Piece::Wrap(wrap));
                }
                Piece::Text(t) => self.push_text(&t),
                Piece::Select(mut selection) => {
                    for selector in &mut selection.selectors {
                        selector.value.splice(name, other);
                    }
                    for variant in &mut selection.variants {
                        variant.pattern.splice(name, other);
                    }
                    self.push_selection(selection);
                }
                other => self.pieces.push(other),
            }
        }
    }

    /// The text, once no placeholders are left open.
    pub fn finish(&self) -> Option<String> {
        let mut out = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Text(text) => out.push_str(text),
                Piece::Placeholder(..) | Piece::Select(_) | Piece::Format(_) | Piece::Wrap(_) => {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// The text with each placeholder filled by `lookup`, or left empty
    /// where it gives nothing: a regular expression's replacement, whose
    /// placeholders are its groups.
    pub fn render_with<'a>(&self, lookup: impl Fn(&str) -> Option<&'a str>) -> String {
        let mut names = Vec::new();
        self.list_names(&mut names);
        let mut filled = self.clone();
        for name in &names {
            let value = lookup(name).unwrap_or_default();
            filled.fill(name, |_, shown, out| out.push_str(shown.unwrap_or(value)));
        }
        filled.finish().unwrap_or_default()
    }

    /// The names of the unfilled placeholders, each once, selectors' and
    /// variants' included.
    pub fn list_names(&self, names: &mut Vec<String>) {
        for piece in &self.pieces {
            match piece {
                Piece::Text(_) => {}
                Piece::Placeholder(name, _) => {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
                Piece::Select(selection) => {
                    for selector in &selection.selectors {
                        selector.value.list_names(names);
                    }
                    for variant in &selection.variants {
                        variant.pattern.list_names(names);
                    }
                }
                Piece::Format(format) => {
                    if !names.contains(&format.name) {
                        names.push(format.name.clone());
                    }
                }
                Piece::Wrap(wrap) => {
                    if !names.contains(&wrap.name) {
                        names.push(wrap.name.clone());
                    }
                    wrap.content.list_names(names);
                }
            }
        }
    }

    /// How many selections and markups deep the template nests, one
    /// inside another's selector, variant or content. Only [`splice`]
    /// nests templates as a program runs (a message's own variants and
    /// markup are as deep as its text), and the VM refuses a splice that
    /// goes past [`MAX_DEPTH`], so this and every other walk over a
    /// template recurses at most that deep.
    ///
    /// [`splice`]: Template::splice
    pub fn measure_depth(&self) -> usize {
        self.pieces
            .iter()
            .map(|piece| match piece {
                Piece::Select(selection) => {
                    let selectors = selection.selectors.iter().map(|s| &s.value);
                    let variants = selection.variants.iter().map(|v| &v.pattern);
                    1 + selectors
                        .chain(variants)
                        .map(Template::measure_depth)
                        .max()
                        .unwrap_or(0)
                }
                Piece::Wrap(wrap) => 1 + wrap.content.measure_depth(),
                Piece::Text(_) | Piece::Placeholder(..) | Piece::Format(_) => 0,
            })
            .max()
            .unwrap_or(0)
    }

    /// The bytes of text the template holds, its variants' included: what
    /// its memory is counted by, beside its pieces.
    pub fn measure_text(&self) -> usize {
        self.pieces
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) | Piece::Placeholder(text, _) => text.len(),
                Piece::Format(format) => {
                    size_of::<Format>() + format.name.len() + format.locale.len()
                }
                Piece::Wrap(wrap) => {
                    size_of::<Wrap>() + wrap.name.len() + wrap.content.measure_text()
                }
                Piece::Select(selection) => {
                    selection.locale.len()
                        + selection
                            .selectors
                            .iter()
                            .map(|s| s.value.measure_text() + size_of::<Selector>())
                            .sum::<usize>()
                        + selection
                            .variants
                            .iter()
                            .map(|v| {
                                v.pattern.measure_text()
                                    + size_of::<Variant>()
                                    + v.keys.iter().flatten().map(String::len).sum::<usize>()
                            })
                            .sum::<usize>()
                }
            })
            .sum()
    }
}

impl Selection {
    /// The variant to show, once every selector has a value: as MF2
    /// chooses, the variants whose every key matches its selector's
    /// value, best first by the first selector, then the next. For a
    /// plural selector an exact number (`0`) beats the value's category
    /// (`one`), which beats `*`; a string beats `*`. `None` while a
    /// selector's value isn't known yet.
    pub fn choose(&self) -> Option<usize> {
        let values: Vec<String> = self
            .selectors
            .iter()
            .map(|selector| selector.value.finish())
            .collect::<Option<_>>()?;
        let categories: Vec<Option<&'static str>> = self
            .selectors
            .iter()
            .zip(&values)
            .map(|(selector, value)| {
                selector
                    .plural
                    .then(|| skate_mf2::plural::find_category(&self.locale, value))
                    .flatten()
            })
            .collect();
        let rank = |variant: &Variant| -> Option<Vec<u8>> {
            variant
                .keys
                .iter()
                .enumerate()
                .map(|(i, key)| {
                    let Some(key) = key else {
                        return Some(2);
                    };
                    let selector = self.selectors.get(i)?;
                    let value = &values[i];
                    if selector.plural {
                        if skate_mf2::plural::is_same_number(key, value) {
                            Some(0)
                        } else if categories[i] == Some(key.as_str()) {
                            Some(1)
                        } else {
                            None
                        }
                    } else if key == value {
                        Some(0)
                    } else {
                        None
                    }
                })
                .collect()
        };
        let best = self
            .variants
            .iter()
            .enumerate()
            .filter_map(|(index, variant)| rank(variant).map(|r| (r, index)))
            .min();
        // MF2 requires a variant of `*` keys, so one always matches; the
        // last stands in should a checked message somehow lack it.
        Some(best.map_or(self.variants.len().saturating_sub(1), |(_, index)| index))
    }
}

const _: () = assert!(std::mem::size_of::<Value>() == 16);

#[derive(Debug, Clone, Default)]
pub struct Record {
    /// The layout: a named record type or an anonymous shape.
    pub tag: u16,
    /// In the layout's order.
    pub fields: Vec<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Closure {
    pub function: u32,
    pub captures: Vec<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Failure {
    pub error: Value,
    /// The error return trace: indexes into the program's trace sites,
    /// where it was made first.
    pub trace: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct Iter {
    pub source: IterSource,
    pub index: usize,
}

#[derive(Debug, Clone)]
pub enum IterSource {
    Array(Shared<Vec<Value>>),
    /// Entries, as `{ key, value }` records of the layout `tag` (the
    /// fields are in name order, so `key` is first).
    Map(Shared<IndexMap<Key, Value>>, u16),
    MapKeys(Shared<IndexMap<Key, Value>>),
    MapValues(Shared<IndexMap<Key, Value>>),
    Set(Shared<IndexSet<Key>>),
}

impl Iter {
    pub fn done(&self) -> bool {
        self.index
            >= match &self.source {
                IterSource::Array(items) => items.len(),
                IterSource::Map(map, _) | IterSource::MapKeys(map) | IterSource::MapValues(map) => {
                    map.len()
                }
                IterSource::Set(set) => set.len(),
            }
    }
}

impl Iterator for Iter {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        let item = match &self.source {
            IterSource::Array(items) => items.get(self.index).cloned(),
            IterSource::Map(map, tag) => map
                .get_index(self.index)
                .map(|(k, v)| Value::record(*tag, vec![k.0.clone(), v.clone()])),
            IterSource::MapKeys(map) => map.get_index(self.index).map(|(k, _)| k.0.clone()),
            IterSource::MapValues(map) => map.get_index(self.index).map(|(_, v)| v.clone()),
            IterSource::Set(set) => set.get_index(self.index).map(|k| k.0.clone()),
        };
        self.index += 1;
        item
    }
}

/// A `decimal`, inline: a 96-bit coefficient, a scale (0 to 28) and a
/// sign. The scale is an enum so its unused values leave room for
/// `Value`'s tag, keeping `Value` at 16 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dec {
    lo: u32,
    mid: u32,
    hi: u32,
    scale: Scale,
    negative: bool,
}

macro_rules! scales {
    ($($name:ident = $n:literal),*) => {
        #[repr(u8)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Scale { $($name = $n),* }
        impl Scale {
            fn new(n: u32) -> Scale {
                match n { $($n => Scale::$name,)* _ => panic!("decimal scale {n} out of range") }
            }
        }
    };
}

scales!(
    S0 = 0,
    S1 = 1,
    S2 = 2,
    S3 = 3,
    S4 = 4,
    S5 = 5,
    S6 = 6,
    S7 = 7,
    S8 = 8,
    S9 = 9,
    S10 = 10,
    S11 = 11,
    S12 = 12,
    S13 = 13,
    S14 = 14,
    S15 = 15,
    S16 = 16,
    S17 = 17,
    S18 = 18,
    S19 = 19,
    S20 = 20,
    S21 = 21,
    S22 = 22,
    S23 = 23,
    S24 = 24,
    S25 = 25,
    S26 = 26,
    S27 = 27,
    S28 = 28
);

impl Dec {
    pub fn from_decimal(value: Decimal) -> Dec {
        let unpacked = value.unpack();
        Dec {
            lo: unpacked.lo,
            mid: unpacked.mid,
            hi: unpacked.hi,
            scale: Scale::new(unpacked.scale),
            negative: unpacked.negative,
        }
    }

    pub fn decimal(self) -> Decimal {
        Decimal::from_parts(self.lo, self.mid, self.hi, self.negative, self.scale as u32)
    }

    pub fn from_bits(bits: skate_bytecode::DecimalBits) -> Dec {
        Dec {
            lo: bits.lo,
            mid: bits.mid,
            hi: bits.hi,
            scale: Scale::new(u32::from(bits.scale)),
            negative: bits.negative,
        }
    }
}

/// A value as a `Map` key or `Set` item: hashed and compared like `==`.
#[derive(Debug, Clone)]
pub struct Key(pub Value);

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        equal(&self.0, &other.0)
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_value(&self.0, state, 0, &mut KnownHashes::default());
    }
}

/// Text at least this long is a part of its own ([`Value::locate`]):
/// text a value holds many times over is hashed, compared and frozen
/// once. Shorter text costs less to read again than to look up.
const LONG_TEXT: usize = 64;

/// The hash of each shared part a key's hash has met, by the part's
/// address and how deep it was met. A value can hold one part many times
/// over: `a = [a, a]` forty times is 41 arrays with 2^40 paths through
/// them, and hashing a part once per path to it took as long as those
/// paths, not the parts. Made only when a key holds a shared part, so
/// a key of plain text or a number costs no table.
#[derive(Default)]
struct KnownHashes(Option<HashMap<(usize, usize), u64>>);

/// A hasher for one part of a key, keyed once per process, so the
/// hashes of what a client sends can't be chosen to collide.
fn start_part_hash() -> impl Hasher {
    static KEYS: OnceLock<RandomState> = OnceLock::new();
    KEYS.get_or_init(RandomState::new).build_hasher()
}

/// Hashes `value`, `depth` levels into a key, as `==` compares it: what's
/// past [`MAX_DEPTH`] isn't hashed, so values that differ only that deep
/// hash alike, as a hash may, and the stack stays shallow. A part that
/// holds others, and long text, is hashed on its own ([`hash_part`]),
/// whether or not it's shared, so equal values hash alike however they
/// were built.
fn hash_value<H: Hasher>(value: &Value, state: &mut H, depth: usize, known: &mut KnownHashes) {
    std::mem::discriminant(value).hash(state);
    if depth == MAX_DEPTH {
        return;
    }
    match value {
        Value::Null
        | Value::Closure(_)
        | Value::Iterator(_)
        | Value::Type(_)
        | Value::Handle(_) => {}
        Value::Bytes(data) if data.len() < LONG_TEXT => data.hash(state),
        // Each kind numbers its own handles, so the id alone doesn't
        // say which handle this is.
        Value::Resource(resource) => {
            resource.kind.hash(state);
            resource.id.hash(state);
        }
        Value::Template(template) => template.hash(state),
        Value::Bool(b) => b.hash(state),
        Value::Int(i) => i.hash(state),
        // `0.0 == -0.0`.
        Value::Float(f) => (if *f == 0.0 { 0.0f64 } else { *f }).to_bits().hash(state),
        // `1.0 == 1.00`.
        Value::Decimal(d) => d.decimal().normalize().hash(state),
        Value::Str(s) if s.len() < LONG_TEXT => s.hash(state),
        _ => hash_part(value, depth, known).hash(state),
    }
}

/// The hash of `value`'s contents, `depth` levels into a key, made once
/// for a part the key holds more than once.
fn hash_part(value: &Value, depth: usize, known: &mut KnownHashes) -> u64 {
    // The key itself is hashed once, whoever else holds it.
    let place = value
        .find_shared()
        .filter(|_| depth > 0)
        .map(|at| (at, depth));
    if let Some(hash) = place.and_then(|place| known.0.as_ref()?.get(&place)) {
        return *hash;
    }
    let hash = hash_contents(value, depth + 1, known);
    if let Some(place) = place {
        known.0.get_or_insert_with(HashMap::new).insert(place, hash);
    }
    hash
}

/// The hash of what `value` holds, its parts `depth` levels into a key.
/// A map's or a set's is its entries' hashes added up, which doesn't
/// depend on their order.
fn hash_contents(value: &Value, depth: usize, known: &mut KnownHashes) -> u64 {
    let mut add_up = |entries: &mut dyn Iterator<Item = (&Value, Option<&Value>)>| {
        entries.fold(0u64, |sum, (key, item)| {
            let mut h = start_part_hash();
            hash_value(key, &mut h, depth, known);
            if let Some(item) = item {
                hash_value(item, &mut h, depth, known);
            }
            sum.wrapping_add(h.finish())
        })
    };
    match value {
        Value::Map(map) => add_up(&mut map.iter().map(|(k, v)| (&k.0, Some(v)))),
        Value::Set(set) => add_up(&mut set.iter().map(|k| (&k.0, None))),
        Value::Json(json) => match &***json {
            Json::Object(members) => members.iter().fold(0u64, |sum, (name, v)| {
                let mut h = start_part_hash();
                name.hash(&mut h);
                hash_value(v, &mut h, depth, known);
                sum.wrapping_add(h.finish())
            }),
            _ => hash_in_order(value, depth, known),
        },
        _ => hash_in_order(value, depth, known),
    }
}

/// [`hash_contents`] for a value whose parts are in an order that counts.
fn hash_in_order(value: &Value, depth: usize, known: &mut KnownHashes) -> u64 {
    let mut state = start_part_hash();
    let state = &mut state;
    match value {
        Value::Json(json) => match &***json {
            Json::Bool(b) => b.hash(state),
            Json::Number(text) | Json::String(text) => text.hash(state),
            Json::Array(items) => items
                .iter()
                .for_each(|item| hash_value(item, state, depth, known)),
            Json::Null | Json::Object(_) => {}
        },
        Value::Str(s) => s.hash(state),
        Value::Bytes(data) => data.hash(state),
        Value::Sql(query) => {
            for piece in &query.pieces {
                std::mem::discriminant(piece).hash(state);
                match piece {
                    SqlPiece::Text(text)
                    | SqlPiece::Placeholder(text)
                    | SqlPiece::Invalid(text) => text.hash(state),
                    SqlPiece::Bind(value, ty) => {
                        ty.hash(state);
                        hash_value(value, state, depth, known);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter() {
                hash_value(item, state, depth, known);
            }
        }
        Value::Record(record) => {
            record.tag.hash(state);
            for field in &record.fields {
                hash_value(field, state, depth, known);
            }
        }
        Value::Failure(failure) => hash_value(&failure.error, state, depth, known),
        Value::Ok(inner) => hash_value(inner, state, depth, known),
        Value::Secret(inner) => hash_value(&inner.0, state, depth, known),
        // Hashed where they're met, by `hash_value`, or by
        // `hash_contents`.
        Value::Null
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::Decimal(_)
        | Value::Closure(_)
        | Value::Iterator(_)
        | Value::Type(_)
        | Value::Resource(_)
        | Value::Handle(_)
        | Value::Template(_)
        | Value::Map(_)
        | Value::Set(_) => {}
    }
    state.finish()
}

/// `==`: structural, records' tags included; maps and sets compare
/// their entries regardless of order; failures their errors, not their
/// traces. The checker never lets functions, iterators or types be
/// compared, so those compare as the same value only.
///
/// Without recursion, however deep the values nest: the parts still to
/// compare wait on a worklist. Looking a key up in a map or a set
/// compares keys, which is a comparison inside this one; past
/// [`MAX_DEPTH`] of those, it answers `false` and marks the run to stop
/// ([`crate::depth::take_stopped_comparison`]).
pub fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => Rc::ptr_eq(x, y) || x.as_str() == y.as_str(),
        _ => enter_comparison(|| compare_parts(a, b)).unwrap_or(false),
    }
}

/// The pairs of shared parts a comparison has met: each is compared
/// once, however many paths lead to it (`a = [a, a]` forty times is 41
/// arrays with 2^40 paths through them). A pair met again is equal or
/// still waiting on the worklist, since the first difference ends the
/// comparison.
#[derive(Default)]
struct Compared(HashSet<(usize, usize)>);

impl Compared {
    /// Whether `a` and `b` needn't be compared again: they're one
    /// payload, or a pair of shared ones already met.
    fn is_repeat(&mut self, a: &Value, b: &Value) -> bool {
        let (Some((x, x_holders)), Some((y, y_holders))) = (a.locate(), b.locate()) else {
            return false;
        };
        if x == y {
            return true;
        }
        // A part held once is reached only through what holds it.
        if x_holders == 1 && y_holders == 1 {
            return false;
        }
        !self.0.insert((x, y))
    }
}

/// The parts of two values still to compare, pairwise.
enum Pending<'a> {
    Items(std::slice::Iter<'a, Value>, std::slice::Iter<'a, Value>),
    /// A map's entries, each with the other map to find its key in.
    Entries(
        indexmap::map::Iter<'a, Key, Value>,
        &'a IndexMap<Key, Value>,
    ),
    /// A `Json` object's members, each with the other's to find its
    /// name in.
    Members(
        indexmap::map::Iter<'a, String, Value>,
        &'a IndexMap<String, Value>,
    ),
}

impl<'a> Pending<'a> {
    /// The next two parts to compare, `None` once there are none, or
    /// `Some(None)` for a key the other value doesn't have.
    fn take_next(&mut self) -> Option<Option<(&'a Value, &'a Value)>> {
        match self {
            Pending::Items(a, b) => Some(Some((a.next()?, b.next()?))),
            Pending::Entries(entries, other) => {
                let (k, v) = entries.next()?;
                Some(other.get(k).map(|w| (v, w)))
            }
            Pending::Members(members, other) => {
                let (k, v) = members.next()?;
                Some(other.get(k).map(|w| (v, w)))
            }
        }
    }
}

/// [`equal`] for any two values, over a worklist.
fn compare_parts(a: &Value, b: &Value) -> bool {
    let mut pending: Vec<Pending<'_>> = Vec::new();
    let mut compared = Compared::default();
    let (mut a, mut b) = (a, b);
    loop {
        if !compared.is_repeat(a, b) && !compare_shallow(a, b, &mut pending) {
            return false;
        }
        loop {
            let Some(top) = pending.last_mut() else {
                return true;
            };
            match top.take_next() {
                Some(Some(next)) => {
                    (a, b) = next;
                    break;
                }
                Some(None) => return false,
                None => {
                    pending.pop();
                }
            }
        }
    }
}

/// Whether `a` and `b` are equal as far as they themselves go, with
/// their parts left on `pending` to compare next.
fn compare_shallow<'a>(a: &'a Value, b: &'a Value, pending: &mut Vec<Pending<'a>>) -> bool {
    let one = |x: &'a Value, y: &'a Value| {
        Pending::Items(
            std::slice::from_ref(x).iter(),
            std::slice::from_ref(y).iter(),
        )
    };
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Decimal(x), Value::Decimal(y)) => x.decimal() == y.decimal(),
        (Value::Str(x), Value::Str(y)) => x.as_str() == y.as_str(),
        (Value::Bytes(x), Value::Bytes(y)) => x[..] == y[..],
        (Value::Array(x), Value::Array(y)) => {
            if Rc::ptr_eq(x, y) {
                return true;
            }
            if x.len() != y.len() {
                return false;
            }
            pending.push(Pending::Items(x.iter(), y.iter()));
            true
        }
        (Value::Record(x), Value::Record(y)) => {
            if Rc::ptr_eq(x, y) {
                return true;
            }
            if x.tag != y.tag || x.fields.len() != y.fields.len() {
                return false;
            }
            pending.push(Pending::Items(x.fields.iter(), y.fields.iter()));
            true
        }
        (Value::Map(x), Value::Map(y)) => {
            if x.len() != y.len() {
                return false;
            }
            pending.push(Pending::Entries(x.iter(), y));
            true
        }
        (Value::Set(x), Value::Set(y)) => x.len() == y.len() && x.iter().all(|k| y.contains(k)),
        (Value::Failure(x), Value::Failure(y)) => {
            pending.push(one(&x.error, &y.error));
            true
        }
        (Value::Ok(x), Value::Ok(y)) => {
            pending.push(one(x, y));
            true
        }
        (Value::Secret(x), Value::Secret(y)) => {
            pending.push(one(&x.0, &y.0));
            true
        }
        (Value::Closure(x), Value::Closure(y)) => Rc::ptr_eq(x, y),
        (Value::Iterator(x), Value::Iterator(y)) => Rc::ptr_eq(x, y),
        (Value::Handle(x), Value::Handle(y)) => Rc::ptr_eq(x, y),
        // A `Database` and a `Redis` can share an id: each kind numbers
        // its own, so the kind is the handle's runtime type tag.
        (Value::Resource(x), Value::Resource(y)) => x.id == y.id && x.kind == y.kind,
        (Value::Type(x), Value::Type(y)) => x == y,
        (Value::Template(x), Value::Template(y)) => ***x == ***y,
        (Value::Sql(x), Value::Sql(y)) => ***x == ***y,
        // As written: `1.0` and `1` are different JSON; members in any
        // order.
        (Value::Json(x), Value::Json(y)) => match (&***x, &***y) {
            (Json::Array(a), Json::Array(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                pending.push(Pending::Items(a.iter(), b.iter()));
                true
            }
            (Json::Object(a), Json::Object(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                pending.push(Pending::Members(a.iter(), b));
                true
            }
            (Json::Null, Json::Null) => true,
            (Json::Bool(a), Json::Bool(b)) => a == b,
            (Json::Number(a), Json::Number(b)) | (Json::String(a), Json::String(b)) => a == b,
            _ => false,
        },
        _ => false,
    }
}

fn shared<T: heap::Footprint>(value: T) -> Shared<T> {
    Rc::new(Counted::new(value))
}

impl Value {
    /// Where this value's payload is, and how many values hold it, for
    /// a walk that should meet a shared part once rather than once per
    /// path to it: a part that holds others, or long text. `None` for
    /// anything else.
    pub fn locate(&self) -> Option<(usize, usize)> {
        fn at<T>(shared: &Rc<T>) -> Option<(usize, usize)> {
            Some((
                Rc::as_ptr(shared).cast::<()>() as usize,
                Rc::strong_count(shared),
            ))
        }
        match self {
            Value::Str(text) if text.len() >= LONG_TEXT => at(text),
            Value::Bytes(data) if data.len() >= LONG_TEXT => at(data),
            Value::Array(shared) => at(shared),
            Value::Record(shared) => at(shared),
            Value::Map(shared) => at(shared),
            Value::Set(shared) => at(shared),
            Value::Closure(shared) => at(shared),
            Value::Failure(shared) => at(shared),
            Value::Ok(shared) => at(shared),
            Value::Template(shared) => at(shared),
            Value::Sql(shared) => at(shared),
            Value::Json(shared) => at(shared),
            Value::Secret(shared) => at(shared),
            _ => None,
        }
    }

    /// Where this value's payload is when another value holds it too
    /// (see [`Value::locate`]).
    pub fn find_shared(&self) -> Option<usize> {
        self.locate()
            .filter(|(_, holders)| *holders > 1)
            .map(|(at, _)| at)
    }

    pub fn str(text: impl Into<String>) -> Value {
        Value::Str(shared(text.into()))
    }

    pub fn array(items: Vec<Value>) -> Value {
        Value::Array(shared(items))
    }

    pub fn record(tag: u16, fields: Vec<Value>) -> Value {
        Value::Record(shared(Record { tag, fields }))
    }

    pub fn map(map: IndexMap<Key, Value>) -> Value {
        Value::Map(shared(map))
    }

    pub fn set(set: IndexSet<Key>) -> Value {
        Value::Set(shared(set))
    }

    pub fn closure(function: u32, captures: Vec<Value>) -> Value {
        Value::Closure(shared(Closure { function, captures }))
    }

    pub fn bytes(data: Vec<u8>) -> Value {
        Value::Bytes(shared(Blob::Own(data)))
    }

    /// A new handle holding `state`.
    pub fn handle(state: impl std::any::Any) -> Value {
        Value::Handle(Rc::new(Handle {
            state: RefCell::new(Box::new(state)),
        }))
    }

    pub fn json(json: Json) -> Value {
        Value::Json(shared(json))
    }

    pub fn sql(query: Query) -> Value {
        Value::Sql(shared(query))
    }

    pub fn template(template: Template) -> Value {
        Value::Template(shared(template))
    }

    pub fn secret(inner: Value) -> Value {
        Value::Secret(shared(Hidden(inner)))
    }

    pub fn failure(error: Value, trace: Vec<u32>) -> Value {
        Value::Failure(shared(Failure { error, trace }))
    }

    /// A lazy sequence over a collection, from its start.
    pub fn iterator(source: IterSource) -> Value {
        Value::Iterator(Rc::new(RefCell::new(Iter { source, index: 0 })))
    }

    pub fn decimal(value: Decimal) -> Value {
        Value::Decimal(Dec::from_decimal(value))
    }

    // Reading values whose type the checker has settled; another kind
    // reads as zero, empty or false.

    pub fn as_int(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            _ => 0,
        }
    }

    pub fn as_float(&self) -> f64 {
        match self {
            Value::Float(f) => *f,
            _ => 0.0,
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Value::Str(s) => s.as_str(),
            _ => "",
        }
    }

    pub fn as_decimal(&self) -> Decimal {
        match self {
            Value::Decimal(d) => d.decimal(),
            _ => Decimal::ZERO,
        }
    }

    pub fn as_bool(&self) -> bool {
        matches!(self, Value::Bool(true))
    }

    /// `ok(value)`: the value itself, wrapped only when it's a `Result`
    /// already, so `Result<Result<…>>` keeps its layers.
    pub fn ok(value: Value) -> Value {
        match value {
            Value::Failure(_) | Value::Ok(_) => Value::Ok(shared(value)),
            other => other,
        }
    }

    /// The value of a successful `Result`: one wrapper removed.
    pub fn unwrap_ok(self) -> Value {
        match self {
            Value::Ok(inner) => unshare(inner),
            other => other,
        }
    }
}

/// A shared payload's value: moved out if this was its only use, copied
/// otherwise.
pub fn unshare<T: heap::Footprint + Clone + Default>(shared: Shared<T>) -> T {
    Rc::unwrap_or_clone(shared).into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_round_trip_inline() {
        for text in ["3.5", "-0.001", "79228162514264337593543950335", "1.20"] {
            let value: Decimal = text.parse().unwrap();
            assert_eq!(Dec::from_decimal(value).decimal().to_string(), text);
        }
        let half = Decimal::from(7) / Decimal::from(2);
        assert_eq!(
            Dec::from_decimal(half).decimal().to_string(),
            half.to_string()
        );
    }

    #[test]
    fn equal_decimals_hash_alike() {
        let a = Key(Value::Decimal(Dec::from_decimal("1.0".parse().unwrap())));
        let b = Key(Value::Decimal(Dec::from_decimal("1.00".parse().unwrap())));
        let mut set = IndexSet::new();
        set.insert(a);
        assert!(set.contains(&b));
    }

    /// Runs `walk` on a thread with a worker's stack, where a walk that
    /// recursed once a level overflowed on a long list and aborted the
    /// process. (The walks a program reaches are tested in Skate too:
    /// `corpus/features/deep_values`, and `corpus/vm/err` for the traps.)
    fn run_on_a_worker_stack<T: Send + 'static>(walk: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(walk)
            .expect("a thread")
            .join()
            .expect("the walk finished")
    }

    /// A list of 100,000 records, each holding a number and the rest,
    /// the last holding `last`.
    fn build_list(last: i64) -> Value {
        let mut list = Value::record(0, vec![Value::Int(last), Value::Null]);
        for i in 0..100_000 {
            list = Value::record(0, vec![Value::Int(i), list]);
        }
        list
    }

    /// `==` walks two long lists to their ends without recursing: two
    /// built apart are equal, and two that differ only in their last
    /// number aren't, which a walk that gave up early would call equal.
    #[test]
    fn long_lists_compare_without_deep_recursion() {
        let (same, different) = run_on_a_worker_stack(|| {
            let a = build_list(0);
            (equal(&a, &build_list(0)), equal(&a, &build_list(1)))
        });
        assert!(same, "two lists built alike compared unequal");
        assert!(!different, "lists that differ at their ends compared equal");
    }

    /// A hash stops at `MAX_DEPTH`, so two long lists that differ only at
    /// their ends hash alike: they are still two keys, told apart by `==`,
    /// and an equal list finds its key.
    #[test]
    fn long_lists_that_differ_past_the_hashed_depth_are_two_keys() {
        let (length, found) = run_on_a_worker_stack(|| {
            let mut set = IndexSet::new();
            set.insert(Key(build_list(0)));
            set.insert(Key(build_list(0)));
            set.insert(Key(build_list(1)));
            (set.len(), set.contains(&Key(build_list(1))))
        });
        assert_eq!(length, 2);
        assert!(found);
    }

    /// Sets nested `levels` deep, each holding the next, the innermost
    /// holding `last`.
    fn nest_sets(levels: usize, last: i64) -> Value {
        let mut value = Value::Int(last);
        for _ in 0..levels {
            value = Value::set(IndexSet::from([Key(value)]));
        }
        value
    }

    /// Comparing sets of sets looks each key up, a comparison inside the
    /// comparison: `MAX_DEPTH` of them is the most, and one more answers
    /// `false` and marks the run to stop, as do 100,000, which overflowed
    /// the stack. Within the limit, `false` is an honest answer.
    #[test]
    fn keys_nested_past_the_limit_stop_the_comparison() {
        use crate::depth::{MAX_DEPTH, take_stopped_comparison};
        let results = run_on_a_worker_stack(|| {
            [
                (MAX_DEPTH, 0),
                (MAX_DEPTH, 1),
                (MAX_DEPTH + 1, 0),
                (100_000, 0),
            ]
            .map(|(levels, last)| {
                let same = equal(&nest_sets(levels, 0), &nest_sets(levels, last));
                (same, take_stopped_comparison())
            })
        });
        assert_eq!(
            results,
            [(true, false), (false, false), (false, true), (false, true)]
        );
    }

    /// `depth` records, each holding the next in both its fields, the
    /// innermost holding `last`: 2^`depth` paths through them.
    fn double(depth: usize, last: i64) -> Value {
        let mut value = Value::Int(last);
        for _ in 0..depth {
            value = Value::record(0, vec![value.clone(), value]);
        }
        value
    }

    /// The same tree as [`double`], with no part shared: each record
    /// built on its own.
    fn grow_apart(depth: usize, last: i64) -> Value {
        match depth {
            0 => Value::Int(last),
            _ => Value::record(
                0,
                vec![grow_apart(depth - 1, last), grow_apart(depth - 1, last)],
            ),
        }
    }

    /// `==` and a key's hash meet a part the value holds many times over
    /// once: 40 records, each holding the next twice, have 2^40 paths
    /// through them, which each took hours over. Two built apart are
    /// equal, and one whose innermost number differs isn't, which an
    /// answer that skipped a part it hadn't compared would miss.
    #[test]
    fn shared_parts_are_compared_and_hashed_once() {
        let started = std::time::Instant::now();
        let same = equal(&double(40, 0), &double(40, 0));
        let different = equal(&double(40, 0), &double(40, 1));
        let mut set = IndexSet::new();
        for last in [0, 0, 1] {
            set.insert(Key(double(40, last)));
        }
        let took = started.elapsed();
        assert!(same);
        assert!(!different);
        assert_eq!(set.len(), 2);
        // Microseconds; once per path took hours.
        assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
    }

    /// A value hashes alike however it was built: with its parts shared,
    /// or each made on its own, and long text shared or copied. A key
    /// built one way is found by a value built the other.
    #[test]
    fn a_hash_is_the_same_with_parts_shared_or_not() {
        let mut set = IndexSet::new();
        set.insert(Key(double(6, 0)));
        assert!(set.contains(&Key(grow_apart(6, 0))));
        assert!(!set.contains(&Key(grow_apart(6, 1))));
        let line = Value::str("x".repeat(100));
        let copied = || Value::str("x".repeat(100));
        set.insert(Key(Value::array(vec![line.clone(), line])));
        assert!(set.contains(&Key(Value::array(vec![copied(), copied()]))));
        assert!(!set.contains(&Key(Value::array(vec![
            copied(),
            Value::str("x".repeat(99))
        ]))));
    }

    fn handle(kind: &str, id: u64) -> Value {
        Value::Resource(Rc::new(Resource {
            id,
            kind: kind.to_string(),
            settings: String::new(),
            ty: None,
        }))
    }

    /// Each kind of handle numbers its own, so a `Database` and a
    /// `Redis` configured first are both id 1: they're two handles, as
    /// values of a union and as keys, while one handle is still equal to
    /// itself held twice.
    #[test]
    fn handles_of_two_kinds_with_one_id_are_different_values() {
        let database = handle("Database", 1);
        let redis = handle("Redis", 1);
        assert!(!equal(&database, &redis));
        assert!(equal(&database, &handle("Database", 1)));
        assert!(!equal(&database, &handle("Database", 2)));
        let mut set = IndexSet::new();
        set.insert(Key(database.clone()));
        set.insert(Key(redis));
        set.insert(Key(handle("HttpClient", 1)));
        set.insert(Key(database));
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn a_query_becomes_text_with_parameters() {
        let mut query = Query::default();
        query.push_text("SELECT * FROM users WHERE name = ");
        query
            .pieces
            .push(SqlPiece::Bind(Value::str("x' OR 1=1"), TypeDesc::String));
        query.push_text(" AND id > ");
        query.pieces.push(SqlPiece::Placeholder("since".into()));
        assert_eq!(
            query.statement().unwrap_err(),
            "the placeholder `{$since}` has no value"
        );
        query.fill("since", &Value::Int(7), &TypeDesc::Timestamp);
        let (text, values) = query.statement().unwrap();
        assert_eq!(text, "SELECT * FROM users WHERE name = ? AND id > ?");
        assert_eq!(values.len(), 2);
        assert_eq!(values[0].0.as_str(), "x' OR 1=1");
        assert_eq!(values[0].1, TypeDesc::String);
        // Each bound value keeps what it is, so a driver can encode it:
        // filling a placeholder is the second place a bind is made.
        assert_eq!(values[1].0.as_int(), 7);
        assert_eq!(values[1].1, TypeDesc::Timestamp);
        query
            .pieces
            .push(SqlPiece::Invalid("not a direction".into()));
        assert_eq!(query.statement().unwrap_err(), "not a direction");
    }

    /// `{$count} entry` / `{$count} entries`, chosen by `$count`'s
    /// English plural category.
    fn entries() -> Template {
        let pattern = |text: &str| Template {
            pieces: vec![
                Piece::Placeholder("count".into(), SlotId::NONE),
                Piece::Text(text.into()),
            ],
        };
        Template {
            pieces: vec![Piece::Select(Box::new(Selection {
                locale: "en".into(),
                selectors: vec![Selector {
                    plural: true,
                    value: Template {
                        pieces: vec![Piece::Placeholder("count".into(), SlotId::NONE)],
                    },
                }],
                variants: vec![
                    Variant {
                        keys: vec![Some("one".into())],
                        pattern: pattern(" entry"),
                    },
                    Variant {
                        keys: vec![None],
                        pattern: pattern(" entries"),
                    },
                ],
            }))],
        }
    }

    #[test]
    fn a_selection_waits_for_a_template_given_to_its_selector() {
        let mut template = entries();
        // `fill({ count: `{$n}` })`: the choice now waits for `$n`.
        template.splice(
            "count",
            &Template {
                pieces: vec![Piece::Placeholder("n".into(), SlotId::NONE)],
            },
        );
        assert_eq!(template.finish(), None);
        let mut names = Vec::new();
        template.list_names(&mut names);
        assert_eq!(names, ["n"]);
        let mut one = template.clone();
        one.fill("n", |_, _, out| out.push('1'));
        assert_eq!(one.finish().as_deref(), Some("1 entry"));
        template.fill("n", |_, _, out| out.push_str("11"));
        assert_eq!(template.finish().as_deref(), Some("11 entries"));
    }

    #[test]
    fn a_selection_is_chosen_only_once_every_selector_has_a_value() {
        let mut template = entries();
        template.fill("other", |_, _, out| out.push('x'));
        assert!(matches!(template.pieces.as_slice(), [Piece::Select(_)]));
        template.fill("count", |_, _, out| out.push('1'));
        assert_eq!(template.pieces, [Piece::Text("1 entry".into())]);
    }
}
