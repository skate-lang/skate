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
    /// `srcset`, `ping`: lists of URLs.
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

/// URL attributes by name (after `data-` and any namespace prefix).
const URL_ATTRIBUTES: [&str; 19] = [
    "href",
    "src",
    "action",
    "formaction",
    "poster",
    "cite",
    "data",
    "codebase",
    "classid",
    "archive",
    "background",
    "longdesc",
    "usemap",
    "manifest",
    "icon",
    "profile",
    "itemid",
    "itemtype",
    "xmlns",
];

/// How holes in `attribute`'s value on `element` are treated (both
/// lowercase).
pub(crate) fn classify(element: &str, attribute: &str) -> AttrKind {
    let refused = match attribute {
        _ if attribute.starts_with("on") => Some(Refusal::Handler),
        "style" => Some(Refusal::Style),
        "srcset" | "ping" => Some(Refusal::UrlList),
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
    let name = attribute.strip_prefix("data-").unwrap_or(attribute);
    let name = name.rsplit(':').next().unwrap_or(name);
    if URL_ATTRIBUTES.contains(&name) {
        return AttrKind::Url;
    }
    if name == "srclang" {
        return AttrKind::Plain;
    }
    if ["src", "uri", "url"].iter().any(|part| name.contains(part)) {
        return AttrKind::Url;
    }
    AttrKind::Plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        assert_eq!(classify("a", "href"), AttrKind::Url);
        assert_eq!(classify("use", "xlink:href"), AttrKind::Url);
        assert_eq!(classify("div", "data-avatar-url"), AttrKind::Url);
        assert_eq!(classify("img", "data-src"), AttrKind::Url);
        assert_eq!(classify("track", "srclang"), AttrKind::Plain);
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
