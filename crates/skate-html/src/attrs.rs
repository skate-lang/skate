//! What a hole in an attribute's value may be: plain text, a URL, or
//! nothing at all.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttrKind {
    /// Escaped as text.
    Plain,
    /// Scheme-checked, or percent-encoded as a URL part.
    Url,
    /// `<meta content>`: escaped as text when the tag's `name` is fixed
    /// text from [`SAFE_META_NAMES`], otherwise refused. Decided once
    /// the whole tag has been read, since `name` may come after it.
    MetaContent,
    /// `<meta name>`: a hole is allowed when it can only be one of
    /// [`SAFE_META_NAMES`], otherwise refused.
    MetaName,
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
}

/// Elements whose interpreter-choosing attributes are refused.
const LOADING_ELEMENTS: [&str; 8] = [
    "script", "style", "link", "base", "meta", "object", "embed", "iframe",
];

const INTERPRETER_ATTRIBUTES: [&str; 7] = [
    "type", "language", "rel", "as", "sandbox", "content", "allow",
];

/// The `<meta name>`s whose `content` is text for people to read, so a
/// hole may fill it.
pub(crate) const SAFE_META_NAMES: [&str; 3] = ["description", "author", "keywords"];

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
/// lowercase).
pub(crate) fn classify(element: &str, attribute: &str) -> AttrKind {
    let refused = match attribute {
        _ if attribute.starts_with("on") => Some(Refusal::Handler),
        "style" => Some(Refusal::Style),
        "srcset" | "imagesrcset" | "ping" => Some(Refusal::UrlList),
        "srcdoc" => Some(Refusal::Srcdoc),
        "http-equiv" | "charset" | "accept-charset" => Some(Refusal::Decoding),
        "content" if element == "meta" => return AttrKind::MetaContent,
        "name" if element == "meta" => return AttrKind::MetaName,
        _ if LOADING_ELEMENTS.contains(&element) && INTERPRETER_ATTRIBUTES.contains(&attribute) => {
            Some(Refusal::Interpreter)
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
        assert_eq!(classify("a", "href"), AttrKind::Url);
        assert_eq!(classify("use", "xlink:href"), AttrKind::Url);
        assert_eq!(classify("my-player", "src"), AttrKind::Url);
        assert_eq!(classify("form", "action"), AttrKind::Url);
        assert_eq!(classify("object", "data"), AttrKind::Url);
        // Text: data attributes, whatever their name says; a URL
        // attribute's name on an element it isn't defined for; a name
        // that only contains one.
        assert_eq!(classify("div", "data-avatar-url"), AttrKind::Plain);
        assert_eq!(classify("img", "data-src"), AttrKind::Plain);
        assert_eq!(classify("div", "data-action"), AttrKind::Plain);
        assert_eq!(classify("my-button", "action"), AttrKind::Plain);
        assert_eq!(classify("div", "data"), AttrKind::Plain);
        assert_eq!(classify("a", ":href"), AttrKind::Plain);
        assert_eq!(classify("span", "data-hourly"), AttrKind::Plain);
        assert_eq!(classify("track", "srclang"), AttrKind::Plain);
        assert_eq!(
            classify("link", "imagesrcset"),
            AttrKind::Refused(Refusal::UrlList)
        );
        assert_eq!(classify("div", "class"), AttrKind::Plain);
        assert_eq!(classify("input", "type"), AttrKind::Plain);
        assert_eq!(classify("script", "nonce"), AttrKind::Plain);
        assert_eq!(
            classify("script", "type"),
            AttrKind::Refused(Refusal::Interpreter)
        );
        assert_eq!(classify("meta", "name"), AttrKind::MetaName);
        assert_eq!(classify("meta", "content"), AttrKind::MetaContent);
        assert_eq!(
            classify("link", "content"),
            AttrKind::Refused(Refusal::Interpreter)
        );
        assert_eq!(
            classify("button", "onclick"),
            AttrKind::Refused(Refusal::Handler)
        );
        assert_eq!(
            classify("img", "srcset"),
            AttrKind::Refused(Refusal::UrlList)
        );
    }
}
