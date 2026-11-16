//! `resp_split` reads the same bytes whole, in every two pieces, and a
//! byte at a time: a reply arrives in whatever pieces TCP delivers, so
//! each must give the same reply, after the same bytes, or the same
//! failure.

#![no_main]

use std::convert::Infallible;

use libfuzzer_sys::fuzz_target;
use skate_resp::{Decoder, Failure, Frame, Progress};

/// Small, so replies over it are found too.
const MAX_REPLY_BYTES: usize = 1024;

/// Every split of a long input is quadratic: past this, only its start
/// is read.
const MAX_INPUT: usize = 2048;

/// The first reply in `pieces`, and the bytes it took; `None` if the
/// pieces end first.
fn first_reply(pieces: &[&[u8]]) -> Result<Option<(Frame, usize)>, Failure<Infallible>> {
    let mut decoder = Decoder::new(MAX_REPLY_BYTES);
    let mut before = 0;
    for piece in pieces {
        match decoder.decode(piece, |_| Ok(()))? {
            Progress::NeedMore => before += piece.len(),
            Progress::Frame { frame, consumed } => {
                return Ok(Some((frame, before + consumed)));
            }
        }
    }
    Ok(None)
}

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(MAX_INPUT)];
    let whole = first_reply(&[data]);
    for split in 1..data.len() {
        let (first, second) = data.split_at(split);
        assert_eq!(first_reply(&[first, second]), whole, "split at {split}");
    }
    let bytes: Vec<&[u8]> = data.chunks(1).collect();
    assert_eq!(first_reply(&bytes), whole, "a byte at a time");
});
