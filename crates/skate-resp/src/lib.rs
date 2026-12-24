//! RESP3, the protocol Redis speaks, for the standard library's
//! `@skate.redis`.
//!
//! A command goes out as an array of bulk strings; a reply comes back
//! as one of RESP3's sixteen types. The reply is read from a server the
//! program doesn't control, so the decoder treats its bytes as a
//! stranger's: it never allocates from a length the bytes declare, only
//! as data actually arrives; it stops a reply at a byte limit the
//! caller sets, and refuses a declared length past it before reading
//! any of it; it nests at most [`MAX_DEPTH`] aggregates, without
//! recursion; and it asks the caller for room before every allocation.
//! Anything unexpected is a [`Failure`], never a panic.
//!
//! Neither direction knows about sockets. The decoder is fed whatever
//! pieces the connection reads and keeps its place between them, so a
//! caller reading a blocking stream under a deadline calls it once per
//! read and never re-reads what it has already given.

use std::mem;

/// The deepest a reply may nest aggregates (arrays, maps, sets, pushes,
/// attributes). The deepest core reply is under ten; hiredis allows
/// 1024, recursively.
pub const MAX_DEPTH: usize = 64;

/// Appends `arguments` to `out` as a command: an array with one bulk
/// string per argument, so any bytes at all can be sent. Several
/// commands appended to one buffer are a pipeline.
pub fn encode<A: AsRef<[u8]>>(arguments: &[A], out: &mut Vec<u8>) {
    header(out, b'*', arguments.len());
    for argument in arguments {
        let bytes = argument.as_ref();
        header(out, b'$', bytes.len());
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    }
}

fn header(out: &mut Vec<u8>, kind: u8, length: usize) {
    out.push(kind);
    let mut digits = [0; 20];
    let mut at = digits.len();
    let mut rest = length;
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    out.extend_from_slice(&digits[at..]);
    out.extend_from_slice(b"\r\n");
}

/// A reply, or one value inside one.
///
/// Attributes (`|`) aren't here: they're read, held to every limit and
/// dropped, since Redis sends them only to `DEBUG PROTOCOL attrib`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// `+`: a short status such as `OK`. Never holds a CR or LF.
    Simple(Vec<u8>),
    /// `-` and `!` (a bulk error, which may hold any bytes): an error
    /// reply, whose first word is usually its code (`WRONGTYPE`).
    Error(Vec<u8>),
    /// `:`
    Integer(i64),
    /// `$`: any bytes; its length, not a delimiter, ends it.
    Bulk(Vec<u8>),
    /// `=`: text with its three-character format, such as `txt` or
    /// `mkd`.
    Verbatim { format: [u8; 3], text: Vec<u8> },
    /// `,`
    Double(Double),
    /// `(`: an integer of any size, as sent: digits, after an optional
    /// sign.
    BigNumber(Box<str>),
    /// `#`
    Boolean(bool),
    /// `_`, and RESP2's null bulk string (`$-1`) and null array (`*-1`).
    Null,
    /// `*`
    Array(Vec<Frame>),
    /// `~`
    Set(Vec<Frame>),
    /// `%`: pairs in the order sent.
    Map(Vec<(Frame, Frame)>),
    /// `>`: data the server sends unasked, such as a client-tracking
    /// invalidation, ahead of a reply. Only ever a whole reply, never
    /// inside another value.
    Push(Vec<Frame>),
}

/// A double, with the text it was read from, so a `decimal` can be read
/// exactly. The text is `inf`, `-inf` or `nan`, or digits after an
/// optional sign, with an optional fraction and exponent.
///
/// Two are equal when their bits and texts are: `nan` equals `nan`, and
/// `-0` isn't `0`.
#[derive(Debug, Clone)]
pub struct Double {
    pub value: f64,
    pub text: Box<str>,
}

impl PartialEq for Double {
    fn eq(&self, other: &Double) -> bool {
        self.value.to_bits() == other.value.to_bits() && self.text == other.text
    }
}

impl Eq for Double {}

