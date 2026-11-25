//! `@skate.markdown`: Markdown rendered as `Html`, by `pulldown-cmark`.
//!
//! CommonMark with GitHub's tables, strikethrough and task lists, and
//! nothing that lets the text write markup of its own. The events are
//! rewritten before `pulldown-cmark`'s HTML writer sees them:
//!
//! - raw HTML, a block or inline, becomes text, so it's escaped and
//!   shown (a block as a paragraph of its own);
//! - every link and image is written here, its URL checked and escaped
//!   by `skate-html`, the same functions a URL hole uses. A link whose
//!   URL fails is its text alone, and an image is its alt text, unless
//!   its URL is `https` or relative (an `http` image would say who's
//!   reading in plain text, and the check refuses `data:` anyway);
//! - a code block's language is kept only if it's letters, digits, `+`
//!   and `-`, since it becomes a class;
//! - a heading's level moves down by `topHeading - 1`, up to `<h6>`;
//! - a heading that ends in a written `{#id}` gets that `id`, the first
//!   time the id is used (see [`with_written_ids`]).
//!
//! No `id` is generated: one could shadow the page's own.

use std::collections::{HashMap, HashSet};

use pulldown_cmark::{
    CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd,
};
use skate_html::Context;
use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[("@skate.markdown.renderMarkdown", render_markdown)];

/// `renderMarkdown(text, topHeading)`.
fn render_markdown(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let top = vm.arg(args, 1).as_int();
    if !(1..=6).contains(&top) {
        return Err(Trap::new(
            TrapKind::Panic,
            format!(
                "give `renderMarkdown` a `topHeading` from 1 to 6: it's {top}, and HTML's headings go from `<h1>` to `<h6>`"
            ),
        ));
    }
    let html = render(vm.arg(args, 0).as_str(), top as usize);
    vm.check_limits()?;
    Ok(Value::str(html))
}

/// The extensions on top of CommonMark: one dialect, no switches.
fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

/// `text` as HTML, `#` written as `<h{top}>`.
pub(crate) fn render(text: &str, top: usize) -> String {
    let mut events = Vec::new();
    let mut parser = with_written_ids(text).into_iter();
    // Whether each open link was written: a refused one leaves out its
    // `</a>` as well as its `<a>`.
    let mut links = Vec::new();
    while let Some(event) = parser.next() {
        let event = match event {
            Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
            Event::Start(Tag::HtmlBlock) => {
                events.push(Event::Start(Tag::Paragraph));
                let mut raw = String::new();
                for inner in parser.by_ref() {
                    match inner {
                        Event::Html(line) | Event::Text(line) => raw.push_str(&line),
                        _ => break,
                    }
                }
                events.push(Event::Text(raw.trim_end_matches('\n').to_string().into()));
                Event::End(TagEnd::Paragraph)
            }
            Event::Start(Tag::Heading { level, id, .. }) => Event::Start(Tag::Heading {
                level: shifted(level, top),
                id,
                classes: Vec::new(),
                attrs: Vec::new(),
            }),
            Event::End(TagEnd::Heading(level)) => Event::End(TagEnd::Heading(shifted(level, top))),
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                let language = info.split_whitespace().next().unwrap_or_default();
                let kept = if is_language(language) { language } else { "" };
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(
                    kept.to_string().into(),
                )))
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            }) => {
                // `<name@example.com>` is a link with the address alone.
                let tag = if link_type == LinkType::Email {
                    link(&format!("mailto:{dest_url}"), &title)
                } else {
                    link(&dest_url, &title)
                };
                links.push(tag.is_some());
                match tag {
                    Some(tag) => Event::InlineHtml(tag.into()),
                    None => continue,
                }
            }
            Event::End(TagEnd::Link) => match links.pop() {
                Some(true) => Event::InlineHtml("</a>".into()),
                _ => continue,
            },
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let alt = alt_text(&mut parser);
                match image(&dest_url, &title, &alt) {
                    Some(tag) => Event::InlineHtml(tag.into()),
                    None => Event::Text(alt.into()),
                }
            }
            other => other,
        };
        events.push(event);
    }
    let mut out = String::with_capacity(text.len() * 3 / 2);
    pulldown_cmark::html::push_html(&mut out, events.into_iter());
    out
}

