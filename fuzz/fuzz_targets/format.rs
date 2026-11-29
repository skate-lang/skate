//! `format` formats any text that parses: formatting never panics,
//! formatting the result again changes nothing (one style, reached in
//! one pass), and the result means what the text did, in the sense of
//! `skate_format::meaning`, which excludes only the rewrites the
//! formatter is allowed to make.
//!
//! Seeds are the corpus's `.sk8` files, copied into
//! `fuzz/corpus/format` by `make fuzz`.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(formatted) = skate_format::format(text) else {
        return;
    };
    let again = skate_format::format(&formatted)
        .unwrap_or_else(|errors| panic!("the formatted text doesn't parse: {errors:?}\n{formatted}"));
    assert_eq!(again, formatted, "formatting twice changed the text");
    assert_eq!(
        skate_format::meaning(&formatted),
        skate_format::meaning(text),
        "formatting changed the meaning:\n{formatted}"
    );
});
