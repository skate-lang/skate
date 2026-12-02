//! The host a request names, in `Host` or in what a trusted proxy
//! forwards, which both sides of the server read: the I/O threads refuse
//! a request whose `Host` isn't one (400), the workers check the host
//! against `[http] hosts` (421), and the standard library builds
//! `request.url` from it.
//!
//! The grammar is RFC 3986's `host [ ":" port ]`, held strictly: a name
//! of letters, digits, `-`, `.` and `_` (an IPv4 address is one), or an
//! IPv6 address in brackets, and a port of 1 to 65535 written without a
//! sign or a leading zero.

use std::net::Ipv6Addr;

/// A host and the port written after it, if one was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Authority<'a> {
    /// As written: a name, or an IPv6 address with its brackets.
    pub host: &'a str,
    pub port: Option<u16>,
}

/// Reads `text` as a host and an optional port; `Err` says what's wrong
/// with it, as the end of a sentence about it.
pub fn parse_authority(text: &str) -> Result<Authority<'_>, &'static str> {
    if text.is_empty() {
        return Err("it's empty");
    }
    let (host, port) = if text.starts_with('[') {
        let Some(close) = text.find(']') else {
            return Err("an IPv6 address has no closing `]`");
        };
        let (host, after) = text.split_at(close + 1);
        if host[1..close].parse::<Ipv6Addr>().is_err() {
            return Err("what's in its brackets isn't an IPv6 address");
        }
        match after {
            "" => (host, None),
            _ => match after.strip_prefix(':') {
                Some(port) => (host, Some(port)),
                None => return Err("something follows its IPv6 address"),
            },
        }
    } else {
        let (host, port) = match text.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        };
        if host.is_empty() {
            return Err("it has no host before its port");
        }
        if !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
        {
            return Err("its host has a character a host name can't");
        }
        (host, port)
    };
    let port = match port {
        None => None,
        Some(digits) => {
            let number = (!digits.is_empty()
                && digits.len() <= 5
                && !digits.starts_with('0')
                && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse::<u16>().ok())
            .flatten();
            match number {
                Some(port) => Some(port),
                None => return Err("its port isn't a number from 1 to 65535"),
            }
        }
    };
    Ok(Authority { host, port })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<(&str, Option<u16>), &'static str> {
        parse_authority(text).map(|a| (a.host, a.port))
    }

    /// Names, IPv4 and IPv6 addresses, each with and without a port, and
    /// the port at both ends of its range. An IPv6 address's port is
    /// read after its brackets, not taken as part of it.
    #[test]
    fn a_host_and_its_port_are_read() {
        assert_eq!(read("example.com"), Ok(("example.com", None)));
        assert_eq!(read("Example.COM:8080"), Ok(("Example.COM", Some(8080))));
        assert_eq!(read("my_app-1.internal"), Ok(("my_app-1.internal", None)));
        assert_eq!(read("127.0.0.1:1"), Ok(("127.0.0.1", Some(1))));
        assert_eq!(read("[::1]"), Ok(("[::1]", None)));
        assert_eq!(read("[::1]:8080"), Ok(("[::1]", Some(8080))));
        assert_eq!(
            read("[2001:db8::1]:65535"),
            Ok(("[2001:db8::1]", Some(65535)))
        );
    }

    /// Nothing outside the grammar: an empty value or port, a port out of
    /// range or with a sign or a leading zero, a character a name can't
    /// hold, and an IPv6 address that isn't one.
    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            ":80",
            "example.com:",
            "example.com:0",
            "example.com:65536",
            "example.com:99999999999",
            "example.com:-5",
            "example.com:+80",
            "example.com:080",
            "example.com:80:80",
            "evil.com/x@y",
            "a b",
            "[::1",
            "[::1]x",
            "[nope]:80",
            "::1",
        ] {
            assert!(parse_authority(text).is_err(), "{text:?}");
        }
    }
}
