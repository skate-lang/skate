//! The strict parser: a tokenizer and an open-element stack in one pass
//! over a template's segments, classifying each interpolation by the state
//! it arrives in.
//!
//! One parser reads both grammars. What both share, XML's grammar, runs
//! for each; where HTML differs (void elements, attributes without a
//! value, raw-text elements, names in one case, the places a browser reads
//! a URL or runs a script) the code says `Grammar::Html`, and where XML
//! adds its own forms (processing instructions, CDATA sections, `xmlns`
//! values) it says `Grammar::Xml`.

use crate::attrs::{
    ANIMATION_ELEMENTS, AttrKind, LibraryAttr, Reading, Refusal, classify, is_resource_attribute,
    link_resource,
};
use crate::escape::is_xml_char;
use crate::names::{self, Namespace};
use crate::references;
use crate::url::{self, SCRIPT_SCHEMES};
use crate::{
    Context, DataHelp, DataRead, Fix, Grammar, HtmlError, Interpolation, Item, Loc, Parsed,
    Resource, Segment, TriggerHelp, VOID_ELEMENTS, WholeAttribute,
};

/// Elements the spec no longer defines that browsers still treat as
/// void; here they need a closing tag like any unknown element.
const OBSOLETE_VOID: [&str; 10] = [
    "basefont", "bgsound", "command", "frame", "image", "isindex", "keygen", "menuitem", "nextid",
    "param",
];

/// The SVG and MathML elements whose children are HTML again (the
/// spec's integration points), so a `<script>` in one is HTML's. In
/// MathML's, `<mglyph>` and `<malignmark>` stay MathML.
const INTEGRATION_POINTS: [&str; 8] = [
    "foreignobject",
    "desc",
    "title",
    "mi",
    "mo",
    "mn",
    "ms",
    "mtext",
];

