//! Every frame here is written by hand from the RESP3 specification, or
//! copied from what `redis-server` 8.10.1 sent when asked, so a decoder
//! and an encoder that agree on a mistake can't pass for correct. The
//! connection's own tests, against a real server, come with
//! `@skate.redis` in `skate-std`.

use std::cell::Cell;
use std::convert::Infallible;

use super::*;

const MIB: usize = 1 << 20;

/// What decoding `bytes` from the start of a connection gives.
fn decode(bytes: &[u8]) -> std::result::Result<Progress, Failure<Infallible>> {
    Decoder::new(MIB).decode(bytes, |_| Ok(()))
}

/// The one reply `bytes` hold, and nothing after it.
fn frame(bytes: &[u8]) -> Frame {
    match decode(bytes) {
        Ok(Progress::Frame { frame, consumed }) if consumed == bytes.len() => frame,
        other => panic!(
            "{} should be one whole reply, but gave {other:?}",
            bytes.escape_ascii()
        ),
    }
}

/// The reason `bytes` aren't RESP3.
fn refused(bytes: &[u8]) -> String {
    match decode(bytes) {
        Err(Failure::Protocol(reason)) => reason,
        other => panic!(
            "{} should be refused, but gave {other:?}",
            bytes.escape_ascii()
        ),
    }
}

fn bulk(text: &str) -> Frame {
    Frame::Bulk(text.as_bytes().to_vec())
}

fn simple(text: &str) -> Frame {
    Frame::Simple(text.as_bytes().to_vec())
}

fn double(value: f64, text: &str) -> Frame {
    Frame::Double(Double {
        value,
        text: text.into(),
    })
}

// One per type byte.

#[test]
fn reads_a_simple_string() {
    assert_eq!(frame(b"+OK\r\n"), simple("OK"));
    assert_eq!(frame(b"+\r\n"), simple(""));
}

#[test]
fn reads_an_error() {
    assert_eq!(
        frame(b"-WRONGTYPE Operation against a key holding the wrong kind of value\r\n"),
        Frame::Error(b"WRONGTYPE Operation against a key holding the wrong kind of value".to_vec())
    );
}

#[test]
fn reads_a_bulk_error_with_bytes_a_simple_one_cant_hold() {
    assert_eq!(
        frame(b"!22\r\nSYNTAX invalid\r\nsyntax\r\n"),
        Frame::Error(b"SYNTAX invalid\r\nsyntax".to_vec())
    );
}

#[test]
fn reads_an_integer() {
    assert_eq!(frame(b":42\r\n"), Frame::Integer(42));
    assert_eq!(frame(b":-42\r\n"), Frame::Integer(-42));
}

#[test]
fn reads_a_bulk_string() {
    assert_eq!(frame(b"$5\r\nhello\r\n"), bulk("hello"));
    assert_eq!(frame(b"$10\r\n0123456789\r\n"), bulk("0123456789"));
}

#[test]
fn an_empty_bulk_string_isnt_null() {
    assert_eq!(frame(b"$0\r\n\r\n"), bulk(""));
    assert_eq!(frame(b"$-1\r\n"), Frame::Null);
}

#[test]
fn reads_both_resp2_nulls_and_resp3s() {
    // `GET missing` before and after `HELLO 3`.
    assert_eq!(frame(b"$-1\r\n"), Frame::Null);
    assert_eq!(frame(b"*-1\r\n"), Frame::Null);
    assert_eq!(frame(b"_\r\n"), Frame::Null);
}

#[test]
fn reads_a_boolean() {
    assert_eq!(frame(b"#t\r\n"), Frame::Boolean(true));
    assert_eq!(frame(b"#f\r\n"), Frame::Boolean(false));
}

#[test]
fn reads_a_double() {
    // `ZSCORE z m`.
    assert_eq!(frame(b",1.5\r\n"), double(1.5, "1.5"));
}

