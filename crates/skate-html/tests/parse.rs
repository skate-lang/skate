//! The parser on templates written with `{}` for each interpolation (other
//! braces are text), shown as the output items and errors: HTML's, XML's,
//! and the core both grammars share, run against each.

use skate_html::{Context, Grammar, HtmlError, Item, Loc, Resource, Segment, parse};
use std::fmt::Write;

/// Splits `{}` interpolations and `{$}` placeholders out of a template
/// written as one string. Each is named `{value}` or `{$value}`, as an
/// error quotes it.
fn segments(template: &str) -> Vec<Segment<'_>> {
    let mut out = Vec::new();
    let mut rest = template;
    loop {
        let next = [rest.find("{}"), rest.find("{$}")]
            .into_iter()
            .flatten()
            .min();
        let Some(at) = next else { break };
        out.push(Segment::Text(&rest[..at]));
        if rest[at..].starts_with("{$}") {
            out.push(Segment::Placeholder("{$value}"));
            rest = &rest[at + 3..];
        } else {
            out.push(Segment::Interpolation("{value}"));
            rest = &rest[at + 2..];
        }
    }
    out.push(Segment::Text(rest));
    out
}

fn show_in(template: &str, grammar: Grammar) -> String {
    let segments = segments(template);
    let parsed = parse(&segments, grammar);
    let mut out = String::new();
    for item in &parsed.items {
        match item {
            Item::Markup(text) => writeln!(out, "markup {text:?}").unwrap(),
            Item::Interpolation(interpolation) => {
                write!(
                    out,
                    "interpolation {} {:?} in <{}>",
                    interpolation.segment, interpolation.context, interpolation.element
                )
                .unwrap();
                if let Some(attribute) = &interpolation.attribute {
                    write!(out, " {attribute}").unwrap();
                }
                if interpolation.resource != Resource::No {
                    write!(out, " resource {:?}", interpolation.resource).unwrap();
                }
                if let Some(whole) = &interpolation.whole {
                    write!(
                        out,
                        " whole {:?} {:?} {:?}",
                        whole.open, whole.bare, whole.close
                    )
                    .unwrap();
                }
                out.push('\n');
            }
        }
    }
    for error in &parsed.errors {
        show_error(&segments, error, &mut out);
    }
    out
}

