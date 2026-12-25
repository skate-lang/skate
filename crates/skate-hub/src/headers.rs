//! What a response's headers may hold, which both sides of the server
//! check: the workers' standard library refuses a header that breaks
//! these rules when the program sets it, and the I/O threads check
//! again before writing a response, for one that reached them another
//! way.
//!
//! Without these checks, a header the server can't write would fail with
//! no message to the program's author. The response builder refuses a
//! name or value outside HTTP's grammar, and a framing header that the
//! program wrote could describe a body other than the one sent.

/// Headers the server writes itself and a response may not set: they
/// frame the body (`content-length`, `transfer-encoding`, `trailer`) or
/// describe the connection rather than the response (`connection`,
/// `keep-alive`, `proxy-connection`, `te`). If a program set a wrong
/// `content-length`, the client would read the rest of the body as the
/// next response. The outbound client leaves the same headers off a
/// request for the same reason.
///
/// Two headers aren't in the list. A 426 must carry `upgrade`, which
/// changes the connection only on a 101, and the server sends that
/// itself. The server writes `date` only when the response has none, and
/// `date` doesn't frame the body.
pub const SERVER_OWNED: &[&str] = &[
    "connection",
    "content-length",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
];

/// Why a header can't be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// A response sets a header in [`SERVER_OWNED`].
    ServerOwned,
    /// The name is empty.
    EmptyName,
    /// The name holds a character a header name can't.
    Name(char),
    /// The value holds a control character other than tab, or DEL.
    Value(char),
}

impl Fault {
    /// What's wrong and what to do, for a panic or a log line: `name` is
    /// the header as it was set.
    pub fn describe(&self, name: &str) -> String {
        match self {
            Fault::ServerOwned
                if matches!(name, "content-length" | "transfer-encoding" | "trailer") =>
            {
                format!(
                    "a response can't set `{name}`: the server writes it from the body it sends, so leave it out"
                )
            }
            Fault::ServerOwned => format!(
                "a response can't set `{name}`: the server writes it, since it describes the connection rather than the response, so leave it out"
            ),
            Fault::EmptyName => {
                String::from("a header name can't be empty: name the header, as in `x-request-id`")
            }
            Fault::Name(c) => format!(
                "`{name}` isn't a header name, because of {}: use letters, digits and `-`, as in `{}`",
                describe_char(*c),
                suggest_name(name)
            ),
            Fault::Value(c) => format!(
                "the value of `{name}` holds {}, which a header can't: take it out, or encode the text with `Url.encodeComponent`",
                describe_char(*c)
            ),
        }
    }
}

/// Checks one header a response sets: its name (lower case, as the
/// standard library holds it) and its value.
pub fn check_response_header(name: &str, value: &str) -> Result<(), Fault> {
    check_name(name)?;
    if SERVER_OWNED.contains(&name) {
        return Err(Fault::ServerOwned);
    }
    check_value(value)
}

/// Checks a header name: one or more of HTTP's token characters (RFC
/// 9110 §5.6.2), letters, digits and ``!#$%&'*+-.^_`|~``.
pub fn check_name(name: &str) -> Result<(), Fault> {
    if name.is_empty() {
        return Err(Fault::EmptyName);
    }
    match name.chars().find(|&c| !is_token_char(c)) {
        Some(c) => Err(Fault::Name(c)),
        None => Ok(()),
    }
}

/// Checks a header value: any text but a control character, tab
/// excepted, and DEL, which is what the response builder takes. Text
/// beyond ASCII is sent as its UTF-8.
pub fn check_value(value: &str) -> Result<(), Fault> {
    match value.chars().find(|&c| is_forbidden_in_value(c)) {
        Some(c) => Err(Fault::Value(c)),
        None => Ok(()),
    }
}

