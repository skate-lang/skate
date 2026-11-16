//! `resp_decode` reads any bytes as replies from a Redis server, one
//! after another as a connection would. Whatever they are, each gives
//! a reply or a failure: never a panic, never more bytes consumed than
//! given, and never room asked for out of proportion to the bytes read
//! (the `-malloc_limit_mb` catches what isn't asked for).

#![no_main]

use std::convert::Infallible;

use libfuzzer_sys::fuzz_target;
use skate_resp::{Decoder, Failure, Progress};

/// Small, so the fuzzer reaches it.
const MAX_REPLY_BYTES: usize = 1 << 16;

/// The most room a byte of reply can need: a map's pair is 64 bytes,
/// four reserved for the first of at least ten bytes, with a 64-deep
/// stack of open aggregates beside it.
const ROOM_PER_BYTE: usize = 64;
const ROOM_FOR_DEPTH: usize = 8192;

fuzz_target!(|data: &[u8]| {
    let mut decoder = Decoder::new(MAX_REPLY_BYTES);
    let mut asked = 0usize;
    let mut rest = data;
    while !rest.is_empty() {
        let room = |bytes: usize| {
            asked += bytes;
            Ok::<(), Infallible>(())
        };
        match decoder.decode(rest, room) {
            Ok(Progress::Frame { consumed, .. }) => {
                assert!(consumed > 0 && consumed <= rest.len(), "consumed {consumed}");
                rest = &rest[consumed..];
            }
            Ok(Progress::NeedMore) | Err(Failure::Protocol(_) | Failure::TooLarge(_)) => break,
            Err(Failure::Room(never)) => match never {},
        }
    }
    assert!(
        asked <= ROOM_PER_BYTE * data.len() + ROOM_FOR_DEPTH,
        "asked for {asked} bytes of room for {} bytes of reply",
        data.len()
    );
});