/// `text`'s events, with each heading that ends in a written `{#id}`
/// given that id and its content without it.
///
/// `pulldown-cmark`'s heading attributes take any `{…}` that ends a
/// heading and drop it from the text: `{.class}` becomes a class,
/// `{key=value}` an attribute, `{#a b}` the id `a` and an attribute `b`,
/// and `{}` nothing at all, with what was written lost. So the text is
/// parsed without them, which keeps every brace as written, and parsed
/// again with them only to find the headings whose braces are exactly
/// `#` and an id; those headings take their content from the second
/// parse. The extension changes nothing but a heading's end, so a
/// heading starts at the same place in both.
///
/// A repeated id stays on the first heading, and the later ones lose
/// the braces but get no id.
fn with_written_ids(text: &str) -> Vec<Event<'_>> {
    let mut written = find_written_ids(text);
    let mut used = HashSet::new();
    let mut events = Vec::new();
    let mut plain = Parser::new_ext(text, options()).into_offset_iter();
    while let Some((event, range)) = plain.next() {
        if let Event::Start(Tag::Heading { level, .. }) = event
            && let Some((id, content)) = written.remove(&range.start)
        {
            plain
                .by_ref()
                .find(|(inner, _)| matches!(inner, Event::End(TagEnd::Heading(_))));
            let id = used.insert(id.clone()).then_some(id);
            events.push(Event::Start(Tag::Heading {
                level,
                id,
                classes: Vec::new(),
                attrs: Vec::new(),
            }));
            events.extend(content);
            events.push(Event::End(TagEnd::Heading(level)));
        } else {
            events.push(event);
        }
    }
    events
}

/// The headings that end in `{#id}`, by where each starts in `text`:
/// the id, and the heading's content without it.
fn find_written_ids(text: &str) -> HashMap<usize, (CowStr<'_>, Vec<Event<'_>>)> {
    let mut found = HashMap::new();
    if !text.contains("{#") {
        return found;
    }
    let mut parser =
        Parser::new_ext(text, options() | Options::ENABLE_HEADING_ATTRIBUTES).into_offset_iter();
    while let Some((event, range)) = parser.next() {
        let Event::Start(Tag::Heading {
            id: Some(id),
            classes,
            attrs,
            ..
        }) = event
        else {
            continue;
        };
        let mut content = Vec::new();
        // Where the content ends, so the braces come next.
        let mut end = None;
        for (inner, at) in parser.by_ref() {
            if matches!(inner, Event::End(TagEnd::Heading(_))) {
                break;
            }
            end = end.max(Some(at.end));
            content.push(inner);
        }
        // An empty heading (`# {#top}`) has its braces after the `#`s.
        let braces = match end {
            Some(end) => &text[end..range.end],
            None => text[range.clone()].trim_start_matches([' ', '\t', '#']),
        };
        let written = braces
            .trim_start_matches([' ', '\t'])
            .strip_prefix("{#")
            .and_then(|rest| rest.split_once('}'))
            .map(|(written, _)| written);
        if classes.is_empty() && attrs.is_empty() && written == Some(&*id) && is_id(&id) {
            found.insert(range.start, (id, content));
        }
    }
    found
}

