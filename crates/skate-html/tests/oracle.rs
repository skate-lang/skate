//! Rendering checked by a browser's reading: each payload is put in an
//! interpolation, the output parsed with html5ever (and URLs with the
//! WHATWG `url` parser), and what the browser would see compared with the
//! value.

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, QualName, local_name, namespace_url, ns, parse_fragment};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use skate_html::{Fill, Grammar, Item, Segment, is_safe_url, parse};

/// Injection attempts and awkward text.
const PAYLOADS: &[&str] = &[
    "<script>alert(1)</script>",
    "\"><script>alert(1)</script>",
    "'><script>alert(1)</script>",
    "\" onmouseover=\"alert(1)",
    "' onmouseover='alert(1)",
    "x onerror=alert(1)",
    "</textarea><script>alert(1)</script>",
    "</title><script>alert(1)</script>",
    "</script><script>alert(1)</script>",
    "--><script>alert(1)</script><!--",
    "<img src=x onerror=alert(1)>",
    "<svg/onload=alert(1)>",
    "<svg><script>alert(1)</script></svg>",
    "&lt;script&gt;",
    "&#60;script&#62;",
    "javascript:alert(1)",
    "?q=<a>&b=\"c\"",
    "/evil?x#y",
    "`backtick` and 'single' and \"double\"",
    "line\u{2028}separator",
    "paragraph\u{2029}separator",
    "<!-- <script>",
    "\nleading newline",
    "\r\nleading crlf",
    "100% & 50%",
    "café ☕ 𝄞",
    "a+b c",
    "",
];

/// Renders a template written with `{}` interpolations, every interpolation
/// filled with `value` (a whole-value attribute keeps its attribute).
fn render(template: &str, value: &str) -> String {
    let mut segments = Vec::new();
    for (i, text) in template.split("{}").enumerate() {
        if i > 0 {
            segments.push(Segment::Interpolation("{value}"));
        }
        segments.push(Segment::Text(text));
    }
    let parsed = parse(&segments, Grammar::Html);
    assert!(parsed.errors.is_empty(), "{template}: {:?}", parsed.errors);
    let mut out = String::new();
    for item in parsed.items {
        match item {
            Item::Markup(markup) => out.push_str(&markup),
            Item::Interpolation(interpolation) => {
                interpolation.slot().write(Fill::Text(value), &mut out);
            }
        }
    }
    out
}

/// The html5ever tree of a fragment parsed in `<body>`.
fn tree(html: &str) -> Handle {
    let context = QualName::new(None, ns!(html), local_name!("body"));
    let dom = parse_fragment(RcDom::default(), ParseOpts::default(), context, Vec::new()).one(html);
    dom.document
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

fn text(node: &Handle) -> String {
    let mut out = String::new();
    for child in node.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            _ => panic!("expected only text in <{}>", name(node)),
        }
    }
    out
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

/// The element names the browser builds (the fragment's `html` root
/// first), and the elements. The document comes first: dropping it
/// empties every node below it.
fn shape(html: &str) -> (Handle, Vec<String>, Vec<Handle>) {
    let document = tree(html);
    let mut found = Vec::new();
    elements(&document, &mut found);
    (document, found.iter().map(name).collect(), found)
}

