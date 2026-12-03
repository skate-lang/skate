//! `url_parse` reads strangers' text as an absolute URL, as `Url.parse`
//! and an HTTP client's redirects do. A URL it reads has a scheme of
//! `http` or `https`, a host in lower case with only the characters a
//! host may have (`_` among them, as a `Host` header allows), a port
//! from 1 to 65535 and a path starting `/`; and written back from its
//! parts, it reads again as the same parts.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_std::http::parse_absolute;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let parts = match parse_absolute(text) {
        Ok(parts) => parts,
        Err((_, at)) => {
            assert!(at <= text.len(), "{text:?} refused at {at}");
            return;
        }
    };
    assert!(matches!(parts.scheme.as_str(), "http" | "https"), "{text:?}");
    assert!(!parts.host.is_empty(), "{text:?}");
    assert!(
        parts
            .host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-._[]:".contains(c)),
        "{text:?}: host {:?}",
        parts.host
    );
    assert!((1..=65535).contains(&parts.port), "{text:?}");
    assert!(parts.raw_path.starts_with('/'), "{text:?}");
    let query = if parts.raw_query.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.raw_query)
    };
    let written = format!(
        "{}://{}:{}{}{query}",
        parts.scheme, parts.host, parts.port, parts.raw_path
    );
    let again = parse_absolute(&written)
        .unwrap_or_else(|(reason, at)| panic!("{text:?} written as {written:?}: {reason} at {at}"));
    assert_eq!(
        (
            &again.scheme,
            &again.host,
            again.port,
            &again.raw_path,
            &again.raw_query
        ),
        (
            &parts.scheme,
            &parts.host,
            parts.port,
            &parts.raw_path,
            &parts.raw_query
        ),
        "{text:?} written as {written:?}"
    );
});
