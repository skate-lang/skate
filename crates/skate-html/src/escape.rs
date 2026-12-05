//! The escaping tables: one per interpolation context, applied when a
//! template is built or rendered. Nothing else in Skate escapes HTML or
//! XML.

use crate::Context;
use crate::url::is_safe_url;

/// What a URL interpolation renders as when its scheme isn't allowed.
pub const BLOCKED_URL: &str = "about:invalid#blocked";

/// A value in an interpolation, escaped for its context. Returns `None`
/// when a URL was blocked (the caller writes [`BLOCKED_URL`] and may log
/// it).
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
        // One path segment: `/` is encoded too, so a value can't add a
        // segment, or a host after a fixed `/` (`/{p}` with
        // `/evil.example/x.js` would be `//evil.example/x.js`).
        Context::UrlPath | Context::UrlQuery => {
            let mut part = String::with_capacity(value.len());
            percent_encode(value, &mut part);
            escape_text(&part, out);
        }
        Context::JsonScript => escape_json(value, out),
        Context::XmlText => escape_xml(value, false, out),
        Context::XmlAttribute => escape_xml(value, true, out),
    }
    Some(())
}

/// XML element content (`in_attribute` false) and quoted attribute
/// values: [`escape_text`]'s table, and also a carriage return as
/// `&#13;`, which a parser would otherwise read as a line feed, and in an
/// attribute a tab and a line feed as `&#9;` and `&#10;`, which it would
/// otherwise read as spaces. A character XML 1.0 can't hold in any
/// spelling (a control character other than tab, line feed, and carriage
/// return; U+FFFE; U+FFFF) becomes U+FFFD.
fn escape_xml(value: &str, in_attribute: bool, out: &mut String) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\r' => out.push_str("&#13;"),
            '\t' if in_attribute => out.push_str("&#9;"),
            '\n' if in_attribute => out.push_str("&#10;"),
            c if !is_xml_char(c) => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
}

/// Whether XML 1.0 can hold `c` at all: its `Char` production. A Rust
/// `char` is never a surrogate, so what's left out is the control
/// characters but tab, line feed, and carriage return, and U+FFFE and
/// U+FFFF.
pub(crate) fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{FFFD}' | '\u{10000}'..)
}

/// JSON text for a `<script>`'s body: `<`, `>` and `&` (so nothing in it
/// can end the script, open a comment or read as markup), and U+2028
/// and U+2029 (line ends to older JavaScript) become `\uXXXX`. Go's
/// `html/template`, Rails' `json_escape` and Django's `json_script`
/// write the same. Each can only be inside a JSON string, where the
/// escape means the same character, so the JSON reads back unchanged.
fn escape_json(json: &str, out: &mut String) {
    let mut rest = json;
    while let Some(at) = rest.find(['<', '>', '&', '\u{2028}', '\u{2029}']) {
        out.push_str(&rest[..at]);
        let c = rest[at..].chars().next().unwrap_or_default();
        out.push_str(&format!("\\u{:04x}", c as u32));
        rest = &rest[at + c.len_utf8()..];
    }
    out.push_str(rest);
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

/// Everything but the unreserved characters percent-encoded as UTF-8:
/// the value is data, never pre-encoded URL text, so `%` is encoded too.
fn percent_encode(value: &str, out: &mut String) {
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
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
    fn xml_tables() {
        // Every character either table changes, between text both leave
        // alone: the content table keeps a tab and a line feed, which the
        // attribute table writes as references.
        let all = "a&<>\"'\t\n\r\0\u{B}\u{1F}\u{FFFE}\u{FFFF}\u{7F}\u{FFFD}\u{10000}é]]>";
        assert_eq!(
            run(Context::XmlText, all),
            "a&amp;&lt;&gt;&#34;&#39;\t\n&#13;\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{7F}\u{FFFD}\u{10000}é]]&gt;"
        );
        assert_eq!(
            run(Context::XmlAttribute, all),
            "a&amp;&lt;&gt;&#34;&#39;&#9;&#10;&#13;\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{7F}\u{FFFD}\u{10000}é]]&gt;"
        );
        // Not idempotent, as HTML's isn't.
        assert_eq!(run(Context::XmlText, "&amp;"), "&amp;amp;");
    }

    /// The five characters both languages escape are written alike, so a
    /// value means the same in either.
    #[test]
    fn xml_shares_htmls_table() {
        for (html, xml) in [
            (Context::Text, Context::XmlText),
            (Context::Attribute, Context::XmlAttribute),
        ] {
            let shared = "Fish & <chips> \"said\" 'she' é";
            assert_eq!(run(html, shared), run(xml, shared));
        }
    }

    #[test]
    fn json_script_table() {
        // Each character the table writes as `\uXXXX`, between text it
        // leaves alone: quotes and backslashes are the encoder's, and
        // already escaped in JSON it wrote.
        assert_eq!(
            run(
                Context::JsonScript,
                "{\"a\":\"</script><!--&\u{2028}\u{2029}é\\\"'\"}"
            ),
            "{\"a\":\"\\u003c/script\\u003e\\u003c!--\\u0026\\u2028\\u2029é\\\"'\"}"
        );
        assert_eq!(run(Context::JsonScript, "[1,null]"), "[1,null]");
    }

    #[test]
    fn url_parts() {
        // One segment: a `/` can't add another, or make `//host`. A
        // value of exactly `..` stays (a browser resolves `%2E%2E` as
        // `..` too), and at worst leads elsewhere on the same site.
        assert_eq!(run(Context::UrlPath, "guide/intro"), "guide%2Fintro");
        assert_eq!(
            run(Context::UrlPath, "/evil.example/x.js"),
            "%2Fevil.example%2Fx.js"
        );
        assert_eq!(run(Context::UrlPath, "\\\\evil"), "%5C%5Cevil");
        assert_eq!(run(Context::UrlPath, ".."), "..");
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
