//! What a request's head must be before anything else is done with it:
//! its body isn't read and it takes no place in the queue until it has
//! passed (decisions: *Hardening the paths client data takes*, 4 and
//! 10). Each limit is fixed, with no setting, and each refusal says
//! which rule the request broke, for the log line the server writes.
//!
//! hyper enforces the two limits it reads the head under, [`HEAD`] and
//! [`HEADERS`], answering 431 itself; the rest are checked here.

/// The most a request's head may take, its request line and headers
/// together, in bytes: past it, 431.
pub(crate) const HEAD: usize = 64 << 10;

/// The most headers a request may have: past it, 431.
pub(crate) const HEADERS: usize = 100;

/// The longest request target, the path and query string, in bytes:
/// past it, 414.
pub(crate) const TARGET: usize = 8 << 10;

/// The most query parameters a target may have: past it, 400. It's
/// `decodeForm`'s default `maxFields`, so a form sent by `GET` is
/// refused no sooner than the same form posted; 400 rather than 414,
/// since the target fits but holds more than a form may.
pub(crate) const PARAMETERS: usize = 1000;

/// The most segments a path may have, one per `/`: past it, 414.
pub(crate) const SEGMENTS: usize = 128;

/// Why a head was refused: the status, the body the client reads, and
/// the reason the log gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub status: u16,
    pub reason: String,
}

impl Refusal {
    fn bad(reason: String) -> Refusal {
        Refusal {
            status: 400,
            reason,
        }
    }

    fn too_long(reason: String) -> Refusal {
        Refusal {
            status: 414,
            reason,
        }
    }

    /// What the client reads.
    pub(crate) fn body(&self) -> &'static str {
        match self.status {
            414 => "URI Too Long\n",
            _ => "Bad Request\n",
        }
    }
}

/// Checks a request's head, as hyper read it, returning its headers as
/// text. Refused, in this order: a target over [`TARGET`]; a target in
/// any form but a path (`OPTIONS *` excepted); a path of more than
/// [`SEGMENTS`] segments or a query of more than [`PARAMETERS`]
/// parameters; a broken percent-escape or bytes that aren't UTF-8 once
/// decoded, in the path or a query name or value; a control character
/// once decoded, any in the path (`%00` to `%1F`, `%7F`), and any but
/// tab, line feed and carriage return in the query; a header
/// value that isn't UTF-8; and no `Host`, two of them, or one that isn't
/// a host and a port of 1 to 65535.
pub(crate) fn check_head(
    method: &hyper::Method,
    uri: &hyper::Uri,
    headers: &hyper::HeaderMap,
) -> Result<Vec<(String, String)>, Refusal> {
    let names_host = uri.scheme().is_some() || uri.authority().is_some();
    let length = match uri.path_and_query() {
        Some(target) if !names_host => target.as_str().len(),
        _ => uri.to_string().len(),
    };
    if length > TARGET {
        return Err(Refusal::too_long(format!(
            "its target is over {}KB",
            TARGET >> 10
        )));
    }
    if names_host {
        return Err(Refusal::bad(
            "its target names a host, where only a path is answered: the host goes in `Host`"
                .to_string(),
        ));
    }
    let path = uri.path();
    if path == "*" {
        if method != hyper::Method::OPTIONS {
            return Err(Refusal::bad(format!(
                "its target is `*`, which only `OPTIONS` may ask for, not `{method}`"
            )));
        }
    } else if !path.starts_with('/') {
        return Err(Refusal::bad("its target isn't a path".to_string()));
    }
    let segments = path.bytes().filter(|b| *b == b'/').count();
    if segments > SEGMENTS {
        return Err(Refusal::too_long(format!(
            "its path has {segments} segments, over the {SEGMENTS} allowed"
        )));
    }
    let query = uri.query().unwrap_or_default();
    let pairs: Vec<&str> = query.split('&').filter(|pair| !pair.is_empty()).collect();
    if pairs.len() > PARAMETERS {
        return Err(Refusal::bad(format!(
            "its query has {} parameters, over the {PARAMETERS} allowed",
            pairs.len()
        )));
    }
    check_escapes(path, &[]).map_err(|why| Refusal::bad(format!("its path {why}")))?;
    for pair in pairs {
        for part in pair.splitn(2, '=') {
            // A form's text may hold lines and tabs; nothing else that
            // isn't printed has a place in a query.
            check_escapes(part, b"\t\n\r")
                .map_err(|why| Refusal::bad(format!("its query {why}")))?;
        }
    }
    let mut texts = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        let Ok(value) = std::str::from_utf8(value.as_bytes()) else {
            return Err(Refusal::bad(format!(
                "the value of its `{name}` header isn't UTF-8"
            )));
        };
        texts.push((name.to_string(), value.to_string()));
    }
    let mut hosts = headers.get_all(hyper::header::HOST).iter();
    match (hosts.next(), hosts.next()) {
        (None, _) => return Err(Refusal::bad("it has no `Host` header".to_string())),
        (Some(_), Some(_)) => {
            return Err(Refusal::bad(
                "it has more than one `Host` header".to_string(),
            ));
        }
        (Some(host), None) => {
            // UTF-8, as every header was checked to be above.
            let host = host.to_str().unwrap_or_default();
            if let Err(why) = skate_hub::host::parse_authority(host) {
                return Err(Refusal::bad(format!(
                    "its `Host` header, {host:?}, isn't a host and port: {why}"
                )));
            }
        }
    }
    Ok(texts)
}

