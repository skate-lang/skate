//! The parser on templates written with `{}` for each hole (other braces
//! are text), shown as the output items and errors.

use skate_html::{HtmlError, Item, Loc, Segment, parse};
use std::fmt::Write;

/// A hole's place in a template written as one string, and the strings
/// its type says it can be (none for any value).
type Written = (std::ops::Range<usize>, Vec<String>);

/// Where the holes are in a template written as one string: `{}` is a
/// hole, and `{=a|b}` a hole whose type says it is `'a'` or `'b'`.
fn holes(template: &str) -> Vec<Written> {
    let mut out: Vec<Written> = Vec::new();
    let mut from = 0;
    while let Some(at) = template[from..].find('{').map(|at| from + at) {
        let rest = &template[at..];
        from = at + 1;
        if rest.starts_with("{}") {
            out.push((at..at + 2, Vec::new()));
            from = at + 2;
        } else if let Some(listed) = rest.strip_prefix("{=")
            && let Some(end) = listed.find('}')
        {
            let strings = listed[..end].split('|').map(str::to_string).collect();
            out.push((at..at + 3 + end, strings));
            from = at + 3 + end;
        }
    }
    out
}

/// Splits a template's holes out (see [`holes`]).
fn segments<'a>(template: &'a str, holes: &'a [Written]) -> Vec<Segment<'a>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (range, strings) in holes {
        out.push(Segment::Text(&template[from..range.start]));
        out.push(if strings.is_empty() {
            Segment::Hole
        } else {
            Segment::OneOf(strings)
        });
        from = range.end;
    }
    out.push(Segment::Text(&template[from..]));
    out
}