/// Parses a template's markup in `grammar`.
pub fn parse(segments: &[Segment<'_>], grammar: Grammar) -> Parsed {
    let mut units = Vec::new();
    for (segment, part) in segments.iter().enumerate() {
        match part {
            Segment::Text(text) => {
                units.extend(
                    text.char_indices()
                        .map(|(at, c)| Unit::Char { c, segment, at }),
                )
            }
            Segment::Interpolation(_) | Segment::Placeholder(_) => {
                units.push(Unit::Interpolation(segment))
            }
        }
    }
    let slots = segments
        .iter()
        .map(|part| match *part {
            Segment::Text(_) => None,
            Segment::Interpolation(text) => Some(Written {
                placeholder: false,
                text: text.to_string(),
            }),
            Segment::Placeholder(text) => Some(Written {
                placeholder: true,
                text: text.to_string(),
            }),
        })
        .collect();
    let end = segments
        .iter()
        .enumerate()
        .rev()
        .find_map(|(segment, part)| match part {
            Segment::Text(text) => Some(Loc {
                segment,
                range: text.len()..text.len(),
            }),
            Segment::Interpolation(_) | Segment::Placeholder(_) => None,
        })
        .unwrap_or(Loc {
            segment: 0,
            range: 0..0,
        });
    let mut parser = Parser {
        grammar,
        units,
        pos: 0,
        items: Vec::new(),
        chunk: String::new(),
        open: Vec::new(),
        errors: Vec::new(),
        end,
        cut_short: false,
        meta_content: Vec::new(),
        data_help: PendingDataHelp::default(),
        type_value: None,
        rel: None,
        unquoted: None,
        slots,
        placeholder_errors: Vec::new(),
    };
    if grammar == Grammar::Xml {
        parser.refuse_non_xml_characters();
    }
    parser.run();
    parser.flush();
    parser.explain_placeholders();
    Parsed {
        items: parser.items,
        errors: parser.errors,
    }
}

/// An interpolation or placeholder as written, for the errors that name
/// it.
struct Written {
    placeholder: bool,
    /// Braces included: `{user.name}`, `{$name}`.
    text: String,
}

/// The longest interpolation an error quotes; a longer one is `{…}`.
const QUOTED_LENGTH: usize = 30;

#[derive(Debug, Clone, Copy)]
enum Unit {
    Char { c: char, segment: usize, at: usize },
    Interpolation(usize),
}

/// An element waiting for its end tag.
struct Open {
    /// Lowercase.
    name: String,
    /// The name in the start tag.
    loc: Loc,
    foreign: bool,
    /// In SVG: foreign, under `<svg>` rather than `<math>`.
    svg: bool,
    /// The name as it's written: lowercase, or SVG's mixed case.
    spelled: String,
    namespace: Namespace,
    /// The error for the start tag's name in the wrong case, which the
    /// end tag's name joins.
    uppercase: Option<usize>,
}

/// A quoted attribute value's parts.
enum ValuePart {
    Literal(String),
    Interpolation(usize),
}

struct Parser {
    grammar: Grammar,
    units: Vec<Unit>,
    pos: usize,
    items: Vec<Item>,
    chunk: String,
    open: Vec<Open>,
    errors: Vec<HtmlError>,
    /// The end of the last text, where missing end tags go.
    end: Loc,
    /// Set once an error says the template ended too soon, which
    /// explains everything left open.
    cut_short: bool,
    /// The start tag being read: the interpolations in a `<meta content>`,
    /// which wait for the whole tag to say whether it has `http-equiv`.
    meta_content: Vec<usize>,
    /// The start tag being read: its `type` attribute, when that is
    /// fixed text, which says whether a `<script>` holds JSON.
    type_value: Option<String>,
    /// The start tag being read: its `rel` attribute, when that is fixed
    /// text, which says whether a `<link>` loads its `href`.
    rel: Option<String>,
    /// The start tag being read: where its last unquoted attribute
    /// value starts and ends (units), which a `/` before `>` may end.
    unquoted: Option<(usize, usize)>,
    /// The start tag being read: the interpolations a client library would
    /// run, for a help that rewrites the whole tag once it has been read.
    data_help: PendingDataHelp,
    /// Each segment's interpolation or placeholder as written, `None` for
    /// text.
    slots: Vec<Option<Written>>,
    /// The errors at a placeholder, and its segment, which end with a note
    /// saying why an interpolation's rule holds for it.
    placeholder_errors: Vec<(usize, usize)>,
}

/// The start tag being read, for a [`DataHelp`]: places by unit index.
#[derive(Default)]
struct PendingDataHelp {
    /// The first error for an interpolation a client library would run,
    /// which gets the help.
    error: Option<usize>,
    /// The unit after the element's name.
    name_end: usize,
    reads: Vec<PendingRead>,
    script_prefixes: Vec<usize>,
    /// The error for an interpolation in `hx-trigger` outside a filter, and
    /// the units of the attribute's value, for a [`TriggerHelp`].
    trigger: Option<(usize, std::ops::Range<usize>)>,
}

/// What an interpolation a client library reads is inside, for an example
/// value that would break out of it.
#[derive(Clone, Copy)]
enum Within {
    Code,
    /// A JavaScript or JSON string, by its quote.
    String(char),
    /// Not known: a character reference hides the quotes.
    Unknown,
}

struct PendingRead {
    interpolation: usize,
    replace: Option<(usize, usize)>,
    dataset: &'static str,
}

impl Parser {
    fn run(&mut self) {
        while let Some(unit) = self.unit(0) {
            match unit {
                Unit::Interpolation(segment) => {
                    self.pos += 1;
                    // In SVG and MathML, `<script>` and `<style>` hold
                    // ordinary text, which the browser decodes before
                    // running it, so escaping can't make data safe there
                    // either. (In HTML they're raw text, read apart.)
                    let code = self
                        .open
                        .iter()
                        .rev()
                        .find(|o| o.foreign && matches!(o.name.as_str(), "script" | "style"))
                        .map(|o| (o.name.clone(), o.loc.clone()));
                    if let Some((name, open)) = code {
                        self.refuse_code_interpolation(&name, segment, Some(open));
                        continue;
                    }
                    let element = self.open.last().map(|o| o.name.clone()).unwrap_or_default();
                    let context = match self.grammar {
                        Grammar::Html => Context::Text,
                        Grammar::Xml => Context::XmlText,
                    };
                    self.add_interpolation(segment, context, element, None, None);
                }
                Unit::Char { c: '<', .. } => self.markup(),
                Unit::Char { c, .. } => {
                    if c == '&' {
                        self.check_reference(false);
                    }
                    if c == ']' && self.grammar == Grammar::Xml && self.looking_at("]]>") {
                        self.refuse_cdata_end();
                    }
                    self.chunk.push(c);
                    self.pos += 1;
                }
            }
        }
        self.unclosed();
    }

    // ---- reading ----

    fn unit(&self, ahead: usize) -> Option<Unit> {
        self.units.get(self.pos + ahead).copied()
    }

    fn char(&self, ahead: usize) -> Option<char> {
        match self.unit(ahead)? {
            Unit::Char { c, .. } => Some(c),
            Unit::Interpolation(_) => None,
        }
    }

    /// The character at unit `index`, if it is one.
    fn char_at(&self, index: usize) -> Option<char> {
        match self.units.get(index)? {
            Unit::Char { c, .. } => Some(*c),
            Unit::Interpolation(_) => None,
        }
    }

    fn find_interpolation_at(&self, ahead: usize) -> Option<usize> {
        match self.unit(ahead)? {
            Unit::Interpolation(segment) => Some(segment),
            Unit::Char { .. } => None,
        }
    }

    /// Whether the text ahead is `text`, ignoring ASCII case.
    fn looking_at(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, t)| self.char(i).is_some_and(|c| c.eq_ignore_ascii_case(&t)))
    }

    /// Takes characters while `keep` holds.
    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let mut out = String::new();
        while let Some(c) = self.char(0).filter(|&c| keep(c)) {
            out.push(c);
            self.pos += 1;
        }
        out
    }

    /// Units `from..to` as a place: the text from `from` to the last
    /// character before `to` in the same segment, or an interpolation.
    fn loc(&self, from: usize, to: usize) -> Loc {
        match self.units.get(from) {
            Some(&Unit::Char { segment, at, c }) => {
                let mut end = at + c.len_utf8();
                for unit in self.units.iter().take(to).skip(from + 1) {
                    match *unit {
                        Unit::Char { segment: s, at, c } if s == segment => end = at + c.len_utf8(),
                        _ => break,
                    }
                }
                Loc {
                    segment,
                    range: at..end,
                }
            }
            Some(&Unit::Interpolation(segment)) => locate_interpolation(segment),
            None => self.end.clone(),
        }
    }

    /// Where text inserted before unit `index` goes.
    fn before(&self, index: usize) -> Loc {
        match self.units.get(index) {
            Some(&Unit::Char { segment, at, .. }) => Loc {
                segment,
                range: at..at,
            },
            _ => self.end.clone(),
        }
    }

    /// Where text inserted after the character at unit `index` goes.
    fn after(&self, index: usize) -> Loc {
        match self.units.get(index) {
            Some(&Unit::Char { segment, at, c }) => {
                let end = at + c.len_utf8();
                Loc {
                    segment,
                    range: end..end,
                }
            }
            _ => self.end.clone(),
        }
    }

    // ---- output ----

    fn flush(&mut self) {
        if !self.chunk.is_empty() {
            self.items
                .push(Item::Markup(std::mem::take(&mut self.chunk)));
        }
    }

    fn add_interpolation(
        &mut self,
        segment: usize,
        context: Context,
        element: String,
        attribute: Option<String>,
        whole: Option<WholeAttribute>,
    ) {
        self.flush();
        let resource = match attribute.as_deref() {
            Some(attribute)
                if self.grammar == Grammar::Html && is_resource_attribute(&element, attribute) =>
            {
                Resource::Loaded
            }
            _ => Resource::No,
        };
        self.items.push(Item::Interpolation(Interpolation {
            segment,
            context,
            element,
            attribute,
            resource,
            whole,
        }));
    }

    fn error(&mut self, code: &'static str, message: String, primary: Loc, label: &str) -> usize {
        self.errors.push(HtmlError {
            code,
            message,
            primary,
            label: label.to_string(),
            secondary: Vec::new(),
            notes: Vec::new(),
            helps: Vec::new(),
            fix: None,
            data_help: None,
            trigger_help: None,
        });
        self.errors.len() - 1
    }

    /// An error at the interpolation or placeholder in `segment`, whose
    /// message names it as written and goes on with `rest`: "the
    /// placeholder `{$tag}` can't be a tag name".
    fn slot_error(&mut self, code: &'static str, segment: usize, rest: &str, label: &str) -> usize {
        let message = format!("{} {rest}", self.describe_slot(segment));
        let e = self.error(code, message, locate_interpolation(segment), label);
        if self.is_placeholder(segment) {
            self.placeholder_errors.push((e, segment));
        }
        e
    }

    /// Ends each error at a placeholder with why the rule holds for it:
    /// the reader may think a placeholder isn't an interpolation.
    fn explain_placeholders(&mut self) {
        for (e, segment) in std::mem::take(&mut self.placeholder_errors) {
            let note = format!(
                "A placeholder's value is given later, by `fill`, and written where `{}` stands, so the rules for an interpolation there hold for it too.",
                self.show_slot(segment)
            );
            self.note(e, &note);
        }
    }

    /// Whether the segment is a placeholder, `{$name}`, rather than an
    /// interpolation, `{user.name}`.
    fn is_placeholder(&self, segment: usize) -> bool {
        matches!(&self.slots[segment], Some(written) if written.placeholder)
    }

    /// The interpolation or placeholder as written, braces included, or
    /// `{…}` for an interpolation too long to quote.
    fn show_slot(&self, segment: usize) -> String {
        match &self.slots[segment] {
            Some(written)
                if written.placeholder
                    || (written.text.chars().count() <= QUOTED_LENGTH
                        && !written.text.contains('\n')) =>
            {
                written.text.clone()
            }
            _ => "{…}".to_string(),
        }
    }

    /// "the interpolation `{user.name}`" or "the placeholder `{$name}`".
    fn describe_slot(&self, segment: usize) -> String {
        let kind = if self.is_placeholder(segment) {
            "placeholder"
        } else {
            "interpolation"
        };
        format!("the {kind} `{}`", self.show_slot(segment))
    }

    /// What a help calls the value: a placeholder's name, or the last name
    /// of an interpolation that is a name or a field path
    /// (`user.firstName` is `firstName`); `None` for any other expression.
    fn find_slot_name(&self, segment: usize) -> Option<String> {
        let written = self.slots[segment].as_ref()?;
        let inner = written
            .text
            .strip_prefix('{')?
            .strip_suffix('}')?
            .trim()
            .trim_start_matches('$');
        let last = inner.rsplit('.').next()?.trim();
        let is_name = |part: &str| {
            part.trim()
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
                && part.trim().chars().all(|c| c.is_alphanumeric() || c == '_')
        };
        inner.split('.').all(is_name).then(|| last.to_string())
    }

    /// A `data-*` attribute for a help that moves the value there, with
    /// the slot to write in it: `data-first-name="{user.firstName}"` and
    /// `firstName`, what `dataset` calls it. `data-value` when the slot
    /// has no name to give it, or one a client library reads as code.
    fn name_data_attribute(&self, segment: usize) -> (String, String) {
        // A name htmx reads as code (`hxVals` would be `data-hx-vals`)
        // can't carry data.
        let attribute = self
            .find_slot_name(segment)
            .map(|name| crate::attrs::to_data_attribute(&name))
            .filter(|attribute| !crate::attrs::is_library_attribute(attribute))
            .unwrap_or_else(|| "data-value".to_string());
        let key = crate::attrs::to_dataset_key(&attribute["data-".len()..]);
        (format!("{attribute}=\"{}\"", self.show_slot(segment)), key)
    }

    /// The interpolation's expression as written, when it's short enough
    /// to quote in a help's code; `None` for a placeholder.
    fn find_short_expression(&self, segment: usize) -> Option<String> {
        let written = self.slots[segment].as_ref()?;
        if written.placeholder {
            return None;
        }
        let shown = self.show_slot(segment);
        let inner = shown.strip_prefix('{')?.strip_suffix('}')?.trim();
        (inner != "…" && !inner.is_empty()).then(|| inner.to_string())
    }

    /// A placeholder's name as written, `name` in `{$name}`.
    fn find_placeholder_name(&self, segment: usize) -> Option<String> {
        let written = self.slots[segment].as_ref().filter(|w| w.placeholder)?;
        let inner = written.text.strip_prefix("{$")?.strip_suffix('}')?;
        Some(inner.trim().to_string())
    }

    fn note(&mut self, error: usize, note: &str) {
        self.errors[error].notes.push(note.to_string());
    }

    fn help(&mut self, error: usize, help: &str) {
        self.errors[error].helps.push(help.to_string());
    }

    fn fix(&mut self, error: usize, message: &str, edits: Vec<(Loc, String)>) {
        self.errors[error].fix = Some(Fix {
            message: message.to_string(),
            edits,
        });
    }

    fn secondary(&mut self, error: usize, loc: Loc, label: &str) {
        self.errors[error].secondary.push((loc, label.to_string()));
    }

    // ---- markup ----

    /// At a `<`.
    fn markup(&mut self) {
        if self.looking_at("<!--") {
            return self.comment();
        }
        if self.looking_at("<![CDATA[") {
            return self.cdata();
        }
        if self.looking_at("<!doctype") {
            return self.doctype();
        }
        if self.grammar == Grammar::Xml && self.char(1) == Some('?') {
            return self.processing_instruction();
        }
        match (self.char(1), self.unit(1)) {
            (Some('/'), _) => self.end_tag(),
            (Some(c), _) if self.starts_name(c) => self.start_tag(),
            (_, Some(Unit::Interpolation(segment))) => {
                self.report_tag_name_interpolation(segment);
                self.pos += 2;
            }
            _ => {
                let at = self.loc(self.pos, self.pos + 1);
                let e = self.error(
                    "E0627",
                    "unexpected `<` in text".into(),
                    at.clone(),
                    "this starts a tag",
                );
                self.note(
                    e,
                    "In text, `<` must be written `&lt;` so it can't be read as a tag.",
                );
                self.fix(e, "write `&lt;`", vec![(at, "&lt;".into())]);
                self.chunk.push('<');
                self.pos += 1;
            }
        }
    }

    fn report_tag_name_interpolation(&mut self, segment: usize) {
        let e = self.slot_error(
            "E0633",
            segment,
            "can't be a tag name",
            "this would choose the element",
        );
        self.note(
            e,
            "Element names are part of the template's structure, which is checked at compile time.",
        );
        let (label, first, other) = match self.grammar {
            Grammar::Html => ("html", "<a>…</a>", "<span>…</span>"),
            Grammar::Xml => ("xml", "<video>…</video>", "<image>…</image>"),
        };
        let help = match self.find_placeholder_name(segment) {
            // A placeholder in element text takes markup, so the whole
            // element can be what fills it.
            Some(name) => format!(
                "make the placeholder the whole element, `{{${name}}}`, and fill it with one: `.fill({{ {name}: {label}`{first}` }})`"
            ),
            None => {
                let kind = self
                    .find_short_expression(segment)
                    .unwrap_or_else(|| "kind".to_string());
                let (tag, _) = first[1..].split_once('>').unwrap_or_default();
                format!(
                    "choose between whole templates instead: `match ({kind}) {{ '{tag}' => {label}`{first}`, else => {label}`{other}` }}`"
                )
            }
        };
        self.help(e, &help);
    }

    fn start_tag(&mut self) {
        let html = self.grammar == Grammar::Html;
        let lt = self.pos;
        self.pos += 1;
        let name_start = self.pos;
        let written = self.take_while(self.name_char());
        let name_loc = self.loc(name_start, self.pos);
        if let Some(segment) = self.find_interpolation_at(0) {
            self.report_tag_name_interpolation(segment);
            self.pos += 1;
        }
        // HTML's names are read in any case and written one way; XML's
        // are exactly as written.
        let name = if html {
            written.to_ascii_lowercase()
        } else {
            written.clone()
        };
        let parent_foreign = html
            && self.open.last().is_some_and(|o| {
                o.foreign
                    && (!INTEGRATION_POINTS.contains(&o.name.as_str())
                        || matches!(name.as_str(), "mglyph" | "malignmark"))
            });
        let foreign = html && (parent_foreign || name == "svg" || name == "math");
        let svg =
            html && (name == "svg" || (parent_foreign && self.open.last().is_some_and(|o| o.svg)));
        let namespace = match (svg, foreign) {
            (true, _) => Namespace::Svg,
            (false, true) => Namespace::MathMl,
            (false, false) => Namespace::Html,
        };
        let (spelled, uppercase) = if html {
            let spelled = names::spell_element(&name, namespace);
            let uppercase =
                self.check_element_spelling(&written, &spelled, namespace, name_loc.clone(), true);
            (spelled, uppercase)
        } else {
            (written.clone(), None)
        };
        self.chunk.push('<');
        self.chunk.push_str(&written);
        self.meta_content.clear();
        self.type_value = None;
        self.rel = None;
        self.unquoted = None;
        self.data_help = PendingDataHelp {
            name_end: name_start + written.chars().count(),
            ..PendingDataHelp::default()
        };

        // Items pushed from here are this tag's, its own markup aside.
        let first_item = self.items.len();
        let mut seen: Vec<(String, Loc)> = Vec::new();
        // The `>` of a tag that doesn't close itself, and whether a
        // space comes before it.
        let mut bare_end = None;
        let self_closing = loop {
            let space_start = self.pos;
            let space = self.take_while(self.space());
            match self.unit(0) {
                None if self.cut_short => return,
                None => {
                    self.cut_short = true;
                    let at = self.loc(lt, name_start + written.chars().count());
                    let e = self.error(
                        "E0647",
                        format!("`<{written}` is never finished"),
                        at,
                        "tag opened here",
                    );
                    self.note(e, "A start tag ends at `>`; the template ended first.");
                    self.help(e, &format!("end the tag with `>`: `<{written}>`"));
                    return;
                }
                Some(Unit::Char { c: '>', .. }) => {
                    self.chunk.push_str(&space);
                    self.chunk.push('>');
                    bare_end = Some((self.pos, !space.is_empty()));
                    self.pos += 1;
                    break None;
                }
                Some(Unit::Char { c: '/', .. }) if self.char(1) == Some('>') => {
                    self.chunk.push_str(&space);
                    self.chunk.push_str("/>");
                    self.pos += 2;
                    break Some(space_start);
                }
                Some(Unit::Interpolation(segment)) => {
                    self.report_attribute_name_interpolation(segment);
                    self.pos += 1;
                }
                Some(Unit::Char { c, .. }) if !self.starts_attribute_name(c) => {
                    let start = self.pos;
                    self.pos += 1;
                    // A stray quoted string goes as a whole.
                    if matches!(c, '"' | '\'') {
                        self.take_while(|other| other != c);
                        if self.char(0) == Some(c) {
                            self.pos += 1;
                        }
                    }
                    let at = self.loc(start, start + 1);
                    let e = self.error(
                        "E0648",
                        format!("expected an attribute or `>`, found `{}`", c.escape_debug()),
                        at,
                        "unexpected here",
                    );
                    let note = match self.grammar {
                        Grammar::Html => {
                            "Attribute names can't contain `\"`, `'`, `=`, `<`, `>`, `/`, or control characters, and a tag ends at `>`."
                        }
                        Grammar::Xml => {
                            "An attribute name starts with a letter or `_`, and holds letters, digits, `-`, `.`, `_`, and `:`; a tag ends at `>` or `/>`."
                        }
                    };
                    self.note(e, note);
                }
                Some(Unit::Char { .. }) => self.attribute(&name, svg, namespace, space, &mut seen),
            }
        };
        if html {
            self.check_meta_content(&seen);
            self.settle_link_href(&name, first_item);
            self.finish_data_help(lt, &name, &seen);
        }

        // XML has no void elements, and any element may close itself.
        let void = html && VOID_ELEMENTS.contains(&name.as_str());
        if let Some(space_start) = self_closing {
            if html && !void && !foreign {
                let at = self.loc(self.pos - 2, self.pos);
                let e = self.error(
                    "E0624",
                    format!("`<{written} />` can't close itself"),
                    at,
                    "only void and SVG/MathML elements may self-close",
                );
                self.note(e, &format!("In HTML the `/` in `<{written} />` is ignored and the element stays open, so the browser's result would differ from what the template looks like."));
                let from = self.loc(space_start, self.pos);
                self.fix(
                    e,
                    &format!("write `<{written}></{written}>`"),
                    vec![(from, format!("></{written}>"))],
                );
            }
            return;
        }
        if void {
            if let Some((gt, spaced)) = bare_end {
                self.unclosed_void(&written, &name, gt, spaced);
            }
            return;
        }
        self.open.push(Open {
            name: name.clone(),
            loc: name_loc,
            foreign,
            svg,
            spelled,
            namespace,
            uppercase,
        });
        // A browser drops a newline straight after these start tags, so
        // an interpolation there that starts with one would lose it: a
        // newline of the template's own goes first, for the browser to
        // drop.
        if !html {
            return;
        }
        if matches!(name.as_str(), "pre" | "listing" | "textarea")
            && !foreign
            && self.find_interpolation_at(0).is_some()
        {
            self.chunk.push('\n');
        }
        match name.as_str() {
            "script" if !foreign => {
                let json = self.type_value.take().and_then(|t| json_type(&t));
                self.raw_text(&name, false, json.as_ref())
            }
            "style" if !foreign => self.raw_text(&name, false, None),
            "textarea" | "title" if !foreign => self.raw_text(&name, true, None),
            _ => {}
        }
    }

    /// Reports a void element's start tag that doesn't close itself,
    /// `<br>` for `<br />`, at its `>` (unit `gt`).
    fn unclosed_void(&mut self, written: &str, name: &str, gt: usize, spaced: bool) {
        let at = self.loc(gt, gt + 1);
        let e = self.error(
            "E0655",
            format!("`<{written}>` needs ` />` at the end"),
            at.clone(),
            "end it with ` />`",
        );
        self.note(e, &format!("`{name}` is a void element: it has no content and no end tag. Templates write every void element as `<{name} />`, so every tag visibly ends."));
        // An unquoted value takes a `/` written straight before the `>`,
        // as in a browser, so `value=a/>` is the value `a/`: quoting it
        // keeps that value and shows where it ends.
        // (E0632 quotes it.)
        if let Some((start, end)) = self.unquoted
            && end == gt
            && self.char_at(gt - 1) == Some('/')
        {
            let value: String = (start..end).filter_map(|i| self.char_at(i)).collect();
            self.note(e, &format!("The `/` in `{value}` is part of the value: an unquoted value runs up to a space or `>`."));
        }
        let end = if spaced { "/>" } else { " />" };
        self.fix(e, "end the tag with ` />`", vec![(at, end.into())]);
    }

    /// Reports an element name not written as it's spelled (`spelled`,
    /// lowercase or SVG's mixed case): a component-like name, or one in
    /// the wrong case with the fix. Returns the error's index.
    fn check_element_spelling(
        &mut self,
        written: &str,
        spelled: &str,
        namespace: Namespace,
        at: Loc,
        start: bool,
    ) -> Option<usize> {
        if written == spelled {
            return None;
        }
        let name = written.to_ascii_lowercase();
        let mixed_case = spelled != name;
        if !mixed_case
            && written.starts_with(|c: char| c.is_ascii_uppercase())
            && written.chars().any(|c| c.is_ascii_lowercase())
        {
            if !start {
                let e = self.error(
                    "E0626",
                    format!("element names are lowercase: `</{written}>`"),
                    at.clone(),
                    "not in lowercase",
                );
                self.note_spelling(e);
                self.fix(
                    e,
                    &format!("write `</{spelled}>`"),
                    vec![(at, spelled.to_string())],
                );
                return Some(e);
            }
            let e = self.error(
                "E0625",
                format!("`<{written}>` looks like a component, and Skate has none"),
                at,
                "element names start with a lowercase letter",
            );
            self.note(e, "To use one template inside another, call a function that returns `Html` in an interpolation. The call is ordinary code.");
            let function = lower_first(written);
            self.help(e, &format!("write `{{{function}(…)}}` and define `constant {function} = (…): Html => html`…`;`"));
            return Some(e);
        }
        let shown = |name: &str| {
            if start {
                format!("<{name}>")
            } else {
                format!("</{name}>")
            }
        };
        let e = if mixed_case {
            let space = namespace.name();
            self.error(
                "E0626",
                format!(
                    "`{}` is written `{}` in {space}",
                    shown(written),
                    shown(spelled)
                ),
                at.clone(),
                &format!("{space} spells this name in mixed case"),
            )
        } else {
            self.error(
                "E0626",
                format!("element names are lowercase: `{}`", shown(written)),
                at.clone(),
                "not in lowercase",
            )
        };
        self.note_spelling(e);
        if let Some((home, proper)) = names::find_mixed_case_home(&name, true)
            && !mixed_case
            && written == proper
        {
            self.note(e, &format!("`{proper}` is {}'s spelling, which holds inside `<svg>`; here the element is {}'s.", home.name(), namespace.name()));
        }
        // A void element's start tag also closes itself (E0655).
        let fixed = if start && crate::VOID_ELEMENTS.contains(&spelled) {
            format!("<{spelled} />")
        } else {
            shown(spelled)
        };
        self.fix(
            e,
            &format!("write `{fixed}`"),
            vec![(at, spelled.to_string())],
        );
        Some(e)
    }

    fn note_spelling(&mut self, error: usize) {
        self.note(error, "A browser reads a name in any case, but a template writes each one way: lowercase, or as SVG and MathML spell their mixed-case names (`viewBox`, `clipPath`).");
    }

    /// Reports an attribute name not written as it's spelled on an element
    /// in `namespace`.
    fn check_attribute_spelling(&mut self, written: &str, namespace: Namespace, at: Loc) {
        let name = written.to_ascii_lowercase();
        let spelled = names::spell_attribute(&name, namespace);
        if written == spelled {
            return;
        }
        let e = if spelled != name {
            let space = namespace.name();
            self.error(
                "E0626",
                format!("`{written}` is written `{spelled}` in {space}"),
                at.clone(),
                &format!("{space} spells this name in mixed case"),
            )
        } else {
            self.error(
                "E0626",
                format!("attribute names are lowercase: `{written}`"),
                at.clone(),
                "not in lowercase",
            )
        };
        self.note_spelling(e);
        if let Some((home, proper)) = names::find_mixed_case_home(&name, false)
            && spelled == name
            && written == proper
        {
            self.note(e, &format!("`{proper}` is {}'s spelling, which holds on its own elements; this element is {}'s.", home.name(), namespace.name()));
        }
        self.fix(e, &format!("write `{spelled}`"), vec![(at, spelled)]);
    }

    fn report_attribute_name_interpolation(&mut self, segment: usize) {
        let e = self.slot_error(
            "E0634",
            segment,
            "can't be an attribute name",
            "this would choose the attribute",
        );
        // The help's slots are written as the reader wrote theirs.
        let (what, slot) = if self.is_placeholder(segment) {
            ("the placeholder", "$")
        } else {
            ("each interpolation", "")
        };
        match self.grammar {
            Grammar::Html => {
                self.note(e, "Attribute names decide how the browser reads the value (`onclick` runs it, `href` navigates), so they're part of the structure.");
                self.help(e, &format!("put {what} inside a quoted attribute value: `data-id=\"{{{slot}id}}\"`; for an attribute that's there or not, use a `boolean`: `disabled=\"{{{slot}isDisabled}}\"`"));
            }
            Grammar::Xml => {
                self.note(e, "Attribute names are part of the document's structure, which is checked at compile time.");
                self.help(e, &format!("put {what} inside a quoted attribute value: `id=\"{{{slot}id}}\"`; for an attribute that's there or not, make its value `null` to leave it out: `rel=\"{{{slot}rel}}\"`"));
            }
        }
    }

    /// One attribute, after the space before it.
    fn attribute(
        &mut self,
        element: &str,
        svg: bool,
        namespace: Namespace,
        space: String,
        seen: &mut Vec<(String, Loc)>,
    ) {
        let html = self.grammar == Grammar::Html;
        let name_start = self.pos;
        let written = match self.grammar {
            Grammar::Html => self.take_while(is_attribute_name_char),
            Grammar::Xml => self.take_while(is_xml_name_char),
        };
        let name_loc = self.loc(name_start, self.pos);
        if let Some(segment) = self.find_interpolation_at(0) {
            self.report_attribute_name_interpolation(segment);
            self.pos += 1;
        }
        let name = if html {
            self.check_attribute_spelling(&written, namespace, name_loc.clone());
            written.to_ascii_lowercase()
        } else {
            written.clone()
        };
        if let Some((_, first)) = seen.iter().find(|(n, _)| *n == name) {
            let first = first.clone();
            let e = self.error(
                "E0630",
                format!("attribute `{written}` is set twice"),
                name_loc.clone(),
                "set again here",
            );
            self.secondary(e, first, "first set here");
            let note = match self.grammar {
                Grammar::Html => "A browser keeps the first value and drops the second.",
                Grammar::Xml => "An XML parser refuses a document with an attribute set twice.",
            };
            self.note(e, note);
            self.errors[e].helps.push("remove one of them".into());
        }
        seen.push((name.clone(), name_loc.clone()));

        // `=` and the value, if there is one.
        let after_name = self.pos;
        let between_space = self.take_while(self.space());
        if self.char(0) != Some('=') {
            self.pos = after_name;
            self.chunk.push_str(&space);
            self.chunk.push_str(&written);
            if !html {
                self.refuse_bare_attribute(&written, name_loc);
            }
            return;
        }
        self.pos += 1;
        let after_space = self.take_while(self.space());
        let between = format!("{between_space}={after_space}");
        match self.unit(0) {
            Some(Unit::Char {
                c: quote @ ('"' | '\''),
                ..
            }) => {
                self.quoted_value(element, svg, &written, &name, space, &between, quote);
            }
            Some(Unit::Interpolation(segment)) => {
                let shown = self.show_slot(segment);
                let e = self.slot_error(
                    "E0632",
                    segment,
                    &format!("needs quotes: `{written}={shown}`"),
                    "an unquoted value",
                );
                self.note(e, "An unquoted attribute value ends at the first space, so the rest of a value with a space would be read as new attributes. Skate escapes a quoted value, so that can't happen there.");
                let before = self.after(self.pos - 1);
                let after = Loc {
                    segment: segment + 1,
                    range: 0..0,
                };
                self.fix(
                    e,
                    &format!("write `{written}=\"{shown}\"`"),
                    vec![(before, "\"".into()), (after, "\"".into())],
                );
                self.pos += 1;
                self.chunk.push_str(&space);
                self.chunk.push_str(&written);
            }
            Some(Unit::Char { c, .. }) if c != '>' => {
                let value_start = self.pos;
                let is_space = self.space();
                let value = self.take_while(|c| !is_space(c) && c != '>');
                self.unquoted = Some((value_start, self.pos));
                self.chunk.push_str(&space);
                self.chunk.push_str(&written);
                self.chunk.push_str(&between);
                self.chunk.push_str(&value);
                if self.find_interpolation_at(0).is_none() {
                    match name.as_str() {
                        "type" => self.type_value = Some(value.clone()),
                        "rel" => self.rel = Some(value.clone()),
                        _ => {}
                    }
                }
                if let Some(segment) = self.find_interpolation_at(0) {
                    let shown = self.show_slot(segment);
                    let e = self.slot_error(
                        "E0632",
                        segment,
                        &format!("needs quotes: `{written}={value}{shown}`"),
                        "part of an unquoted value",
                    );
                    self.note(e, "An unquoted attribute value ends at the first space, so the rest of a value with a space would be read as new attributes. Skate escapes a quoted value, so that can't happen there.");
                    let before = self.before(value_start);
                    let after = Loc {
                        segment: segment + 1,
                        range: 0..0,
                    };
                    self.fix(
                        e,
                        &format!("write `{written}=\"{value}{shown}\"`"),
                        vec![(before, "\"".into()), (after, "\"".into())],
                    );
                    self.pos += 1;
                } else {
                    self.report_unquoted(&written, &value, value_start);
                }
            }
            _ => {
                let at = self.loc(self.pos.saturating_sub(1), self.pos);
                let e = self.error(
                    "E0648",
                    format!("expected a value after `{written}=`"),
                    at,
                    "no value",
                );
                self.note(e, "An `=` after an attribute name starts its value.");
                self.help(
                    e,
                    &format!("give it a value, `{written}=\"…\"`, or remove the `=`"),
                );
                self.chunk.push_str(&space);
                self.chunk.push_str(&written);
            }
        }
    }

    /// Reports an attribute's fixed value written without quotes,
    /// `value` from unit `start` up to here.
    fn report_unquoted(&mut self, written: &str, value: &str, start: usize) {
        let at = self.loc(start, self.pos);
        let e = self.error(
            "E0632",
            format!("the value needs quotes: `{written}={value}`"),
            at.clone(),
            "an unquoted value",
        );
        let note = match self.grammar {
            Grammar::Html => {
                "Templates quote every attribute value, so a value visibly ends at its closing quote. An attribute written without a value, as `disabled` is, needs none."
            }
            Grammar::Xml => {
                "XML quotes every attribute value, so a value visibly ends at its closing quote."
            }
        };
        self.note(e, note);
        // A `"` in the value takes the other quote, or a reference if it
        // has both.
        let quoted = match (value.contains('"'), value.contains('\'')) {
            (true, false) => format!("'{value}'"),
            (true, true) => format!("\"{}\"", value.replace('"', "&quot;")),
            _ => format!("\"{value}\""),
        };
        self.fix(
            e,
            &format!("write `{written}={quoted}`"),
            vec![(at, quoted)],
        );
    }

    /// At an `&` in text or a quoted attribute value: reports a named
    /// reference a template can't have, with the fix that writes what it
    /// stands for.
    fn check_reference(&mut self, in_attribute: bool) {
        if self.grammar == Grammar::Xml {
            return self.check_xml_reference();
        }
        let Some(refused) = references::find_refused(|i| self.char(1 + i), in_attribute) else {
            return;
        };
        let written = format!("&{}", refused.written);
        let at = self.loc(self.pos, self.pos + written.chars().count());
        let general = "A template is UTF-8, so a character is written as itself. The only named references are XML's five, `&amp;`, `&lt;`, `&gt;`, `&quot;`, and `&apos;`, and a numeric one, `&#160;`, writes a character that's invisible or hard to type.";
        let Some(text) = refused.text else {
            let e = self.error(
                "E0619",
                format!("`{written}` isn't a character reference"),
                at.clone(),
                "names no character",
            );
            self.note(e, general);
            let literal = format!("&amp;{}", refused.written);
            self.fix(
                e,
                &format!("write `{literal}` for the text `{written}`"),
                vec![(at, literal)],
            );
            return;
        };
        let replacement = references::write_replacement(text);
        let e = self.error(
            "E0619",
            format!("write `{replacement}`, not the named reference `{written}`"),
            at.clone(),
            "a named character reference",
        );
        let semicolon = refused.written.ends_with(';');
        if !semicolon {
            self.note(
                e,
                &format!("A browser reads `{written}` as a reference even without a `;`."),
            );
        }
        self.note(e, general);
        self.fix(
            e,
            &format!("write `{replacement}`"),
            vec![(at, replacement.clone())],
        );
        if !semicolon {
            self.help(
                e,
                &format!(
                    "or write `&amp;{}` for the text `{written}`",
                    refused.written
                ),
            );
        }
    }

    /// A quoted value, from its opening quote.
    #[allow(clippy::too_many_arguments)]
    fn quoted_value(
        &mut self,
        element: &str,
        svg: bool,
        written: &str,
        name: &str,
        space: String,
        between: &str,
        quote: char,
    ) {
        let quote_at = self.pos;
        self.pos += 1;
        let mut parts: Vec<ValuePart> = Vec::new();
        loop {
            match self.unit(0) {
                None => {
                    self.cut_short = true;
                    let at = self.loc(quote_at, quote_at + 1);
                    let e = self.error(
                        "E0631",
                        format!("the value of `{written}` is never closed"),
                        at,
                        "the value starts here",
                    );
                    self.note(e, &format!("The value started with `{quote}` and no closing `{quote}` was found before the end of the template."));
                    let entity = if quote == '"' { "&#34;" } else { "&#39;" };
                    self.help(
                        e,
                        &format!(
                            "add the closing `{quote}`, or write `{entity}` for a literal quote"
                        ),
                    );
                    return;
                }
                Some(Unit::Char { c, .. }) if c == quote => {
                    self.pos += 1;
                    break;
                }
                Some(Unit::Char { c, .. }) => {
                    if c == '&' {
                        self.check_reference(true);
                    }
                    if c == '<' && self.grammar == Grammar::Xml {
                        let at = self.loc(self.pos, self.pos + 1);
                        let e = self.error(
                            "E0627",
                            format!("unexpected `<` in the value of `{written}`"),
                            at.clone(),
                            "write `&lt;` for the character",
                        );
                        self.note(e, "In XML, `<` is never written as itself in an attribute value; it's `&lt;`.");
                        self.fix(e, "write `&lt;`", vec![(at, "&lt;".into())]);
                    }
                    match parts.last_mut() {
                        Some(ValuePart::Literal(text)) => text.push(c),
                        _ => parts.push(ValuePart::Literal(c.to_string())),
                    }
                    self.pos += 1;
                }
                Some(Unit::Interpolation(segment)) => {
                    parts.push(ValuePart::Interpolation(segment));
                    self.pos += 1;
                }
            }
        }
        let value = quote_at + 1..self.pos - 1;

        let contexts = match self.grammar {
            Grammar::Html => self.html_contexts(element, svg, written, name, &parts, value),
            Grammar::Xml => self.xml_contexts(written, &parts),
        };
        let whole = matches!(parts.as_slice(), [ValuePart::Interpolation(_)]);
        if let (true, Some(contexts), [ValuePart::Interpolation(segment)]) =
            (whole, &contexts, parts.as_slice())
        {
            self.add_interpolation(
                *segment,
                contexts[0],
                element.to_string(),
                Some(written.to_string()),
                Some(WholeAttribute {
                    open: format!("{space}{written}{between}{quote}"),
                    bare: format!("{space}{written}"),
                    close: quote.to_string(),
                }),
            );
            return;
        }
        self.chunk.push_str(&space);
        self.chunk.push_str(written);
        self.chunk.push_str(between);
        self.chunk.push(quote);
        for (i, part) in parts.iter().enumerate() {
            match part {
                ValuePart::Literal(text) => self.chunk.push_str(text),
                ValuePart::Interpolation(segment) => {
                    if let Some(contexts) = &contexts {
                        self.add_interpolation(
                            *segment,
                            contexts[i],
                            element.to_string(),
                            Some(written.to_string()),
                            None,
                        );
                    }
                }
            }
        }
        self.chunk.push(quote);
    }

    /// Each part's context in an XML attribute's value (`written`): a
    /// namespace declaration is fixed text, and anything else is escaped
    /// as an attribute value. `None` after refusing its interpolations.
    fn xml_contexts(&mut self, written: &str, parts: &[ValuePart]) -> Option<Vec<Context>> {
        if written != "xmlns" && !written.starts_with("xmlns:") {
            return Some(vec![Context::XmlAttribute; parts.len()]);
        }
        let mut refused = false;
        for part in parts {
            if let ValuePart::Interpolation(segment) = part {
                refused = true;
                let e = self.slot_error(
                    "E0611",
                    *segment,
                    &format!("can't be in `{written}`"),
                    "this would choose what the names under it mean",
                );
                self.note(e, "A namespace declaration says what every name inside its element means, so it is fixed text, checked when the program is.");
                self.help(
                    e,
                    &format!("write the namespace in the template, `{written}=\"https://…\"`, choosing between whole templates if it varies"),
                );
            }
        }
        (!refused).then(|| vec![Context::XmlAttribute; parts.len()])
    }

    /// Each part's context in an HTML attribute's value (units `value`):
    /// by what the attribute is, on this element. `None` after refusing
    /// its interpolations.
    fn html_contexts(
        &mut self,
        element: &str,
        svg: bool,
        written: &str,
        name: &str,
        parts: &[ValuePart],
        value: std::ops::Range<usize>,
    ) -> Option<Vec<Context>> {
        if matches!(name, "type" | "rel") {
            let fixed = match parts {
                [] => Some(String::new()),
                [ValuePart::Literal(text)] => Some(text.clone()),
                _ => None,
            };
            if name == "type" {
                self.type_value = fixed;
            } else {
                self.rel = fixed;
            }
        }
        let kind = classify(element, name, svg);
        match kind {
            AttrKind::Refused(refusal) => {
                for part in parts {
                    if let ValuePart::Interpolation(segment) = part {
                        self.refused(refusal, *segment, element, written);
                    }
                }
                None
            }
            AttrKind::Library(library) => {
                self.library_contexts(library, value, parts.len(), element, written)
            }
            _ if self.scheme_refused(kind == AttrKind::Url, parts, written) => None,
            AttrKind::Url => self.url_contexts(parts, written),
            AttrKind::Plain => Some(parts.iter().map(|_| Context::Attribute).collect::<Vec<_>>()),
            AttrKind::MetaContent => {
                self.meta_content
                    .extend(parts.iter().filter_map(|part| match part {
                        ValuePart::Interpolation(segment) => Some(*segment),
                        ValuePart::Literal(_) => None,
                    }));
                Some(parts.iter().map(|_| Context::Attribute).collect::<Vec<_>>())
            }
        }
    }

    /// Refuses the interpolations in a value that starts with a fixed
    /// scheme an interpolation can't be in: `javascript:` in any attribute,
    /// and in a URL attribute any scheme the check wouldn't let a whole
    /// value have. Returns whether it refused them.
    fn scheme_refused(&mut self, url: bool, parts: &[ValuePart], attribute: &str) -> bool {
        let Some(ValuePart::Literal(start)) = parts.first() else {
            return false;
        };
        let Some(scheme) = url::scheme(start) else {
            return false;
        };
        let script = SCRIPT_SCHEMES.contains(&scheme.as_str());
        if !script && !(url && !url::ALLOWED.contains(&scheme.as_str())) {
            return false;
        }
        let interpolations: Vec<usize> = parts
            .iter()
            .filter_map(|part| match part {
                ValuePart::Interpolation(segment) => Some(*segment),
                ValuePart::Literal(_) => None,
            })
            .collect();
        for &segment in &interpolations {
            let e = self.slot_error(
                "E0649",
                segment,
                &format!("can't be in this `{scheme}:` URL"),
                &format!("after the fixed scheme `{scheme}:`"),
            );
            if script {
                self.note(e, &format!("A `{scheme}:` URL is code, and the browser decodes it, percent-encoding included, before running it; escaping can't make data safe there."));
                let (data, key) = self.name_data_attribute(segment);
                self.help(e, &format!("put the value in a `data-*` attribute, `{data}`, and attach the handler with `addEventListener` in a script that reads `element.dataset.{key}`"));
            } else {
                self.note(e, &format!("A value may be in an `http:`, `https:`, `mailto:`, or `tel:` URL, or a relative one. The browser reads this one by `{scheme}:`'s own rules, and percent-encoding can't make data safe there."));
                let shown = self.show_slot(segment);
                self.help(
                    e,
                    &format!(
                        "serve the content from a URL of your own: `{attribute}=\"/files/{shown}\"`"
                    ),
                );
            }
        }
        !interpolations.is_empty()
    }

    /// Each part's context in a URL attribute's value; `None` after
    /// reporting an interpolation in a position that could change the
    /// scheme.
    fn url_contexts(&mut self, parts: &[ValuePart], attribute: &str) -> Option<Vec<Context>> {
        let mut contexts = Vec::new();
        let mut prefix = String::new();
        let mut ok = true;
        // `{a}:{b}`: the first interpolation's text and the `:` after it
        // could make a scheme of their own, which the check on the first
        // interpolation alone never sees, with every later interpolation
        // inside it.
        let scheme_from_interpolation = match parts {
            [
                ValuePart::Interpolation(first),
                ValuePart::Literal(text),
                ..,
            ] if text
                .find([':', '/', '?', '#'])
                .is_some_and(|at| text[at..].starts_with(':')) =>
            {
                Some(*first)
            }
            _ => None,
        };
        for (i, part) in parts.iter().enumerate() {
            let context = match part {
                ValuePart::Literal(text) => {
                    prefix.push_str(text);
                    Context::Attribute
                }
                ValuePart::Interpolation(_) if i == 0 => Context::UrlWhole,
                ValuePart::Interpolation(segment)
                    if let Some(first) = scheme_from_interpolation =>
                {
                    self.report_scheme_after_interpolation(first, *segment, attribute, &prefix);
                    ok = false;
                    Context::Attribute
                }
                ValuePart::Interpolation(segment) => {
                    let previous = match parts[i - 1] {
                        ValuePart::Interpolation(previous) => Some(previous),
                        ValuePart::Literal(_) => None,
                    };
                    let after_interpolation = previous.is_some();
                    let earlier = contexts.last().copied();
                    if prefix.contains(['?', '#']) {
                        Context::UrlQuery
                    } else if (after_interpolation && earlier == Some(Context::UrlPath))
                        || (!after_interpolation && prefix.contains(['/', ':']))
                    {
                        Context::UrlPath
                    } else {
                        self.ambiguous_url(*segment, attribute, &prefix, previous);
                        ok = false;
                        Context::Attribute
                    }
                }
            };
            contexts.push(context);
        }
        ok.then_some(contexts)
    }

    /// Reports a slot joined to what's before it in a URL, where its
    /// value could change the scheme: after fixed text with no `/`, `:`,
    /// `?` or `#`, or straight after the slot `previous`.
    fn ambiguous_url(
        &mut self,
        segment: usize,
        attribute: &str,
        prefix: &str,
        previous: Option<usize>,
    ) {
        let shown = self.show_slot(segment);
        let before = previous.map(|p| self.show_slot(p)).unwrap_or_default();
        let e = self.slot_error(
            "E0643",
            segment,
            &format!("could change this URL's scheme: `{attribute}=\"{prefix}{before}{shown}\"`"),
            "joined to what comes before it",
        );
        self.note(e, "Skate checks a value's scheme only when the value starts the URL, and escapes it as a path or query part only after a `/`, `:`, `?`, or `#`. Here the value would be joined to the text before it, and the browser would read the scheme from both.");
        let help = match previous {
            Some(previous) => self.write_joined_help(previous, segment, attribute, " + "),
            None if self.is_placeholder(segment) => format!(
                "fill one placeholder with the whole URL, `{attribute}=\"{{$url}}\"`, or start with a fixed part: `{attribute}=\"/{shown}\"`"
            ),
            None => format!(
                "put the whole URL in one interpolation, `{attribute}=\"{{url}}\"`, or start with a fixed part: `{attribute}=\"/{shown}\"`"
            ),
        };
        self.help(e, &help);
    }

    /// Reports a slot in a URL after the slot `first` and a `:`, which
    /// together could make a scheme.
    fn report_scheme_after_interpolation(
        &mut self,
        first: usize,
        segment: usize,
        attribute: &str,
        prefix: &str,
    ) {
        let (before, shown) = (self.show_slot(first), self.show_slot(segment));
        let e = self.slot_error(
            "E0643",
            segment,
            &format!("could change this URL's scheme: `{attribute}=\"{before}{prefix}{shown}\"`"),
            &format!("`{before}` and the `:` after it could make a scheme"),
        );
        self.note(e, &format!("Only a value's own text is checked for a scheme. Here `{before}` and the `:` after it could still make one (`javascript` and `:`), and `{shown}` would be inside it."));
        let help = self.write_joined_help(first, segment, attribute, " + ':' + ");
        self.help(e, &help);
    }

    /// The help for two slots in a URL that should be one, checked as a
    /// whole: two interpolations join in one, `{a + b}` (`joiner` between
    /// them); with a placeholder, one placeholder takes the whole URL.
    fn write_joined_help(
        &self,
        first: usize,
        second: usize,
        attribute: &str,
        joiner: &str,
    ) -> String {
        if self.is_placeholder(second) {
            return format!(
                "fill one placeholder with the whole URL, which is then checked as a whole: `{attribute}=\"{{$url}}\"`"
            );
        }
        if self.is_placeholder(first) {
            return format!(
                "put the whole URL in one interpolation, which is then checked as a whole: `{attribute}=\"{{url}}\"`"
            );
        }
        // An expression is joined as written only when it's a name or a
        // field path, which `+` can't split.
        let path = |segment: usize, or: &str| {
            self.find_short_expression(segment)
                .filter(|e| {
                    e.chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
                })
                .unwrap_or_else(|| or.to_string())
        };
        let (a, b) = (path(first, "a"), path(second, "b"));
        format!(
            "join the parts in one interpolation, which is then checked as a whole: `{attribute}=\"{{{a}{joiner}{b}}}\"`"
        )
    }

    /// After a start tag: a `<link>` whose `rel` only names an address
    /// (`canonical`) is a link, as `<a href>` is, so its `href` takes any
    /// URL the scheme check allows; any other keeps the `ResourceUrl`
    /// rule. `rel` may come after `href`, so this waits for the whole
    /// tag; the tag's interpolations are the items from `first`.
    fn settle_link_href(&mut self, element: &str, first: usize) {
        if element != "link" {
            return;
        }
        let resource = link_resource(self.rel.as_deref());
        for item in &mut self.items[first..] {
            if let Item::Interpolation(interpolation) = item
                && interpolation.resource == Resource::Loaded
            {
                interpolation.resource = resource;
            }
        }
    }

    /// Refuses the interpolations in a `<meta content>` when the tag has
    /// `http-equiv`, which makes the browser act on the content.
    fn check_meta_content(&mut self, seen: &[(String, Loc)]) {
        let Some((_, http_equiv)) = seen.iter().find(|(name, _)| name == "http-equiv") else {
            return;
        };
        let http_equiv = http_equiv.clone();
        for segment in std::mem::take(&mut self.meta_content) {
            let e = self.slot_error(
                "E0642",
                segment,
                "can't be in `content` when the `<meta>` tag has `http-equiv`",
                "this is fixed text with `http-equiv`",
            );
            self.secondary(
                e,
                http_equiv.clone(),
                "this makes the browser act on `content`",
            );
            self.note(e, "With `http-equiv`, `content` tells the browser what to do with the page (`refresh` can send the visitor elsewhere), so it is fixed text.");
            self.help(
                e,
                "write the value in the template, `<meta http-equiv=\"refresh\" content=\"300\" />`, choosing between whole templates if it varies",
            );
        }
    }

    /// The interpolations' contexts in an attribute a client library reads
    /// as code (units `value`, `parts` long): `None` after refusing the
    /// interpolations it would run, which in `hx-trigger` are all of them,
    /// since one outside a filter could start a filter.
    fn library_contexts(
        &mut self,
        attr: LibraryAttr,
        value: std::ops::Range<usize>,
        parts: usize,
        element: &str,
        attribute: &str,
    ) -> Option<Vec<Context>> {
        let trigger = attr.reading == Reading::Trigger;
        let first = value
            .clone()
            .find(|&i| !matches!(self.units[i], Unit::Char { c, .. } if c.is_whitespace()));
        // htmx reads `hx-vals` as code when it starts with a fixed
        // `js:` or `javascript:`, or when an interpolation there could make
        // it so.
        let literal: String = self.units[value.clone()]
            .iter()
            .map_while(|unit| match unit {
                Unit::Char { c, .. } => Some(*c),
                Unit::Interpolation(_) => None,
            })
            .collect();
        let literal = literal.trim_start();
        let script = literal.starts_with("js:") || literal.starts_with("javascript:");
        // A character reference (`&#39;`) would hide the quotes the scan
        // follows, so the help doesn't rewrite a value with one.
        // `&&` is JavaScript's own; `&#39;` and `&quot;` are references.
        let chars: Vec<Option<char>> = self.units[value.clone()]
            .iter()
            .map(|unit| match unit {
                Unit::Char { c, .. } => Some(*c),
                Unit::Interpolation(_) => None,
            })
            .collect();
        let references = chars.iter().enumerate().any(|(i, c)| {
            *c == Some('&')
                && match chars.get(i + 1) {
                    Some(Some('#')) => true,
                    Some(Some(letter)) if letter.is_ascii_alphabetic() => {
                        let name = chars[i + 1..]
                            .iter()
                            .take_while(|c| c.is_some_and(|c| c.is_ascii_alphanumeric()))
                            .count();
                        chars.get(i + 1 + name) == Some(&Some(';'))
                    }
                    _ => false,
                }
        });
        // Where the scan is: inside a JavaScript or JSON string (its
        // quote and unit), and how deep in `hx-trigger`'s `[…]`.
        let mut string: Option<(char, usize)> = None;
        let mut escaped = false;
        let mut depth = 0usize;
        let mut refused = false;
        for i in value.clone() {
            match self.units[i] {
                Unit::Char { c, .. } => {
                    if let Some((quote, _)) = string {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' {
                            escaped = true;
                        } else if c == quote {
                            string = None;
                        }
                        continue;
                    }
                    match c {
                        '\'' | '"' | '`' if !trigger || depth > 0 => string = Some((c, i)),
                        '[' if trigger => depth += 1,
                        ']' if trigger => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                }
                Unit::Interpolation(segment) => {
                    refused = true;
                    // Outside a filter there is no code to read the value
                    // in, so the tag isn't rewritten around it.
                    let text = trigger && depth == 0;
                    // A string that is just the interpolation goes with it,
                    // so the read isn't quoted: `'{name}'`.
                    let replace = match string {
                        _ if text => None,
                        None => Some((i, i)),
                        Some((quote, start))
                            if start + 1 == i
                                && i + 1 < value.end
                                && matches!(self.units[i + 1], Unit::Char { c, .. } if c == quote) =>
                        {
                            Some((i - 1, i + 1))
                        }
                        Some(_) => None,
                    };
                    let at_start = first == Some(i);
                    let json = attr.reading == Reading::Json && !script && !at_start;
                    let e = if text {
                        let e =
                            self.report_trigger_interpolation(attr, segment, element, attribute);
                        self.data_help.trigger.get_or_insert((e, value.clone()));
                        e
                    } else {
                        self.report_library_interpolation(
                            attr,
                            segment,
                            attribute,
                            match string {
                                _ if references => Within::Unknown,
                                Some((quote, _)) => Within::String(quote),
                                None => Within::Code,
                            },
                            json,
                            attr.reading == Reading::Json && at_start,
                        )
                    };
                    let pending = &mut self.data_help;
                    pending.error.get_or_insert(e);
                    pending.reads.push(PendingRead {
                        interpolation: segment,
                        // A value that is an interpolation from the start
                        // has no fixed code to read it in.
                        replace: replace.filter(|_| {
                            !references && !(attr.reading == Reading::Json && at_start)
                        }),
                        dataset: attr.library.dataset(),
                    });
                    if json && !pending.script_prefixes.contains(&value.start) {
                        pending.script_prefixes.push(value.start);
                    }
                }
            }
        }
        if refused {
            None
        } else {
            Some(vec![Context::Attribute; parts])
        }
    }

    /// Reports an interpolation in `hx-trigger` outside a filter, which
    /// isn't code but could start a filter. Returns the error's index.
    fn report_trigger_interpolation(
        &mut self,
        attr: LibraryAttr,
        segment: usize,
        element: &str,
        attribute: &str,
    ) -> usize {
        let library = attr.library.name();
        let e = self.slot_error(
            "E0656",
            segment,
            &format!("in `{attribute}` could add a filter that runs as JavaScript"),
            &format!("a value with `[` here would start a filter {library} runs as code"),
        );
        self.note(e, &format!("Escaping doesn't change `[` and `]`, and {library} runs a filter in `[…]` as JavaScript, so a value like `1s [alert(1)]` would run."));
        let void = VOID_ELEMENTS.contains(&element);
        let tag = |trigger: &str| {
            if void {
                format!("html`<{element} {attribute}=\"{trigger}\" />`")
            } else {
                format!("html`<{element} {attribute}=\"{trigger}\">…</{element}>`")
            }
        };
        self.help(
            e,
            &format!(
                "write the trigger as fixed text, choosing between whole templates if it varies:\n(isFast) ? {} : {}",
                tag("every 1s"),
                tag("every 10s")
            ),
        );
        e
    }

    /// Reports an interpolation a client library would run, or (`json`)
    /// read as JSON it could rewrite; `within` is what it's in, and
    /// `leading` says it starts a JSON value, where it could add `js:`.
    /// Returns the error's index.
    fn report_library_interpolation(
        &mut self,
        attr: LibraryAttr,
        segment: usize,
        attribute: &str,
        within: Within,
        json: bool,
        leading: bool,
    ) -> usize {
        let library = attr.library.name();
        let dataset = attr.library.dataset();
        let (message, label) = if json {
            (
                format!("in `{attribute}` could rewrite its JSON"),
                format!("{library} reads this attribute as JSON"),
            )
        } else if attr.reading == Reading::Trigger {
            (
                format!("in a filter in `{attribute}` would run as JavaScript"),
                format!("{library} runs the filter in `[…]` as code"),
            )
        } else if leading {
            (
                format!("in `{attribute}` would run as JavaScript"),
                format!("{library} runs this attribute as code when it starts with `js:`"),
            )
        } else {
            (
                format!("in `{attribute}` would run as JavaScript"),
                format!("{library} runs this attribute as code"),
            )
        };
        let e = self.slot_error("E0656", segment, &message, &label);
        let note = if json {
            let (key, sends) = if attribute.to_ascii_lowercase().ends_with("hx-headers") {
                ("X-Role", "a header")
            } else {
                ("role", "a value")
            };
            let value = match within {
                Within::String(_) => format!(" like `x\", \"{key}\": \"admin`"),
                Within::Code => format!(" like `1, \"{key}\": \"admin\"`"),
                Within::Unknown => String::new(),
            };
            format!(
                "Escaping keeps the value inside the attribute, but the browser decodes it before {library} reads the JSON, so a value{value} could send {sends} of its own."
            )
        } else {
            let example = match within {
                _ if leading => "a value like `js:alert(1)` would run".to_string(),
                Within::String('`') => "a value like `${alert(1)}` would run".to_string(),
                Within::String(quote) => {
                    format!("a value like `{quote}+alert(1)+{quote}` would run")
                }
                Within::Code => "a value like `alert(1)` would run".to_string(),
                Within::Unknown => "a value could run as code".to_string(),
            };
            format!(
                "Escaping keeps the value inside the attribute, but the browser decodes it before {library} runs it, so {example}."
            )
        };
        self.note(e, &note);
        let (data, key) = self.name_data_attribute(segment);
        let help = if json || leading {
            format!(
                "pass the value in a `data-*` attribute, `{data}`, and read it with `js:`: `{attribute}='js:\\{{\"{key}\": this.dataset.{key}}}'`"
            )
        } else {
            format!(
                "pass the value in a `data-*` attribute, `{data}`, and read it there as `{dataset}.{key}`"
            )
        };
        self.help(e, &help);
        e
    }

    /// Gives the first error for an interpolation a client library would
    /// run the tag rewritten to read every such interpolation from `data-*`
    /// attributes, now that the tag (from unit `lt`) has been read.
    fn finish_data_help(&mut self, lt: usize, name: &str, seen: &[(String, Loc)]) {
        let pending = std::mem::take(&mut self.data_help);
        let at = |parser: &Self, i: usize| parser.loc(i, i + 1);
        if let Some((error, value)) = &pending.trigger {
            let rest = if VOID_ELEMENTS.contains(&name) {
                String::new()
            } else {
                format!("…</{name}>")
            };
            self.errors[*error].trigger_help = Some(TriggerHelp {
                tag: (at(self, lt), at(self, self.pos - 1)),
                value: (at(self, value.start), at(self, value.end - 1)),
                rest,
            });
        }
        let Some(error) = pending.error else {
            return;
        };
        let help = DataHelp {
            tag: (at(self, lt), at(self, self.pos - 1)),
            insert: at(self, pending.name_end),
            reads: pending
                .reads
                .iter()
                .map(|read| DataRead {
                    interpolation: read.interpolation,
                    replace: read
                        .replace
                        .map(|(from, to)| (at(self, from), at(self, to))),
                    dataset: read.dataset,
                })
                .collect(),
            script_prefixes: pending
                .script_prefixes
                .iter()
                .map(|&i| at(self, i))
                .collect(),
            attributes: seen.iter().map(|(name, _)| name.clone()).collect(),
        };
        self.errors[error].data_help = Some(help);
    }

    fn refused(&mut self, refusal: Refusal, segment: usize, element: &str, attribute: &str) {
        match refusal {
            Refusal::Handler => {
                let e = self.slot_error(
                    "E0637",
                    segment,
                    &format!("can't be in an `{attribute}` attribute"),
                    "inside an event handler",
                );
                self.note(
                    e,
                    "Event-handler attributes are JavaScript; escaping can't make data safe there.",
                );
                let (data, key) = self.name_data_attribute(segment);
                self.help(e, &format!("put the value in a `data-*` attribute, `{data}`, and attach the handler with `addEventListener` in a script that reads `element.dataset.{key}`"));
            }
            Refusal::Style => {
                let e = self.slot_error(
                    "E0638",
                    segment,
                    "can't be in a `style` attribute",
                    "inside CSS",
                );
                self.note(
                    e,
                    "A `style` attribute is CSS; escaping can't make data safe there.",
                );
                let help = self.write_class_help(segment);
                self.help(e, &help);
            }
            Refusal::UrlList => {
                let e = self.slot_error(
                    "E0640",
                    segment,
                    &format!("can't be in the `{attribute}` attribute"),
                    "inside a list of URLs",
                );
                self.note(e, &format!("`{attribute}` holds a list of URLs, and one value could hold several; each URL needs its own scheme check. Not supported yet."));
                if attribute.eq_ignore_ascii_case("ping") {
                    // A link has no single-URL attribute to ping one.
                    self.help(e, &format!("write the URLs in the template, `{attribute}=\"/track\"`, or remove `{attribute}`"));
                } else {
                    // A `<link>` loads its `href` as the page's own, so
                    // a value starting it takes a `ResourceUrl`.
                    // What the slot holds is a list, so the help names
                    // the one URL afresh, in the slot's kind.
                    let shown = if self.is_placeholder(segment) {
                        "{$url}"
                    } else {
                        "{url}"
                    };
                    let single = if element == "link" {
                        format!("`href=\"{shown}\"`, holding a `ResourceUrl`")
                    } else {
                        format!("`src=\"{shown}\"`")
                    };
                    self.help(
                        e,
                        &format!("use one URL in {single}, or write the list from fixed URLs"),
                    );
                }
            }
            Refusal::Srcdoc => {
                let e = self.slot_error(
                    "E0641",
                    segment,
                    "can't be in a `srcdoc` attribute",
                    "inside a document in an attribute",
                );
                self.note(e, "`srcdoc` is a whole HTML document inside an attribute; markup inside an attribute isn't supported.");
                self.help(e, "give the iframe a `src` URL instead");
            }
            Refusal::Decoding => {
                let e = self.slot_error(
                    "E0642",
                    segment,
                    &format!("can't be in an `{attribute}` attribute"),
                    "this attribute is fixed text",
                );
                self.note(e, "`http-equiv`, `charset`, and `accept-charset` tell the browser how to read the page or a form, so they are fixed text.");
                self.help(e, "write the value in the template");
            }
            Refusal::Interpreter => {
                let e = self.slot_error(
                    "E0642",
                    segment,
                    &format!("can't be in the `{attribute}` attribute of `<{element}>`"),
                    "this attribute is fixed text",
                );
                self.note(e, &format!("On `<{element}>`, `{attribute}` chooses how content is loaded or run, so it is fixed text."));
                self.help(
                    e,
                    "write the value in the template, or choose between whole templates",
                );
            }
            Refusal::Animation => {
                let svg_name = ANIMATION_ELEMENTS
                    .iter()
                    .find(|(name, _)| *name == element)
                    .map_or(element, |(_, svg_name)| *svg_name);
                let target = attribute.eq_ignore_ascii_case("attributename");
                let e = self.slot_error(
                    "E0642",
                    segment,
                    &format!("can't be in the `{attribute}` attribute of `<{svg_name}>`"),
                    if target {
                        "this chooses what the animation sets"
                    } else {
                        "a value the animation sets"
                    },
                );
                if target {
                    self.note(e, &format!("`{attribute}` chooses which attribute an SVG animation sets, a link's `href` included, so it is fixed text."));
                } else {
                    self.note(e, &format!("An SVG animation sets the attribute named by `attributeName` to its `{attribute}`, so a value here could make a link's `href` a `javascript:` URL, which escaping doesn't stop."));
                }
                self.help(
                    e,
                    "write the animation's values in the template, choosing between whole templates if they vary",
                );
            }
        }
    }

    /// The help that moves a value out of CSS into a class: a condition
    /// choosing it for an interpolation, the class's name for a placeholder.
    fn write_class_help(&self, segment: usize) -> String {
        match self.find_placeholder_name(segment) {
            Some(name) => format!("choose a class instead, `class=\"{{${name}}}\"`, filled with the class's name, and put the rule in the stylesheet"),
            None => "choose a class instead, `class=\"{(isActive) ? 'active' : ''}\"`, and put the rule in the stylesheet".to_string(),
        }
    }

    /// The body of `<script>`/`<style>` (raw text) or `<textarea>`/
    /// `<title>` (text with interpolations), up to its end tag. `json` is
    /// set for a `<script>` whose `type` names JSON.
    fn raw_text(&mut self, name: &str, escapable: bool, json: Option<&JsonType>) {
        let whole = json
            .filter(|json| json.exact)
            .and_then(|_| self.json_body(name));
        loop {
            match self.unit(0) {
                // `unclosed` reports the missing end tag.
                None => return,
                Some(Unit::Char { c: '<', .. })
                    if self.char(1) == Some('/') && self.closes_raw_text(0, name) =>
                {
                    return;
                }
                Some(Unit::Interpolation(segment)) if whole == Some(segment) => {
                    self.pos += 1;
                    self.add_interpolation(
                        segment,
                        Context::JsonScript,
                        name.to_string(),
                        None,
                        None,
                    );
                }
                Some(Unit::Char { c, .. }) => {
                    if c == '&' && escapable {
                        self.check_reference(false);
                    }
                    self.chunk.push(c);
                    self.pos += 1;
                }
                Some(Unit::Interpolation(segment)) => {
                    self.pos += 1;
                    if escapable {
                        self.add_interpolation(
                            segment,
                            Context::EscapableText,
                            name.to_string(),
                            None,
                            None,
                        );
                        continue;
                    }
                    let open = self.open.last().map(|o| o.loc.clone());
                    match json {
                        Some(json) => self.refuse_json_interpolation(json, segment, open),
                        None => self.refuse_code_interpolation(name, segment, open),
                    }
                }
            }
        }
    }

    /// The interpolation that is a JSON `<script>`'s whole body, from just
    /// after its start tag: JSON's own whitespace may stand around it, and
    /// nothing else may.
    fn json_body(&self, name: &str) -> Option<usize> {
        let mut ahead = 0;
        let mut interpolation = None;
        loop {
            match self.unit(ahead)? {
                Unit::Char {
                    c: ' ' | '\t' | '\n' | '\r',
                    ..
                } => {}
                Unit::Char { c: '<', .. }
                    if self.char(ahead + 1) == Some('/') && self.closes_raw_text(ahead, name) =>
                {
                    return interpolation;
                }
                Unit::Interpolation(segment) if interpolation.is_none() => {
                    interpolation = Some(segment)
                }
                _ => return None,
            }
            ahead += 1;
        }
    }

    /// Refuses an interpolation in a JSON `<script>` that isn't its whole
    /// body, or whose `type` has more than the JSON type in it.
    fn refuse_json_interpolation(&mut self, json: &JsonType, segment: usize, open: Option<Loc>) {
        let (written, named) = (&json.written, json.named);
        let e = if self.is_placeholder(segment) {
            // A placeholder can't be the body either: it's filled with
            // text, not written as JSON.
            let e = self.slot_error(
                "E0635",
                segment,
                "can't be in a JSON `<script>`",
                "inside the script",
            );
            self.note(e, "Only an interpolation that is the whole body goes in a JSON `<script>`: it's written as JSON from its value as the template is built. A placeholder is filled later, with text.");
            // That note says why, so the one saying an interpolation's
            // rules hold for a placeholder, which they don't here, isn't
            // added.
            self.placeholder_errors.retain(|&(error, _)| error != e);
            e
        } else if json.exact {
            let e = self.slot_error(
                "E0635",
                segment,
                "can only be in a JSON `<script>` as its whole body",
                "part of the JSON",
            );
            self.note(e, "An interpolation that is the whole body is written as JSON from its value. In part of the body it would need escaping for whatever JSON is around it, which the template can't tell.");
            e
        } else {
            let e = self.slot_error(
                "E0635",
                segment,
                &format!(
                    "can be the body of a JSON `<script>` only when its `type` is exactly `{named}`"
                ),
                "inside the script",
            );
            self.note(e, &format!("`type=\"{written}\"` has more than the type in it, and an interpolation is taken as JSON only under the type alone."));
            e
        };
        if let Some(open) = open {
            self.secondary(
                e,
                open,
                &format!("`<script type=\"{written}\">` opened here"),
            );
        }
        let data = self
            .find_placeholder_name(segment)
            .unwrap_or_else(|| "data".to_string());
        self.help(e, &format!("build the whole value in Skate, as a record or an array, and make an interpolation of it the body: `<script type=\"{named}\">{{{data}}}</script>`"));
    }

    /// Refuses an interpolation or placeholder inside `<script>` or
    /// `<style>`, opened at `open`.
    fn refuse_code_interpolation(&mut self, name: &str, segment: usize, open: Option<Loc>) {
        let (code, what, help) = if name == "script" {
            let (data, key) = self.name_data_attribute(segment);
            (
                "E0635",
                "JavaScript",
                format!(
                    "put the value in a `data-*` attribute on an element and read it from the script: `<div {data}></div>` and `element.dataset.{key}`"
                ),
            )
        } else {
            ("E0636", "CSS", self.write_class_help(segment))
        };
        let e = self.slot_error(
            code,
            segment,
            &format!("can't be inside `<{name}>`"),
            &format!("inside {what}"),
        );
        if let Some(open) = open {
            self.secondary(e, open, &format!("`<{name}>` opened here"));
        }
        self.note(
            e,
            &format!(
                "Escaping can't make data safe inside {what}, so no value goes in `<{name}>` yet."
            ),
        );
        self.help(e, &help);
    }

    /// At `</`, `ahead` units on: whether `name` follows, then a space,
    /// `/` or `>`.
    fn closes_raw_text(&self, ahead: usize, name: &str) -> bool {
        let matches = name.chars().enumerate().all(|(i, n)| {
            self.char(ahead + 2 + i)
                .is_some_and(|c| c.eq_ignore_ascii_case(&n))
        });
        matches
            && self
                .char(ahead + 2 + name.len())
                .is_some_and(|c| c.is_whitespace() || c == '/' || c == '>')
    }

    fn end_tag(&mut self) {
        let html = self.grammar == Grammar::Html;
        let lt = self.pos;
        self.pos += 2;
        if let Some(segment) = self.find_interpolation_at(0) {
            self.report_tag_name_interpolation(segment);
            self.take_while(|c| c != '>');
            self.pos += 1;
            return;
        }
        let name_start = self.pos;
        let written = self.take_while(self.name_char());
        if written.is_empty() {
            let at = self.loc(lt, lt + 2);
            let e = self.error(
                "E0627",
                "`</` must be followed by an element name".into(),
                at.clone(),
                "this starts an end tag",
            );
            self.note(
                e,
                "In text, `<` must be written `&lt;` so it can't be read as a tag.",
            );
            self.fix(e, "write `&lt;/`", vec![(at, "&lt;/".into())]);
            self.chunk.push_str("</");
            return;
        }
        let name_loc = self.loc(name_start, self.pos);
        if let Some(segment) = self.find_interpolation_at(0) {
            self.report_tag_name_interpolation(segment);
            self.pos += 1;
        }
        let space = self.take_while(self.space());
        match self.unit(0) {
            Some(Unit::Char { c: '>', .. }) => self.pos += 1,
            None => {
                self.cut_short = true;
                let at = self.loc(lt, self.pos);
                let e = self.error(
                    "E0647",
                    format!("`</{written}` is never finished"),
                    at,
                    "tag opened here",
                );
                self.note(e, "An end tag ends at `>`; the template ended first.");
                self.help(e, &format!("write `</{written}>`"));
                return;
            }
            Some(_) => {
                let at = self.loc(self.pos, self.pos + 1);
                let e = self.error(
                    "E0648",
                    format!("expected `>` to end `</{written}`"),
                    at,
                    "unexpected here",
                );
                self.note(e, "End tags have no attributes.");
                self.take_while(|c| c != '>');
                self.pos += 1;
            }
        }
        let whole = self.loc(lt, self.pos);
        let name = if html {
            written.to_ascii_lowercase()
        } else {
            written.clone()
        };

        if html && VOID_ELEMENTS.contains(&name.as_str()) {
            let e = self.error(
                "E0623",
                format!("`<{name}>` is a void element and has no end tag"),
                whole.clone(),
                "remove this",
            );
            self.note(e, "Void elements (`area`, `base`, `br`, `col`, `embed`, `hr`, `img`, `input`, `link`, `meta`, `source`, `track`, `wbr`) close themselves, `<br />`, and have no end tag.");
            self.fix(
                e,
                &format!("remove `</{written}>`"),
                vec![(whole, String::new())],
            );
            return;
        }
        let Some(index) = self.open.iter().rposition(|o| o.name == name) else {
            let e = self.error(
                "E0622",
                format!("`</{written}>` has no open `<{name}>`"),
                whole.clone(),
                "nothing to close",
            );
            // XML's names are case-sensitive: `<Entry>` isn't closed by
            // `</entry>`, and the fix is the start tag's spelling.
            let other_case = (!html)
                .then(|| {
                    self.open
                        .last()
                        .filter(|o| o.name.eq_ignore_ascii_case(&name))
                        .map(|o| (o.name.clone(), o.loc.clone()))
                })
                .flatten();
            if let Some((open, open_loc)) = other_case {
                self.secondary(e, open_loc, &format!("`<{open}>` opened here"));
                self.note(e, "XML names are case-sensitive, so an end tag is spelled exactly as its start tag.");
                self.fix(e, &format!("write `</{open}>`"), vec![(name_loc, open)]);
                // Closed, as the fix spells it, so it isn't reported as
                // never closed too.
                self.open.pop();
                self.chunk.push_str(&format!("</{written}{space}>"));
                return;
            }
            self.note(e, "Every end tag needs a start tag earlier in the same template; a template can't close an element opened in another.");
            self.fix(
                e,
                &format!("remove `</{written}>`"),
                vec![(whole, String::new())],
            );
            return;
        };
        self.chunk.push_str("</");
        self.chunk.push_str(&written);
        self.chunk.push_str(&space);
        self.chunk.push('>');
        if index + 1 != self.open.len() {
            let top = self.open.last().expect("an open element");
            let (top_name, top_loc) = (top.name.clone(), top.loc.clone());
            let e = self.error(
                "E0621",
                format!("`</{written}>` closes `<{name}>` while `<{top_name}>` is open"),
                name_loc.clone(),
                &format!("expected `</{top_name}>`"),
            );
            self.secondary(e, top_loc, &format!("`<{top_name}>` opened here"));
            self.note(e, "Elements must close in the order they were opened.");
            self.help(
                e,
                &format!("close `<{top_name}>` first, or move `</{written}>` after its end"),
            );
        }
        let open = self.open.drain(index..).next().expect("the element");
        if !html {
            return;
        }
        match open.uppercase {
            Some(e) if self.errors[e].code == "E0626" => {
                if let Some(fix) = &mut self.errors[e].fix {
                    fix.edits.push((name_loc, open.spelled));
                }
            }
            Some(_) => {}
            None => {
                self.check_element_spelling(
                    &written,
                    &open.spelled,
                    open.namespace,
                    name_loc,
                    false,
                );
            }
        }
    }

    fn comment(&mut self) {
        let start = self.pos;
        self.pos += 4;
        let open = self.loc(start, start + 4);
        self.chunk.push_str("<!--");
        let mut content = String::new();
        let mut content_start = self.pos;
        loop {
            if self.looking_at("-->") {
                self.pos += 3;
                break;
            }
            match self.unit(0) {
                None => {
                    let e = self.error(
                        "E0628",
                        "the comment is never closed".into(),
                        open,
                        "opened here",
                    );
                    self.note(e, "A comment ends at `-->`; the template ended first.");
                    self.help(e, "end the comment with `-->`");
                    return;
                }
                Some(Unit::Interpolation(segment)) => {
                    let e = self.slot_error(
                        "E0639",
                        segment,
                        "can't be inside a comment",
                        "inside `<!-- … -->`",
                    );
                    self.note(e, "Comments are sent to the browser as written; data in them has no escaping that works for every browser.");
                    let shown = self.show_slot(segment);
                    self.help(
                        e,
                        &format!("remove `{shown}`, or move it outside the comment"),
                    );
                    self.pos += 1;
                    content_start = self.pos;
                }
                Some(Unit::Char { c, .. }) => {
                    content.push(c);
                    self.chunk.push(c);
                    self.pos += 1;
                }
            }
        }
        self.chunk.push_str("-->");
        if self.grammar == Grammar::Xml {
            let problem = if content.contains("--") {
                Some("contains `--`")
            } else if content.ends_with('-') {
                Some("ends with `-`, which makes `--->`")
            } else {
                None
            };
            if let Some(problem) = problem {
                let at = self.loc(content_start.min(self.pos - 3), self.pos);
                let e = self.error(
                    "E0629",
                    format!("the comment {problem}"),
                    at,
                    "in this comment",
                );
                self.note(e, "An XML comment can't contain `--` or end with `-`: a parser refuses the document.");
                self.help(
                    e,
                    "reword the comment, with `-` written once at a time and not last",
                );
            }
            return;
        }
        let problem = if content.starts_with('>') || content.starts_with("->") {
            Some("starts with `>` or `->`, which ends it at once")
        } else if content.contains("<!--") {
            Some("contains `<!--`")
        } else if content.contains("--!>") {
            Some("contains `--!>`, which ends it early")
        } else if content.ends_with("<!-") {
            Some("ends with `<!-`")
        } else {
            None
        };
        if let Some(problem) = problem {
            let at = self.loc(content_start.min(self.pos - 3), self.pos);
            let e = self.error(
                "E0629",
                format!("the comment {problem}"),
                at,
                "in this comment",
            );
            self.note(e, "A comment must not contain `<!--` or `--!>`, start with `>` or `->`, or end with `<!-`: browsers end it early there and show the rest as content.");
            self.help(e, "reword the comment, or write `&gt;` for `>`");
        }
    }

    fn cdata(&mut self) {
        if self.grammar == Grammar::Xml {
            return self.xml_cdata();
        }
        let start = self.pos;
        let at = self.loc(start, start + 9);
        let e = self.error(
            "E0646",
            "`<![CDATA[` isn't supported".into(),
            at,
            "a CDATA section",
        );
        self.note(
            e,
            "CDATA sections are only allowed inside SVG and MathML, and never needed there.",
        );
        self.help(e, "write the text directly, with `&lt;` for a literal `<`");
        while self.unit(0).is_some() && !self.looking_at("]]>") {
            self.pos += 1;
        }
        self.pos = (self.pos + 3).min(self.units.len());
    }

    fn doctype(&mut self) {
        if self.grammar == Grammar::Xml {
            return self.refuse_doctype();
        }
        loop {
            match self.unit(0) {
                None => {
                    let at = self.loc(self.pos.saturating_sub(1), self.pos);
                    let e = self.error(
                        "E0647",
                        "the doctype is never finished".into(),
                        at,
                        "the template ends here",
                    );
                    self.note(e, "A doctype ends at `>`.");
                    self.help(e, "write `<!doctype html>`");
                    return;
                }
                Some(Unit::Char { c, .. }) => {
                    self.chunk.push(c);
                    self.pos += 1;
                    if c == '>' {
                        return;
                    }
                }
                Some(Unit::Interpolation(segment)) => {
                    let e = self.slot_error(
                        "E0639",
                        segment,
                        "can't be inside a doctype",
                        "inside `<!doctype …>`",
                    );
                    self.note(e, "The doctype is fixed text.");
                    self.help(e, "write `<!doctype html>`");
                    self.pos += 1;
                }
            }
        }
    }

    // ---- the grammars ----

    /// Whether `c` after `<` starts an element's name.
    fn starts_name(&self, c: char) -> bool {
        match self.grammar {
            Grammar::Html => c.is_ascii_alphabetic(),
            Grammar::Xml => is_xml_name_start(c),
        }
    }

    /// What an element's name is made of, after its first character.
    fn name_char(&self) -> fn(char) -> bool {
        match self.grammar {
            Grammar::Html => is_name_char,
            Grammar::Xml => is_xml_name_char,
        }
    }

    /// Whether `c` starts an attribute's name in a start tag.
    fn starts_attribute_name(&self, c: char) -> bool {
        match self.grammar {
            Grammar::Html => is_attribute_name_char(c),
            Grammar::Xml => is_xml_name_start(c),
        }
    }

    /// The white space between a tag's parts: XML's is a space, tab,
    /// line feed, and carriage return only.
    fn space(&self) -> fn(char) -> bool {
        match self.grammar {
            Grammar::Html => char::is_whitespace,
            Grammar::Xml => is_xml_space,
        }
    }

    /// In XML, at an `&` in text or an attribute value: reports one that
    /// doesn't start one of XML's references. A name other than XML's
    /// five is refused as HTML's are, with the character it stands for.
    fn check_xml_reference(&mut self) {
        let mut name = String::new();
        let mut length = 1;
        while let Some(c) = self.char(length) {
            if c == ';' || !(is_xml_name_char(c) || (length == 1 && c == '#')) {
                break;
            }
            name.push(c);
            length += 1;
        }
        let closed = self.char(length) == Some(';');
        if closed && let Some(number) = name.strip_prefix('#') {
            let value = match number.strip_prefix('x') {
                Some(hex) if !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()) => {
                    u32::from_str_radix(hex, 16).ok()
                }
                Some(_) => None,
                None if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => {
                    number.parse().ok()
                }
                None => None,
            };
            match value.map(char::from_u32) {
                Some(Some(c)) if is_xml_char(c) => return,
                Some(_) => {
                    let at = self.loc(self.pos, self.pos + length + 1);
                    let e = self.error(
                        "E0613",
                        format!("`&{name};` is a character XML can't hold"),
                        at,
                        "no XML document may hold this",
                    );
                    self.note_non_xml_character(e);
                    self.help(e, &format!("remove `&{name};`"));
                    return;
                }
                // `&#x;` and the like aren't references: a bare `&`.
                None => {}
            }
        }
        if closed && !name.starts_with('#') && !name.is_empty() {
            if references::XML_ENTITIES.iter().any(|(xml, _)| *xml == name) {
                return;
            }
            let written = format!("&{name};");
            let at = self.loc(self.pos, self.pos + length + 1);
            let general = "XML's only named references are its five, `&amp;`, `&lt;`, `&gt;`, `&quot;`, and `&apos;`. A template is UTF-8, so a character is written as itself, and a numeric reference, `&#160;`, writes one that's invisible or hard to type.";
            match references::find_named(&name) {
                Some(text) => {
                    let replacement = references::write_replacement(text);
                    let e = self.error(
                        "E0619",
                        format!("write `{replacement}`, not the named reference `{written}`"),
                        at.clone(),
                        "a named character reference",
                    );
                    self.note(e, general);
                    self.fix(
                        e,
                        &format!("write `{replacement}`"),
                        vec![(at, replacement.clone())],
                    );
                }
                None => {
                    let e = self.error(
                        "E0619",
                        format!("`{written}` isn't a character reference"),
                        at.clone(),
                        "names no character",
                    );
                    self.note(e, general);
                    let literal = format!("&amp;{name};");
                    self.fix(
                        e,
                        &format!("write `{literal}` for the text `{written}`"),
                        vec![(at, literal)],
                    );
                }
            }
            return;
        }
        let at = self.loc(self.pos, self.pos + 1);
        let e = self.error(
            "E0607",
            "a `&` that doesn't start a reference".into(),
            at.clone(),
            "write `&amp;` for the character",
        );
        self.note(e, "In XML, `&` always starts a reference such as `&amp;` or `&#160;`, so the character itself is written `&amp;`.");
        self.fix(e, "write `&amp;`", vec![(at, "&amp;".into())]);
    }

    /// At `]]>` in XML text.
    fn refuse_cdata_end(&mut self) {
        let at = self.loc(self.pos, self.pos + 3);
        let gt = self.loc(self.pos + 2, self.pos + 3);
        let e = self.error(
            "E0608",
            "`]]>` in text".into(),
            at,
            "this ends a CDATA section",
        );
        self.note(
            e,
            "In XML, `]]>` only ends a CDATA section, so in text its `>` is written `&gt;`.",
        );
        self.fix(e, "write `]]&gt;`", vec![(gt, "&gt;".into())]);
    }

    /// Reports each character in the template's text that XML can't hold.
    fn refuse_non_xml_characters(&mut self) {
        for i in 0..self.units.len() {
            if let Unit::Char { c, .. } = self.units[i]
                && !is_xml_char(c)
            {
                let at = self.loc(i, i + 1);
                let e = self.error(
                    "E0613",
                    format!("U+{:04X} is a character XML can't hold", c as u32),
                    at,
                    "no XML document may hold this",
                );
                self.note_non_xml_character(e);
                self.help(e, "remove it");
            }
        }
    }

    fn note_non_xml_character(&mut self, error: usize) {
        self.note(error, "XML 1.0 has no way to write a control character other than tab, line feed, and carriage return, or U+FFFE and U+FFFF, not even as a reference. A value in an interpolation that holds one gets U+FFFD in its place.");
    }

    /// In XML, an attribute written without a value, `<a b>`.
    fn refuse_bare_attribute(&mut self, written: &str, at: Loc) {
        let e = self.error(
            "E0612",
            format!("attribute `{written}` needs a value"),
            at,
            "no value",
        );
        self.note(e, "XML has no attribute without a value. For an attribute that's there or not, make an interpolation its whole value: `null` leaves the attribute out.");
        self.help(
            e,
            &format!("give it a value, `{written}=\"…\"`, or remove it"),
        );
    }

    /// In XML, at `<?`: a processing instruction, written as it is,
    /// unless it's the XML declaration, which `toBytes` writes.
    fn processing_instruction(&mut self) {
        let start = self.pos;
        let target: String = (2..)
            .map_while(|i| self.char(i).filter(|&c| is_xml_name_char(c)))
            .collect();
        if target.is_empty() {
            // Not an instruction: a `<` to write `&lt;`.
            let at = self.loc(start, start + 1);
            let e = self.error(
                "E0627",
                "unexpected `<` in text".into(),
                at.clone(),
                "this starts a tag",
            );
            self.note(
                e,
                "In text, `<` must be written `&lt;` so it can't be read as a tag.",
            );
            self.fix(e, "write `&lt;`", vec![(at, "&lt;".into())]);
            self.chunk.push('<');
            self.pos += 1;
            return;
        }
        let declaration = target.eq_ignore_ascii_case("xml");
        let mut text = String::new();
        loop {
            if self.looking_at("?>") {
                self.pos += 2;
                text.push_str("?>");
                break;
            }
            match self.unit(0) {
                None => {
                    self.cut_short = true;
                    let at = self.loc(start, start + 2 + target.chars().count());
                    let e = self.error(
                        "E0647",
                        format!("`<?{target}` is never finished"),
                        at,
                        "opened here",
                    );
                    self.note(
                        e,
                        "A processing instruction ends at `?>`; the template ended first.",
                    );
                    self.help(e, "end it with `?>`");
                    return;
                }
                Some(Unit::Interpolation(segment)) => {
                    let e = self.slot_error(
                        "E0639",
                        segment,
                        "can't be inside a processing instruction",
                        "inside `<? … ?>`",
                    );
                    self.note(e, "A processing instruction is sent as written; nothing in it is escaped, so a value holding `?>` would end it.");
                    let shown = self.show_slot(segment);
                    self.help(
                        e,
                        &format!("remove `{shown}`, or move it into an element's text or an attribute value"),
                    );
                    self.pos += 1;
                }
                Some(Unit::Char { c, .. }) => {
                    text.push(c);
                    self.pos += 1;
                }
            }
        }
        if declaration {
            let at = self.loc(start, self.pos);
            let e = self.error(
                "E0610",
                "an `xml` template can't have an XML declaration".into(),
                at.clone(),
                "`toBytes` writes this",
            );
            self.note(e, "`toBytes` writes `<?xml version=\"1.0\" encoding=\"UTF-8\"?>` at the start of the document, so a declaration in a template would come twice, or in the middle of it.");
            self.fix(e, "remove the declaration", vec![(at, String::new())]);
            return;
        }
        self.chunk.push_str(&text);
    }

    /// In XML, at `<![CDATA[`: a section of text written as it is, up to
    /// `]]>`.
    fn xml_cdata(&mut self) {
        let start = self.pos;
        self.pos += 9;
        self.chunk.push_str("<![CDATA[");
        loop {
            if self.looking_at("]]>") {
                self.pos += 3;
                self.chunk.push_str("]]>");
                return;
            }
            match self.unit(0) {
                None => {
                    self.cut_short = true;
                    let at = self.loc(start, start + 9);
                    let e = self.error(
                        "E0647",
                        "the CDATA section is never finished".into(),
                        at,
                        "opened here",
                    );
                    self.note(
                        e,
                        "A CDATA section ends at `]]>`; the template ended first.",
                    );
                    self.help(e, "end it with `]]>`");
                    return;
                }
                Some(Unit::Interpolation(segment)) => {
                    let e = self.slot_error(
                        "E0639",
                        segment,
                        "can't be inside a CDATA section",
                        "inside `<![CDATA[ … ]]>`",
                    );
                    self.note(e, "A CDATA section is sent as written; nothing in it is escaped, so a value holding `]]>` would end it.");
                    let shown = self.show_slot(segment);
                    self.help(
                        e,
                        &format!("move `{shown}` out of the CDATA section, into the element's text, where it's escaped"),
                    );
                    self.pos += 1;
                }
                Some(Unit::Char { c, .. }) => {
                    self.chunk.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    /// In XML, at `<!DOCTYPE`: refused, and read past, `[…]` and all.
    fn refuse_doctype(&mut self) {
        let start = self.pos;
        let mut depth = 0usize;
        while let Some(unit) = self.unit(0) {
            self.pos += 1;
            match unit {
                Unit::Char { c: '[', .. } => depth += 1,
                Unit::Char { c: ']', .. } => depth = depth.saturating_sub(1),
                Unit::Char { c: '>', .. } if depth == 0 => break,
                _ => {}
            }
        }
        let at = self.loc(start, start + 9);
        let e = self.error(
            "E0609",
            "an `xml` template can't have a `<!DOCTYPE>`".into(),
            at,
            "a document type declaration",
        );
        self.note(e, "A document type can declare entities, which whoever reads the document would expand, so Skate writes XML without one.");
        self.help(e, "remove the `<!DOCTYPE …>`: `toBytes` writes the XML declaration, and a document needs nothing else before its root element");
    }

    /// Elements still open at the end of the template.
    fn unclosed(&mut self) {
        if self.cut_short {
            return;
        }
        let single = self.open.len() == 1;
        for open in std::mem::take(&mut self.open).into_iter().rev() {
            let name = open.name;
            let e = self.error(
                "E0620",
                format!("`<{name}>` is never closed"),
                open.loc,
                "opened here",
            );
            if self.grammar == Grammar::Xml {
                self.note(e, &format!("Every element needs its end tag in the same template, or closes itself: `<{name} />`."));
            } else if OBSOLETE_VOID.contains(&name.as_str()) {
                self.note(e, &format!("`<{name}>` is obsolete: current HTML has no such element, so it isn't void here and needs an end tag."));
            } else {
                self.note(e, "Every element except the void elements (`br`, `img`, `input`, …) needs its end tag in the same template; Skate never infers one.");
            }
            if single {
                let end = self.end.clone();
                self.fix(
                    e,
                    &format!("add `</{name}>` at the end"),
                    vec![(end, format!("</{name}>"))],
                );
            } else {
                self.help(e, &format!("add `</{name}>` where the element ends"));
            }
        }
    }
}

/// A `<script>` whose `type` names JSON.
struct JsonType {
    /// The `type` as written.
    written: String,
    /// The JSON type it names, lowercase.
    named: &'static str,
    /// Whether it is that type and nothing more, which an interpolation as
    /// the whole body needs.
    exact: bool,
}

/// What a `<script>`'s `type` says about JSON. An interpolation may be the
/// body only when it is `application/json` or `application/ld+json`, in any
/// case (HTML matches a MIME type that way), with nothing around it;
/// with spaces or parameters too it still names JSON, which the
/// message for an interpolation there says.
fn json_type(written: &str) -> Option<JsonType> {
    let essence = written.split(';').next().unwrap_or_default();
    let essence = essence.trim_matches(|c: char| c.is_ascii_whitespace());
    let named = ["application/json", "application/ld+json"]
        .into_iter()
        .find(|t| essence.eq_ignore_ascii_case(t))?;
    Some(JsonType {
        written: written.to_string(),
        named,
        exact: written.eq_ignore_ascii_case(named),
    })
}

fn locate_interpolation(segment: usize) -> Loc {
    Loc {
        segment,
        range: 0..0,
    }
}

/// XML's `NameStartChar`, but `:`: a name that starts with one has an
/// empty prefix, which namespaces don't allow.
fn is_xml_name_start(c: char) -> bool {
    matches!(c,
        'A'..='Z'
        | '_'
        | 'a'..='z'
        | '\u{C0}'..='\u{D6}'
        | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}'
        | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}'
        | '\u{2C00}'..='\u{2FEF}'
        | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}'
        | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}

/// XML's `NameChar`.
fn is_xml_name_char(c: char) -> bool {
    is_xml_name_start(c)
        || matches!(c,
            ':' | '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// XML's white space, `S`.
fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':')
}

fn is_attribute_name_char(c: char) -> bool {
    !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '\'' | '>' | '/' | '=' | '<')
}

fn lower_first(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}