fn place(segments: &[Segment<'_>], loc: &Loc) -> String {
    match segments[loc.segment] {
        Segment::Text(text) => format!("{:?}", &text[loc.range.clone()]),
        Segment::Interpolation(_) => format!("interpolation {}", loc.segment),
        Segment::Placeholder(_) => format!("placeholder {}", loc.segment),
    }
}

fn show_error(segments: &[Segment<'_>], error: &HtmlError, out: &mut String) {
    writeln!(out, "error[{}]: {}", error.code, error.message).unwrap();
    writeln!(
        out,
        "  at {}: {}",
        place(segments, &error.primary),
        error.label
    )
    .unwrap();
    for (loc, label) in &error.secondary {
        writeln!(out, "  also {}: {label}", place(segments, loc)).unwrap();
    }
    for note in &error.notes {
        writeln!(out, "  note: {note}").unwrap();
    }
    for help in &error.helps {
        writeln!(out, "  help: {help}").unwrap();
    }
    if let Some(help) = &error.data_help {
        writeln!(
            out,
            "  data help: tag {}..{}, insert before {}, attributes {:?}",
            place(segments, &help.tag.0),
            place(segments, &help.tag.1),
            place(segments, &help.insert),
            help.attributes
        )
        .unwrap();
        for read in &help.reads {
            let replace = match &read.replace {
                Some((from, to)) => format!("{}..{}", place(segments, from), place(segments, to)),
                None => "nothing".into(),
            };
            writeln!(
                out,
                "    interpolation {} read from {}, replacing {replace}",
                read.interpolation, read.dataset
            )
            .unwrap();
        }
        for prefix in &help.script_prefixes {
            writeln!(out, "    `js:` before {}", place(segments, prefix)).unwrap();
        }
    }
    if let Some(fix) = &error.fix {
        writeln!(out, "  fix: {}", fix.message).unwrap();
        for (loc, text) in &fix.edits {
            writeln!(out, "    {}@{:?} -> {text:?}", loc.segment, loc.range).unwrap();
        }
    }
}

fn ok(template: &str) -> String {
    ok_in(template, Grammar::Html)
}

fn err(template: &str) -> String {
    err_in(template, Grammar::Html)
}

fn ok_in(template: &str, grammar: Grammar) -> String {
    let shown = show_in(template, grammar);
    assert!(!shown.contains("error["), "{template}\n{shown}");
    shown
}

fn err_in(template: &str, grammar: Grammar) -> String {
    let shown = show_in(template, grammar);
    assert!(shown.contains("error["), "{template}\n{shown}");
    shown
}

#[test]
fn accepted() {
    let cases = [
        "<li>{}</li>",
        "plain text, no tags",
        "<p>one</p><p>two</p> and text",
        "<ul><li><a href=\"/users/{}\">{}</a></li></ul>",
        "<br /><br/><hr /><img src=\"{}\" alt=\"{}\" /><input disabled /><wbr/>",
        "<input type=\"checkbox\" checked value='{}' name=\"x\" data-empty=\"\" />",
        "<button disabled=\"{}\" class=\"btn {}\">Go</button>",
        "<a href=\"{}\">x</a><a href=\"{}?page=2\">y</a><a href=\"/search?q={}&amp;p={}\">z</a>",
        "<a href=\"https://{}/x/{}{}\">x</a><a href=\"mailto:{}\">m</a><a href=\"#{}\">f</a>",
        // URL attributes by the HTML standard's names, on the elements
        // that define them; `data-*` and every other name is text.
        "<form action=\"{}\"><button formaction=\"{}\">x</button></form><object data=\"{}\"></object>",
        // A `<link>` loads its `href` unless every word of a fixed `rel`,
        // before or after it, names an address; one that can't be read
        // is assumed to load.
        "<link rel=\"canonical\" href=\"{}\" /><link href=\"{}\" rel=\"me author\" /><link rel=\"next\" href=\"/news/{}\" />",
        "<link href=\"{}\" rel=\"alternate stylesheet\" /><link rel=\"icon\" href=\"{}\" /><link rel=\"Canonical\" href=\"{}\" /><link rel=\"help\" href=\"{}\" /><link href=\"{}\" /><script src=\"{}\"></script>",
        "<video poster=\"{}\"></video><q cite=\"{}\">x</q><my-player src=\"{}\"></my-player>",
        "<div data-avatar-url=\"{}\" data-id=\"{}\" data-action=\"{}\" data-icon=\"{}\"></div>",
        "<my-button action=\"{}\" data=\"{}\"></my-button>",
        "<title>{} | Site</title><textarea name=\"bio\">{}</textarea>",
        "<textarea><b>not a tag</b> {}</textarea>",
        // A newline the browser drops goes before an interpolation that
        // starts `<pre>`, `<listing>` or `<textarea>`, so the value keeps
        // its own; not before fixed text, or an interpolation that comes
        // later.
        "<pre>{}</pre><listing>{}</listing><textarea>{}</textarea><pre>a{}</pre><svg><pre>{}</pre></svg>",
        "<script>if (a < b && c) { x('</div>'); } <!-- </script>",
        "<style>p > a { color: red; }</style>",
        "<!-- a comment --><!doctype html><!DOCTYPE html>",
        "<p>${}, $19.99, a > b</p>",
        "<div style=\"{color: red}\"></div>",
        "<svg viewBox=\"0 0 1 1\"><linearGradient id=\"g\"/><use xlink:href=\"{}\"/><path d=\"M0\" /></svg>",
        "<math><mi>x</mi><mspace /></math>",
        // SVG's and MathML's mixed-case names, as those specs spell
        // them, on their own elements.
        "<svg viewBox=\"0 0 1 1\" preserveAspectRatio=\"none\"><clipPath id=\"c\" clipPathUnits=\"x\"></clipPath><foreignObject><p>{}</p></foreignObject></svg>",
        "<math definitionURL=\"x\"><mi>x</mi></math>",
        // XML's five named references and numeric ones; a bare `&`; a
        // name a browser leaves alone in an attribute, before `=` or a
        // letter.
        "<p title=\"&quot;&apos;\">&amp; &lt; &gt; &quot; &apos; &#160; &#xA0; AT&T, R&D, a & b</p>",
        "<a href=\"/a?b=1&copy=2&notice=3\">x</a><textarea>&amp;</textarea>",
        // An SVG animation's timing is text; so are the values of a
        // `<set>` that isn't SVG's: in HTML, under `<foreignObject>`, or
        // in MathML.
        "<svg><animate attributeName=\"opacity\" values=\"0;1\" dur=\"{}\" begin=\"{}s\"/></svg>",
        "<set to=\"{}\"></set><svg><foreignObject><set to=\"{}\"></set></foreignObject></svg><math><set to=\"{}\"/></math>",
        // SVG's `<title>` and `<desc>` hold text; under `<foreignObject>`
        // (and MathML's `<mtext>`) it's HTML again, where `<script>` is
        // raw text.
        "<svg><title>{}</title><desc>{}</desc></svg>",
        "<svg><foreignObject><script>if (a < b) x('</div>');</script><p>{}</p></foreignObject></svg>",
        "<math><mtext><style>p > a { color: red; }</style></mtext><mtext><mglyph /></mtext></math>",
        "<p>{}{}</p>{}",
        "<my-element some.attr=\"1\"></my-element>",
        "<p\n  class=\"a\"\n  id=\"{}\"\n>text</p >",
        // A fixed allowed scheme, or none, before an interpolation; a
        // scheme-like word in an attribute that isn't a URL; a first
        // interpolation whose `:` comes after a `/` or `?`.
        "<a href=\"mailto:{}?subject={}\">m</a><a href=\"TEL:{}\">t</a>",
        "<a href=\"/go?to=javascript:{}\">x</a>",
        "<p title=\"Note: {}\" data-icon=\"mdi:{}\"></p>",
        "<a href=\"{}/a:{}\">x</a><a href=\"{}?q=a:{}\">y</a>",
        // A `<meta>` interpolation without `http-equiv` is any attribute's,
        // in `content` or `name`, whatever the name is.
        "<meta name=\"description\" content=\"{}\" />",
        "<meta property=\"og:title\" content=\"{} | Site\" />",
        "<meta name=\"robots\" content=\"{}\" /><meta content=\"{}\" />",
        "<meta name=\"{}\" content=\"{}\" /><meta name=\"x-{}\" content=\"x\" />",
        // An interpolation that is a JSON script's whole body, JSON's
        // whitespace around it, the type in any case and quoted or not.
        "<script type=\"application/json\">{}</script>",
        "<script type=\"Application/LD+JSON\">\n  {}\r\n\t</script>",
        "<script id=\"data\" type='application/json'>{}</script >",
        // Fixed JSON, with or without the type, needs no interpolation.
        "<script type=\"application/json\">{\"a\": 1}</script>",
        // Beside a client library's attributes: a `data-*` attribute it
        // reads; its attributes with no interpolation; names that only look
        // like its own, `data-` before anything but `hx-` included; a fixed
        // `hx-trigger`, its filters too, under either name; htmx's
        // attributes that aren't code.
        "<button data-name=\"{}\" x-on:click=\"greet($el.dataset.name)\" x-cloak>Greet</button>",
        "<div x-data=\"{ open: false }\" @click=\"open = !open\" :class=\"open && 'shown'\" hx-vals='{\"a\": 1}'></div>",
        "<svg><a xlink:title=\"{}\" x=\"{}\"></a></svg><div hxfoo=\"{}\" max=\"{}\" data-x-on=\"{}\"></div>",
        "<div data-hx=\"{}\" data-hxfoo=\"{}\" data-name=\"{}\" data-hx-get=\"/rows/{}\"></div>",
        "<div hx-get=\"/poll\" hx-trigger=\"load\"></div><div hx-trigger=\"every 1s [ready]\"></div>",
        "<div hx-trigger=\"keyup[key=='[' || key==']'] from:body\" data-hx-trigger=\"every 5s\"></div>",
        "<button data-hx-on:click=\"go()\" data-hx-on::after-request=\"done()\" data-hx-on-click=\"y()\" data-hx-vars=\"n: 1\" data-hx-vals='{\"a\": 1}' data-hx-headers='{\"X-A\": \"1\"}'>x</button>",
        "<button hx-post=\"/rows\" hx-target=\"#row-{}\" hx-swap=\"{}\" hx-confirm=\"Delete {}?\">x</button>",
    ];
    let mut out = String::new();
    for case in cases {
        writeln!(out, "=== {case}").unwrap();
        out.push_str(&ok(case));
    }
    insta::assert_snapshot!(out);
}

#[test]
fn rejected() {
    let cases = [
        // E0620
        "<p>text",
        "<div><p>text</div>",
        "<param name=\"x\">",
        "<ul><li>a",
        // E0621
        "<div><p></div></p>",
        // E0622
        "text</span>",
        // E0623, on its own and with E0655's bare start tag.
        "<br /></br>",
        "<br></br>",
        // E0624
        "<div />",
        // E0625
        "<UserCard user=\"{}\"></UserCard>",
        // E0626: element names in any case but their own, start and end
        // tags apart or together; SVG's mixed-case names in lowercase in
        // SVG, and in mixed case outside it; attribute names likewise.
        "<DIV>x</DIV>",
        "<div>x</DIV>",
        "<dIv>x</dIv>",
        "<div>x</Div>",
        "<svg><clippath></clippath><clipPath></clippath></svg>",
        "<clipPath></clipPath>",
        "<button onClick=\"go()\">x</button>",
        "<svg viewbox=\"0 0 1 1\"></svg><div viewBox=\"x\"></div>",
        "<math definitionurl=\"x\"></math>",
        // E0627
        "a < b",
        "<p>1 <= 2</p>",
        "<?xml?>",
        // E0628, E0629
        "<!-- never closed",
        "<!--> -->",
        "<!-- a <!-- b -->",
        // E0630
        "<p class=\"a\" id=\"b\" CLASS=\"c\"></p>",
        // E0631
        "<p class=\"a {} b></p>",
        // E0632: an unquoted value, fixed or with an interpolation; a
        // `"` in it takes the other quote, or a reference beside a `'`.
        "<p class=x></p>",
        "<p title=a\"b></p>",
        "<p title=a\"b'c></p>",
        "<p class={}></p>",
        "<p class=btn-{}></p>",
        // A placeholder, named as one.
        "<p class={$}></p>",
        // E0619: a named reference other than XML's five, in text, an
        // attribute value or `<title>`; an invisible character's fix is a
        // numeric reference, and one of XML's five characters its own
        // name; a name a browser reads without `;`; a name that names
        // nothing.
        "<p>a &mdash; b</p>",
        "<p>&nbsp;&shy;&acE;</p>",
        "<p title=\"&hellip;\"></p><title>&mdash;</title>",
        "<p>&AMP; &LT;</p>",
        "<p>&copy 2024, &notit;</p><a title=\"&copy\">x</a>",
        "<p>&bogus;</p>",
        // E0633
        "<{}>x</{}>",
        "<div{}></div>",
        "<{$}>x</{$}>",
        // E0634
        "<input {} />",
        "<div data-{}=\"x\"></div>",
        "<input {$} />",
        // E0635, E0636
        "<script>let x = {};</script>",
        "<style>p { color: {}; }</style>",
        "<script>let x = {$};</script>",
        "<style>p { color: {$}; }</style>",
        // In SVG and MathML too, where their text is decoded, at any
        // depth; and in HTML's raw text under `<foreignObject>`.
        "<svg><script>var a = \"{}\";</script></svg>",
        "<svg><style>.a { fill: {} }</style></svg>",
        "<svg><script><tspan>{}</tspan></script></svg>",
        "<math><mtext><svg><style>{}</style></svg></mtext></math>",
        "<svg><foreignObject><script>go({})</script></foreignObject></svg>",
        // A JSON script takes an interpolation only as its whole body: not
        // in part of it, not two, not with a type that has more around it,
        // not another type, and not in SVG.
        "<script type=\"application/json\">{\"id\": {}}</script>",
        "<script type=\"application/ld+json\">{}{}</script>",
        "<script type=\"application/json\">{} </ script></script>",
        "<script type=\" application/json\">{}</script>",
        "<script type=\"application/json; charset=utf-8\">{}</script>",
        "<script type=\"text/json\">{}</script>",
        "<script type=\"module\">{}</script>",
        "<svg><script type=\"application/json\">{}</script></svg>",
        // A placeholder in part of the body or under a longer type.
        "<script type=\"application/json\">{\"id\": {$}}</script>",
        "<script type=\"application/json; charset=utf-8\">{$}</script>",
        // E0624 under `<foreignObject>`, which is HTML again.
        "<svg><foreignObject><div /></foreignObject></svg>",
        // E0637, E0638
        "<button onclick=\"go({})\">x</button>",
        "<button onclick=\"go({$})\">x</button>",
        // E0656: Alpine's directives and their shorthands, an interpolation
        // in a string or out of one, every interpolation in a tag read in
        // the help on the first; the names in any case.
        "<button x-on:click=\"greet('{}')\">Greet</button>",
        "<button x-on:click=\"greet('{$}')\">Greet</button>",
        "<div x-data=\"{ count: {}, name: '{}' }\"></div>",
        "<a :href=\"{}\" @click.prevent=\"go('a {}')\">x</a>",
        "<p x-text=\"{}\" x-bind:title=\"`{}`\"></p>",
        "<button X-On:Click=\"greet('{}')\">x</button>",
        // A character reference hides the quotes: no rewrite.
        "<button x-on:click=\"greet(&#39;{}&#39;)\">x</button>",
        // htmx: `hx-on*` in each form, `hx-vars`, JSON in `hx-vals` and
        // `hx-headers` (code when it starts `js:` or with the
        // interpolation), and every interpolation in `hx-trigger`: in a
        // filter, at any depth, in a poll's too, and outside one, where a
        // value could start one.
        "<button hx-on:click=\"alert('{}')\" hx-on::after-request=\"done({})\" hx-on:htmx:before-request=\"x({})\" hx-on-click=\"y({})\">x</button>",
        "<div hx-vars=\"id: {}\"></div>",
        "<button hx-post=\"/like\" hx-vals='{\"id\": \"{}\"}'>Like</button>",
        "<body hx-headers='{\"X-CSRF-Token\": \"{}\"}'></body>",
        "<div hx-vals=\"{}\"></div><div hx-vals=' {}'></div><div hx-vals='js:{n: {}}'></div>",
        "<div hx-trigger=\"click[ctrlKey && {}]\"></div><div hx-trigger=\"every 1s [a[0] == {}]\"></div>",
        "<div HX-TRIGGER=\"keyup[key == '{}']\"></div>",
        "<div hx-get=\"/poll\" hx-trigger=\"every {}s\"></div><input hx-trigger=\"{} delay:{}ms\" />",
        "<div hx-trigger=\"every {}s, keyup[key == '{}']\"></div><div hx-trigger=\"click[{}]\"></div>",
        // Each of them under htmx's `data-hx-` prefix, in any case.
        "<button data-hx-on:click=\"alert('{}')\" data-hx-on::after-request=\"done({})\" data-hx-on-click=\"y({})\">x</button>",
        "<div data-hx-vars=\"id: {}\" data-hx-vals='{\"id\": \"{}\"}' data-hx-headers='{\"X-A\": \"{}\"}'></div>",
        "<div data-hx-trigger=\"every {}s\"></div><div data-hx-trigger=\"click[{}]\"></div>",
        "<button DATA-HX-ON:CLICK=\"go('{}')\">x</button>",
        "<p style=\"color: {}\"></p>",
        "<p style=\"color: {$}\"></p>",
        // E0639
        "<!-- {} -->",
        "<!-- {$} -->",
        "<!doctype {}>",
        // E0640, E0641, E0642
        "<img srcset=\"{} 2x\" />",
        "<img srcset=\"{$} 2x\" />",
        "<link rel=\"preload\" as=\"image\" imagesrcset=\"{} 2x\" />",
        "<a ping=\"{}\">x</a>",
        "<area href=\"/a\" ping=\"/track {}\" />",
        "<iframe srcdoc=\"{}\"></iframe>",
        "<meta http-equiv=\"{}\" />",
        "<script type=\"{}\"></script>",
        // `content` on a `<meta>` with `http-equiv`, before or after it,
        // in any case, whatever its `name`.
        "<meta http-equiv=\"refresh\" content=\"{}\" />",
        "<meta content=\"0; url={}\" name=\"description\" HTTP-EQUIV=\"refresh\" />",
        // SVG's animations choose an attribute and set it, `href`
        // included: every value of every one, whole or in part, at any
        // depth in SVG, the names in any case.
        "<svg><a><set attributeName=\"href\" to=\"{}\"/></a></svg>",
        "<svg><a><set attributeName=\"{}\" to=\"/home\"/></a></svg>",
        "<svg><g><a><animate attributeName=\"href\" values=\"/a;{}\" from=\"{}\" to=\"{}\" by=\"{}\"/></a></g></svg>",
        "<svg><animateMotion from=\"0,0\" to=\"{},0\"/><animatemotion values=\"{}\"/></svg>",
        "<svg><animateTransform attributename=\"transform\" by=\"{}\"/><animatetransform TO=\"{}\"/></svg>",
        "<math><mi><svg><set attributeName=\"href\" to=\"{}\"/></svg></mi></math>",
        // E0643
        "<a href=\"java{}\">x</a>",
        "<a href=\" {}\">x</a>",
        "<a href=\"{}{}\">x</a>",
        "<a href=\"{}-{}\">x</a>",
        "<a href=\"java{$}\">x</a>",
        "<a href=\"{}{$}\">x</a>",
        // A first interpolation and a `:` could make a scheme.
        "<a href=\"{}:{}\">x</a>",
        "<a href=\"{}x:{}/{}\">x</a>",
        "<a href=\"{}:{$}\">x</a>",
        "<a href=\"{$}:{}\">x</a>",
        // E0649: an interpolation after a fixed scheme an interpolation
        // can't be in, in any case, after the spaces and controls a browser
        // strips.
        "<a href=\"javascript:greet('{}')\">x</a>",
        "<a href=\"javascript:greet('{$}')\">x</a>",
        "<a href=\" \u{1}JavaScript:go({}, {})\">x</a>",
        "<a href=\"java\tscript:{}\">x</a>",
        "<iframe src=\"data:text/html,{}\"></iframe>",
        "<a href=\"ftp://files.example/{}\">x</a>",
        // `javascript:` in any attribute, a URL or not.
        "<div data-run=\"javascript:{}\"></div>",
        "<p title=\"VBScript:{}\"></p>",
        // E0646
        "<svg><![CDATA[x]]></svg>",
        // E0647
        "<div class=\"a\"",
        "<p>x</p",
        // E0655: a void element's start tag that doesn't close itself
        // (`<br />` beside it does), with attributes and a space before
        // the `>`; in SVG; in uppercase, with E0626.
        "<br /><br>",
        "<input type=\"checkbox\" checked >",
        "<svg><foreignObject><img src=\"/a.png\"></foreignObject></svg>",
        "<BR>",
        // An unquoted last value: before `/>` it takes the `/`, as in a
        // browser, so the fix quotes it; before ` />` it doesn't.
        "<input value=a/><input value=a />",
        "<input value=a>",
        // E0648
        "<div \"x\"></div>",
        "<a href=>x</a>",
    ];
    let mut out = String::new();
    for case in cases {
        writeln!(out, "=== {case}").unwrap();
        out.push_str(&err(case));
    }
    insta::assert_snapshot!(out);
}

/// The core both grammars share, XML's: each template, read as HTML and
/// as XML, gives the same markup, interpolations in the same places, and
/// the same errors with the same fixes, each with the codes written here.
/// A rule of the core changed for one grammar alone fails here.
#[test]
fn the_core_is_the_same_in_both_grammars() {
    let cases: &[(&str, &[&str])] = &[
        // Elements, text, attributes, and where interpolations go.
        ("<p>{}</p>", &[]),
        ("<ul><li class=\"a {}\" id='{}'>{} and {}</li></ul>", &[]),
        ("<p title=\"{}\">x</p>", &[]),
        ("<p>one</p><p>two</p> and text", &[]),
        ("<!-- a comment --><p>x</p>", &[]),
        ("<p>&amp; &lt; &gt; &quot; &apos; &#160; &#xA0;</p>", &[]),
        ("<p title=\"&amp;&#34;\">a &gt; b</p>", &[]),
        // E0619: a named reference other than XML's five.
        ("<p>&mdash;</p>", &["E0619"]),
        ("<p title=\"&nbsp;\">x</p>", &["E0619"]),
        ("<p>&bogus;</p>", &["E0619"]),
        // E0620, E0621, E0622: elements close in order, in the template.
        ("<p>text", &["E0620"]),
        ("<div><p>text</div>", &["E0621"]),
        ("<div><p></div></p>", &["E0621", "E0622"]),
        ("text</span>", &["E0622"]),
        // E0627: a `<` that starts nothing.
        ("<p>1 < 2</p>", &["E0627"]),
        ("<p>1 <{}</p>", &["E0633"]),
        // E0628, E0631, E0647: never finished.
        ("<p>x</p><!-- open", &["E0628"]),
        ("<p title=\"x>y", &["E0631"]),
        ("<p title=\"x\"", &["E0647"]),
        ("<p>x</p", &["E0647"]),
        // E0630: an attribute set twice.
        ("<p id=\"a\" id=\"b\">x</p>", &["E0630"]),
        // E0632: every value quoted.
        ("<p id=a>x</p>", &["E0632"]),
        ("<p id={}>x</p>", &["E0632"]),
        // E0633, E0634, E0639: an interpolation in a name or a comment.
        ("<{}>x", &["E0633"]),
        ("<p {}>y</p>", &["E0634"]),
        ("<!-- {} --><p>x</p>", &["E0639"]),
        // E0648: what a tag can't hold.
        ("<p \"x\">y</p>", &["E0648"]),
        ("<p id=>y</p>", &["E0648"]),
    ];
    for (template, codes) in cases {
        let segments = segments(template);
        let html = parse(&segments, Grammar::Html);
        let xml = parse(&segments, Grammar::Xml);
        let found: Vec<&str> = html.errors.iter().map(|e| e.code).collect();
        assert_eq!(&found, codes, "{template} as HTML");
        let found: Vec<&str> = xml.errors.iter().map(|e| e.code).collect();
        assert_eq!(&found, codes, "{template} as XML");
        for (html, xml) in html.errors.iter().zip(&xml.errors) {
            assert_eq!(
                (&html.message, &html.primary, &html.label, &html.fix),
                (&xml.message, &xml.primary, &xml.label, &xml.fix),
                "{template}"
            );
        }
        // The same markup, and each interpolation in the same place: XML's
        // contexts are HTML's text and attribute.
        let shape = |items: &[Item]| -> Vec<String> {
            items
                .iter()
                .map(|item| match item {
                    Item::Markup(text) => format!("markup {text:?}"),
                    Item::Interpolation(i) => {
                        let context = match i.context {
                            Context::XmlText => Context::Text,
                            Context::XmlAttribute => Context::Attribute,
                            other => other,
                        };
                        format!("{} {context:?} {:?} {:?}", i.segment, i.attribute, i.whole)
                    }
                })
                .collect()
        };
        assert_eq!(shape(&html.items), shape(&xml.items), "{template}");
    }
}

#[test]
fn xml_accepted() {
    let cases = [
        "<entry><title>{}</title><link href=\"{}/news/{}\" /></entry>",
        // Several elements, and text around them.
        "<a /><b></b> text {}",
        // Any element closes itself; names keep their case, and may hold
        // `-`, `.`, `_`, `:`, and letters past ASCII.
        "<Entry><br/><feed-item.x_y /><dc:creator>{}</dc:creator><名前 /></Entry>",
        // A whole value, which `null` leaves out; `xmlns` written out.
        "<feed xmlns=\"http://www.w3.org/2005/Atom\" xmlns:media=\"http://search.yahoo.com/mrss/\"><link rel=\"{}\" /></feed>",
        // No URL places, raw text, or client-library attributes: each is
        // an attribute or text like any other.
        "<script>{}</script><a href=\"{}\" onclick=\"{}\" style=\"{}\" x-on:click=\"{}\">{}</a>",
        // Comments, processing instructions, and CDATA, written as they
        // are; a `>` and `]]` in text.
        "<!-- c --><?xml-stylesheet href=\"/feed.xsl\"?><a><![CDATA[<b> & ]] ]]></a> a > b ]] c",
        // `<` and `&` in an attribute only as references.
        "<a title=\"&lt;b&gt; &amp; c\" />",
        // Whitespace in a tag is XML's own.
        "<a\n\tb=\"1\"\r\n/>",
    ];
    let mut out = String::new();
    for case in cases {
        writeln!(out, "=== {case}").unwrap();
        out.push_str(&ok_in(case, Grammar::Xml));
    }
    insta::assert_snapshot!(out);
}

#[test]
fn xml_rejected() {
    let cases = [
        // E0607
        "<p>Fish & chips</p>",
        "<a href=\"/?a=1&b=2\" />",
        "<p>&copy 2024 &#; &#x;</p>",
        // E0608
        "<p>a]]>b</p>",
        // E0609
        "<!DOCTYPE feed [<!ENTITY x \"y\">]><feed />",
        "<!doctype html><feed />",
        // E0610
        "<?xml version=\"1.0\"?><feed />",
        "<?XML version=\"1.0\"?><feed />",
        // E0611
        "<feed xmlns=\"{}\" />",
        "<feed xmlns=\"{$}\" />",
        "<feed xmlns:media=\"http://{}/mrss/\" />",
        // E0612
        "<input disabled />",
        // E0613: in text, an attribute, and as a reference.
        "<p>a\u{1}b</p><p title=\"\u{FFFE}\" />",
        "<p>&#0;&#x1F;&#xFFFF;</p>",
        // E0620: no void elements.
        "<br>",
        // E0622: names are case-sensitive.
        "<Entry></entry>",
        "<a><Entry></a>",
        // E0627: `<` in an attribute value, and `<?` with no target.
        "<a title=\"<b>\" />",
        "<p>a <? b</p>",
        // E0629: XML's comment rules.
        "<!-- a -- b --><p />",
        "<!--x---><p />",
        // E0639: an interpolation in an instruction or CDATA section.
        "<?style {}?><p><![CDATA[{}]]></p>",
        "<?style {$}?><p><![CDATA[{$}]]></p>",
        // E0647: an instruction or CDATA section never finished.
        "<p><![CDATA[x</p>",
        "<?style x",
        // E0648: an attribute's name starts with a letter or `_`.
        "<a -b=\"1\" />",
    ];
    let mut out = String::new();
    for case in cases {
        writeln!(out, "=== {case}").unwrap();
        out.push_str(&err_in(case, Grammar::Xml));
    }
    insta::assert_snapshot!(out);
}
