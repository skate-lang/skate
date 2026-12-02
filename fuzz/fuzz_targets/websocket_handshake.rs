//! `websocket_handshake` reads strangers' requests as a WebSocket's
//! opening handshake, as the server does before it holds a connection:
//! the input is a request's head, its method on the first line and a
//! `name: value` header on each after. It must agree with RFC 6455
//! §4.2.1 written out again here: a `GET`, `Upgrade` listing `websocket`
//! and `Connection` listing `upgrade` (any case),
//! `Sec-WebSocket-Version: 13`, and a first `Sec-WebSocket-Key` that is
//! 16 bytes in base64. A key it accepts gets the accept key a second
//! SHA-1 (`sha1_smol`) makes.

#![no_main]

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use libfuzzer_sys::fuzz_target;
use skate_hub::{accept_key, handshake};

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut lines = text.split("\r\n");
    let method = lines.next().unwrap_or_default();
    // Names arrive in lower case, as the server hands them over.
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.to_string()))
        .collect();
    fn values<'a>(
        headers: &'a [(String, String)],
        name: &'a str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        headers
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    let lists = |name: &str, token: &str| {
        values(&headers, name)
            .flat_map(|value| value.split(','))
            .any(|item| item.trim().eq_ignore_ascii_case(token))
    };
    let key = values(&headers, "sec-websocket-key").next().map(str::trim);
    let expected = (method == "GET"
        && lists("upgrade", "websocket")
        && lists("connection", "upgrade")
        && values(&headers, "sec-websocket-version").any(|v| v.trim() == "13"))
    .then_some(key)
    .flatten()
    .filter(|key| BASE64.decode(key).is_ok_and(|bytes| bytes.len() == 16));
    match handshake(method, &headers) {
        Ok(key) => {
            assert_eq!(Some(key.as_str()), expected, "{text:?}");
            let digest = sha1_smol::Sha1::from(format!("{key}{GUID}"))
                .digest()
                .bytes();
            assert_eq!(accept_key(&key), BASE64.encode(digest));
        }
        Err(_) => assert_eq!(expected, None, "{text:?}"),
    }
});
