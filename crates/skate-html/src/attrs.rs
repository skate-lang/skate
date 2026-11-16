//! What a hole in an attribute's value may be: plain text, a URL, or
//! nothing at all.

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
    /// No hole allowed: why, as the error to report.
    Refused(Refusal),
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

/// How holes in `attribute`'s value on `element` are treated (both
/// lowercase); `svg` says the element is in SVG.
pub(crate) fn classify(element: &str, attribute: &str, svg: bool) -> AttrKind {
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
        assert_eq!(classify("a", ":href", false), AttrKind::Plain);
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
}
