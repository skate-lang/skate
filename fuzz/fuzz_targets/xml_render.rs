//! `xml_render` puts the fuzzer's text in every place an `xml` template
//! accepts an interpolation, through the real compiler and VM (the
//! program in `fuzz/xml`, compiled once), makes the document's bytes
//! with `toBytes`, and reads them back with roxmltree, a strict XML
//! parser:
//!
//! - `toBytes` always gives a document: no text can add a root element,
//!   take one away, or use a namespace prefix;
//! - the bytes are the XML declaration, a line break, and a document
//!   roxmltree reads;
//! - the document holds exactly the template's own elements,
//!   attributes, comments, and instructions, whatever the text: none
//!   new, and none lost;
//! - each interpolation reads back as the text it was given, with each
//!   character XML can't hold as U+FFFD.
//!
//! The input is two texts separated by U+001F (`a` and `b` in the
//! template; without one, both are the same text). Seeds are in
//! `fuzz/seeds/xml_render`.

#![no_main]

use std::cell::RefCell;

use libfuzzer_sys::fuzz_target;
use roxmltree::{Document, Node, NodeType};
use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::{Limits, Value};

struct Feed {
    loaded: &'static Loaded,
    render: u32,
    /// The document's shape filled with plain text, which every other
    /// filling must match.
    shape: Vec<String>,
}

thread_local! {
    static FEED: RefCell<Option<Feed>> = const { RefCell::new(None) };
}

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

fn compile() -> Feed {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("xml/skate.toml");
    let project = Project::from_config(&config).expect("fuzz/xml/skate.toml");
    let loaded = skate_program::load(&project).unwrap_or_else(|error| panic!("{error}"));
    let loaded: &'static Loaded = Box::leak(Box::new(loaded));
    let render = loaded.entry_function("render").expect("`render`");
    let mut feed = Feed {
        loaded,
        render,
        shape: Vec::new(),
    };
    let plain = feed.fill("plain", "text");
    feed.shape = shape(&read(&plain));
    feed
}

impl Feed {
    /// The document's text, after its declaration.
    fn fill(&self, a: &str, b: &str) -> String {
        let mut run = self.loaded.run(Limits::default());
        let value = run
            .call(self.render, vec![Value::str(a), Value::str(b)])
            .unwrap_or_else(|trap| panic!("{trap}"));
        let Value::Bytes(data) = &value else {
            panic!("toBytes refused {a:?} and {b:?}: {}", run.render(&value));
        };
        let text = std::str::from_utf8(data).expect("toBytes writes UTF-8");
        text.strip_prefix(DECLARATION)
            .unwrap_or_else(|| panic!("no declaration first:\n{text}"))
            .to_string()
    }
}

fn read(text: &str) -> Document<'_> {
    Document::parse(text).unwrap_or_else(|e| panic!("{e}:\n{text}"))
}

/// Every element (namespace, name, and attributes' namespaces and names,
/// in order), comment, and instruction, depth first. Text isn't part of
/// it: interpolations are text.
fn shape(document: &Document<'_>) -> Vec<String> {
    fn walk(node: Node<'_, '_>, depth: usize, out: &mut Vec<String>) {
        match node.node_type() {
            NodeType::Element => {
                let tag = node.tag_name();
                let attributes: Vec<String> = node
                    .attributes()
                    .map(|a| format!("{}:{}", a.namespace().unwrap_or(""), a.name()))
                    .collect();
                out.push(format!(
                    "{depth} <{} {}> {}",
                    tag.namespace().unwrap_or(""),
                    tag.name(),
                    attributes.join(" ")
                ));
            }
            NodeType::Comment => out.push(format!("{depth} <!--{}-->", node.text().unwrap_or(""))),
            NodeType::PI => {
                let pi = node.pi().expect("an instruction");
                out.push(format!("{depth} <?{} {:?}?>", pi.target, pi.value));
            }
            NodeType::Root | NodeType::Text => {}
        }
        for child in node.children() {
            walk(child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(document.root(), 0, &mut out);
    out
}

/// What a value reads back as: each character XML can't hold is U+FFFD.
fn read_back(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' | '\u{20}'..='\u{FFFD}' | '\u{10000}'.. => c,
            _ => '\u{FFFD}',
        })
        .collect()
}

/// An element's text: its text children joined.
fn text(node: Node<'_, '_>) -> String {
    node.children()
        .filter(|n| n.is_text())
        .map(|n| n.text().unwrap_or_default())
        .collect()
}

fn check(feed: &Feed, a: &str, b: &str) {
    let xml = feed.fill(a, b);
    let document = read(&xml);
    assert_eq!(
        shape(&document),
        feed.shape,
        "the document's shape changed:\n{xml}"
    );

    let found: Vec<Node<'_, '_>> = document.descendants().filter(|n| n.is_element()).collect();
    let one = |wanted: &str, nth: usize| -> Node<'_, '_> {
        *found
            .iter()
            .filter(|e| e.tag_name().name() == wanted)
            .nth(nth)
            .unwrap_or_else(|| panic!("<{wanted}> {nth} in\n{xml}"))
    };
    let (a_text, b_text) = (read_back(a), read_back(b));
    let attr =
        |node: Node<'_, '_>, wanted: &str| node.attribute(wanted).unwrap_or_default().to_string();

    // Element content.
    assert_eq!(text(one("title", 0)), a_text, "{xml}");
    assert_eq!(
        text(one("summary", 0)),
        format!("{a_text}{b_text}"),
        "{xml}"
    );
    assert_eq!(text(one("heading", 0)), a_text, "{xml}");
    assert_eq!(text(one("raw", 0)), format!("x & <b>{b_text}"), "{xml}");
    // Fragments: an array, a join, and a placeholder's.
    for (nth, value) in [&a_text, &b_text, &a_text, &b_text, &b_text]
        .into_iter()
        .enumerate()
    {
        let item = one("item", nth);
        assert_eq!(text(item), *value, "item {nth}:\n{xml}");
        assert_eq!(attr(item, "key"), *value, "item {nth}:\n{xml}");
    }
    // `Html` is another language's markup: its text, shown.
    let content = text(one("content", 0));
    assert!(
        content.starts_with("<p title=\"") && content.ends_with("</p>"),
        "{content}:\n{xml}"
    );

    // Attribute values, whole and in part, in either quote, and with a
    // prefix.
    let entry = one("entry", 0);
    assert_eq!(attr(entry, "id"), a_text, "{xml}");
    assert_eq!(
        entry
            .attribute(("urn:media", "caption"))
            .unwrap_or_default(),
        b_text,
        "{xml}"
    );
    assert_eq!(
        attr(entry, "label"),
        format!("x {a_text} y {b_text} z"),
        "{xml}"
    );
    assert_eq!(
        attr(one("thumb", 0), "url"),
        format!("/i/{b_text}.png"),
        "{xml}"
    );
}

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    let (a, b) = input.split_once('\u{1F}').unwrap_or((&input, &input));
    FEED.with(|feed| {
        let mut feed = feed.borrow_mut();
        let feed = feed.get_or_insert_with(compile);
        check(feed, a, b);
    });
});