/// What the browser reads back from text: NUL becomes U+FFFD, and the
/// input stream turns CR LF and CR into LF.
fn read_back(value: &str) -> String {
    value
        .replace('\0', "\u{FFFD}")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

fn values() -> Vec<String> {
    let mut all: Vec<String> = PAYLOADS.iter().map(|p| p.to_string()).collect();
    all.push("nul \0 inside".into());
    // Every ASCII character, once.
    all.push((1u8..0x80).map(char::from).collect());
    all
}

#[test]
fn text_interpolations_stay_text() {
    for value in values() {
        let html = render("<p>{}</p>", &value);
        let (_document, names, found) = shape(&html);
        assert_eq!(names, ["html", "p"], "{html}");
        assert_eq!(text(&found[1]), read_back(&value), "{html}");
    }
}

#[test]
fn escapable_text_interpolations_stay_text() {
    // `<pre>` holds element text, but drops a newline at its start as
    // `<textarea>` does, which a value starting with one must keep.
    for element in ["textarea", "title", "pre"] {
        for value in values() {
            let html = render(&format!("<{element}>{{}}</{element}>"), &value);
            let (_document, names, found) = shape(&html);
            assert_eq!(names, ["html", element], "{html}");
            let expected = read_back(&value);
            assert_eq!(text(&found[1]), expected, "{html}");
        }
    }
}

#[test]
fn text_next_to_scripts_and_comments_stays_text() {
    for value in values() {
        let html = render("<script>let a = 1;</script><p>{}</p><!-- note -->", &value);
        let (_document, names, found) = shape(&html);
        assert_eq!(names, ["html", "script", "p"], "{html}");
        assert_eq!(text(&found[2]), read_back(&value), "{html}");
    }
}

/// A JSON script's body holds JSON written from the value (here by
/// `serde_json`, which, unlike Skate's encoder, leaves `<` alone, so the
/// table alone has to keep it in): the browser sees one `<script>`
/// whose text is that JSON, which reads back as the value.
#[test]
fn json_script_bodies_read_back_as_the_value() {
    for value in values() {
        for json in [
            serde_json::json!(value),
            serde_json::json!({ "name": value, "tags": [value, 1] }),
        ] {
            let html = render(
                "<script type=\"application/ld+json\">\n  {}\n</script><p>after</p>",
                &json.to_string(),
            );
            let (_document, names, found) = shape(&html);
            assert_eq!(names, ["html", "script", "p"], "{html}");
            let body = text(&found[1]);
            let read: serde_json::Value = serde_json::from_str(&body).expect("JSON");
            assert_eq!(read, json, "{html}");
            assert!(
                !body.contains(['<', '>', '&', '\u{2028}', '\u{2029}']),
                "{html}"
            );
        }
    }
}

/// Why an interpolation in SVG's `<script>` is refused like one in HTML's:
/// there the browser reads markup and entities in it, so escaping is
/// undone, while under `<foreignObject>` it's HTML's raw text again, as the
/// parser takes it.
#[test]
fn scripts_in_svg_are_read_as_the_browser_reads_them() {
    let (_document, names, found) = shape("<svg><script>&#34;<tspan>x</tspan></script></svg>");
    assert_eq!(names, ["html", "svg", "script", "tspan"]);
    let NodeData::Text { contents } = &found[2].children.borrow()[0].data else {
        panic!("text first in <script>");
    };
    assert_eq!(&**contents.borrow(), "\"");

    let template = "<svg><foreignObject><script>a<b>&#34;</script><p>{}</p></foreignObject></svg>";
    let (_document, names, found) = shape(&render(template, "x"));
    assert_eq!(names, ["html", "svg", "foreignObject", "script", "p"]);
    assert_eq!(text(&found[3]), "a<b>&#34;");
}

/// The element's namespace and name, and the attribute names as the
/// browser adjusts them.
fn qualified(node: &Handle) -> (String, String, Vec<String>) {
    match &node.data {
        NodeData::Element { name, attrs, .. } => (
            name.ns.to_string(),
            name.local.to_string(),
            attrs
                .borrow()
                .iter()
                .map(|a| a.name.local.to_string())
                .collect(),
        ),
        _ => panic!("not an element"),
    }
}

fn interpolation_codes(template: &str) -> Vec<&'static str> {
    let segments: Vec<Segment<'_>> = template
        .split("{}")
        .enumerate()
        .flat_map(|(i, text)| {
            (i > 0)
                .then_some(Segment::Interpolation("{value}"))
                .into_iter()
                .chain([Segment::Text(text)])
        })
        .collect();
    parse(&segments, Grammar::Html)
        .errors
        .iter()
        .map(|e| e.code)
        .collect()
}

/// Why interpolations in an SVG animation's `to`, `from`, `by`, `values`
/// and `attributeName` are refused: the browser reads these elements in
/// SVG, whatever case the template writes them in, as SVG's animations,
/// whose `attributeName` can name a link's `href`. A `<set>` in HTML,
/// or under `<foreignObject>`, is an unknown HTML element whose `to` is
/// text, and the parser takes it so.
#[test]
fn svg_animations_are_read_as_the_browser_reads_them() {
    let svg = "http://www.w3.org/2000/svg";
    for (written, read) in [
        ("set", "set"),
        ("animate", "animate"),
        ("animateMotion", "animateMotion"),
        ("animatemotion", "animateMotion"),
        ("animateTransform", "animateTransform"),
        ("animatetransform", "animateTransform"),
    ] {
        let fixed =
            format!("<svg><a href=\"/\"><{written} attributename=\"href\" to=\"/x\"/></a></svg>");
        let (_document, _names, found) = shape(&fixed);
        let (ns, name, attrs) = qualified(&found[3]);
        assert_eq!((ns.as_str(), name.as_str()), (svg, read), "{fixed}");
        assert_eq!(attrs, ["attributeName", "to"], "{fixed}");
        for attribute in ["to", "from", "by", "values", "attributeName"] {
            let template = format!(
                "<svg><a href=\"/\"><{written} {attribute}=\"{{}}\" begin=\"{{}}\"/></a></svg>"
            );
            // A name not written as SVG spells it is refused too (E0626).
            let expected: &[&str] = if written == read {
                &["E0642"]
            } else {
                &["E0626", "E0642"]
            };
            assert_eq!(interpolation_codes(&template), expected, "{template}");
        }
    }

    for template in [
        "<set to=\"{}\"></set>",
        "<svg><foreignObject><set to=\"{}\"></set></foreignObject></svg>",
    ] {
        let html = render(template, "javascript:alert(1)");
        let (_document, _names, found) = shape(&html);
        let set = found.iter().find(|e| name(e) == "set").expect("<set>");
        let (ns, _name, _attrs) = qualified(set);
        assert_eq!(ns, "http://www.w3.org/1999/xhtml", "{html}");
        assert_eq!(
            attribute(set, "to").as_deref(),
            Some("javascript:alert(1)"),
            "{html}"
        );
    }
}

