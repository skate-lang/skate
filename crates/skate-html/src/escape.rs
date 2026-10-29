//! The escaping tables: one per hole context, applied when a template is
//! built or rendered. Nothing else in Skate escapes HTML.

use crate::Context;
use crate::url::is_safe_url;

/// What a URL hole renders as when its scheme isn't allowed.
pub const BLOCKED_URL: &str = "about:invalid#blocked";

/// A value in a hole, escaped for its context. Returns `None` when a URL
/// was blocked (the caller writes [`BLOCKED_URL`] and may log it).
pub fn escape(context: Context, value: &str, out: &mut String) -> Option<()> {
    match context {
        Context::Text | Context::EscapableText | Context::Attribute => escape_text(value, out),
        Context::UrlWhole => {
            if !is_safe_url(value) {
                out.push_str(BLOCKED_URL);
                return None;
            }
            let mut url = String::with_capacity(value.len());
            normalize_url(value, &mut url);
            escape_text(&url, out);
        }
        Context::UrlPath => {
            let mut part = String::with_capacity(value.len());
            percent_encode(value, &mut part, |b| b == b'/');
            escape_text(&part, out);
        }
        Context::UrlQuery => {
            let mut part = String::with_capacity(value.len());
            percent_encode(value, &mut part, |_| false);
            escape_text(&part, out);
        }
    }
    Some(())
}

/// Element text and quoted attribute values: `& < > " '` become entities
/// and NUL becomes U+FFFD; nothing else changes. One table for both, so
/// a value escaped for text is safe in an attribute too.
pub fn escape_text(value: &str, out: &mut String) {
    let mut rest = value;
    while let Some(at) = rest.find(['&', '<', '>', '"', '\'', '\0']) {
        out.push_str(&rest[..at]);
        out.push_str(match rest.as_bytes()[at] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&#34;",
            b'\'' => "&#39;",
            _ => "\u{FFFD}",
        });
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
}

/// A whole URL, made valid without changing what it points to: bytes a
/// URL can't hold are percent-encoded; reserved characters and valid
/// `%XX` escapes stay.
fn normalize_url(value: &str, out: &mut String) {
    let bytes = value.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        let keep = b.is_ascii_alphanumeric()
            || b"-._~:/?#[]@!$&'()*+,;=".contains(&b)
            || (b == b'%'
                && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit));
        if keep {
            out.push(b as char);
        } else {
            push_percent(b, out);
        }
    }
}

/// Everything but the unreserved characters (and what `also` keeps)
/// percent-encoded as UTF-8: the value is data, never pre-encoded URL
/// text, so `%` is encoded too.
fn percent_encode(value: &str, out: &mut String, also: impl Fn(u8) -> bool) {
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || also(b) {
            out.push(b as char);
        } else {
            push_percent(b, out);
        }
    }
}

fn push_percent(b: u8, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[usize::from(b >> 4)] as char);
    out.push(HEX[usize::from(b & 15)] as char);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(context: Context, value: &str) -> String {
        let mut out = String::new();
        let _ = escape(context, value, &mut out);
        out
    }

    #[test]
    fn text_table() {
        let all: String = (0u8..0x80).map(char::from).collect();
        let mut out = String::new();
        escape_text(&all, &mut out);
        insta::assert_snapshot!(out.escape_debug().to_string());
        assert_eq!(run(Context::Text, "a\u{2028}é€"), "a\u{2028}é€");
        // Not idempotent, deliberately: escaped twice is shown escaped.
        assert_eq!(run(Context::Text, "&amp;"), "&amp;amp;");
    }

    #[test]
    fn url_parts() {
        assert_eq!(run(Context::UrlPath, "guide/intro"), "guide/intro");
        assert_eq!(
            run(Context::UrlPath, "a b?c#d%e&'\"<>é"),
            "a%20b%3Fc%23d%25e%26%27%22%3C%3E%C3%A9"
        );
        assert_eq!(run(Context::UrlQuery, "a/b c&d=e"), "a%2Fb%20c%26d%3De");
        assert_eq!(run(Context::UrlQuery, "-._~"), "-._~");
        assert_eq!(
            run(
                Context::UrlWhole,
                "https://x.example/a b?q=1&r=%2F%zz\"<>`{}|\\^é"
            ),
            "https://x.example/a%20b?q=1&amp;r=%2F%25zz%22%3C%3E%60%7B%7D%7C%5C%5E%C3%A9"
        );
        assert_eq!(run(Context::UrlWhole, "javascript:alert(1)"), BLOCKED_URL);
    }
}