/// What [`Decoder::decode`] made of the bytes it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Every byte was read and the reply isn't complete: read more and
    /// pass only the new bytes.
    NeedMore,
    /// A whole reply, from the first `consumed` bytes. The bytes after
    /// them belong to the next reply.
    Frame { frame: Frame, consumed: usize },
}

/// Why a reply couldn't be read. Each one leaves the connection's
/// stream at an unknown point: drop the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure<E> {
    /// The bytes aren't RESP3, or are a part of it Skate doesn't read
    /// (streamed strings and aggregates). The reason says how, for a
    /// person, with the byte's offset in the reply.
    Protocol(String),
    /// The reply is longer than the limit the decoder was made with,
    /// in bytes.
    TooLarge(usize),
    /// The caller's `room` refused an allocation: its own error.
    Room(E),
}

/// Reads replies from a connection's bytes, in whatever pieces they
/// arrive. One decoder per connection: a reply that ends partway
/// through a piece leaves the rest for the next call.
#[derive(Debug)]
pub struct Decoder {
    max_reply_bytes: usize,
    /// Bytes of the current reply read so far: of every reply since
    /// [`Decoder::together`] was turned on, while it is.
    read: usize,
    /// Whether replies count against the limit as one.
    together: bool,
    /// Where the value being read began, in the current reply.
    start: usize,
    state: State,
    /// The aggregates the value being read is inside, outermost first.
    open: Vec<Open>,
    /// The text of a line being read, kept between lines when the line
    /// doesn't become a value's own.
    line: Vec<u8>,
    failed: bool,
}

#[derive(Debug)]
enum State {
    /// Waiting for a type byte.
    Type,
    /// Reading a length or an integer, a digit at a time.
    Number(NumberLine),
    /// Reading a line of text into `line`.
    Text { of: Texted, cr: bool },
    /// Reading the bytes a length announced.
    Payload {
        of: Payload,
        bytes: Vec<u8>,
        left: usize,
    },
    /// Reading the CR LF after them: `seen` of the two so far.
    PayloadEnd {
        of: Payload,
        bytes: Vec<u8>,
        seen: u8,
    },
}

#[derive(Debug)]
struct NumberLine {
    of: Numbered,
    sign: Sign,
    magnitude: u64,
    digits: usize,
    /// A carriage return was the last byte.
    cr: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    None,
    Plus,
    Minus,
}

/// What a number line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Numbered {
    Integer,
    Length(Payload),
    Count(Aggregate),
}

/// The types whose bytes follow a length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Payload {
    Bulk,
    BulkError,
    Verbatim,
}

/// The types whose items follow a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aggregate {
    Array,
    Set,
    Map,
    Push,
    Attribute,
}

/// The types that are one line of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Texted {
    Simple,
    Error,
    Double,
    BigNumber,
    Boolean,
    Null,
}

#[derive(Debug)]
enum Open {
    /// An array, set or push.
    List {
        of: Aggregate,
        left: usize,
        items: Vec<Frame>,
    },
    Map {
        left: usize,
        pairs: Vec<(Frame, Frame)>,
        key: Option<Frame>,
    },
    /// Read and dropped: `left` counts keys and values both.
    Attribute { left: usize },
}

impl Payload {
    fn name(self) -> &'static str {
        match self {
            Payload::Bulk => "bulk string",
            Payload::BulkError => "bulk error",
            Payload::Verbatim => "verbatim string",
        }
    }
}

impl Aggregate {
    fn name(self) -> &'static str {
        match self {
            Aggregate::Array => "array",
            Aggregate::Set => "set",
            Aggregate::Map => "map",
            Aggregate::Push => "push",
            Aggregate::Attribute => "attribute",
        }
    }

    /// The fewest bytes one of its entries can take: `_\r\n` per item,
    /// two per pair.
    fn least_bytes(self, count: usize) -> Option<usize> {
        let items = match self {
            Aggregate::Map | Aggregate::Attribute => count.checked_mul(2)?,
            _ => count,
        };
        items.checked_mul(3)
    }

    fn frame(self, items: Vec<Frame>) -> Frame {
        match self {
            Aggregate::Set => Frame::Set(items),
            Aggregate::Push => Frame::Push(items),
            _ => Frame::Array(items),
        }
    }
}

