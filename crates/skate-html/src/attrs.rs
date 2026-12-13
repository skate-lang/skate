//! What an interpolation in an attribute's value may be: plain text, a URL,
//! or nothing at all.

use crate::Resource;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttrKind {
    /// Escaped as text.
    Plain,
    /// Scheme-checked, or percent-encoded as a URL part.
    Url,
    /// `<meta content>`: escaped as text, unless the tag has
    /// `http-equiv`. Decided once the whole tag has been read, since
    /// `http-equiv` may come after it.
    MetaContent,
    /// No interpolation allowed: why, as the error to report.
    Refused(Refusal),
    /// Read by a client library as code or JSON: no interpolation allowed.
    Library(LibraryAttr),
}

/// A client library that reads attributes of its own as code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Library {
    Alpine,
    Htmx,
}

impl Library {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Library::Alpine => "Alpine",
            Library::Htmx => "htmx",
        }
    }

    /// What reads the element's `data-*` attributes from the library's
    /// code: Alpine names the element `$el`, and htmx runs its code
    /// with the element as `this`.
    pub(crate) fn dataset(self) -> &'static str {
        match self {
            Library::Alpine => "$el.dataset",
            Library::Htmx => "this.dataset",
        }
    }
}

/// How a client library reads an attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    /// The whole value is JavaScript.
    Code,
    /// JSON, or JavaScript when it starts with `js:` or `javascript:`
    /// (`hx-vals`, `hx-headers`).
    Json,
    /// `hx-trigger`: events and timings, with JavaScript filters inside
    /// `[…]`. An interpolation outside a filter isn't code, but its value
    /// could add one, since escaping leaves `[` alone.
    Trigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LibraryAttr {
    pub(crate) library: Library,
    pub(crate) reading: Reading,
}

/// How a client library reads `attribute` (lowercase), if it reads it
/// as code: Alpine's directives (`x-*` and the shorthands `@*` and
/// `:*`), and htmx's `hx-on*`, `hx-vars`, `hx-vals`, `hx-headers` and
/// `hx-trigger`, each also under `data-`, which htmx reads exactly as
/// the `hx-*` name.
fn library_attribute(attribute: &str) -> Option<LibraryAttr> {
    let htmx = attribute
        .strip_prefix("data-")
        .filter(|name| name.starts_with("hx-"))
        .unwrap_or(attribute);
    let (library, reading) = match htmx {
        _ if attribute.starts_with("x-")
            || attribute.starts_with('@')
            || attribute.starts_with(':') =>
        {
            (Library::Alpine, Reading::Code)
        }
        _ if htmx.starts_with("hx-on") => (Library::Htmx, Reading::Code),
        "hx-vars" => (Library::Htmx, Reading::Code),
        "hx-vals" | "hx-headers" => (Library::Htmx, Reading::Json),
        "hx-trigger" => (Library::Htmx, Reading::Trigger),
        _ => return None,
    };
    Some(LibraryAttr { library, reading })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// `on*`: JavaScript.
    Handler,
    /// `style`: CSS.
    Style,
    /// `srcset`, `imagesrcset`, `ping`: lists of URLs.
    UrlList,
    /// `srcdoc`: a whole document.
    Srcdoc,
    /// `http-equiv`, `charset`, `accept-charset`: how content is read.
    Decoding,
    /// An attribute that chooses an interpreter, content type, sandbox
    /// or directive on one of the elements that load or run things.
    Interpreter,
    /// `attributeName` and the values (`to`, `from`, `by`, `values`) of
    /// an SVG animation, which can set another attribute, `href`
    /// included, to them.
    Animation,
}

/// Elements whose interpreter-choosing attributes are refused.
const LOADING_ELEMENTS: [&str; 8] = [
    "script", "style", "link", "base", "meta", "object", "embed", "iframe",
];

const INTERPRETER_ATTRIBUTES: [&str; 6] = ["type", "language", "rel", "as", "sandbox", "allow"];

/// SVG's animation elements, lowercase as the parser reads them, with
/// the names SVG gives them.
pub(crate) const ANIMATION_ELEMENTS: [(&str, &str); 4] = [
    ("set", "set"),
    ("animate", "animate"),
    ("animatemotion", "animateMotion"),
    ("animatetransform", "animateTransform"),
];