/// Whether a written id can be one: ASCII letters, digits, `-` and `_`.
fn is_id(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// `level` moved down by `top - 1`, never past `<h6>`.
fn shifted(level: HeadingLevel, top: usize) -> HeadingLevel {
    let level = (level as usize + top - 1).min(6);
    HeadingLevel::try_from(level).unwrap_or(HeadingLevel::H6)
}

/// Whether a fence's language can be a class as it is.
fn is_language(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'))
}

/// The `<a>` for a link, or `None` when its URL is refused.
fn link(url: &str, title: &str) -> Option<String> {
    let mut tag = String::from("<a href=\"");
    skate_html::escape(Context::UrlWhole, url, &mut tag)?;
    tag.push('"');
    push_title(title, &mut tag);
    tag.push('>');
    Some(tag)
}

/// The `<img>` for an image, or `None` when its URL isn't `https` or
/// relative.
fn image(url: &str, title: &str, alt: &str) -> Option<String> {
    if skate_html::url_scheme(url).is_some_and(|scheme| scheme != "https") {
        return None;
    }
    let mut tag = String::from("<img src=\"");
    skate_html::escape(Context::UrlWhole, url, &mut tag)?;
    tag.push_str("\" alt=\"");
    skate_html::escape_text(alt, &mut tag);
    tag.push('"');
    push_title(title, &mut tag);
    tag.push_str(" loading=\"lazy\" />");
    Some(tag)
}

fn push_title(title: &str, tag: &mut String) {
    if !title.is_empty() {
        tag.push_str(" title=\"");
        skate_html::escape_text(title, tag);
        tag.push('"');
    }
}

/// An image's description as plain text, up to its end: the text of
/// everything inside it, an image in it included.
fn alt_text<'a>(parser: &mut impl Iterator<Item = Event<'a>>) -> String {
    let mut alt = String::new();
    let mut depth = 1;
    for event in parser.by_ref() {
        match event {
            Event::Start(Tag::Image { .. }) => depth += 1,
            Event::End(TagEnd::Image) => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                alt.push_str(&text)
            }
            Event::SoftBreak | Event::HardBreak => alt.push(' '),
            _ => {}
        }
    }
    alt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn renders(markdown: &str, html: &str) {
        assert_eq!(render(markdown, 1), html, "{markdown:?}");
    }

    /// Every construct the std promises, written out element by element.
    #[test]
    fn a_document_renders_element_by_element() {
        let markdown = "\
# Notes

Some *emphasis*, **strong** and ~~struck~~ text, with [a link](https://example.com/a?b=1&c=2).

- one
- [x] done
- [ ] to do

```rust
let x = 1 < 2;
```

| Name | Count |
| :--- | ----: |
| a & b | 2 |
";
        let html = "\
<h1>Notes</h1>
<p>Some <em>emphasis</em>, <strong>strong</strong> and <del>struck</del> text, with <a href=\"https://example.com/a?b=1&amp;c=2\">a link</a>.</p>
<ul>
<li>one</li>
<li><input disabled=\"\" type=\"checkbox\" checked=\"\"/>
done</li>
<li><input disabled=\"\" type=\"checkbox\"/>
to do</li>
</ul>
<pre><code class=\"language-rust\">let x = 1 &lt; 2;
</code></pre>
<table><thead><tr><th style=\"text-align: left\">Name</th><th style=\"text-align: right\">Count</th></tr></thead><tbody>
<tr><td style=\"text-align: left\">a &amp; b</td><td style=\"text-align: right\">2</td></tr>
</tbody></table>
";
        renders(markdown, html);
    }

    #[test]
    fn top_heading_moves_every_level_and_stops_at_h6() {
        let markdown = "# a\n\n## b\n\n##### e\n\n###### f\n";
        assert_eq!(
            render(markdown, 1),
            "<h1>a</h1>\n<h2>b</h2>\n<h5>e</h5>\n<h6>f</h6>\n"
        );
        assert_eq!(
            render(markdown, 2),
            "<h2>a</h2>\n<h3>b</h3>\n<h6>e</h6>\n<h6>f</h6>\n"
        );
        assert_eq!(render("Title\n=====\n", 6), "<h6>Title</h6>\n");
        // No generated `id`, even where the text would make one.
        assert_eq!(render("# Install it\n", 2), "<h2>Install it</h2>\n");
        // A written one moves with its heading.
        assert_eq!(
            render("# Install it {#install}\n", 2),
            "<h2 id=\"install\">Install it</h2>\n"
        );
    }

    #[test]
    fn a_written_id_ends_a_heading() {
        renders(
            "## Field defaults {#field-defaults}\n",
            "<h2 id=\"field-defaults\">Field defaults</h2>\n",
        );
        renders(
            "## *Snake* case {#snake_case-2}\n",
            "<h2 id=\"snake_case-2\"><em>Snake</em> case</h2>\n",
        );
        renders("Setext {#set}\n===\n", "<h1 id=\"set\">Setext</h1>\n");
        renders(
            "Two\nlines {#two}\n---\n",
            "<h2 id=\"two\">Two\nlines</h2>\n",
        );
        renders(
            "> ## Quoted {#q}\n",
            "<blockquote>\n<h2 id=\"q\">Quoted</h2>\n</blockquote>\n",
        );
        renders("# {#empty}\n", "<h1 id=\"empty\"></h1>\n");
        // Only at the very end: a closing `##` after it, or a paragraph.
        renders("## Closed {#x} ##\n", "<h2>Closed {#x}</h2>\n");
        renders("Text {#p}\n", "<p>Text {#p}</p>\n");
    }

    #[test]
    fn braces_that_are_not_one_id_stay_as_text() {
        for block in [
            "{#a b}",
            "{.class}",
            "{#x .y}",
            "{key=value}",
            "{}",
            "{ #x }",
            "{#x #y}",
            "{#}",
            "{#café}",
            "{#a.b}",
        ] {
            renders(&format!("## A {block}\n"), &format!("<h2>A {block}</h2>\n"));
        }
        // As written, Markdown in it included, as without the braces.
        renders("## A  {&amp; *b*}\n", "<h2>A  {&amp; <em>b</em>}</h2>\n");
        // Raw HTML in a heading is text, with or without an id.
        renders(
            "## <b>Bold</b> {#bold}\n",
            "<h2 id=\"bold\">&lt;b&gt;Bold&lt;/b&gt;</h2>\n",
        );
        renders("## A {#x onclick=go()}\n", "<h2>A {#x onclick=go()}</h2>\n");
    }

    #[test]
    fn a_repeated_id_is_kept_on_the_first_heading() {
        renders(
            "# One {#same}\n\n# Two {#same}\n\n# Three {#other}\n",
            "<h1 id=\"same\">One</h1>\n<h1>Two</h1>\n<h1 id=\"other\">Three</h1>\n",
        );
    }

    #[test]
    fn raw_html_is_shown_as_text() {
        renders(
            "<script>alert(1)</script>\n",
            "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>\n",
        );
        renders(
            "A <img src=x onerror=alert(1)> here\n",
            "<p>A &lt;img src=x onerror=alert(1)&gt; here</p>\n",
        );
        // A block that goes on for lines stays one paragraph of text.
        renders(
            "<div onclick=\"go()\">\n*hi*\n</div>\n",
            "<p>&lt;div onclick=\"go()\"&gt;\n*hi*\n&lt;/div&gt;</p>\n",
        );
        // Its neighbours: `<` that isn't a tag, and an image Markdown wrote.
        renders("1 < 2 and 3 > 2\n", "<p>1 &lt; 2 and 3 &gt; 2</p>\n");
        renders(
            "![x](https://example.com/x.png)\n",
            "<p><img src=\"https://example.com/x.png\" alt=\"x\" loading=\"lazy\" /></p>\n",
        );
    }

    #[test]
    fn a_link_to_a_refused_scheme_is_its_text() {
        renders("[x](javascript:alert(1))\n", "<p>x</p>\n");
        renders("[x](JaVaScRiPt:alert(1))\n", "<p>x</p>\n");
        renders(
            "[x](data:text/html,<script>alert(1)</script>)\n",
            "<p>x</p>\n",
        );
        renders("<javascript:alert(1)>\n", "<p>javascript:alert(1)</p>\n");
        // The parser decodes the entity, so the check sees `javascript:`.
        renders("[x](&#106;avascript:alert(1))\n", "<p>x</p>\n");
        // What a refused link held is still rendered, without the `<a>`.
        renders("[*x*](javascript:alert(1)) y\n", "<p><em>x</em> y</p>\n");

        renders(
            "[x](https://example.com)\n",
            "<p><a href=\"https://example.com\">x</a></p>\n",
        );
        renders(
            "[x](&#104;ttps://example.com)\n",
            "<p><a href=\"https://example.com\">x</a></p>\n",
        );
        renders(
            "<https://example.com>\n",
            "<p><a href=\"https://example.com\">https://example.com</a></p>\n",
        );
        renders(
            "<someone@example.com>\n",
            "<p><a href=\"mailto:someone@example.com\">someone@example.com</a></p>\n",
        );
        renders(
            "[x](</docs/a b.md>)\n",
            "<p><a href=\"/docs/a%20b.md\">x</a></p>\n",
        );
        renders("[x](tel:+1-555)\n", "<p><a href=\"tel:+1-555\">x</a></p>\n");
    }

    #[test]
    fn a_title_is_escaped_in_its_attribute() {
        renders(
            "[x](https://example.com \"say \\\"hi\\\" & go\")\n",
            "<p><a href=\"https://example.com\" title=\"say &#34;hi&#34; &amp; go\">x</a></p>\n",
        );
        renders(
            "[x](https://example.com 'it\"s')\n",
            "<p><a href=\"https://example.com\" title=\"it&#34;s\">x</a></p>\n",
        );
    }

    #[test]
    fn an_image_loads_only_from_https_or_a_relative_url() {
        renders(
            "![a cat](cat.png \"Tom\")\n",
            "<p><img src=\"cat.png\" alt=\"a cat\" title=\"Tom\" loading=\"lazy\" /></p>\n",
        );
        renders("![a cat](http://example.com/cat.png)\n", "<p>a cat</p>\n");
        renders("![a cat](javascript:alert(1))\n", "<p>a cat</p>\n");
        renders(
            "![a \"cat\"](data:image/png;base64,AAAA)\n",
            "<p>a \"cat\"</p>\n",
        );
        renders(
            "![a \"cat\" & *dog*](/pets.png)\n",
            "<p><img src=\"/pets.png\" alt=\"a &#34;cat&#34; &amp; dog\" loading=\"lazy\" /></p>\n",
        );
    }

    #[test]
    fn a_code_block_keeps_only_a_plain_language() {
        renders(
            "```\"><script>alert(1)</script>\nx\n```\n",
            "<pre><code>x\n</code></pre>\n",
        );
        renders(
            "```rust\nx\n```\n",
            "<pre><code class=\"language-rust\">x\n</code></pre>\n",
        );
        renders(
            "``` c++ {.numbered}\nx\n```\n",
            "<pre><code class=\"language-c++\">x\n</code></pre>\n",
        );
        renders("```\nx\n```\n", "<pre><code>x\n</code></pre>\n");
    }

    #[test]
    fn an_ampersand_is_escaped_once() {
        renders(
            "Tom & Jerry, Tom &amp; Jerry, `a && b`\n",
            "<p>Tom &amp; Jerry, Tom &amp; Jerry, <code>a &amp;&amp; b</code></p>\n",
        );
    }

    /// CommonMark's own examples, from `tests/commonmark/spec-0.31.2.json`
    /// (spec.commonmark.org, CC BY-SA 4.0). Each must come out as the
    /// spec writes it, except those listed below, which differ on
    /// purpose. Three differences in form are evened out first, since
    /// each is the same HTML to a browser: `"` written as `&quot;`,
    /// `&#34;` or itself in text; `<img … />` against `<img …>`; and the
    /// `loading="lazy"` every image has here. Whatever an example gives,
    /// it holds no element or attribute the writer doesn't make.
    #[test]
    fn commonmark_examples_render_as_the_spec_writes_them() {
        // Raw HTML, which is shown here and kept by the spec: every
        // example of an HTML block, and these inline. (The rest of the
        // "Raw HTML" section is text that isn't a tag, shown by both.)
        const RAW_HTML: &[u64] = &[
            21, 31, 201, 308, 309, 344, 475, 476, 477, 491, 494, 524, 536, 613, 614, 615, 616, 617,
            623, 625, 626, 627, 628, 629, 630, 631, 642, 643,
        ];
        const RAW_HTML_SECTIONS: &[&str] = &["HTML blocks"];
        // A fence language that isn't letters, digits, `+` and `-`
        // (`föö`, `;`), so no class.
        const LANGUAGE_DROPPED: &[u64] = &[34, 144];
        // An autolink with a scheme a URL hole refuses (`irc:`,
        // `localhost:`, made-up ones), so its text alone.
        const SCHEME_REFUSED: &[u64] = &[596, 598, 599, 601];
        // `[` and `]` left as they are in a URL, as a URL hole writes
        // them, where the spec percent-encodes them: the same address.
        const BRACKETS_KEPT: &[u64] = &[526, 538, 603];

        let spec: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/commonmark/spec-0.31.2.json")).unwrap();
        assert_eq!(spec.len(), 652);
        let even = |html: &str| {
            html.replace(" loading=\"lazy\"", "")
                .replace("&quot;", "\"")
                .replace("&#34;", "\"")
                .replace(" />", ">")
        };
        let mut unexpected = Vec::new();
        for case in &spec {
            let number = case["example"].as_u64().unwrap();
            let section = case["section"].as_str().unwrap();
            let markdown = case["markdown"].as_str().unwrap();
            let got = render(markdown, 1);
            assert_only_our_markup(&got, number);
            let same = even(&got) == even(case["html"].as_str().unwrap());
            let listed = RAW_HTML.contains(&number)
                || RAW_HTML_SECTIONS.contains(&section)
                || LANGUAGE_DROPPED.contains(&number)
                || SCHEME_REFUSED.contains(&number)
                || BRACKETS_KEPT.contains(&number);
            if same == listed {
                let what = if same {
                    "is listed as differing, and doesn't"
                } else {
                    "differs"
                };
                unexpected.push(format!(
                    "example {number} ({section}) {what}: {markdown:?} gave {got:?}"
                ));
            }
        }
        assert!(unexpected.is_empty(), "{}", unexpected.join("\n"));
    }

    /// That `html` holds only the elements and attributes the writer
    /// makes, so nothing in the text became markup. All text is
    /// escaped, so every `<` starts a tag of ours, and every attribute
    /// value is quoted with no `"` inside.
    #[track_caller]
    fn assert_only_our_markup(html: &str, example: u64) {
        const ELEMENTS: &[&str] = &[
            "a",
            "blockquote",
            "br",
            "code",
            "del",
            "em",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "hr",
            "img",
            "input",
            "li",
            "ol",
            "p",
            "pre",
            "strong",
            "table",
            "tbody",
            "td",
            "th",
            "thead",
            "tr",
            "ul",
        ];
        const ATTRIBUTES: &[&str] = &[
            "alt", "checked", "class", "disabled", "href", "loading", "src", "start", "style",
            "title", "type",
        ];
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            let tag = &rest[at + 1..];
            let end = tag
                .find('>')
                .unwrap_or_else(|| panic!("example {example}: a tag left open in {html:?}"));
            let inner = tag[..end].trim_start_matches('/').trim_end_matches('/');
            let (name, mut attributes) = inner.split_once(' ').unwrap_or((inner, ""));
            assert!(
                ELEMENTS.contains(&name),
                "example {example}: <{name}> in {html:?}"
            );
            while let Some((attribute, value)) = attributes.trim_start().split_once("=\"") {
                assert!(
                    ATTRIBUTES.contains(&attribute),
                    "example {example}: {attribute} in {html:?}"
                );
                let close = value
                    .find('"')
                    .unwrap_or_else(|| panic!("example {example}: an unclosed value in {html:?}"));
                attributes = &value[close + 1..];
            }
            assert!(
                attributes.trim().is_empty(),
                "example {example}: {attributes:?} in {html:?}"
            );
            rest = &tag[end..];
        }
    }
}