impl Numbered {
    fn name(self) -> &'static str {
        match self {
            Numbered::Integer => "integer",
            Numbered::Length(of) => of.name(),
            Numbered::Count(of) => of.name(),
        }
    }

    /// RESP2's nulls are the only negative lengths.
    fn nullable(self) -> bool {
        matches!(
            self,
            Numbered::Length(Payload::Bulk) | Numbered::Count(Aggregate::Array)
        )
    }
}

impl Texted {
    fn name(self) -> &'static str {
        match self {
            Texted::Simple => "simple string",
            Texted::Error => "error",
            Texted::Double => "double",
            Texted::BigNumber => "big number",
            Texted::Boolean => "boolean",
            Texted::Null => "null",
        }
    }
}

type Result<T, E> = std::result::Result<T, Failure<E>>;

impl Decoder {
    /// A decoder for one connection, refusing any reply longer than
    /// `max_reply_bytes`.
    pub fn new(max_reply_bytes: usize) -> Decoder {
        Decoder {
            max_reply_bytes,
            read: 0,
            together: false,
            start: 0,
            state: State::Type,
            open: Vec::new(),
            line: Vec::new(),
            failed: false,
        }
    }

    /// Counts the replies read from now on against the limit as one,
    /// for a pipeline, whose replies are one answer; `false` counts each
    /// reply on its own again, from the next.
    pub fn together(&mut self, on: bool) {
        self.together = on;
        if !on {
            self.read = 0;
        }
    }

