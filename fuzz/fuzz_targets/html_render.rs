//! `html_render` puts the fuzzer's text in every interpolation context
//! an `html` template accepts, through the real compiler and VM (the
//! program in `fuzz/html`, compiled once), and reads the page back as a
//! browser would, with html5ever:
//!
//! - the page holds exactly the template's own elements, attributes and
//!   comments, whatever the text: no new element, attribute or comment,
//!   and no text in a `<script>` but the JSON written for it;
//! - every URL attribute resolves to an allowed scheme (`http`, `https`,
//!   `mailto`, `tel`) or is the blocked URL, and so does every value an
//!   SVG animation sets a URL attribute to;
//! - each interpolation reads back as the text it was given (a whole URL is
//!   only checked for its scheme: it is written as a URL, not as text);
//! - each JSON script body parses back to the value written into it.
//!
//! The input is two texts separated by U+001F (`a` and `b` in the
//! template; without one, both are the same text). Seeds are in
//! `fuzz/seeds/html_render`.

#![no_main]

use std::cell::RefCell;

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, QualName, local_name, namespace_url, ns, parse_fragment};
use libfuzzer_sys::fuzz_target;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::{Limits, Value};

struct Page {
    loaded: &'static Loaded,
    render: u32,
    /// The page's shape filled with plain text, which every other
    /// filling must match.
    shape: Vec<String>,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn compile() -> Page {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("html/skate.toml");
    let project = Project::from_config(&config).expect("fuzz/html/skate.toml");
    let loaded = skate_program::load(&project).unwrap_or_else(|error| panic!("{error}"));
    let loaded: &'static Loaded = Box::leak(Box::new(loaded));
    let render = loaded.entry_function("render").expect("`render`");
    let mut page = Page {
        loaded,
        render,
        shape: Vec::new(),
    };
    page.shape = shape(&tree(&page.fill("plain", "text")));
    page
}

impl Page {
    fn fill(&self, a: &str, b: &str) -> String {
        let mut run = self.loaded.run(Limits::default());
        let value = run
            .call(self.render, vec![Value::str(a), Value::str(b)])
            .unwrap_or_else(|trap| panic!("{trap}"));
        value.as_str().to_string()
    }
}

/// The fragment's tree, parsed in `<body>`.
fn tree(html: &str) -> Handle {
    let context = QualName::new(None, ns!(html), local_name!("body"));
    parse_fragment(RcDom::default(), ParseOpts::default(), context, Vec::new())
        .one(html)
        .document
}

/// Every element (namespace, name and attribute names, in order) and
/// comment, depth first. Text isn't part of it: interpolations are text.
fn shape(node: &Handle) -> Vec<String> {
    fn walk(node: &Handle, depth: usize, out: &mut Vec<String>) {
        match &node.data {
            NodeData::Element { name, attrs, .. } => {
                let attrs: Vec<String> = attrs
                    .borrow()
                    .iter()
                    .map(|a| format!("{}:{}", a.name.ns, a.name.local))
                    .collect();
                out.push(format!(
                    "{depth} <{} {}> {}",
                    name.ns,
                    name.local,
                    attrs.join(" ")
                ));
            }
            NodeData::Comment { contents } => out.push(format!("{depth} <!--{contents}-->")),
            NodeData::Doctype { .. } | NodeData::ProcessingInstruction { .. } => {
                out.push(format!("{depth} unexpected node"))
            }
            _ => {}
        }
        for child in node.children.borrow().iter() {
            walk(child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(node, 0, &mut out);
    out
}

fn elements(node: &Handle, out: &mut Vec<Handle>) {
    if let NodeData::Element { .. } = node.data {
        out.push(node.clone());
    }
    for child in node.children.borrow().iter() {
        elements(child, out);
    }
}

fn name(node: &Handle) -> String {
    match &node.data {
        NodeData::Element { name, .. } => name.local.to_string(),
        _ => String::new(),
    }
}

fn attribute(node: &Handle, wanted: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs
            .borrow()
            .iter()
            .find(|a| &*a.name.local == wanted)
            .map(|a| a.value.to_string()),
        _ => None,
    }
}

/// An element's text: its text children joined.
fn text(node: &Handle) -> String {
    let mut out = String::new();
    for child in node.children.borrow().iter() {
        if let NodeData::Text { contents } = &child.data {
            out.push_str(&contents.borrow());
        }
    }
    out
}

/// What a browser reads back from text: NUL becomes U+FFFD, and the
/// input stream turns CR LF and CR into LF.
fn read_back(value: &str) -> String {
    value
        .replace('\0', "\u{FFFD}")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// The attributes that hold a URL, by the HTML standard.
const URL_ATTRIBUTES: [&str; 7] = [
    "href",
    "src",
    "action",
    "formaction",
    "cite",
    "poster",
    "data",
];

/// SVG's animation elements, as the browser names them: their
/// `attributeName` names an attribute they set to their `to`, `from`,
/// `by` and each of their `values`.
const ANIMATIONS: [&str; 4] = ["set", "animate", "animateMotion", "animateTransform"];

/// The URLs an element gives URL attributes: its own, and, for an SVG
/// animation of one, the values it sets it to.
fn urls(element: &Handle) -> Vec<(String, String)> {
    let NodeData::Element { name, attrs, .. } = &element.data else {
        return Vec::new();
    };
    let attrs = attrs.borrow();
    let mut out: Vec<(String, String)> = attrs
        .iter()
        .filter(|a| URL_ATTRIBUTES.contains(&&*a.name.local))
        .map(|a| (a.name.local.to_string(), a.value.to_string()))
        .collect();
    let animated = attrs
        .iter()
        .find(|a| &*a.name.local == "attributeName")
        .map(|a| a.value.trim().to_string());
    let sets_url = animated.is_some_and(|target| {
        let target = target.strip_prefix("xlink:").unwrap_or(&target);
        URL_ATTRIBUTES.contains(&target)
    });
    if name.ns == ns!(svg) && ANIMATIONS.contains(&&*name.local) && sets_url {
        for a in attrs.iter() {
            match &*a.name.local {
                "to" | "from" | "by" => out.push((a.name.local.to_string(), a.value.to_string())),
                "values" => out.extend(
                    a.value
                        .split(';')
                        .map(|value| ("values".to_string(), value.trim().to_string())),
                ),
                _ => {}
            }
        }
    }
    out
}

fn check(page: &Page, a: &str, b: &str) {
    let html = page.fill(a, b);
    let document = tree(&html);
    assert_eq!(
        shape(&document),
        page.shape,
        "the page's shape changed:\n{html}"
    );

    let mut found = Vec::new();
    elements(&document, &mut found);
    let one = |wanted: &str, nth: usize| -> &Handle {
        found
            .iter()
            .filter(|e| name(e) == wanted)
            .nth(nth)
            .unwrap_or_else(|| panic!("<{wanted}> {nth} in\n{html}"))
    };
    let (a_text, b_text) = (read_back(a), read_back(b));
    let attr = |node: &Handle, wanted: &str| attribute(node, wanted).unwrap_or_default();

    // Element text, and text-only content.
    assert_eq!(text(one("title", 0)), format!("{a_text} | Site"), "{html}");
    assert_eq!(text(one("p", 0)), a_text, "{html}");
    assert_eq!(text(one("pre", 0)), b_text, "{html}");
    assert_eq!(text(one("textarea", 0)), a_text, "{html}");
    assert_eq!(text(one("blockquote", 0)), b_text, "{html}");
    assert_eq!(text(one("div", 0)), b_text, "{html}");
    assert_eq!(text(one("title", 1)), a_text, "{html}");
    assert_eq!(text(one("desc", 0)), b_text, "{html}");
    assert_eq!(text(one("text", 0)), a_text, "{html}");
    assert_eq!(text(one("text", 1)), b_text, "{html}");
    assert_eq!(text(one("mi", 0)), a_text, "{html}");
    assert_eq!(text(one("mtext", 0)), b_text, "{html}");

    // Attributes that are text, `data-*` and `<meta>` ones included.
    assert_eq!(attr(one("meta", 0), "content"), a_text, "{html}");
    assert_eq!(attr(one("meta", 1), "content"), b_text, "{html}");
    assert_eq!(
        attr(one("p", 0), "class"),
        format!("note {a_text}"),
        "{html}"
    );
    assert_eq!(attr(one("p", 0), "title"), b_text, "{html}");
    assert_eq!(attr(one("img", 0), "alt"), a_text, "{html}");
    assert_eq!(attr(one("div", 0), "data-user"), a_text, "{html}");
    assert_eq!(attr(one("div", 0), "data-url"), b_text, "{html}");
    assert_eq!(attr(one("button", 1), "data-name"), a_text, "{html}");
    assert_eq!(
        attr(one("button", 1), "x-on:click"),
        "greet($el.dataset.name)",
        "{html}"
    );
    // An SVG animation's timing; what it sets, and to what, is fixed.
    assert_eq!(attr(one("set", 0), "begin"), a_text, "{html}");
    assert_eq!(attr(one("set", 0), "to"), "/home", "{html}");
    assert_eq!(attr(one("animate", 0), "dur"), b_text, "{html}");

    // No URL attribute gets a scheme the check refuses, set directly or
    // by an SVG animation.
    let base = url::Url::parse("https://site.example/dir/page").expect("a base URL");
    for element in &found {
        for (attribute, value) in urls(element) {
            if value == skate_html::BLOCKED_URL {
                continue;
            }
            let Ok(url) = base.join(&value) else {
                continue;
            };
            assert!(
                ["http", "https", "mailto", "tel"].contains(&url.scheme()),
                "<{} {attribute}=\"{value}\"> resolves to {url}:\n{html}",
                name(element),
            );
        }
    }

    // Parts of a URL read back as written, percent-decoded: an encoded
    // part holds no `?`, so the first one ends the path.
    let parts = attr(one("a", 1), "href");
    let (path, query) = parts.split_once('?').unwrap_or_else(|| panic!("{parts}"));
    let path = path
        .strip_prefix("/users/")
        .and_then(|rest| rest.strip_suffix("/posts"))
        .unwrap_or_else(|| panic!("{parts}"));
    // A path interpolation is one segment: its value adds no `/`.
    assert!(!path.contains('/'), "{parts}:\n{html}");
    assert_eq!(percent_decode(path), a, "{html}");
    let query = query
        .strip_prefix("q=")
        .unwrap_or_else(|| panic!("{parts}"));
    assert_eq!(percent_decode(query), b, "{html}");
    // A resource the page loads stays on the site: the interpolation after
    // `/files/` is one segment of its path.
    let data = attr(one("object", 0), "data");
    let file = data
        .strip_prefix("/files/")
        .unwrap_or_else(|| panic!("{data}"));
    assert!(!file.contains('/'), "{data}:\n{html}");
    assert_eq!(percent_decode(file), a, "{html}");
    let mail = attr(one("a", 2), "href");
    let (address, subject) = mail
        .strip_prefix("mailto:")
        .and_then(|rest| rest.split_once("?subject="))
        .unwrap_or_else(|| panic!("{mail}"));
    assert_eq!(percent_decode(address), a, "{html}");
    assert_eq!(percent_decode(subject), b, "{html}");

    // JSON script bodies parse back to what was written into them.
    let ld: serde_json::Value =
        serde_json::from_str(&text(one("script", 0))).unwrap_or_else(|e| panic!("{e}:\n{html}"));
    assert_eq!(
        ld,
        serde_json::json!({ "text": a, "items": [a, b] }),
        "{html}"
    );
    let settings: serde_json::Value =
        serde_json::from_str(&text(one("script", 1))).unwrap_or_else(|e| panic!("{e}:\n{html}"));
    assert_eq!(settings, serde_json::json!(a), "{html}");
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    let (a, b) = input.split_once('\u{1F}').unwrap_or((&input, &input));
    PAGE.with(|page| {
        let mut page = page.borrow_mut();
        let page = page.get_or_insert_with(compile);
        check(page, a, b);
    });
});
