//! The scheme check for a value at the start of a URL attribute.
//!
//! It models how the browser reads the attribute once the HTML parser has
//! decoded it. The check runs on the raw value, and the attribute escape
//! makes the browser decode exactly that value back, so the two agree.
//! Nothing is decoded here: `javascript&#58;` has no `:` and is a
//! relative URL, and once its `&` is escaped the browser reads it as one.
//! Open redirects (`//evil.example`) are allowed: they aren't script.

/// The schemes a URL interpolation may have; anything else is blocked.
pub(crate) const ALLOWED: [&str; 4] = ["http", "https", "mailto", "tel"];

/// The schemes whose URL is code the browser runs, after decoding it:
/// an interpolation after one is refused in any attribute.
pub(crate) const SCRIPT_SCHEMES: [&str; 2] = ["javascript", "vbscript"];

/// Whether the browser would read `value` as a URL with an allowed
/// scheme, or with none (a relative URL).
pub fn is_safe_url(value: &str) -> bool {
    scheme(value).is_none_or(|scheme| ALLOWED.contains(&scheme.as_str()))
}

/// Whether the browser would read `value` as a URL on another site:
/// one with a scheme, or one starting with two slashes (`//host`), which
/// a browser also reads from `\` in any mix with `/` (`/\host`).
pub fn names_other_site(value: &str) -> bool {
    if scheme(value).is_some() {
        return true;
    }
    let mut chars = preprocess(value);
    matches!(
        (chars.next(), chars.next()),
        (Some('/' | '\\'), Some('/' | '\\'))
    )
}

/// The URL parser's own preprocessing: trim C0 controls and spaces,
/// then drop every tab and newline.
fn preprocess(value: &str) -> impl Iterator<Item = char> + '_ {
    value
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
}

/// The scheme the browser would read at the start of `value`, lowercase,
/// or `None` for a relative URL.
pub fn scheme(value: &str) -> Option<String> {
    let mut chars = preprocess(value).peekable();
    let mut scheme = String::new();
    match chars.peek() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return None,
    }
    while let Some(&c) = chars.peek() {
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            break;
        }
        scheme.push(c.to_ascii_lowercase());
        chars.next();
    }
    (chars.next() == Some(':')).then_some(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_sites() {
        for other in [
            "https://evil.example",
            "//evil.example",
            "/\\evil.example",
            "\\/evil.example",
            "\\\\evil.example",
            " //evil.example",
            "/\t/evil.example",
            "javascript:alert(1)",
            "mailto:a@b",
        ] {
            assert!(names_other_site(other), "{other:?}");
        }
        for same in [
            "/",
            "/a//b",
            "/a\\b",
            "a/b",
            "?next=//x",
            "#top",
            "./a:b",
            "",
        ] {
            assert!(!names_other_site(same), "{same:?}");
        }
    }

    pub(crate) const ALLOWED_CASES: &[&str] = &[
        "https://example.com",
        "HTTP://EXAMPLE.COM",
        "mailto:a@b",
        "tel:+1-555",
        "/path",
        "path",
        "./a",
        "../a",
        "?q=1",
        "#top",
        "//cdn.example.com/x.js",
        "",
        "   /path",
        "/x?u=javascript:alert(1)",
        "/a:b",
        "\u{FF2A}avascript:alert(1)",
        "%6Aavascript:alert(1)",
        "java script:alert(1)",
        "javascript&#58;alert(1)",
        "javascript&colon;alert(1)",
        "\u{A0}javascript:alert(1)",
        "\u{2000}javascript:alert(1)",
        "\u{200B}javascript:alert(1)",
    ];

    pub(crate) const BLOCKED_CASES: &[&str] = &[
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        " javascript:alert(1)",
        "\tjavascript:",
        "\njavascript:",
        "\u{1}javascript:",
        "\u{0}javascript:",
        "java\tscript:",
        "java\nscript:",
        "java\r\nscript:",
        "j\na\tv\ra\ns\tc\rr\ni\tp\rt:",
        "javascript://%0aalert(1)",
        "javascript:/*x*/alert(1)",
        "vbscript:msgbox(1)",
        "data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==",
        "data:image/png;base64,iVBORw0KGgo=",
        "blob:https://example.com/x",
        "file:///etc/passwd",
        "ftp://x",
        "about:blank",
        "ws://x",
        "javascript:",
        "jAvAsCrIpT\t:",
        "livescript:",
        "mocha:",
        "ms-its:",
        "x-custom:",
    ];

    #[test]
    fn allow_list() {
        for case in ALLOWED_CASES {
            assert!(is_safe_url(case), "should allow {case:?}");
        }
        for case in BLOCKED_CASES {
            assert!(!is_safe_url(case), "should block {case:?}");
        }
    }

    /// The WHATWG parser agrees: whatever is allowed has an allowed scheme
    /// or none, and whatever is blocked has another scheme.
    #[test]
    fn agrees_with_the_url_parser() {
        let base = ::url::Url::parse("https://base.example/dir/").unwrap();
        for case in ALLOWED_CASES {
            let parsed = ::url::Url::parse(case);
            if let Ok(url) = parsed {
                assert!(ALLOWED.contains(&url.scheme()), "{case:?} → {url}");
            } else {
                let url = base.join(case).unwrap();
                assert!(ALLOWED.contains(&url.scheme()), "{case:?} → {url}");
            }
        }
        for case in BLOCKED_CASES {
            let url = ::url::Url::parse(case).unwrap();
            assert!(!ALLOWED.contains(&url.scheme()), "{case:?} → {url}");
        }
    }
}