/// Whether `text`'s percent-escapes decode to UTF-8 holding no control
/// character but those in `allowed`, each `%` followed by two
/// hexadecimal digits; `Err` ends a sentence saying which rule it broke.
fn check_escapes(text: &str, allowed: &[u8]) -> Result<(), String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
                .ok_or("has a `%` that isn't followed by two hexadecimal digits")?;
            let byte = u8::from_str_radix(std::str::from_utf8(hex).unwrap_or("00"), 16)
                .unwrap_or_default();
            if byte == 0 {
                return Err("has `%00`, a NUL character".to_string());
            }
            if (byte < 0x20 || byte == 0x7f) && !allowed.contains(&byte) {
                let escape = std::str::from_utf8(hex).unwrap_or_default();
                return Err(format!(
                    "has `%{escape}`, a control character, which has no place in it"
                ));
            }
            decoded.push(byte);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    match std::str::from_utf8(&decoded) {
        Ok(_) => Ok(()),
        Err(_) => Err("decodes to bytes that aren't UTF-8".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(method: &str, target: &str, headers: &[(&str, &[u8])]) -> Result<(), Refusal> {
        let request = hyper::Request::builder()
            .method(method)
            .uri(target)
            .body(())
            .unwrap();
        let mut map = hyper::HeaderMap::new();
        for (name, value) in headers {
            map.append(
                hyper::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                hyper::header::HeaderValue::from_bytes(value).unwrap(),
            );
        }
        check_head(request.method(), request.uri(), &map).map(|_| ())
    }

    fn get(target: &str) -> Result<(), Refusal> {
        check("GET", target, &[("host", b"example.com")])
    }

    fn status(result: Result<(), Refusal>) -> u16 {
        result.err().map_or(200, |refusal| refusal.status)
    }

    /// A target of exactly 8KB is read, and one byte more is 414.
    #[test]
    fn a_target_is_refused_one_byte_past_eight_kilobytes() {
        let at = format!("/{}", "a".repeat(TARGET - 1));
        assert_eq!(status(get(&at)), 200);
        let past = format!("/{}", "a".repeat(TARGET));
        let refused = get(&past).unwrap_err();
        assert_eq!(refused.status, 414);
        assert_eq!(refused.reason, "its target is over 8KB");
    }

    /// 128 segments are read, 129 are 414.
    #[test]
    fn a_path_is_refused_one_segment_past_its_limit() {
        assert_eq!(status(get(&"/a".repeat(SEGMENTS))), 200);
        let refused = get(&"/a".repeat(SEGMENTS + 1)).unwrap_err();
        assert_eq!(refused.status, 414);
        assert_eq!(
            refused.reason,
            "its path has 129 segments, over the 128 allowed"
        );
    }

    /// 1,000 parameters are read, 1,001 are 400, not the 414 of a
    /// target too long; empty pairs between `&`s aren't parameters.
    // describes: "tools/request-lifecycle#head-limits"
    #[test]
    fn a_query_is_refused_one_parameter_past_its_limit() {
        let query = |n: usize| {
            (0..n)
                .map(|i| format!("p{i}=1"))
                .collect::<Vec<_>>()
                .join("&")
        };
        assert_eq!(status(get(&format!("/?{}&&", query(PARAMETERS)))), 200);
        assert_eq!(PARAMETERS, 1000);
        let refused = get(&format!("/?{}", query(PARAMETERS + 1))).unwrap_err();
        assert_eq!(refused.status, 400);
        assert_eq!(
            refused.reason,
            "its query has 1001 parameters, over the 1000 allowed"
        );
    }

    /// Each broken escape is 400 wherever it is, and its nearest good
    /// form is read: `%FF` isn't UTF-8 but `%C3%A9` is, and `%2F` stays an
    /// escape. A control character is refused in a path, and in a query
    /// but for tab, line feed and carriage return, which a form's text
    /// may hold.
    // describes: "tools/request-lifecycle#malformed-requests"
    #[test]
    fn a_target_that_doesn_t_decode_is_refused() {
        for (target, says) in [
            (
                "/a%zzb",
                "its path has a `%` that isn't followed by two hexadecimal digits",
            ),
            (
                "/a%",
                "its path has a `%` that isn't followed by two hexadecimal digits",
            ),
            (
                "/a%F",
                "its path has a `%` that isn't followed by two hexadecimal digits",
            ),
            ("/a%00b", "its path has `%00`, a NUL character"),
            ("/a%FFb", "its path decodes to bytes that aren't UTF-8"),
            (
                "/?q=%zz",
                "its query has a `%` that isn't followed by two hexadecimal digits",
            ),
            ("/?%00=1", "its query has `%00`, a NUL character"),
            ("/?q=%C3", "its query decodes to bytes that aren't UTF-8"),
            (
                "/a%01b",
                "its path has `%01`, a control character, which has no place in it",
            ),
            (
                "/a%1Fb",
                "its path has `%1F`, a control character, which has no place in it",
            ),
            (
                "/a%7fb",
                "its path has `%7f`, a control character, which has no place in it",
            ),
            (
                "/a%0Ab",
                "its path has `%0A`, a control character, which has no place in it",
            ),
            (
                "/?q=a%0Bb",
                "its query has `%0B`, a control character, which has no place in it",
            ),
            (
                "/?q%1B=1",
                "its query has `%1B`, a control character, which has no place in it",
            ),
        ] {
            let refused = get(target).unwrap_err();
            assert_eq!(
                (refused.status, refused.reason.as_str()),
                (400, says),
                "{target}"
            );
        }
        for target in [
            "/caf%C3%A9",
            "/a%2Fb",
            "/?q=%C3%A9&r=a+b",
            "/?q=a%09b%0Ac%0Dd",
            "/a%20b%7Eb",
            "/%EF%BF%BD",
        ] {
            assert_eq!(status(get(target)), 200, "{target}");
        }
    }

    /// Only a path, or `*` for `OPTIONS`: absolute and authority forms,
    /// and `*` for any other method, are 400.
    #[test]
    fn a_target_that_isn_t_a_path_is_refused() {
        let host: &[(&str, &[u8])] = &[("host", b"example.com")];
        assert_eq!(status(check("OPTIONS", "*", host)), 200);
        assert_eq!(status(check("GET", "*", host)), 400);
        assert_eq!(status(check("GET", "http://example.com/a", host)), 400);
        assert_eq!(status(check("CONNECT", "example.com:443", host)), 400);
    }

    /// One `Host` that reads as a host and port is accepted; none, two,
    /// or one that doesn't read, is 400.
    #[test]
    fn a_missing_doubled_or_unreadable_host_is_refused() {
        let ok: &[(&str, &[u8])] = &[("host", b"[::1]:8080")];
        assert_eq!(status(check("GET", "/", ok)), 200);
        for headers in [
            &[][..],
            &[("host", &b"a.example"[..]), ("host", &b"b.example"[..])][..],
            &[("host", &b""[..])][..],
            &[("host", &b"example.com:-5"[..])][..],
            &[("host", &b"example.com:65536"[..])][..],
            &[("host", &b"evil.com/x@y"[..])][..],
        ] {
            assert_eq!(status(check("GET", "/", headers)), 400, "{headers:?}");
        }
    }

    /// A header value is text: bytes that aren't UTF-8 are 400, and one
    /// that is, non-ASCII included, is read as it was sent.
    #[test]
    fn a_header_value_that_isn_t_utf8_is_refused() {
        let refused = check("GET", "/", &[("host", b"a"), ("x-name", b"caf\xe9")]).unwrap_err();
        assert_eq!(
            (refused.status, refused.reason.as_str()),
            (400, "the value of its `x-name` header isn't UTF-8")
        );
        let request = hyper::Request::builder().uri("/").body(()).unwrap();
        let mut map = hyper::HeaderMap::new();
        map.append("host", hyper::header::HeaderValue::from_static("a"));
        map.append(
            "x-name",
            hyper::header::HeaderValue::from_bytes("café".as_bytes()).unwrap(),
        );
        let texts = check_head(request.method(), request.uri(), &map).unwrap();
        assert_eq!(texts[1], ("x-name".to_string(), "café".to_string()));
    }
}
