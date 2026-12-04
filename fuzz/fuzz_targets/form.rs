//! `form` reads strangers' bytes as a urlencoded form body, and text as a
//! URL's path and query, as `decodeForm`, `request.url.path` and
//! `request.url.query` do. Each must agree with the `url` crate's
//! readers: a form it reads has the pairs `form_urlencoded` finds (the
//! form refuses broken escapes and bytes that aren't UTF-8, which
//! `form_urlencoded` passes through mangled), and never more than 1,000
//! of them; a path or query part decodes as `percent_encoding` decodes
//! it, `+` a space in a query.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_std::http::{form_pairs, path_decode, query_decode};

/// `decodeForm`'s default `maxFields`.
const FIELDS: usize = 1000;

fuzz_target!(|data: &[u8]| {
    match form_pairs(data, FIELDS) {
        Ok(pairs) => {
            assert!(pairs.len() <= FIELDS);
            let theirs: Vec<(String, String)> = url::form_urlencoded::parse(data)
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect();
            assert_eq!(pairs, theirs, "{:?}", String::from_utf8_lossy(data));
        }
        Err((_, at)) => assert!(at <= data.len()),
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let decode = |text: &str| {
        percent_encoding::percent_decode_str(text)
            .decode_utf8_lossy()
            .into_owned()
    };
    assert_eq!(path_decode(text), decode(text), "{text:?}");
    assert_eq!(query_decode(text), decode(&text.replace('+', " ")), "{text:?}");
});
