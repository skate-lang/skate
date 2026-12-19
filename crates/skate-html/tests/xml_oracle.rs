//! XML rendering checked by a strict XML parser's reading: each payload is
//! put in an interpolation, the output read with `roxmltree`, and what it
//! reads compared with the value. And [`check_document`] held to the same
//! parser: a document it accepts, `roxmltree` reads.

use skate_html::{Fill, Grammar, Item, Segment, check_document, parse};

/// Injection attempts, every character either XML table escapes, and the
/// characters XML can't hold.
const PAYLOADS: &[&str] = &[
    "<b>x</b>",
    "\"/><b x=\"",
    "' onmouseover='alert(1)",
    "]]><b/>",
    "--><b/><!--",
    "<?pi x?>",
    "&amp; &lt; &#60; &unknown;",
    "& < > \" '",
    "tab\there, line\nfeed, carriage\rreturn, both\r\n",
    "café ☕ 𝄞",
    "\u{0}\u{1}\u{B}\u{1F}\u{7F}\u{FFFE}\u{FFFF}\u{FFFD}",
    "",
];

/// Renders a template written with `{}` interpolations, every one filled
/// with `value`.
fn render(template: &str, value: &str) -> String {
    let mut segments = Vec::new();
    for (i, text) in template.split("{}").enumerate() {
        if i > 0 {
            segments.push(Segment::Interpolation("{value}"));
        }
        segments.push(Segment::Text(text));
    }
    let parsed = parse(&segments, Grammar::Xml);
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

#[test]
fn values_stay_in_their_text_and_attribute() {
    let template = "<feed xmlns:m=\"urn:m\"><entry id=\"{}\" m:a='{}' b=\"x {} y\"><title>{}</title>{}<![CDATA[c]]></entry></feed>";
    for payload in PAYLOADS {
        let document = render(template, payload);
        assert_eq!(check_document(&document), Ok(()), "{payload:?}");
        let tree = roxmltree::Document::parse(&document)
            .unwrap_or_else(|e| panic!("{payload:?}: {e}\n{document}"));
        let elements: Vec<String> = tree
            .descendants()
            .filter(|n| n.is_element())
            .map(|n| n.tag_name().name().to_string())
            .collect();
        assert_eq!(elements, ["feed", "entry", "title"], "{payload:?}");
        let entry = tree
            .descendants()
            .find(|n| n.has_tag_name("entry"))
            .unwrap();
        // An attribute's tab, line feed, and carriage return read back as
        // themselves, not as the spaces a parser makes of them written
        // bare.
        let value = read_back(payload);
        assert_eq!(entry.attribute("id"), Some(value.as_str()), "{payload:?}");
        assert_eq!(
            entry.attribute(("urn:m", "a")),
            Some(value.as_str()),
            "{payload:?}"
        );
        assert_eq!(
            entry.attribute("b"),
            Some(format!("x {value} y").as_str()),
            "{payload:?}"
        );
        assert_eq!(entry.attributes().count(), 3, "{payload:?}");
        // In content, a carriage return reads back too, not as a line
        // feed.
        let title = entry.first_element_child().unwrap();
        assert_eq!(title.text().unwrap_or_default(), value, "{payload:?}");
        let text: String = entry
            .children()
            .filter(|n| n.is_text())
            .map(|n| n.text().unwrap_or_default())
            .collect();
        assert_eq!(text, format!("{value}c"), "{payload:?}");
    }
}

#[test]
fn a_whole_attribute_is_left_out_for_null_and_shows_a_boolean() {
    let template = "<a b=\"{}\" />";
    let mut segments = Vec::new();
    for (i, text) in template.split("{}").enumerate() {
        if i > 0 {
            segments.push(Segment::Interpolation("{value}"));
        }
        segments.push(Segment::Text(text));
    }
    let Item::Interpolation(interpolation) = &parse(&segments, Grammar::Xml).items[1] else {
        panic!("an interpolation");
    };
    let slot = interpolation.slot();
    let write = |fill: Fill<'_>| {
        let mut out = String::new();
        slot.write(fill, &mut out);
        out
    };
    assert_eq!(write(Fill::Null), "");
    assert_eq!(write(Fill::Bool(true)), " b=\"true\"");
    assert_eq!(write(Fill::Bool(false)), " b=\"false\"");
    assert_eq!(write(Fill::Text("")), " b=\"\"");
}

/// Documents `check_document` accepts and refuses, each read by
/// `roxmltree` too: the two agree.
#[test]
fn the_document_check_agrees_with_a_parser() {
    let accepted = [
        "<a/>",
        "<!-- c -->\n<?pi x?>\n<a><b/></a>\n<!-- d -->",
        "<f xmlns=\"urn:f\" xmlns:m=\"urn:m\"><m:t m:u=\"1\"/></f>",
        "<a xml:lang=\"en\"><b xmlns:p=\"urn:p\"><p:c/></b></a>",
        "<a xmlns:xml=\"http://www.w3.org/XML/1998/namespace\"/>",
        "<a xmlns:p=\"http://www.w3.org/XML/1998/namespaces\"/>",
    ];
    for document in accepted {
        assert_eq!(check_document(document), Ok(()), "{document}");
        roxmltree::Document::parse(document).unwrap_or_else(|e| panic!("{document}: {e}"));
    }
    let refused = [
        "<a/><b/>",
        "",
        "<!-- only -->",
        "text<a/>",
        "<a/>text",
        "<a/><![CDATA[x]]>",
        "<m:a/>",
        "<a m:b=\"1\"/>",
        "<a><b xmlns:p=\"urn:p\"/><p:c/></a>",
        "<a xmlns:p=\"urn:x\" xmlns:q=\"urn:x\" p:b=\"1\" q:b=\"2\"/>",
        "<a xmlns:p=\"urn:x\" xmlns:q=\"urn:&#x78;\" p:b=\"1\" q:b=\"2\"/>",
        "<a xmlns:p=\"http://www.w3.org/XML/1998/namespace\"/>",
        "<a xmlns:p=\"http://www.w3.org/XML/1998&#47;namespace\"/>",
        "<a xmlns=\"http://www.w3.org/XML/1998/namespace\"/>",
        "<a xmlns:p=\"http://www.w3.org/2000/xmlns/\"/>",
        "<a xmlns=\"http://www.w3.org/2000/xmlns/\"/>",
    ];
    for document in refused {
        assert!(check_document(document).is_err(), "{document}");
        assert!(
            roxmltree::Document::parse(document).is_err(),
            "roxmltree reads {document}"
        );
    }
    // Stricter than `roxmltree`, which reads namespaces as XML 1.1 does:
    // XML 1.0's namespaces refuse a prefix declared empty.
    assert!(check_document("<a xmlns:p=\"\"/>").is_err());
}
