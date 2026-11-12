//! `decompress` reads strangers' bytes in both formats, through
//! libzstd (C) for zstd. Whatever the input, it must return data or a
//! failure: never panic, never crash, never produce more than its limit.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_compression::{Failure, Format, Limits, decompress};

/// Small, so a bomb reaches it quickly.
const MAX_BYTES: usize = 1 << 16;

fuzz_target!(|data: &[u8]| {
    for format in [Format::Gzip, Format::Zstd] {
        // The fuzzer finds inputs that begin right much faster when it
        // is also handed them with the magic already in place.
        let magic: &[u8] = match format {
            Format::Gzip => &[0x1f, 0x8b, 0x08],
            Format::Zstd => &[0x28, 0xb5, 0x2f, 0xfd],
        };
        let prefixed = [magic, data].concat();
        for input in [data, &prefixed[..]] {
            match decompress(input, format, MAX_BYTES, Limits::none()) {
                Ok(plain) => assert!(plain.len() <= MAX_BYTES),
                Err(Failure::Damaged(_) | Failure::TooLarge(_)) => {}
                Err(other) => panic!("no limits were set, and yet {other:?}"),
            }
        }
    }
});
