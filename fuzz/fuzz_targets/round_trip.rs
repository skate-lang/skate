//! `round_trip` compresses any bytes in both formats at every level and
//! reads them back: what comes back must be the input, under a limit of
//! exactly its length, since `compress` can't fail on its input and
//! `decompress` must read whatever `compress` wrote.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_compression::{Format, Level, Limits, compress, decompress};

fuzz_target!(|data: &[u8]| {
    for format in [Format::Gzip, Format::Zstd] {
        for level in [Level::Fastest, Level::Balanced, Level::Smallest] {
            let packed = compress(data, format, level, Limits::none()).unwrap();
            let plain = decompress(&packed, format, data.len(), Limits::none());
            assert_eq!(plain.as_deref(), Ok(data), "{format:?} {level:?}");
        }
    }
});