#[test]
fn reads_a_big_number_as_its_text() {
    // `EVAL "return { big_number = '…' }" 0`.
    assert_eq!(
        frame(b"(123456789012345678901234567890\r\n"),
        Frame::BigNumber("123456789012345678901234567890".into())
    );
    assert_eq!(frame(b"(-1\r\n"), Frame::BigNumber("-1".into()));
}

#[test]
fn reads_a_verbatim_string_with_its_format_apart() {
    // `DEBUG PROTOCOL verbatim`.
    assert_eq!(
        frame(b"=29\r\ntxt:This is a verbatim\nstring\r\n"),
        Frame::Verbatim {
            format: *b"txt",
            text: b"This is a verbatim\nstring".to_vec(),
        }
    );
}

#[test]
fn reads_an_array() {
    assert_eq!(
        frame(b"*3\r\n:1\r\n$1\r\na\r\n_\r\n"),
        Frame::Array(vec![Frame::Integer(1), bulk("a"), Frame::Null])
    );
    assert_eq!(frame(b"*0\r\n"), Frame::Array(vec![]));
}

#[test]
fn reads_a_set() {
    assert_eq!(
        frame(b"~2\r\n$1\r\nx\r\n$1\r\ny\r\n"),
        Frame::Set(vec![bulk("x"), bulk("y")])
    );
}

#[test]
fn reads_a_map_whose_count_is_its_pairs() {
    // `HGETALL h`.
    assert_eq!(
        frame(b"%2\r\n$1\r\na\r\n$1\r\n1\r\n$1\r\nb\r\n$1\r\n2\r\n"),
        Frame::Map(vec![(bulk("a"), bulk("1")), (bulk("b"), bulk("2"))])
    );
    // Read as a count of items, `%2` would end after these two.
    assert_eq!(decode(b"%2\r\n:1\r\n:2\r\n"), Ok(Progress::NeedMore));
    assert_eq!(decode(b"%1\r\n:1\r\n"), Ok(Progress::NeedMore));
    assert_eq!(frame(b"%0\r\n"), Frame::Map(vec![]));
}

#[test]
fn reads_a_push() {
    assert_eq!(
        frame(b">2\r\n$10\r\ninvalidate\r\n*1\r\n$1\r\nt\r\n"),
        Frame::Push(vec![bulk("invalidate"), Frame::Array(vec![bulk("t")])])
    );
}

#[test]
fn drops_an_attribute_and_reads_the_value_after_it() {
    // The shape `DEBUG PROTOCOL attrib` sends.
    let bytes = b"|1\r\n$14\r\nkey-popularity\r\n*2\r\n$7\r\nkey:123\r\n:90\r\n\
                  $39\r\nSome real reply following the attribute\r\n";
    assert_eq!(
        frame(bytes),
        bulk("Some real reply following the attribute")
    );
}

#[test]
fn an_attribute_inside_an_aggregate_isnt_one_of_its_items() {
    assert_eq!(
        frame(b"*2\r\n|1\r\n+a\r\n+b\r\n:1\r\n:2\r\n"),
        Frame::Array(vec![Frame::Integer(1), Frame::Integer(2)])
    );
    assert_eq!(
        frame(b"%1\r\n|1\r\n+a\r\n+b\r\n+key\r\n|0\r\n:1\r\n"),
        Frame::Map(vec![(simple("key"), Frame::Integer(1))])
    );
}

#[test]
fn reads_a_map_in_a_set_in_an_array() {
    assert_eq!(
        frame(b"*2\r\n~1\r\n%2\r\n+k\r\n*2\r\n:1\r\n:2\r\n:3\r\n#f\r\n+v\r\n"),
        Frame::Array(vec![
            Frame::Set(vec![Frame::Map(vec![
                (
                    simple("k"),
                    Frame::Array(vec![Frame::Integer(1), Frame::Integer(2)])
                ),
                (Frame::Integer(3), Frame::Boolean(false)),
            ])]),
            simple("v"),
        ])
    );
    // The `:4` after it is the next reply's.
    assert!(matches!(
        decode(b"*1\r\n~1\r\n%1\r\n+k\r\n:1\r\n:4\r\n"),
        Ok(Progress::Frame { consumed: 20, .. })
    ));
}

