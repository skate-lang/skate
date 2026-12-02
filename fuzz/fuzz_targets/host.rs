//! `host` reads strangers' text as a request's `Host`, as the server does
//! before anything else sees the request. A host it reads is the text
//! split, nothing changed: written back, `host` and `:port` are the text
//! again. A host is letters, digits, `-`, `.` and `_`, or an IPv6
//! address in brackets, and a port is 1 to 65535.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_hub::host::parse_authority;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(authority) = parse_authority(text) else {
        return;
    };
    let written = match authority.port {
        Some(port) => format!("{}:{port}", authority.host),
        None => authority.host.to_string(),
    };
    assert_eq!(written, text);
    assert_ne!(authority.port, Some(0), "{text:?}");
    match authority.host.strip_prefix('[') {
        Some(inner) => {
            let inner = inner.strip_suffix(']').expect("a closing `]`");
            assert!(inner.parse::<std::net::Ipv6Addr>().is_ok(), "{text:?}");
        }
        None => assert!(
            !authority.host.is_empty()
                && authority
                    .host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_')),
            "{text:?}"
        ),
    }
});
