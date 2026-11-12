//! Fixtures are made by the `gzip -n` and `zstd` commands, not by this
//! crate, so a round trip through a function that does nothing can't
//! pass for one that works. The language-level cases are in
//! `corpus/features/compression/`.

use std::time::{Duration, Instant};

use super::*;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// `printf 'hello, skate\n' | gzip -n`
const HELLO_GZIP: &str = "1f8b0800000000000003cb48cdc9c9d75128ce4e2c49e502007dabb7d30d000000";
/// `printf 'second\n' | gzip -n`
const SECOND_GZIP: &str = "1f8b08000000000000032b4e4dcecf4be102007ec00f0607000000";
/// `printf 'hello, skate\n' | zstd`
const HELLO_ZSTD: &str = "28b52ffd045869000068656c6c6f2c20736b6174650aeb20c32b";
/// `printf 'second\n' | zstd`
const SECOND_ZSTD: &str = "28b52ffd04583900007365636f6e640a16404c55";
/// An empty frame whose header asks for a 128 MiB window
/// (`zstd -d --memory=8MB` refuses it).
const WIDE_WINDOW_ZSTD: &str = "28b52ffd0088010000";

const MIB: usize = 1 << 20;

fn read(data: &[u8], format: Format) -> Result<Vec<u8>, Failure> {
    decompress(data, format, 8 * MIB, Limits::none())
}

fn reason(result: Result<Vec<u8>, Failure>) -> String {
    match result {
        Err(Failure::Damaged(reason) | Failure::TooLarge(reason)) => reason,
        other => panic!("expected a reason, got {other:?}"),
    }
}

fn write(data: &[u8], format: Format, level: Level) -> Vec<u8> {
    compress(data, format, level, Limits::none()).unwrap()
}

/// Text that compresses, and differently at each level.
fn sample() -> Vec<u8> {
    let mut text = String::new();
    for i in 0..4000 {
        text.push_str(&format!(
            "line {i}: the {} fox, {} times\n",
            ["quick", "slow", "red"][i % 3],
            i * 7 % 13
        ));
    }
    text.into_bytes()
}

#[test]
fn reads_what_the_commands_wrote() {
    assert_eq!(
        read(&hex(HELLO_GZIP), Format::Gzip).unwrap(),
        b"hello, skate\n"
    );
    assert_eq!(
        read(&hex(HELLO_ZSTD), Format::Zstd).unwrap(),
        b"hello, skate\n"
    );
}

#[test]
fn reads_every_member_and_frame_not_only_the_first() {
    let gzip = [hex(HELLO_GZIP), hex(SECOND_GZIP)].concat();
    assert_eq!(
        read(&gzip, Format::Gzip).unwrap(),
        b"hello, skate\nsecond\n"
    );
    let zstd = [hex(HELLO_ZSTD), hex(SECOND_ZSTD)].concat();
    assert_eq!(
        read(&zstd, Format::Zstd).unwrap(),
        b"hello, skate\nsecond\n"
    );
}