#[test]
fn a_push_arrives_before_the_reply() {
    // `CLIENT TRACKING on; GET t`; another connection's `SET t 10`; `PING`.
    let bytes = b">2\r\n$10\r\ninvalidate\r\n*1\r\n$1\r\nt\r\n+PONG\r\n";
    let mut decoder = Decoder::new(MIB);
    let Ok(Progress::Frame { frame, consumed }) =
        decoder.decode(bytes, |_| Ok::<_, Infallible>(()))
    else {
        panic!("the push should come first");
    };
    assert_eq!(
        frame,
        Frame::Push(vec![bulk("invalidate"), Frame::Array(vec![bulk("t")])])
    );
    assert_eq!(consumed, bytes.len() - 7);
    assert_eq!(
        decoder.decode(&bytes[consumed..], |_| Ok::<_, Infallible>(())),
        Ok(Progress::Frame {
            frame: simple("PONG"),
            consumed: 7
        })
    );
}

#[test]
fn reads_pipelined_replies_one_at_a_time() {
    // `SET p 1`, `INCR p`, `GET p` in one write.
    let bytes = b"+OK\r\n:2\r\n$1\r\n2\r\n";
    let mut decoder = Decoder::new(MIB);
    let mut rest = &bytes[..];
    let mut replies = Vec::new();
    while !rest.is_empty() {
        match decoder.decode(rest, |_| Ok::<_, Infallible>(())) {
            Ok(Progress::Frame { frame, consumed }) => {
                replies.push(frame);
                rest = &rest[consumed..];
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(replies, vec![simple("OK"), Frame::Integer(2), bulk("2")]);
}

#[test]
fn an_error_can_sit_inside_an_array() {
    // `MULTI; SET t 1; LPUSH t x; INCR t; EXEC`.
    assert_eq!(
        frame(b"*3\r\n+OK\r\n-WRONGTYPE wrong kind\r\n:2\r\n"),
        Frame::Array(vec![
            simple("OK"),
            Frame::Error(b"WRONGTYPE wrong kind".to_vec()),
            Frame::Integer(2),
        ])
    );
}

// Witnesses that tell the right reading from the nearest wrong one.

#[test]
fn a_bulk_strings_length_ends_it_not_a_delimiter() {
    assert_eq!(
        frame(b"$7\r\na\r\n\0b\r\n\r\n"),
        Frame::Bulk(b"a\r\n\0b\r\n".to_vec())
    );
    assert_eq!(frame(b"$1\r\n\0\r\n"), Frame::Bulk(vec![0]));
}

#[test]
fn reads_integer_signs() {
    assert_eq!(frame(b":0\r\n"), Frame::Integer(0));
    assert_eq!(frame(b":-0\r\n"), Frame::Integer(0));
    assert_eq!(frame(b":+1\r\n"), Frame::Integer(1));
    assert_eq!(frame(b":-1\r\n"), Frame::Integer(-1));
    assert_eq!(frame(b":007\r\n"), Frame::Integer(7));
}

#[test]
fn reads_integers_to_the_ends_of_64_bits_and_no_further() {
    assert_eq!(
        frame(b":9223372036854775807\r\n"),
        Frame::Integer(9223372036854775807)
    );
    assert_eq!(
        frame(b":-9223372036854775808\r\n"),
        Frame::Integer(-9223372036854775808)
    );
    for past in [
        &b":9223372036854775808\r\n"[..],
        b":-9223372036854775809\r\n",
        b":+9223372036854775808\r\n",
        b":99999999999999999999999\r\n",
    ] {
        assert_eq!(
            refused(past),
            "the integer doesn't fit in 64 bits: Redis sends a larger one as a big number (byte 0)"
        );
    }
}

#[test]
fn reads_doubles_in_every_form() {
    assert_eq!(frame(b",1e0\r\n"), double(1.0, "1e0"));
    assert_eq!(frame(b",1E+2\r\n"), double(100.0, "1E+2"));
    assert_eq!(frame(b",-2.5e-3\r\n"), double(-0.0025, "-2.5e-3"));
    assert_eq!(frame(b",+3\r\n"), double(3.0, "+3"));
    assert_eq!(frame(b",inf\r\n"), double(f64::INFINITY, "inf"));
    assert_eq!(frame(b",-inf\r\n"), double(f64::NEG_INFINITY, "-inf"));
    let Frame::Double(nan) = frame(b",nan\r\n") else {
        panic!("nan is a double");
    };
    assert!(nan.value.is_nan());
    assert_eq!(&*nan.text, "nan");
    assert_eq!(frame(b",nan\r\n"), frame(b",nan\r\n"));
    // Equal in value, but not the same double.
    assert_ne!(frame(b",-0\r\n"), frame(b",0\r\n"));
    assert_eq!(frame(b",-0\r\n"), double(-0.0, "-0"));
}

#[test]
fn refuses_doubles_outside_the_grammar() {
    for text in [
        "", "1.", ".5", "1e", "1e+", "+inf", "Infinity", "NaN", "1.5.2", "0x10", "1 ", "--1",
    ] {
        let bytes = format!(",{text}\r\n");
        assert_eq!(
            refused(bytes.as_bytes()),
            format!(
                "a double should be digits with an optional sign, fraction, and exponent, \
                 or `inf`, `-inf`, or `nan`, but it's `{text}` (byte 0)"
            ),
            "{text:?}"
        );
    }
}

// Refusals.

#[test]
fn refuses_an_unknown_type_byte() {
    assert_eq!(
        refused(b"?\r\n"),
        "a value should start with a type byte such as `+`, `$`, or `*`, but this one starts \
         with `?` (byte 0)"
    );
    assert_eq!(
        refused(b"*1\r\n\x00"),
        "a value should start with a type byte such as `+`, `$`, or `*`, but this one starts \
         with the byte 0x00 (byte 4)"
    );
}

#[test]
fn refuses_streamed_strings_and_aggregates() {
    assert_eq!(
        refused(b"*?\r\n:1\r\n.\r\n"),
        "the array is streamed (`?` for its length), which Redis doesn't send and Skate \
         doesn't read (byte 0)"
    );
    assert_eq!(
        refused(b"$?\r\n;4\r\nHell\r\n;0\r\n"),
        "the bulk string is streamed (`?` for its length), which Redis doesn't send and \
         Skate doesn't read (byte 0)"
    );
    for kind in *b"%~>|=!" {
        let reason = refused(&[kind, b'?', b'\r', b'\n']);
        assert!(reason.contains("is streamed"), "{reason}");
    }
    assert_eq!(
        refused(b";4\r\nHell\r\n"),
        "`;` belongs to a streamed string or aggregate, which Redis doesn't send and Skate \
         doesn't read (byte 0)"
    );
}

#[test]
fn refuses_negative_lengths_other_than_resp2s_nulls() {
    assert_eq!(
        refused(b"$-2\r\n"),
        "the bulk string's length can't be negative, other than -1 for null (byte 0)"
    );
    assert_eq!(
        refused(b"*-0\r\n"),
        "the array's length can't be negative, other than -1 for null (byte 0)"
    );
    assert_eq!(
        refused(b"$-01\r\n"),
        "the bulk string's length can't be negative, other than -1 for null (byte 0)"
    );
    assert_eq!(
        refused(b"%-1\r\n"),
        "the map's length can't be negative: only a bulk string or an array can be null, \
         as length -1 (byte 0)"
    );
    for kind in *b"~>|=!" {
        let reason = refused(&[kind, b'-', b'1', b'\r', b'\n']);
        assert!(
            reason.contains("length can't be negative: only"),
            "{reason}"
        );
    }
}

#[test]
fn a_length_is_digits_only() {
    assert_eq!(
        refused(b"$+1\r\na\r\n"),
        "the bulk string's length should be digits, but it has `+` (byte 0)"
    );
    assert_eq!(
        refused(b"* 1\r\n"),
        "the array's length should be digits, but it has the byte 0x20 (byte 0)"
    );
    assert_eq!(
        refused(b"$1a\r\n"),
        "the bulk string's length should be digits, but it has `a` (byte 0)"
    );
    assert_eq!(refused(b"$\r\n"), "the bulk string has no digits (byte 0)");
    assert_eq!(refused(b":\r\n"), "the integer has no digits (byte 0)");
    assert_eq!(refused(b":-\r\n"), "the integer has no digits (byte 0)");
    assert_eq!(
        refused(b":1.5\r\n"),
        "the integer should be digits, after an optional sign, but it has `.` (byte 0)"
    );
    assert_eq!(
        refused(b"*99999999999999999999\r\n"),
        "the array's length is too large to be real (byte 0)"
    );
}

#[test]
fn refuses_a_line_without_its_crlf() {
    assert_eq!(
        refused(b"+OK\n"),
        "the simple string can't hold a line feed without a carriage return before it (byte 0)"
    );
    assert_eq!(
        refused(b"+O\rK\r\n"),
        "the simple string can't hold a carriage return without a line feed after it (byte 0)"
    );
    assert_eq!(
        refused(b":1\n"),
        "the integer's line ends with a line feed but no carriage return before it (byte 0)"
    );
    assert_eq!(
        refused(b":1\r\r"),
        "the integer's line has a carriage return without a line feed after it (byte 0)"
    );
    assert_eq!(
        refused(b"*1\r\n$1\r\nab\r\n"),
        "the bulk string should end with `\\r\\n` after its 1 bytes, but has `b` there (byte 4)"
    );
    assert_eq!(
        refused(b"$1\r\na\r\r"),
        "the bulk string should end with `\\r\\n` after its 1 bytes, but has the byte 0x0d \
         there (byte 0)"
    );
}

#[test]
fn refuses_malformed_short_values() {
    assert_eq!(
        refused(b"#x\r\n"),
        "a boolean should be `#t` or `#f`, but it's `x` (byte 0)"
    );
    assert_eq!(
        refused(b"#tt\r\n"),
        "a boolean should be `#t` or `#f`, but it's `tt` (byte 0)"
    );
    assert_eq!(
        refused(b"_x\r\n"),
        "a null should be `_` alone on its line, but it's `x` (byte 0)"
    );
    for text in ["", "-", "12a", "1.0"] {
        assert_eq!(
            refused(format!("({text}\r\n").as_bytes()),
            format!(
                "a big number should be digits, after an optional sign, but it's `{text}` \
                 (byte 0)"
            )
        );
    }
}

#[test]
fn refuses_a_verbatim_string_without_its_format() {
    assert_eq!(
        refused(b"=3\r\ntxt\r\n"),
        "a verbatim string's length counts its format and colon, so it's at least 4, but \
         this one is 3 (byte 0)"
    );
    assert_eq!(
        refused(b"=5\r\ntxt;x\r\n"),
        "a verbatim string should begin with a three-letter format and a colon, such as \
         `txt:`, but begins `txt;` (byte 0)"
    );
    assert_eq!(
        frame(b"=4\r\nmkd:\r\n"),
        Frame::Verbatim {
            format: *b"mkd",
            text: vec![]
        }
    );
}

#[test]
fn refuses_a_push_inside_another_value() {
    assert_eq!(
        refused(b"*1\r\n>1\r\n+x\r\n"),
        "a push (`>`) arrives only on its own, but this one is inside another value (byte 4)"
    );
    assert_eq!(
        refused(b"|1\r\n>1\r\n"),
        "a push (`>`) arrives only on its own, but this one is inside another value (byte 4)"
    );
}

fn nested(depth: usize) -> Vec<u8> {
    let mut bytes = b"*1\r\n".repeat(depth);
    bytes.extend_from_slice(b":7\r\n");
    bytes
}

#[test]
fn nests_64_deep_and_no_deeper() {
    let mut value = Frame::Integer(7);
    for _ in 0..MAX_DEPTH {
        value = Frame::Array(vec![value]);
    }
    assert_eq!(frame(&nested(64)), value);
    assert_eq!(
        refused(&nested(65)),
        "the reply nests more than 64 arrays, maps, or sets inside each other (byte 256)"
    );
    // Attributes are aggregates too.
    let mut bytes = b"|1\r\n".repeat(65);
    bytes.extend_from_slice(b"+a\r\n");
    assert!(refused(&bytes).starts_with("the reply nests more than 64"));
}

#[test]
fn depth_doesnt_reach_the_stack() {
    // Far past the limit, refused at the 65th without recursing.
    assert!(refused(&nested(100_000)).ends_with("(byte 256)"));
}

/// A `room` that records every request, refusing none.
fn counting(
    log: &Cell<Vec<usize>>,
) -> impl FnMut(usize) -> std::result::Result<(), Infallible> + '_ {
    |bytes| {
        let mut asked = log.take();
        asked.push(bytes);
        log.set(asked);
        Ok(())
    }
}

#[test]
fn never_allocates_from_a_declared_length() {
    let asked = Cell::new(Vec::new());
    // Refused by the limit before anything is read or held.
    for header in [
        &b"$2147483647\r\n"[..],
        b"*2147483647\r\n",
        b"%2147483647\r\n",
    ] {
        assert_eq!(
            Decoder::new(MIB).decode(header, counting(&asked)),
            Err(Failure::TooLarge(MIB))
        );
        assert_eq!(asked.take(), Vec::<usize>::new());
    }
    // With no limit to refuse it, still nothing is held for the items
    // until they arrive, and then only room for those: the one request
    // is the decoder's own note that an array is open, sized by depth.
    let mut decoder = Decoder::new(usize::MAX);
    for header in [&b"*2147483647\r\n"[..], b"$2147483647\r\n"] {
        assert_eq!(
            decoder.decode(header, counting(&asked)),
            Ok(Progress::NeedMore)
        );
    }
    assert_eq!(asked.take(), vec![4 * size_of::<Open>()]);
    assert_eq!(
        decoder.decode(b"abc", counting(&asked)),
        Ok(Progress::NeedMore)
    );
    // The bytes that arrived, four at least.
    assert_eq!(asked.take(), vec![4]);
}

#[test]
fn asks_for_room_before_each_allocation_and_no_more_than_it_holds() {
    let asked = Cell::new(Vec::new());
    let bytes = [b"$1000\r\n".as_slice(), &[b'x'; 1000], b"\r\n"].concat();
    let mut decoder = Decoder::new(MIB);
    let whole = decoder.decode(&bytes, counting(&asked));
    assert!(matches!(whole, Ok(Progress::Frame { .. })));
    assert_eq!(asked.take(), vec![1000]);
    // A byte at a time, it grows by doubling and ends at the same size.
    for byte in &bytes {
        let _ = decoder.decode(std::slice::from_ref(byte), counting(&asked));
    }
    let grown = asked.take();
    assert_eq!(grown.iter().sum::<usize>(), 1000);
    assert_eq!(grown.len(), 9, "{grown:?}");

    // Three items: room for three frames, not the four it starts with.
    let mut decoder = Decoder::new(MIB);
    let _ = decoder.decode(b"*3\r\n:1\r\n:2\r\n:3\r\n", counting(&asked));
    assert_eq!(
        asked.take(),
        vec![4 * size_of::<Open>(), 3 * size_of::<Frame>()]
    );
}

#[test]
fn a_refusal_of_room_ends_the_reply() {
    let mut decoder = Decoder::new(MIB);
    assert_eq!(
        decoder.decode(b"$5\r\nhello\r\n", Err),
        Err(Failure::Room(5))
    );
    assert_eq!(
        decoder.decode(b"+OK\r\n", |_| Ok::<_, usize>(())),
        Err(Failure::Protocol(
            "an earlier reply on this connection couldn't be read, so the replies after it can't be read either"
                .to_string()
        ))
    );
}

#[test]
fn a_reply_may_be_exactly_its_limit_and_no_longer() {
    let bytes = b"*2\r\n$3\r\nabc\r\n+OK\r\n";
    let fits = Decoder::new(bytes.len()).decode(bytes, |_| Ok::<_, Infallible>(()));
    assert!(matches!(fits, Ok(Progress::Frame { consumed: 18, .. })));
    let over = Decoder::new(bytes.len() - 1).decode(bytes, |_| Ok::<_, Infallible>(()));
    assert_eq!(over, Err(Failure::TooLarge(17)));
    // The limit counts each reply on its own.
    let mut decoder = Decoder::new(5);
    for _ in 0..3 {
        assert_eq!(
            decoder.decode(b"+OK\r\n", |_| Ok::<_, Infallible>(())),
            Ok(Progress::Frame {
                frame: simple("OK"),
                consumed: 5
            })
        );
    }
}

/// Counted together, three replies of five bytes fit a limit of fifteen
/// and not of fourteen, though each alone fits five; turned off, each
/// counts on its own again.
#[test]
fn replies_counted_together_share_one_limit() {
    let ok = || {
        Ok(Progress::Frame {
            frame: simple("OK"),
            consumed: 5,
        })
    };
    let mut fits = Decoder::new(15);
    fits.together(true);
    for _ in 0..3 {
        assert_eq!(fits.decode(b"+OK\r\n", |_| Ok::<_, Infallible>(())), ok());
    }
    let mut over = Decoder::new(14);
    over.together(true);
    for _ in 0..2 {
        assert_eq!(over.decode(b"+OK\r\n", |_| Ok::<_, Infallible>(())), ok());
    }
    assert_eq!(
        over.decode(b"+OK\r\n", |_| Ok::<_, Infallible>(())),
        Err(Failure::TooLarge(14))
    );
    let mut apart = Decoder::new(5);
    apart.together(true);
    assert_eq!(apart.decode(b"+OK\r\n", |_| Ok::<_, Infallible>(())), ok());
    apart.together(false);
    for _ in 0..3 {
        assert_eq!(apart.decode(b"+OK\r\n", |_| Ok::<_, Infallible>(())), ok());
    }
}

#[test]
fn a_bulk_length_over_the_limit_is_refused_before_its_bytes() {
    // Nine bytes in all; the header alone shows they won't fit in eight.
    let mut decoder = Decoder::new(8);
    assert_eq!(
        decoder.decode(b"$3\r\n", |_| Ok::<_, Infallible>(())),
        Err(Failure::TooLarge(8))
    );
    // An array that can't fit is refused at its count, too.
    assert_eq!(
        Decoder::new(10).decode(b"*3\r\n", |_| Ok::<_, Infallible>(())),
        Err(Failure::TooLarge(10))
    );
}

#[test]
fn reads_every_kind_with_no_limit_at_all() {
    for bytes in samples() {
        let read = Decoder::new(usize::MAX).decode(bytes, |_| Ok::<_, Infallible>(()));
        assert_eq!(
            read,
            Ok(Progress::Frame {
                frame: frame(bytes),
                consumed: bytes.len()
            })
        );
    }
}

#[test]
fn a_line_with_no_end_stops_at_the_limit() {
    let mut decoder = Decoder::new(64);
    let mut line = vec![b'+'];
    line.extend([b'a'; 63]);
    assert_eq!(
        decoder.decode(&line, |_| Ok::<_, Infallible>(())),
        Ok(Progress::NeedMore)
    );
    assert_eq!(
        decoder.decode(b"a", |_| Ok::<_, Infallible>(())),
        Err(Failure::TooLarge(64))
    );
}

/// One reply of every kind, and several nested.
fn samples() -> Vec<&'static [u8]> {
    vec![
        b"+OK\r\n",
        b"-ERR unknown command\r\n",
        b"!22\r\nSYNTAX invalid\r\nsyntax\r\n",
        b":-42\r\n",
        b"$7\r\na\r\n\0b\r\n\r\n",
        b"$0\r\n\r\n",
        b"$-1\r\n",
        b"*-1\r\n",
        b"_\r\n",
        b"#t\r\n",
        b",-2.5e-3\r\n",
        b",inf\r\n",
        b"(123456789012345678901234567890\r\n",
        b"=29\r\ntxt:This is a verbatim\nstring\r\n",
        b"*0\r\n",
        b"%0\r\n",
        b"*2\r\n~1\r\n%2\r\n+k\r\n*2\r\n:1\r\n:2\r\n:3\r\n#f\r\n+v\r\n",
        b"|1\r\n+a\r\n+b\r\n*2\r\n|0\r\n:1\r\n|1\r\n+c\r\n+d\r\n:2\r\n",
        b">2\r\n$10\r\ninvalidate\r\n*1\r\n$1\r\nt\r\n",
    ]
}

#[test]
fn a_reply_cut_short_anywhere_needs_more() {
    for bytes in samples() {
        let whole = frame(bytes);
        for cut in 0..bytes.len() {
            let mut decoder = Decoder::new(MIB);
            assert_eq!(
                decoder.decode(&bytes[..cut], |_| Ok::<_, Infallible>(())),
                Ok(Progress::NeedMore),
                "{} cut at {cut}",
                bytes.escape_ascii()
            );
            assert_eq!(
                decoder.decode(&bytes[cut..], |_| Ok::<_, Infallible>(())),
                Ok(Progress::Frame {
                    frame: whole.clone(),
                    consumed: bytes.len() - cut
                }),
                "{} cut at {cut}",
                bytes.escape_ascii()
            );
        }
    }
}

#[test]
fn a_reply_a_byte_at_a_time_reads_as_it_does_whole() {
    for bytes in samples() {
        let mut decoder = Decoder::new(MIB);
        let (last, rest) = bytes.split_last().unwrap();
        for byte in rest {
            assert_eq!(
                decoder.decode(std::slice::from_ref(byte), |_| Ok::<_, Infallible>(())),
                Ok(Progress::NeedMore)
            );
        }
        assert_eq!(
            decoder.decode(&[*last], |_| Ok::<_, Infallible>(())),
            Ok(Progress::Frame {
                frame: frame(bytes),
                consumed: 1
            })
        );
    }
}

// The encoder.

#[test]
fn encodes_a_command_as_an_array_of_bulk_strings() {
    let mut out = Vec::new();
    encode(&["SET", "page:/", "0123456789"], &mut out);
    assert_eq!(
        out,
        b"*3\r\n$3\r\nSET\r\n$6\r\npage:/\r\n$10\r\n0123456789\r\n"
    );
}

#[test]
fn encodes_any_bytes_and_appends() {
    let mut out = b"*1\r\n$4\r\nPING\r\n".to_vec();
    encode(&[&b"ECHO"[..], b"", b"\x00\xff\r\n"], &mut out);
    assert_eq!(
        out,
        b"*1\r\n$4\r\nPING\r\n*3\r\n$4\r\nECHO\r\n$0\r\n\r\n$4\r\n\x00\xff\r\n\r\n"
    );
}

#[test]
fn a_command_decodes_back_to_its_arguments() {
    let arguments: [&[u8]; 4] = [b"SET", b"k\r\n", b"", &[0, 255, 13]];
    let mut out = Vec::new();
    encode(&arguments, &mut out);
    assert_eq!(
        frame(&out),
        Frame::Array(
            arguments
                .iter()
                .map(|argument| Frame::Bulk(argument.to_vec()))
                .collect()
        )
    );
}