    /// Reads `input`, the bytes that arrived since the last call, as
    /// far as the end of a reply. `room` is called with a number of
    /// bytes before each allocation that size, and its error, if any,
    /// ends the reply as [`Failure::Room`].
    ///
    /// After a failure the decoder refuses everything: the stream is at
    /// an unknown point, and the connection has to go.
    pub fn decode<E>(
        &mut self,
        input: &[u8],
        mut room: impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Progress, E> {
        if self.failed {
            return Err(Failure::Protocol(
                "an earlier reply on this connection couldn't be read, so the replies after it can't be read either"
                    .to_string(),
            ));
        }
        let result = self.run(input, &mut room);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn run<E>(
        &mut self,
        input: &[u8],
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Progress, E> {
        let mut at = 0;
        while at < input.len() {
            let state = mem::replace(&mut self.state, State::Type);
            let done = match state {
                State::Type => {
                    self.type_byte(input, &mut at)?;
                    None
                }
                State::Number(line) => self.number(input, &mut at, line, room)?,
                State::Text { of, cr } => self.text(input, &mut at, of, cr, room)?,
                State::Payload { of, bytes, left } => {
                    self.payload(input, &mut at, of, bytes, left, room)?;
                    None
                }
                State::PayloadEnd { of, bytes, seen } => {
                    self.payload_end(input, &mut at, of, bytes, seen, room)?
                }
            };
            if let Some(frame) = done {
                if !self.together {
                    self.read = 0;
                }
                return Ok(Progress::Frame {
                    frame,
                    consumed: at,
                });
            }
        }
        Ok(Progress::NeedMore)
    }

    /// Counts `bytes` more of the reply as read.
    fn take<E>(&mut self, bytes: usize) -> Result<(), E> {
        match self.read.checked_add(bytes) {
            Some(read) if read <= self.max_reply_bytes => {
                self.read = read;
                Ok(())
            }
            _ => Err(Failure::TooLarge(self.max_reply_bytes)),
        }
    }

    fn protocol<T, E>(&self, reason: String) -> Result<T, E> {
        Err(Failure::Protocol(format!("{reason} (byte {})", self.start)))
    }

    fn type_byte<E>(&mut self, input: &[u8], at: &mut usize) -> Result<(), E> {
        let byte = input[*at];
        self.start = self.read;
        self.take(1)?;
        *at += 1;
        let number = |of| {
            State::Number(NumberLine {
                of,
                sign: Sign::None,
                magnitude: 0,
                digits: 0,
                cr: false,
            })
        };
        let text = |of| State::Text { of, cr: false };
        self.state = match byte {
            b'+' => text(Texted::Simple),
            b'-' => text(Texted::Error),
            b',' => text(Texted::Double),
            b'(' => text(Texted::BigNumber),
            b'#' => text(Texted::Boolean),
            b'_' => text(Texted::Null),
            b':' => number(Numbered::Integer),
            b'$' => number(Numbered::Length(Payload::Bulk)),
            b'!' => number(Numbered::Length(Payload::BulkError)),
            b'=' => number(Numbered::Length(Payload::Verbatim)),
            b'*' => number(Numbered::Count(Aggregate::Array)),
            b'~' => number(Numbered::Count(Aggregate::Set)),
            b'%' => number(Numbered::Count(Aggregate::Map)),
            b'>' => number(Numbered::Count(Aggregate::Push)),
            b'|' => number(Numbered::Count(Aggregate::Attribute)),
            b';' | b'.' => {
                return self.protocol(format!(
                    "{} belongs to a streamed string or aggregate, which Redis doesn't send \
                     and Skate doesn't read",
                    shown(byte)
                ));
            }
            _ => {
                return self.protocol(format!(
                    "a value should start with a type byte such as `+`, `$`, or `*`, \
                     but this one starts with {}",
                    shown(byte)
                ));
            }
        };
        Ok(())
    }

    fn number<E>(
        &mut self,
        input: &[u8],
        at: &mut usize,
        mut line: NumberLine,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        let name = line.of.name();
        while *at < input.len() {
            let byte = input[*at];
            self.take(1)?;
            *at += 1;
            if line.cr {
                if byte != b'\n' {
                    return self.protocol(format!(
                        "the {name}'s line has a carriage return without a line feed after it"
                    ));
                }
                return self.number_done(line, room);
            }
            let first = line.digits == 0 && line.sign == Sign::None;
            match byte {
                b'0'..=b'9' => {
                    // An integer reaches i64's least value; a length or
                    // count stops at its greatest, far past any limit.
                    let most = if line.sign == Sign::Minus && line.of == Numbered::Integer {
                        1 << 63
                    } else {
                        i64::MAX as u64
                    };
                    let next = line
                        .magnitude
                        .checked_mul(10)
                        .and_then(|value| value.checked_add(u64::from(byte - b'0')))
                        .filter(|value| *value <= most);
                    let Some(next) = next else {
                        return self.protocol(if line.of == Numbered::Integer {
                            "the integer doesn't fit in 64 bits: Redis sends a larger one as a \
                             big number"
                                .to_string()
                        } else {
                            format!("the {name}'s length is too large to be real")
                        });
                    };
                    line.magnitude = next;
                    line.digits += 1;
                }
                b'-' if first && (line.of == Numbered::Integer || line.of.nullable()) => {
                    line.sign = Sign::Minus;
                }
                b'-' if first => {
                    return self.protocol(format!(
                        "the {name}'s length can't be negative: only a bulk string or an array \
                         can be null, as length -1"
                    ));
                }
                b'+' if first && line.of == Numbered::Integer => line.sign = Sign::Plus,
                b'?' if first && line.of != Numbered::Integer => {
                    return self.protocol(format!(
                        "the {name} is streamed (`?` for its length), which Redis doesn't send \
                         and Skate doesn't read"
                    ));
                }
                b'\r' => line.cr = true,
                b'\n' => {
                    return self.protocol(format!(
                        "the {name}'s line ends with a line feed but no carriage return before it"
                    ));
                }
                _ => {
                    let what = if line.of == Numbered::Integer {
                        "the integer should be digits, after an optional sign".to_string()
                    } else {
                        format!("the {name}'s length should be digits")
                    };
                    return self.protocol(format!("{what}, but it has {}", shown(byte)));
                }
            }
        }
        self.state = State::Number(line);
        Ok(None)
    }

    fn number_done<E>(
        &mut self,
        line: NumberLine,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        let NumberLine {
            of,
            sign,
            magnitude,
            digits,
            ..
        } = line;
        if digits == 0 {
            return self.protocol(format!("the {} has no digits", of.name()));
        }
        // On a 64-bit machine every length fits; elsewhere one that
        // doesn't is past any limit.
        let count = usize::try_from(magnitude).unwrap_or(usize::MAX);
        match of {
            Numbered::Integer => {
                let value = if sign == Sign::Minus {
                    0i64.wrapping_sub_unsigned(magnitude)
                } else {
                    magnitude as i64
                };
                self.complete(Frame::Integer(value), room)
            }
            _ if sign == Sign::Minus => {
                if magnitude == 1 && digits == 1 {
                    return self.complete(Frame::Null, room);
                }
                self.protocol(format!(
                    "the {}'s length can't be negative, other than -1 for null",
                    of.name()
                ))
            }
            Numbered::Length(payload) => self.start_payload(payload, count),
            Numbered::Count(aggregate) => self.open(aggregate, count, room),
        }
    }

    fn start_payload<E>(&mut self, of: Payload, length: usize) -> Result<Option<Frame>, E> {
        // Refused before any of it is read, let alone held.
        let fits = length
            .checked_add(2)
            .and_then(|bytes| self.read.checked_add(bytes))
            .is_some_and(|end| end <= self.max_reply_bytes);
        if !fits {
            return Err(Failure::TooLarge(self.max_reply_bytes));
        }
        if of == Payload::Verbatim && length < 4 {
            return self.protocol(format!(
                "a verbatim string's length counts its format and colon, so it's at least 4, \
                 but this one is {length}"
            ));
        }
        self.state = if length == 0 {
            State::PayloadEnd {
                of,
                bytes: Vec::new(),
                seen: 0,
            }
        } else {
            State::Payload {
                of,
                bytes: Vec::new(),
                left: length,
            }
        };
        Ok(None)
    }

    fn payload<E>(
        &mut self,
        input: &[u8],
        at: &mut usize,
        of: Payload,
        mut bytes: Vec<u8>,
        mut left: usize,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<(), E> {
        let arrived = left.min(input.len() - *at);
        // Within the limit: `start_payload` counted it.
        self.take(arrived)?;
        let ceiling = bytes.len() + left;
        reserve(&mut bytes, arrived, ceiling, room)?;
        bytes.extend_from_slice(&input[*at..*at + arrived]);
        *at += arrived;
        left -= arrived;
        self.state = if left == 0 {
            State::PayloadEnd { of, bytes, seen: 0 }
        } else {
            State::Payload { of, bytes, left }
        };
        Ok(())
    }

    fn payload_end<E>(
        &mut self,
        input: &[u8],
        at: &mut usize,
        of: Payload,
        bytes: Vec<u8>,
        mut seen: u8,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        while *at < input.len() {
            let byte = input[*at];
            self.take(1)?;
            *at += 1;
            if byte != b"\r\n"[usize::from(seen)] {
                return self.protocol(format!(
                    "the {} should end with `\\r\\n` after its {} bytes, but has {} there",
                    of.name(),
                    bytes.len(),
                    shown(byte)
                ));
            }
            seen += 1;
            if seen == 2 {
                let frame = match of {
                    Payload::Bulk => Frame::Bulk(bytes),
                    Payload::BulkError => Frame::Error(bytes),
                    Payload::Verbatim => self.verbatim(bytes)?,
                };
                return self.complete(frame, room);
            }
        }
        self.state = State::PayloadEnd { of, bytes, seen };
        Ok(None)
    }

    fn verbatim<E>(&self, mut bytes: Vec<u8>) -> Result<Frame, E> {
        let format = [bytes[0], bytes[1], bytes[2]];
        if bytes[3] != b':' || !format.iter().all(u8::is_ascii_alphanumeric) {
            return self.protocol(format!(
                "a verbatim string should begin with a three-letter format and a colon, \
                 such as `txt:`, but begins `{}`",
                bytes[..4].escape_ascii()
            ));
        }
        bytes.drain(..4);
        Ok(Frame::Verbatim {
            format,
            text: bytes,
        })
    }

    fn text<E>(
        &mut self,
        input: &[u8],
        at: &mut usize,
        of: Texted,
        mut cr: bool,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        while *at < input.len() {
            if cr {
                let byte = input[*at];
                self.take(1)?;
                *at += 1;
                if byte != b'\n' {
                    return self.protocol(format!(
                        "the {} can't hold a carriage return without a line feed after it",
                        of.name()
                    ));
                }
                return self.text_done(of, room);
            }
            // Only as far as the limit, so a reply that's too long is
            // found at the same byte however it arrives.
            let room_left = self.max_reply_bytes - self.read;
            let window = &input[*at..*at + room_left.min(input.len() - *at)];
            match window.iter().position(|&b| b == b'\r' || b == b'\n') {
                Some(end) if window[end] == b'\n' => {
                    return self.protocol(format!(
                        "the {} can't hold a line feed without a carriage return before it",
                        of.name()
                    ));
                }
                Some(end) => {
                    self.take(end + 1)?;
                    let ceiling = self.max_reply_bytes;
                    reserve(&mut self.line, end, ceiling, room)?;
                    self.line.extend_from_slice(&window[..end]);
                    *at += end + 1;
                    cr = true;
                }
                None if window.len() < input.len() - *at => {
                    return Err(Failure::TooLarge(self.max_reply_bytes));
                }
                None => {
                    self.take(window.len())?;
                    let ceiling = self.max_reply_bytes;
                    reserve(&mut self.line, window.len(), ceiling, room)?;
                    self.line.extend_from_slice(window);
                    *at += window.len();
                }
            }
        }
        self.state = State::Text { of, cr };
        Ok(None)
    }

    fn text_done<E>(
        &mut self,
        of: Texted,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        let frame = match of {
            Texted::Simple => Frame::Simple(mem::take(&mut self.line)),
            Texted::Error => Frame::Error(mem::take(&mut self.line)),
            Texted::Null => {
                if !self.line.is_empty() {
                    return self.line_refused("a null should be `_` alone on its line");
                }
                Frame::Null
            }
            Texted::Boolean => {
                let value = match self.line[..] {
                    [b't'] => true,
                    [b'f'] => false,
                    _ => return self.line_refused("a boolean should be `#t` or `#f`"),
                };
                self.line.clear();
                Frame::Boolean(value)
            }
            Texted::BigNumber => {
                let digits = self
                    .line
                    .strip_prefix(b"-")
                    .or(self.line.strip_prefix(b"+"));
                let digits = digits.unwrap_or(&self.line);
                if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
                    return self
                        .line_refused("a big number should be digits, after an optional sign");
                }
                Frame::BigNumber(ascii(mem::take(&mut self.line)))
            }
            Texted::Double => {
                let Some(value) = double(&self.line) else {
                    return self.line_refused(
                        "a double should be digits with an optional sign, fraction, and \
                         exponent, or `inf`, `-inf`, or `nan`",
                    );
                };
                Frame::Double(Double {
                    value,
                    text: ascii(mem::take(&mut self.line)),
                })
            }
        };
        self.complete(frame, room)
    }

    fn line_refused<T, E>(&self, what: &str) -> Result<T, E> {
        let line = &self.line[..self.line.len().min(40)];
        let more = if self.line.len() > 40 { "…" } else { "" };
        self.protocol(format!("{what}, but it's `{}{more}`", line.escape_ascii()))
    }

    fn open<E>(
        &mut self,
        of: Aggregate,
        count: usize,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        if of == Aggregate::Push && !self.open.is_empty() {
            return self.protocol(
                "a push (`>`) arrives only on its own, but this one is inside another value"
                    .to_string(),
            );
        }
        if self.open.len() == MAX_DEPTH {
            return self.protocol(format!(
                "the reply nests more than {MAX_DEPTH} arrays, maps, or sets inside each other"
            ));
        }
        // An announced count the rest of the reply can't hold is refused
        // now, not after reading up to the limit.
        let fits = of
            .least_bytes(count)
            .and_then(|bytes| self.read.checked_add(bytes))
            .is_some_and(|end| end <= self.max_reply_bytes);
        if !fits {
            return Err(Failure::TooLarge(self.max_reply_bytes));
        }
        if count == 0 {
            return match of {
                Aggregate::Attribute => Ok(None),
                Aggregate::Map => self.complete(Frame::Map(Vec::new()), room),
                _ => self.complete(of.frame(Vec::new()), room),
            };
        }
        // Nothing is reserved for the items: they're counted as they come.
        let open = match of {
            Aggregate::Map => Open::Map {
                left: count,
                pairs: Vec::new(),
                key: None,
            },
            Aggregate::Attribute => Open::Attribute { left: count * 2 },
            _ => Open::List {
                of,
                left: count,
                items: Vec::new(),
            },
        };
        reserve(&mut self.open, 1, MAX_DEPTH, room)?;
        self.open.push(open);
        Ok(None)
    }

    /// Puts a finished value in the aggregate it's inside, finishing
    /// that too if it was the last; gives back the reply once the
    /// outermost is finished.
    fn complete<E>(
        &mut self,
        mut frame: Frame,
        room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> Result<Option<Frame>, E> {
        loop {
            let Some(innermost) = self.open.last_mut() else {
                return Ok(Some(frame));
            };
            match innermost {
                Open::List { left, items, .. } => {
                    reserve(items, 1, items.len() + *left, room)?;
                    items.push(frame);
                    *left -= 1;
                    if *left > 0 {
                        return Ok(None);
                    }
                }
                Open::Map { left, pairs, key } => match key.take() {
                    None => {
                        *key = Some(frame);
                        return Ok(None);
                    }
                    Some(key) => {
                        reserve(pairs, 1, pairs.len() + *left, room)?;
                        pairs.push((key, frame));
                        *left -= 1;
                        if *left > 0 {
                            return Ok(None);
                        }
                    }
                },
                Open::Attribute { left } => {
                    *left -= 1;
                    if *left == 0 {
                        // Done, and not a value: what follows is the one
                        // it describes.
                        self.open.pop();
                    }
                    return Ok(None);
                }
            }
            frame = match self.open.pop() {
                Some(Open::List { of, items, .. }) => of.frame(items),
                Some(Open::Map { pairs, .. }) => Frame::Map(pairs),
                _ => unreachable!("only a finished list or map reaches here"),
            };
        }
    }
}

/// Makes room in `items` for `more`, asking `room` first. Grows by
/// doubling, so the cost stays in proportion to what arrived, but never
/// past `ceiling`, the most it can come to hold.
fn reserve<T, E>(
    items: &mut Vec<T>,
    more: usize,
    ceiling: usize,
    room: &mut impl FnMut(usize) -> std::result::Result<(), E>,
) -> Result<(), E> {
    let needed = items.len() + more;
    let capacity = items.capacity();
    if needed <= capacity {
        return Ok(());
    }
    let target = needed.max(capacity.saturating_mul(2).max(4).min(ceiling));
    let bytes = (target - capacity).saturating_mul(mem::size_of::<T>());
    room(bytes).map_err(Failure::Room)?;
    items.reserve_exact(target - items.len());
    Ok(())
}

/// The value of a double's text, if it's one RESP3 allows.
fn double(text: &[u8]) -> Option<f64> {
    match text {
        b"inf" => return Some(f64::INFINITY),
        b"-inf" => return Some(f64::NEG_INFINITY),
        b"nan" => return Some(f64::NAN),
        _ => {}
    }
    let digits = |at: usize| text[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut at = usize::from(matches!(text.first(), Some(b'+' | b'-')));
    let whole = digits(at);
    if whole == 0 {
        return None;
    }
    at += whole;
    if text.get(at) == Some(&b'.') {
        let fraction = digits(at + 1);
        if fraction == 0 {
            return None;
        }
        at += 1 + fraction;
    }
    if matches!(text.get(at), Some(b'e' | b'E')) {
        at += 1;
        at += usize::from(matches!(text.get(at), Some(b'+' | b'-')));
        let exponent = digits(at);
        if exponent == 0 {
            return None;
        }
        at += exponent;
    }
    if at != text.len() {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// Text already checked to be ASCII.
fn ascii(bytes: Vec<u8>) -> Box<str> {
    String::from_utf8(bytes)
        .map(String::into_boxed_str)
        .unwrap_or_default()
}

/// A byte as a message shows it.
fn shown(byte: u8) -> String {
    if byte.is_ascii_graphic() {
        format!("`{}`", byte as char)
    } else {
        format!("the byte 0x{byte:02x}")
    }
}

#[cfg(test)]
mod tests;