#[test]
fn writes_each_format_with_its_own_header() {
    let gzip = write(b"hello, skate\n", Format::Gzip, Level::Balanced);
    // No name, no time, "unknown" system: equal input, equal output.
    assert_eq!(gzip[..10], [0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    let zstd = write(b"hello, skate\n", Format::Zstd, Level::Balanced);
    assert_eq!(zstd[..4], [0x28, 0xb5, 0x2f, 0xfd]);
    // Frame header descriptor: the checksum flag (bit 2) is set.
    assert_eq!(zstd[4] & 0x04, 0x04);
}

#[test]
fn what_is_written_reads_back_with_the_commands_own_reader_too() {
    let data = sample();
    for format in [Format::Gzip, Format::Zstd] {
        for level in [Level::Fastest, Level::Balanced, Level::Smallest] {
            let packed = write(&data, format, level);
            assert!(
                packed.len() < data.len() / 4,
                "{format:?} {level:?} didn't shrink"
            );
            assert_eq!(read(&packed, format).unwrap(), data, "{format:?} {level:?}");
        }
    }
    // And by a reader that isn't ours: flate2's plain decoder.
    let packed = write(&data, Format::Gzip, Level::Balanced);
    let mut plain = Vec::new();
    flate2::read::GzDecoder::new(&packed[..])
        .read_to_end(&mut plain)
        .unwrap();
    assert_eq!(plain, data);
}

#[test]
fn the_levels_differ() {
    let data = sample();
    for format in [Format::Gzip, Format::Zstd] {
        let fastest = write(&data, format, Level::Fastest).len();
        let smallest = write(&data, format, Level::Smallest).len();
        assert!(
            smallest < fastest,
            "{format:?}: {smallest} isn't under {fastest}"
        );
    }
}

#[test]
fn equal_input_gives_equal_output() {
    let data = sample();
    for format in [Format::Gzip, Format::Zstd] {
        assert_eq!(
            write(&data, format, Level::Balanced),
            write(&data, format, Level::Balanced)
        );
    }
}

#[test]
fn empty_data_compresses_and_reads_back_empty() {
    for format in [Format::Gzip, Format::Zstd] {
        let packed = write(b"", format, Level::Balanced);
        assert!(!packed.is_empty());
        assert_eq!(read(&packed, format).unwrap(), b"");
    }
}

#[test]
fn the_limit_is_exact() {
    let packed = hex(HELLO_GZIP); // 13 bytes decompressed
    assert_eq!(
        decompress(&packed, Format::Gzip, 13, Limits::none()).unwrap(),
        b"hello, skate\n"
    );
    assert_eq!(
        reason(decompress(&packed, Format::Gzip, 12, Limits::none())),
        "the data is larger than `maxBytes` (12) once decompressed: if data this large is expected, pass a larger `maxBytes`"
    );
    let packed = hex(HELLO_ZSTD);
    assert!(decompress(&packed, Format::Zstd, 13, Limits::none()).is_ok());
    assert!(matches!(
        decompress(&packed, Format::Zstd, 12, Limits::none()),
        Err(Failure::TooLarge(_))
    ));
}

#[test]
fn a_bomb_stops_at_the_limit_not_at_its_end() {
    let zeros = vec![0; 64 * MIB];
    for format in [Format::Gzip, Format::Zstd] {
        let bomb = write(&zeros, format, Level::Fastest);
        assert!(
            bomb.len() < 400 * 1024,
            "{format:?} bomb is {} bytes",
            bomb.len()
        );
        let started = Instant::now();
        assert!(matches!(
            decompress(&bomb, format, MIB, Limits::none()),
            Err(Failure::TooLarge(_))
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

#[test]
fn data_past_the_room_left_is_no_room_not_too_large() {
    let packed = write(&sample(), Format::Zstd, Level::Balanced);
    let limits = Limits {
        room: 1000,
        deadline: None,
    };
    assert!(matches!(
        decompress(&packed, Format::Zstd, 8 * MIB, limits),
        Err(Failure::NoRoom(_))
    ));
}

#[test]
fn time_running_out_stops_both_directions() {
    let past = Limits {
        room: usize::MAX,
        deadline: Some(Instant::now()),
    };
    assert_eq!(
        compress(&sample(), Format::Zstd, Level::Balanced, past),
        Err(Stopped::OutOfTime)
    );
    assert_eq!(
        decompress(&hex(HELLO_GZIP), Format::Gzip, 100, past),
        Err(Failure::OutOfTime)
    );
}

#[test]
fn the_wrong_format_is_named() {
    assert_eq!(
        reason(read(&hex(HELLO_ZSTD), Format::Gzip)),
        "these bytes are zstd, not gzip (they begin 28 b5 2f fd): pass 'zstd'"
    );
    assert_eq!(
        reason(read(&hex(HELLO_GZIP), Format::Zstd)),
        "these bytes are gzip, not zstd (they begin 1f 8b 08 00): pass 'gzip'"
    );
    assert_eq!(
        reason(read(b"{\"a\": 1}", Format::Gzip)),
        "these bytes aren't gzip: gzip data begins 1f 8b, and these begin 7b 22 61 22"
    );
}

#[test]
fn empty_input_is_damaged() {
    assert_eq!(
        reason(read(b"", Format::Gzip)),
        "there are no bytes to decompress: an empty value isn't gzip"
    );
    assert_eq!(
        reason(read(b"", Format::Zstd)),
        "there are no bytes to decompress: an empty value isn't zstd"
    );
}

#[test]
fn cut_short() {
    let gzip = hex(HELLO_GZIP);
    assert_eq!(
        reason(read(&gzip[..gzip.len() - 3], Format::Gzip)),
        "the gzip data is cut short: it ends before its checksum"
    );
    let zstd = hex(HELLO_ZSTD);
    assert_eq!(
        reason(read(&zstd[..zstd.len() - 3], Format::Zstd)),
        "the zstd data is cut short: it ends partway through a frame"
    );
}

#[test]
fn a_flipped_bit_fails_the_checksum() {
    // The last byte of the text, inside a stored (uncompressed) block
    // for zstd and inside the deflate data for gzip: both decode, and
    // only the checksum can tell.
    let mut zstd = hex(HELLO_ZSTD);
    let at = zstd.len() - 5;
    zstd[at] ^= 0x01;
    assert_eq!(
        reason(read(&zstd, Format::Zstd)),
        "the zstd data is damaged: its checksum doesn't match what was decompressed"
    );
    let mut gzip = hex(HELLO_GZIP);
    // The stored CRC-32, so the deflate data still decodes.
    let at = gzip.len() - 8;
    gzip[at] ^= 0x01;
    assert_eq!(
        reason(read(&gzip, Format::Gzip)),
        "the gzip data is damaged: its checksum doesn't match what was decompressed"
    );
}

#[test]
fn trailing_bytes_are_named() {
    let gzip = [hex(HELLO_GZIP), b"junk".to_vec()].concat();
    assert_eq!(
        reason(read(&gzip, Format::Gzip)),
        "4 bytes follow the end of the gzip data, and they aren't gzip"
    );
    let zstd = [hex(HELLO_ZSTD), b"j".to_vec()].concat();
    assert_eq!(
        reason(read(&zstd, Format::Zstd)),
        "1 byte follows the end of the zstd data, and it isn't zstd"
    );
}

#[test]
fn a_window_past_8_mib_is_refused_before_it_is_allocated() {
    assert_eq!(
        reason(read(&hex(WIDE_WINDOW_ZSTD), Format::Zstd)),
        "the zstd data asks for a window larger than 8 MiB, which Skate doesn't read: it was made with `zstd --long` or `--ultra`"
    );
}

#[test]
fn smallest_on_a_large_input_still_reads_back_under_the_window_cap() {
    // Past 8 MiB of varied data, where level 19 alone could choose a
    // wider window than `decompress` reads.
    let mut data = Vec::with_capacity(9 * MIB);
    let mut state: u32 = 1;
    while data.len() < 9 * MIB {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        data.push(b'a' + (state >> 16) as u8 % 16);
    }
    let packed = write(&data, Format::Zstd, Level::Smallest);
    assert_eq!(
        decompress(&packed, Format::Zstd, 10 * MIB, Limits::none()).unwrap(),
        data
    );
}

#[test]
fn names_are_the_skate_values() {
    assert_eq!(Format::from_name("gzip"), Some(Format::Gzip));
    assert_eq!(Format::from_name("zstd"), Some(Format::Zstd));
    assert_eq!(Format::from_name("gz"), None);
    assert_eq!(Level::from_name("smallest"), Some(Level::Smallest));
    assert_eq!(Level::from_name("9"), None);
}
