//! `resp_round_trip` encodes any arguments as a command and reads it
//! back: what comes back must be those arguments, as bulk strings, under
//! a limit of exactly the command's length, and a limit a byte shorter
//! must refuse it.

#![no_main]

use std::convert::Infallible;

use libfuzzer_sys::fuzz_target;
use skate_resp::{Decoder, Failure, Frame, Progress, encode};

fuzz_target!(|arguments: Vec<Vec<u8>>| {
    let mut command = Vec::new();
    encode(&arguments, &mut command);
    let read = Decoder::new(command.len()).decode(&command, |_| Ok::<(), Infallible>(()));
    let expected = Frame::Array(arguments.into_iter().map(Frame::Bulk).collect());
    assert_eq!(
        read,
        Ok(Progress::Frame {
            frame: expected,
            consumed: command.len()
        })
    );
    let short = command.len() - 1;
    let read = Decoder::new(short).decode(&command, |_| Ok::<(), Infallible>(()));
    assert_eq!(read, Err(Failure::TooLarge(short)));
});