/// The attributes of an SVG animation that choose what it sets, and to
/// what.
const ANIMATION_ATTRIBUTES: [&str; 5] = ["attributename", "to", "from", "by", "values"];

/// The attributes whose value is one URL the browser loads, follows or
/// submits to, from the HTML standard's index of attributes, with SVG's
/// `xlink:href`: by name, and the elements they're URLs on. `href` and
/// `src` are URLs on any element, custom and SVG ones included. Every
/// other attribute is text, `data-*` ones included: a script reads
/// those, and only it knows what they mean.
const URL_ATTRIBUTES: [(&str, Option<&[&str]>); 8] = [
    ("href", None),
    ("src", None),
    ("xlink:href", None),
    ("action", Some(&["form"])),
    ("formaction", Some(&["button", "input"])),
    ("cite", Some(&["blockquote", "del", "ins", "q"])),
    ("data", Some(&["object"])),
    ("poster", Some(&["video"])),
];

/// The URL attributes whose resource runs as the page's own, or changes
/// where the page's other URLs lead: a script, a stylesheet or other
/// `<link>`, a plugin, a frame, the page's base. An interpolation at the
/// start of one takes a `ResourceUrl`, so a value can't choose another
/// site. SVG's `<script>` loads its script from `href` or `xlink:href`; an
/// HTML one ignores both, so they're held to the rule on every `<script>`.
const RESOURCE_ATTRIBUTES: [(&str, &str); 8] = [
    ("script", "src"),
    ("script", "href"),
    ("script", "xlink:href"),
    ("base", "href"),
    ("link", "href"),
    ("object", "data"),
    ("embed", "src"),
    ("iframe", "src"),
];

/// Whether `attribute` on `element` (lowercase) is a URL the page loads
/// as its own: where an interpolation that starts the value must be a
/// `ResourceUrl`, which can only name this site or an origin
/// `skate.toml` lists. A `<link>`'s `href` is one unless its `rel` only
/// names an address, which [`link_resource`] decides once the whole tag
/// has been read.
pub(crate) fn is_resource_attribute(element: &str, attribute: &str) -> bool {
    RESOURCE_ATTRIBUTES
        .iter()
        .any(|(e, a)| *e == element && attribute.eq_ignore_ascii_case(a))
}

/// The `rel` tokens that name an address without loading it: a `<link>`
/// with only these is a link, as `<a href>` is. (`help` and `search`
/// aren't settled, so they count as loading.)
const NAMING_RELS: [&str; 7] = [
    "canonical",
    "alternate",
    "prev",
    "next",
    "author",
    "license",
    "me",
];

/// The `rel` tokens that make a `<link>` load its `href`.
const LOADING_RELS: [&str; 8] = [
    "stylesheet",
    "preload",
    "modulepreload",
    "prefetch",
    "icon",
    "manifest",
    "dns-prefetch",
    "preconnect",
];

/// Whether a `<link>` loads its `href`, from its `rel` when that is
/// fixed text. One or more tokens, each naming an address, make it a
/// link; a token that loads makes it load (`alternate stylesheet`).
/// Anything else, an empty or missing `rel`, one with an interpolation,
/// or a token in another case (`Canonical`), is assumed to load: strict,
/// since the checker would rather ask for a `ResourceUrl` than guess.
pub(crate) fn link_resource(rel: Option<&str>) -> Resource {
    let Some(rel) = rel else {
        return Resource::Assumed;
    };
    let tokens: Vec<&str> = rel.split_ascii_whitespace().collect();
    if tokens.iter().any(|token| LOADING_RELS.contains(token)) {
        Resource::Loaded
    } else if !tokens.is_empty() && tokens.iter().all(|token| NAMING_RELS.contains(token)) {
        Resource::No
    } else {
        Resource::Assumed
    }
}

/// Whether a client library reads `attribute` (lowercase) as code or
/// JSON, so that an interpolation there is refused: a `data-*` name chosen
/// to carry a value mustn't be one (`data-hx-vals`).
pub fn is_library_attribute(attribute: &str) -> bool {
    library_attribute(attribute).is_some()
}

