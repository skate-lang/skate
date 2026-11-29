//! `parse` reads any text as a `.sk8` file: the parser never panics,
//! the tree it builds holds exactly the text it was given (it's
//! lossless, so the formatter and the language server can rebuild the
//! file from it), and every syntax error, its other labels and its fixes point
//! inside the text, on character boundaries.
//!
//! Seeds are the corpus's `.sk8` files, copied into
//! `fuzz/corpus/parse` by `make fuzz`.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let parse = skate_syntax::parse(text);
    assert_eq!(parse.syntax_node().to_string(), text, "the tree lost text");
    for error in parse.errors() {
        let ranges = std::iter::once(&error.range)
            .chain(error.secondary.iter().map(|(range, _)| range))
            .chain(error.fixes.iter().flat_map(|fix| fix.edits.iter().map(|(range, _)| range)));
        for range in ranges {
            assert!(
                range.start <= range.end && range.end <= text.len(),
                "{range:?} is outside the text: {error:?}"
            );
            assert!(
                text.is_char_boundary(range.start) && text.is_char_boundary(range.end),
                "{range:?} splits a character: {error:?}"
            );
        }
    }
});
