//! `Image.parse` on arbitrary bytes, with a small pixel limit: it must
//! return (a picture or a reason) and never panic, hang or allocate past
//! the limit, whatever the decoders do. This tests the limits Skate sets,
//! which the decoders' own fuzzing doesn't.
//!
//! Seed `corpus/image_parse/` with a bomb PNG, a truncated JPEG, a
//! many-scan progressive JPEG, a GIF whose canvas is larger than its
//! frame, and a JPEG for each EXIF orientation.
#![no_main]

use libfuzzer_sys::fuzz_target;

/// Small enough that any picture the fuzzer finds is cheap to decode.
const MAX_PIXELS: i64 = 1 << 20;

fuzz_target!(|data: &[u8]| {
    let started = std::time::Instant::now();
    if let Ok((width, height)) = skate_std::image::parse_for_fuzzing(data, MAX_PIXELS) {
        assert!(i64::from(width) * i64::from(height) <= MAX_PIXELS);
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
});