/// Whether `c` can't be in a header value, or a URL a header carries.
pub fn is_forbidden_in_value(c: char) -> bool {
    (c.is_ascii_control() && c != '\t') || c == '\x7f'
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

/// A character as a message names it: the control characters by a name
/// and the escape that writes them in a Skate string, since printing
/// one would break the line it's in.
pub fn describe_char(c: char) -> String {
    match c {
        '\n' => String::from("a line feed (`\\n`)"),
        '\r' => String::from("a carriage return (`\\r`)"),
        '\t' => String::from("a tab (`\\t`)"),
        '\0' => String::from("a NUL character (`\\u{0}`)"),
        ' ' => String::from("a space"),
        '\x7f' => String::from("a delete character (`\\u{7f}`)"),
        c if c.is_control() => format!("a control character (`\\u{{{:x}}}`)", u32::from(c)),
        c => format!("`{c}`"),
    }
}

/// `name` with each run of characters a name can't hold made one `-`.
fn suggest_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if is_token_char(c) {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        String::from("x-request-id")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name in the list is one the response builder would take: a
    /// server-owned header is refused for what it means, not by accident.
    #[test]
    fn server_owned_names_are_names() {
        for name in SERVER_OWNED {
            assert_eq!(check_name(name), Ok(()));
        }
    }

    #[test]
    fn a_response_can_t_set_a_header_the_server_writes() {
        assert_eq!(
            check_response_header("content-length", "5"),
            Err(Fault::ServerOwned)
        );
        assert_eq!(
            Fault::ServerOwned.describe("content-length"),
            "a response can't set `content-length`: the server writes it from the body it sends, so leave it out"
        );
        assert_eq!(
            check_response_header("keep-alive", "timeout=5"),
            Err(Fault::ServerOwned)
        );
        assert_eq!(
            Fault::ServerOwned.describe("keep-alive"),
            "a response can't set `keep-alive`: the server writes it, since it describes the connection rather than the response, so leave it out"
        );
        // The near misses are ordinary headers.
        assert_eq!(check_response_header("content-type", "text/plain"), Ok(()));
        assert_eq!(check_response_header("upgrade", "websocket"), Ok(()));
        assert_eq!(check_response_header("date", "Tue, 1 Dec 2026"), Ok(()));
    }

    #[test]
    fn a_name_is_token_characters() {
        assert_eq!(check_name("x-tag"), Ok(()));
        // Every token character but the letters and digits.
        assert_eq!(check_name("!#$%&'*+-.^_`|~"), Ok(()));
        assert_eq!(check_name(""), Err(Fault::EmptyName));
        assert_eq!(check_name("x tag"), Err(Fault::Name(' ')));
        assert_eq!(check_name("x:tag"), Err(Fault::Name(':')));
        assert_eq!(check_name("x\ntag"), Err(Fault::Name('\n')));
        assert_eq!(check_name("café"), Err(Fault::Name('é')));
        assert_eq!(
            Fault::Name(' ').describe("x  tag "),
            "`x  tag ` isn't a header name, because of a space: use letters, digits and `-`, as in `x-tag`"
        );
        assert_eq!(
            Fault::EmptyName.describe(""),
            "a header name can't be empty: name the header, as in `x-request-id`"
        );
    }

    #[test]
    fn a_value_has_no_control_characters_but_tab() {
        assert_eq!(check_value("a\tb"), Ok(()));
        assert_eq!(check_value("café ☕"), Ok(()));
        assert_eq!(check_value("a\nb"), Err(Fault::Value('\n')));
        assert_eq!(check_value("a\rb"), Err(Fault::Value('\r')));
        assert_eq!(check_value("a\0b"), Err(Fault::Value('\0')));
        assert_eq!(check_value("a\x7fb"), Err(Fault::Value('\x7f')));
        assert_eq!(check_value("a\x1bb"), Err(Fault::Value('\x1b')));
        assert_eq!(
            Fault::Value('\n').describe("x-tag"),
            "the value of `x-tag` holds a line feed (`\\n`), which a header can't: take it out, or encode the text with `Url.encodeComponent`"
        );
        assert_eq!(
            Fault::Value('\0').describe("x-tag"),
            "the value of `x-tag` holds a NUL character (`\\u{0}`), which a header can't: take it out, or encode the text with `Url.encodeComponent`"
        );
        assert_eq!(
            Fault::Value('\x7f').describe("x-tag"),
            "the value of `x-tag` holds a delete character (`\\u{7f}`), which a header can't: take it out, or encode the text with `Url.encodeComponent`"
        );
        assert_eq!(
            Fault::Value('\x1b').describe("x-tag"),
            "the value of `x-tag` holds a control character (`\\u{1b}`), which a header can't: take it out, or encode the text with `Url.encodeComponent`"
        );
    }

    /// The rules are the response builder's own: what one refuses, the
    /// other does, byte by byte over ASCII.
    #[test]
    fn the_rules_are_the_response_builder_s() {
        for byte in 0u8..0x80 {
            let c = char::from(byte);
            let text = format!("a{c}b");
            assert_eq!(
                check_value(&text).is_ok(),
                http::HeaderValue::from_bytes(text.as_bytes()).is_ok(),
                "value {byte:#x}"
            );
            assert_eq!(
                check_name(&text.to_ascii_lowercase()).is_ok(),
                http::HeaderName::from_bytes(text.as_bytes()).is_ok(),
                "name {byte:#x}"
            );
        }
    }
}