/// A `data-*` attribute's name for a Skate name: `firstName` is
/// `data-first-name`.
pub fn to_data_attribute(name: &str) -> String {
    let mut out = String::from("data-");
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// What `dataset` calls a `data-*` attribute, from the name after
/// `data-`, as the HTML standard says: a `-` before a lowercase letter
/// is dropped and the letter uppercased (`first-name` is `firstName`).
pub fn to_dataset_key(name: &str) -> String {
    let mut out = String::new();
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '-' && next.is_ascii_lowercase() => {
                out.push(next.to_ascii_uppercase());
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// How interpolations in `attribute`'s value on `element` are treated (both
/// lowercase); `svg` says the element is in SVG.
pub(crate) fn classify(element: &str, attribute: &str, svg: bool) -> AttrKind {
    if let Some(library) = library_attribute(attribute) {
        return AttrKind::Library(library);
    }
    let refused = match attribute {
        _ if attribute.starts_with("on") => Some(Refusal::Handler),
        "style" => Some(Refusal::Style),
        "srcset" | "imagesrcset" | "ping" => Some(Refusal::UrlList),
        "srcdoc" => Some(Refusal::Srcdoc),
        "http-equiv" | "charset" | "accept-charset" => Some(Refusal::Decoding),
        "content" if element == "meta" => return AttrKind::MetaContent,
        _ if LOADING_ELEMENTS.contains(&element) && INTERPRETER_ATTRIBUTES.contains(&attribute) => {
            Some(Refusal::Interpreter)
        }
        _ if svg
            && ANIMATION_ELEMENTS.iter().any(|(name, _)| *name == element)
            && ANIMATION_ATTRIBUTES.contains(&attribute) =>
        {
            Some(Refusal::Animation)
        }
        _ => None,
    };
    if let Some(refusal) = refused {
        return AttrKind::Refused(refusal);
    }
    let url = URL_ATTRIBUTES.iter().any(|(name, elements)| {
        *name == attribute && elements.is_none_or(|elements| elements.contains(&element))
    });
    if url { AttrKind::Url } else { AttrKind::Plain }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_rels() {
        // Only naming words: a link.
        assert_eq!(link_resource(Some("canonical")), Resource::No);
        assert_eq!(link_resource(Some(" me  author\t")), Resource::No);
        // A word that loads, beside naming ones or not.
        assert_eq!(link_resource(Some("stylesheet")), Resource::Loaded);
        assert_eq!(
            link_resource(Some("alternate stylesheet")),
            Resource::Loaded
        );
        assert_eq!(link_resource(Some("dns-prefetch")), Resource::Loaded);
        // Anything the checker can't read as either: assumed to load.
        assert_eq!(link_resource(None), Resource::Assumed);
        assert_eq!(link_resource(Some("")), Resource::Assumed);
        assert_eq!(link_resource(Some("  ")), Resource::Assumed);
        assert_eq!(link_resource(Some("Canonical")), Resource::Assumed);
        assert_eq!(link_resource(Some("canonical pingback")), Resource::Assumed);
        assert_eq!(link_resource(Some("help")), Resource::Assumed);
        assert_eq!(link_resource(Some("search")), Resource::Assumed);
    }

    #[test]
    fn classes() {
        assert_eq!(classify("a", "href", false), AttrKind::Url);
        assert_eq!(classify("use", "xlink:href", true), AttrKind::Url);
        assert_eq!(classify("my-player", "src", false), AttrKind::Url);
        assert_eq!(classify("form", "action", false), AttrKind::Url);
        assert_eq!(classify("object", "data", false), AttrKind::Url);
        // Text: data attributes, whatever their name says; a URL
        // attribute's name on an element it isn't defined for; a name
        // that only contains one.
        assert_eq!(classify("div", "data-avatar-url", false), AttrKind::Plain);
        assert_eq!(classify("img", "data-src", false), AttrKind::Plain);
        assert_eq!(classify("div", "data-action", false), AttrKind::Plain);
        assert_eq!(classify("my-button", "action", false), AttrKind::Plain);
        assert_eq!(classify("div", "data", false), AttrKind::Plain);
        assert_eq!(classify("span", "data-hourly", false), AttrKind::Plain);
        assert_eq!(classify("track", "srclang", false), AttrKind::Plain);
        assert_eq!(
            classify("link", "imagesrcset", false),
            AttrKind::Refused(Refusal::UrlList)
        );
        assert_eq!(classify("div", "class", false), AttrKind::Plain);
        assert_eq!(classify("input", "type", false), AttrKind::Plain);
        assert_eq!(classify("script", "nonce", false), AttrKind::Plain);
        assert_eq!(
            classify("script", "type", false),
            AttrKind::Refused(Refusal::Interpreter)
        );
        assert_eq!(classify("meta", "name", false), AttrKind::Plain);
        assert_eq!(classify("meta", "property", false), AttrKind::Plain);
        assert_eq!(classify("meta", "content", false), AttrKind::MetaContent);
        assert_eq!(
            classify("link", "rel", false),
            AttrKind::Refused(Refusal::Interpreter)
        );
        assert_eq!(
            classify("button", "onclick", false),
            AttrKind::Refused(Refusal::Handler)
        );
        assert_eq!(
            classify("img", "srcset", false),
            AttrKind::Refused(Refusal::UrlList)
        );
        // An SVG animation's target and values, and only in SVG: outside
        // it `<set>` is an unknown HTML element, and `dur` is timing.
        for (element, attribute) in [
            ("set", "to"),
            ("set", "attributename"),
            ("animate", "values"),
            ("animatemotion", "from"),
            ("animatetransform", "by"),
        ] {
            assert_eq!(
                classify(element, attribute, true),
                AttrKind::Refused(Refusal::Animation)
            );
        }
        assert_eq!(classify("set", "to", false), AttrKind::Plain);
        assert_eq!(classify("animate", "dur", true), AttrKind::Plain);
        assert_eq!(classify("animate", "begin", true), AttrKind::Plain);
        assert_eq!(classify("text", "to", true), AttrKind::Plain);
    }

    #[test]
    fn client_libraries() {
        let alpine = AttrKind::Library(LibraryAttr {
            library: Library::Alpine,
            reading: Reading::Code,
        });
        for attribute in [
            "x-on:click",
            "x-data",
            "x-bind:class",
            "@click",
            ":href",
            "x-text",
        ] {
            assert_eq!(classify("div", attribute, false), alpine, "{attribute}");
        }
        let htmx = |reading| {
            AttrKind::Library(LibraryAttr {
                library: Library::Htmx,
                reading,
            })
        };
        for attribute in [
            "hx-on:click",
            "hx-on::after-request",
            "hx-on-click",
            "hx-vars",
            "data-hx-on:click",
            "data-hx-on::after-request",
            "data-hx-on-click",
            "data-hx-vars",
        ] {
            assert_eq!(
                classify("div", attribute, false),
                htmx(Reading::Code),
                "{attribute}"
            );
        }
        for prefix in ["", "data-"] {
            for (attribute, reading) in [
                ("hx-vals", Reading::Json),
                ("hx-headers", Reading::Json),
                ("hx-trigger", Reading::Trigger),
            ] {
                let attribute = format!("{prefix}{attribute}");
                assert_eq!(
                    classify("div", &attribute, false),
                    htmx(reading),
                    "{attribute}"
                );
            }
        }
        // Names that only look like theirs: `data-` before anything but
        // `hx-`, or before an htmx attribute that isn't code.
        for attribute in [
            "x",
            "xlink:title",
            "hxfoo",
            "hx-target",
            "hx-get",
            "data-x-on",
            "data-hx",
            "data-hxfoo",
            "data-hx-get",
            "data-name",
            "data-data-hx-vals",
        ] {
            assert_eq!(
                classify("div", attribute, false),
                AttrKind::Plain,
                "{attribute}"
            );
        }
        assert_eq!(classify("use", "xlink:href", true), AttrKind::Url);
        assert!(is_library_attribute("data-hx-vals"));
        assert!(!is_library_attribute("data-vals"));
    }
}