#[test]
fn attribute_interpolations_stay_in_their_attribute() {
    for (template, before, after) in [
        ("<p title=\"{}\"></p>", "", ""),
        ("<p title='{}'></p>", "", ""),
        ("<p title=\"x {} y\"></p>", "x ", " y"),
    ] {
        for value in values() {
            let html = render(template, &value);
            let (_document, names, found) = shape(&html);
            assert_eq!(names, ["html", "p"], "{html}");
            let expected = format!("{before}{}{after}", read_back(&value));
            assert_eq!(attribute(&found[1], "title"), Some(expected), "{html}");
            if let NodeData::Element { attrs, .. } = &found[1].data {
                assert_eq!(attrs.borrow().len(), 1, "{html}");
            }
        }
    }
}

fn href(html: &str) -> String {
    let (_document, names, found) = shape(html);
    assert_eq!(names, ["html", "a"], "{html}");
    attribute(&found[1], "href").expect("an href")
}

#[test]
fn url_interpolations_never_get_a_disallowed_scheme() {
    let base = url::Url::parse("https://site.example/dir/page").unwrap();
    let mut cases: Vec<String> = values();
    cases.extend(
        [
            "javascript:alert(1)",
            " javascript:alert(1)",
            "\u{1}javascript:alert(1)",
            "java\nscript:alert(1)",
            "jAvAsCrIpT\t:alert(1)",
            "javascript&#58;alert(1)",
            "javascript&colon;alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:x",
            "https://ok.example/a b?c=d&e=f#g",
            "mailto:a@b.example",
        ]
        .map(String::from),
    );
    for value in cases {
        let html = render("<a href=\"{}\">x</a>", &value);
        let read = href(&html);
        let url = base.join(&read).expect("a URL");
        assert!(
            ["http", "https", "mailto", "tel"].contains(&url.scheme())
                || read == skate_html::BLOCKED_URL,
            "{value:?} → {html} → {url}"
        );
        if is_safe_url(&value) {
            assert_ne!(read, skate_html::BLOCKED_URL, "{value:?}");
        } else {
            assert_eq!(read, skate_html::BLOCKED_URL, "{value:?}");
        }
    }
}

#[test]
fn url_parts_read_back_exactly() {
    let base = url::Url::parse("https://site.example/").unwrap();
    for value in values() {
        let html = render("<a href=\"/search?q={}&page=2\">x</a>", &value);
        let url = base.join(&href(&html)).unwrap();
        let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        assert_eq!(
            pairs,
            [("q".into(), value.clone()), ("page".into(), "2".into())],
            "{html}"
        );

        let html = render("<a href=\"/docs/{}\">x</a>", &value);
        let url = base.join(&href(&html)).unwrap();
        assert!(url.query().is_none() && url.fragment().is_none(), "{html}");
        let path = url.path().strip_prefix("/docs/").unwrap();
        let decoded = percent_decode(path);
        // `.` and `..` segments are the URL parser's to resolve.
        if !value.split('/').any(|s| s == "." || s == "..") {
            assert_eq!(decoded, value, "{html}");
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 1 {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn whole_attributes_from_booleans_and_null() {
    let slot = |template: &str| {
        let segments = [
            Segment::Text(template),
            Segment::Interpolation("{value}"),
            Segment::Text("\">"),
        ];
        match &parse(&segments, Grammar::Html).items[1] {
            Item::Interpolation(interpolation) => interpolation.slot(),
            other => panic!("{other:?}"),
        }
    };
    let disabled = slot("<button disabled=\"");
    let mut out = String::new();
    disabled.write(Fill::Bool(true), &mut out);
    out.push('|');
    disabled.write(Fill::Bool(false), &mut out);
    out.push('|');
    disabled.write(Fill::Null, &mut out);
    out.push('|');
    disabled.write(Fill::Text("x\""), &mut out);
    assert_eq!(out, " disabled||| disabled=\"x&#34;\"");
}

#[test]
fn large_values_are_linear() {
    let value = "<&\"'>".repeat(200_000);
    let start = std::time::Instant::now();
    let html = render("<p title=\"{}\">{}</p>", &value);
    assert!(start.elapsed().as_secs() < 2);
    assert!(html.len() > value.len() * 4);
}