fn show(template: &str) -> String {
    let holes = holes(template);
    let segments = segments(template, &holes);
    let parsed = parse(&segments);
    let mut out = String::new();
    for item in &parsed.items {
        match item {
            Item::Markup(text) => writeln!(out, "markup {text:?}").unwrap(),
            Item::Hole(hole) => {
                write!(
                    out,
                    "hole {} {:?} in <{}>",
                    hole.segment, hole.context, hole.element
                )
                .unwrap();
                if let Some(attribute) = &hole.attribute {
                    write!(out, " {attribute}").unwrap();
                }
                if let Some(whole) = &hole.whole {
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
        Segment::Hole | Segment::OneOf(_) => format!("hole {}", loc.segment),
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
    if let Some(fix) = &error.fix {
        writeln!(out, "  fix: {}", fix.message).unwrap();
        for (loc, text) in &fix.edits {
            writeln!(out, "    {}@{:?} -> {text:?}", loc.segment, loc.range).unwrap();
        }
    }
}

fn ok(template: &str) -> String {
    let shown = show(template);
    assert!(!shown.contains("error["), "{template}\n{shown}");
    shown
}

fn err(template: &str) -> String {
    let shown = show(template);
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
        "<br><br /><hr><img src=\"{}\" alt=\"{}\"><input disabled><wbr/>",
        "<input type=checkbox checked value='{}' name=\"x\" data-empty=\"\">",
        "<button disabled=\"{}\" class=\"btn {}\">Go</button>",
        "<a href=\"{}\">x</a><a href=\"{}?page=2\">y</a><a href=\"/search?q={}&amp;p={}\">z</a>",
        "<a href=\"https://{}/x/{}{}\">x</a><a href=\"mailto:{}\">m</a><a href=\"#{}\">f</a>",
        // URL attributes by the HTML standard's names, on the elements
        // that define them; `data-*` and every other name is text.
        "<form action=\"{}\"><button formaction=\"{}\">x</button></form><object data=\"{}\"></object>",
        "<video poster=\"{}\"></video><q cite=\"{}\">x</q><my-player src=\"{}\"></my-player>",
        "<div data-avatar-url=\"{}\" data-id=\"{}\" data-action=\"{}\" data-icon=\"{}\"></div>",
        "<my-button action=\"{}\" data=\"{}\"></my-button><a :href=\"{}\">x</a>",
        "<title>{} | Site</title><textarea name=\"bio\">{}</textarea>",
        "<textarea><b>not a tag</b> {}</textarea>",
        "<script>if (a < b && c) { x('</div>'); } <!-- </script>",
        "<style>p > a { color: red; }</style>",
        "<!-- a comment --><!doctype html><!DOCTYPE html>",
        "<p>${}, $19.99, a > b</p>",
        "<div style=\"{color: red}\"></div>",
        "<svg viewBox=\"0 0 1 1\"><linearGradient id=\"g\"/><use xlink:href=\"{}\"/><path d=\"M0\" /></svg>",
        "<math><mi>x</mi><mspace /></math>",
        // SVG's `<title>` and `<desc>` hold text; under `<foreignObject>`
        // (and MathML's `<mtext>`) it's HTML again, where `<script>` is
        // raw text.
        "<svg><title>{}</title><desc>{}</desc></svg>",
        "<svg><foreignObject><script>if (a < b) x('</div>');</script><p>{}</p></foreignObject></svg>",
        "<math><mtext><style>p > a { color: red; }</style></mtext><mtext><mglyph /></mtext></math>",
        "<p>{}{}</p>{}",
        "<my-element some.attr=\"1\"></my-element>",
        "<p\n  class=\"a\"\n  id=\"{}\"\n>text</p >",
        // A fixed allowed scheme, or none, before a hole; a scheme-like
        // word in an attribute that isn't a URL; a first hole whose `:`
        // comes after a `/` or `?`.
        "<a href=\"mailto:{}?subject={}\">m</a><a href=\"TEL:{}\">t</a>",
        "<a href=\"/go?to=javascript:{}\">x</a>",
        "<p title=\"Note: {}\" data-icon=\"mdi:{}\"></p>",
        "<a href=\"{}/a:{}\">x</a><a href=\"{}?q=a:{}\">y</a>",
        // A `<meta content>` hole, with a `name` from the safe list
        // written before or after it, in any case.
        "<meta name=\"description\" content=\"{}\">",
        "<meta content=\"By {}\" name=\"Author\">",
        "<meta name=\"keywords\" content=\"{}, {}\">",
        // A `<meta name>` hole whose type allows only names from the safe
        // list, in any case, and then a `content` hole too.
        "<meta name=\"{=description|author|keywords}\" content=\"{}\">",
        "<meta content=\"{}\" name=\"{=Keywords}\">",
        "<meta name=\"{=author}\" content=\"Ada\">",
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
        // E0623
        "<br></br>",
        // E0624
        "<div />",
        // E0625
        "<UserCard user=\"{}\"></UserCard>",
        // E0626
        "<DIV>x</DIV>",
        "<div>x</DIV>",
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
        // E0632
        "<p class={}></p>",
        "<p class=btn-{}></p>",
        // E0633
        "<{}>x</{}>",
        "<div{}></div>",
        // E0634
        "<input {}>",
        "<div data-{}=\"x\"></div>",
        // E0635, E0636
        "<script>let x = {};</script>",
        "<style>p { color: {}; }</style>",
        // In SVG and MathML too, where their text is decoded, at any
        // depth; and in HTML's raw text under `<foreignObject>`.
        "<svg><script>var a = \"{}\";</script></svg>",
        "<svg><style>.a { fill: {} }</style></svg>",
        "<svg><script><tspan>{}</tspan></script></svg>",
        "<math><mtext><svg><style>{}</style></svg></mtext></math>",
        "<svg><foreignObject><script>go({})</script></foreignObject></svg>",
        // E0624 under `<foreignObject>`, which is HTML again.
        "<svg><foreignObject><div /></foreignObject></svg>",
        // E0637, E0638
        "<button onclick=\"go({})\">x</button>",
        "<p style=\"color: {}\"></p>",
        // E0639
        "<!-- {} -->",
        "<!doctype {}>",
        // E0640, E0641, E0642
        "<img srcset=\"{} 2x\">",
        "<link rel=\"preload\" as=\"image\" imagesrcset=\"{} 2x\">",
        "<a ping=\"{}\">x</a>",
        "<iframe srcdoc=\"{}\"></iframe>",
        "<meta http-equiv=\"{}\">",
        "<script type=\"{}\"></script>",
        "<meta name=\"{}\" content=\"x\">",
        "<meta name=\"robots\" content=\"{}\">",
        "<meta content=\"{}\">",
        "<meta name=\"{}\" content=\"{}\">",
        "<meta name=\"description\" http-equiv=\"refresh\" content=\"{}\">",
        // A `<meta name>` hole whose type allows a name off the safe
        // list, is part of the value, or brings `http-equiv`.
        "<meta name=\"{=description|robots}\" content=\"{}\">",
        "<meta name=\"{=robots|description|referrer|viewport}\">",
        "<meta name=\"x-{=author}\" content=\"{}\">",
        "<meta name=\"{=description}\" http-equiv=\"refresh\" content=\"{}\">",
        // Elsewhere it's any hole.
        "<script type=\"{=module}\"></script>",
        // E0643
        "<a href=\"java{}\">x</a>",
        "<a href=\" {}\">x</a>",
        "<a href=\"{}{}\">x</a>",
        "<a href=\"{}-{}\">x</a>",
        // A first hole and a `:` could make a scheme.
        "<a href=\"{}:{}\">x</a>",
        "<a href=\"{}x:{}/{}\">x</a>",
        // E0649: a hole after a fixed scheme a hole can't be in, in any
        // case, after the spaces and controls a browser strips.
        "<a href=\"javascript:greet('{}')\">x</a>",
        "<a href=\" \u{1}JavaScript:go({}, {})\">x</a>",
        "<a href=\"java\tscript:{}\">x</a>",
        "<iframe src=\"data:text/html,{}\"></iframe>",
        "<a href=\"ftp://files.example/{}\">x</a>",
        // `javascript:` in any attribute, a URL or not.
        "<div data-run=\"javascript:{}\"></div>",
        "<svg><set attributeName=\"href\" to=\"vbscript:{}\"/></svg>",
        // E0646
        "<svg><![CDATA[x]]></svg>",
        // E0647
        "<div class=\"a\"",
        "<p>x</p",
        // E0648
        "<div \"x\"></div>",
        "<a href=>x</a>",
        "<a href=a\"b>x</a>",
    ];
    let mut out = String::new();
    for case in cases {
        writeln!(out, "=== {case}").unwrap();
        out.push_str(&err(case));
    }
    insta::assert_snapshot!(out);
}
