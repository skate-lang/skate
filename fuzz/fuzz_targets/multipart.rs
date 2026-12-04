//! `multipart` reads strangers' bytes as a `multipart/form-data` body
//! with the boundary `b`, as `decodeForm` does. Whatever the bytes, it
//! returns parts or a refusal at a byte inside the body, never more than
//! 1,000 parts. And parts made from the same bytes, written as `setForm`
//! writes them, read back as they were.

#![no_main]

use libfuzzer_sys::arbitrary::Unstructured;
use libfuzzer_sys::fuzz_target;
use skate_std::multipart::{Part, boundary, parse, write};

/// `decodeForm`'s default `maxFields`.
const PARTS: usize = 1000;

fuzz_target!(|data: &[u8]| {
    match parse(data, "b", PARTS) {
        Ok(parts) => assert!(parts.len() <= PARTS),
        Err(invalid) => assert!(invalid.at <= data.len(), "{invalid:?}"),
    }
    let Ok(written) =
        Unstructured::new(data).arbitrary::<Vec<(bool, String, String, Vec<u8>)>>()
    else {
        return;
    };
    // A name is written with `"` and line breaks as `%22`, `%0D` and
    // `%0A`, and read with those turned back, so a name that has a `%`
    // of its own can't come back as it was: the browser's encoding has
    // the same gap.
    let parts: Vec<Part> = written
        .into_iter()
        .filter(|(_, name, file_name, _)| !name.contains('%') && !file_name.contains('%'))
        .map(|(is_file, name, file_name, contents)| {
            if is_file && !file_name.is_empty() {
                Part::File {
                    name,
                    file_name,
                    content_type: "image/png".to_string(),
                    contents,
                }
            } else {
                Part::Text {
                    name,
                    text: String::from_utf8_lossy(&contents).into_owned(),
                }
            }
        })
        .take(PARTS)
        .collect();
    let (body, content_type) = write(&parts);
    let boundary = boundary(&content_type).expect("written with a boundary");
    match parse(&body, &boundary, PARTS) {
        Ok(read) => assert_eq!(read, parts),
        Err(invalid) => {
            // A part with no name fills no field, and is refused.
            assert!(
                parts.iter().any(|part| match part {
                    Part::Text { name, .. } | Part::File { name, .. } => name.is_empty(),
                }),
                "{invalid:?} for {parts:?}"
            );
        }
    }
});
