//! gzip and zstd for the standard library's `@skate.compression`.
//!
//! One implementation of each direction, shared by the natives and,
//! later, by `skate build` (pre-compressed static files) and the HTTP
//! client. Decompressing reads bytes from strangers, so it always runs
//! under a limit on what it produces, and every failure is described in
//! Skate's own words: the libraries' messages are for their developers.
//!
//! Neither direction knows about the VM. The caller says how much room
//! the run has left and when its time is up; work is done in chunks so
//! both are checked between them, since a native isn't interrupted.

use std::io::{self, Read, Write};
use std::time::Instant;

use flate2::Compression;
use flate2::bufread::GzDecoder;

/// The formats, as `CompressionFormat` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Gzip,
    Zstd,
}

impl Format {
    /// The value Skate code writes: `'gzip'`, `'zstd'`.
    pub fn from_name(name: &str) -> Option<Format> {
        match name {
            "gzip" => Some(Format::Gzip),
            "zstd" => Some(Format::Zstd),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Gzip => "gzip",
            Format::Zstd => "zstd",
        }
    }

    fn magic(self) -> &'static [u8] {
        match self {
            Format::Gzip => GZIP_MAGIC,
            Format::Zstd => ZSTD_MAGIC,
        }
    }
}

/// What `compress` trades, as `CompressionLevel` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Fastest,
    Balanced,
    Smallest,
}

impl Level {
    /// The value Skate code writes: `'fastest'`, `'balanced'`, `'smallest'`.
    pub fn from_name(name: &str) -> Option<Level> {
        match name {
            "fastest" => Some(Level::Fastest),
            "balanced" => Some(Level::Balanced),
            "smallest" => Some(Level::Smallest),
            _ => None,
        }
    }

    fn gzip(self) -> u32 {
        match self {
            Level::Fastest => 1,
            Level::Balanced => 6,
            Level::Smallest => 9,
        }
    }

    fn zstd(self) -> i32 {
        match self {
            Level::Fastest => 1,
            Level::Balanced => 3,
            Level::Smallest => 19,
        }
    }
}

const GZIP_MAGIC: &[u8] = &[0x1f, 0x8b];
const ZSTD_MAGIC: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];

/// The largest zstd window read, as a power of two: 8 MiB, the figure
/// RFC 9659 sets for HTTP. A frame's header says how large a window
/// the decoder must allocate before any output exists, so without a
/// ceiling a few bytes could ask for gigabytes. `compress` never writes
/// a frame past it.
const ZSTD_WINDOW_LOG: u32 = 23;

/// How much is read or written between checks of the limits.
const CHUNK: usize = 64 * 1024;

/// Why `decompress` gave no data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The bytes aren't what the caller said they were: the reason says
    /// how, for a person. `DecompressError`'s `'damaged'`.
    Damaged(String),
    /// The data is larger than the limit once decompressed.
    /// `DecompressError`'s `'tooLarge'`.
    TooLarge(String),
    /// The data fits the limit but not the room the run has left: the
    /// caller traps, as for any value too large to hold.
    NoRoom(usize),
    /// The run's time ran out between chunks.
    OutOfTime,
}

/// Why `compress` stopped. It can't fail on its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    OutOfTime,
}

/// The run's limits, as the caller knows them.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Bytes the run may still take.
    pub room: usize,
    pub deadline: Option<Instant>,
}

impl Limits {
    /// No limits: for building, where nothing is a stranger's.
    pub fn none() -> Limits {
        Limits {
            room: usize::MAX,
            deadline: None,
        }
    }

    fn out_of_time(&self) -> bool {
        self.deadline.is_some_and(|at| Instant::now() >= at)
    }
}

/// About how much memory `compress` takes beyond its input, so the
/// caller can ask for the room first: libzstd's working memory isn't
/// counted by the run's allocator, and `'smallest'` takes several times
/// its input. An estimate on the high side, from measurement.
pub fn compress_room(len: usize, format: Format, level: Level) -> usize {
    let output = len + len / 8 + 1024;
    let scratch = match (format, level) {
        (Format::Gzip, _) => 512 * 1024,
        (Format::Zstd, Level::Smallest) => len.min(1 << ZSTD_WINDOW_LOG) * 6 + (4 << 20),
        (Format::Zstd, _) => (4 << 20).min(len * 4 + (1 << 20)),
    };
    output + scratch
}

/// About how much memory `decompress` takes beyond its output: zstd's
/// window, which is libzstd's own allocation.
pub fn decompress_room(len: usize, format: Format, max_bytes: usize) -> usize {
    match format {
        Format::Gzip => 64 * 1024,
        Format::Zstd => {
            max_bytes
                .min(1 << ZSTD_WINDOW_LOG)
                .min(len.saturating_mul(64 * 1024))
                + 256 * 1024
        }
    }
}

/// `data` in `format`, complete. gzip is written with no file name, a
/// zero time and "unknown" as the system, so equal input gives equal
/// output; zstd with its checksum and its size, so a damaged copy is
/// caught rather than returned.
pub fn compress(
    data: &[u8],
    format: Format,
    level: Level,
    limits: Limits,
) -> Result<Vec<u8>, Stopped> {
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    match format {
        Format::Gzip => {
            let mut encoder = flate2::GzBuilder::new()
                .mtime(0)
                .operating_system(255)
                .write(&mut out, Compression::new(level.gzip()));
            feed(&mut encoder, data, limits)?;
            encoder.finish().map_err(unexpected)?;
        }
        Format::Zstd => {
            let mut encoder =
                zstd::stream::write::Encoder::new(&mut out, level.zstd()).map_err(unexpected)?;
            encoder.include_checksum(true).map_err(unexpected)?;
            encoder.include_contentsize(true).map_err(unexpected)?;
            encoder
                .set_pledged_src_size(Some(data.len() as u64))
                .map_err(unexpected)?;
            // Level 19 may choose a larger window for a large input than
            // `decompress` reads: cap it, so what's written reads back.
            if level == Level::Smallest {
                encoder.window_log(ZSTD_WINDOW_LOG).map_err(unexpected)?;
            }
            feed(&mut encoder, data, limits)?;
            encoder.finish().map_err(unexpected)?;
        }
    }
    Ok(out)
}

fn feed(encoder: &mut impl Write, data: &[u8], limits: Limits) -> Result<(), Stopped> {
    for chunk in data.chunks(CHUNK) {
        if limits.out_of_time() {
            return Err(Stopped::OutOfTime);
        }
        encoder.write_all(chunk).map_err(unexpected)?;
    }
    Ok(())
}

/// An encoder writing to memory can't fail: if one does, the library is
/// broken, and pretending otherwise would hide it.
fn unexpected(error: io::Error) -> Stopped {
    panic!("compressing into memory failed: {error}")
}

/// The data compressed into `data`, which must be `format` from its
/// first byte to its last. Several gzip members or zstd frames one
/// after another are read as one, as `gunzip` and `zstd -d` read them.
/// Stops with `TooLarge` past `max_bytes`, and nothing is cut short.
pub fn decompress(
    data: &[u8],
    format: Format,
    max_bytes: usize,
    limits: Limits,
) -> Result<Vec<u8>, Failure> {
    let name = format.name();
    if data.is_empty() {
        return Err(Failure::Damaged(format!(
            "there are no bytes to decompress: an empty value isn't {name}"
        )));
    }
    if !data.starts_with(format.magic()) {
        return Err(Failure::Damaged(not_this_format(data, format)));
    }
    let mut out = Output {
        data: Vec::new(),
        max_bytes,
        limits,
    };
    match format {
        Format::Gzip => gunzip(data, &mut out)?,
        Format::Zstd => unzstd(data, &mut out)?,
    }
    Ok(out.data)
}

/// The decompressed data so far, and the limits it grows under.
struct Output {
    data: Vec<u8>,
    max_bytes: usize,
    limits: Limits,
}

impl Output {
    /// Reads `reader` to its end into the output, a chunk at a time,
    /// checking the limits before each one grows it.
    fn read_from(&mut self, mut reader: impl Read, format: Format) -> Result<(), Failure> {
        let mut chunk = vec![0; CHUNK];
        loop {
            if self.limits.out_of_time() {
                return Err(Failure::OutOfTime);
            }
            let read = match reader.read(&mut chunk) {
                Ok(0) => return Ok(()),
                Ok(read) => read,
                Err(error) => return Err(Failure::Damaged(damaged(format, &error))),
            };
            let total = self.data.len() + read;
            if total > self.max_bytes {
                return Err(Failure::TooLarge(format!(
                    "the data is larger than `maxBytes` ({}) once decompressed: if data this large is expected, pass a larger `maxBytes`",
                    self.max_bytes
                )));
            }
            if total > self.limits.room {
                return Err(Failure::NoRoom(total));
            }
            self.data.extend_from_slice(&chunk[..read]);
        }
    }
}

/// Every gzip member in `data`, in order.
fn gunzip(data: &[u8], out: &mut Output) -> Result<(), Failure> {
    let mut rest = data;
    loop {
        let mut member = GzDecoder::new(rest);
        out.read_from(&mut member, Format::Gzip)?;
        // The bufread decoder takes exactly one member's bytes.
        rest = member.into_inner();
        if rest.is_empty() {
            return Ok(());
        }
        if !rest.starts_with(GZIP_MAGIC) {
            return Err(Failure::Damaged(trailing(rest.len(), Format::Gzip)));
        }
    }
}

/// Every zstd frame in `data`, in order. The frames are found first, so
/// bytes after the last one are named as such rather than as a frame
/// that doesn't parse.
fn unzstd(data: &[u8], out: &mut Output) -> Result<(), Failure> {
    let mut end = 0;
    while end < data.len() {
        let rest = &data[end..];
        if !starts_a_zstd_frame(rest) {
            return Err(Failure::Damaged(trailing(rest.len(), Format::Zstd)));
        }
        match zstd::zstd_safe::find_frame_compressed_size(rest) {
            Ok(size) if size > 0 && size <= rest.len() => end += size,
            _ => {
                return Err(Failure::Damaged(
                    "the zstd data is cut short: it ends partway through a frame".to_string(),
                ));
            }
        }
    }
    let mut decoder = zstd::stream::read::Decoder::with_buffer(data)
        .map_err(|error| Failure::Damaged(damaged(Format::Zstd, &error)))?;
    decoder
        .window_log_max(ZSTD_WINDOW_LOG)
        .map_err(|error| Failure::Damaged(damaged(Format::Zstd, &error)))?;
    out.read_from(decoder, Format::Zstd)
}

/// A zstd frame, or a skippable frame, which zstd readers pass over.
fn starts_a_zstd_frame(bytes: &[u8]) -> bool {
    bytes.starts_with(ZSTD_MAGIC)
        || (bytes.len() >= 4 && bytes[0] & 0xf0 == 0x50 && bytes[1..4] == [0x2a, 0x4d, 0x18])
}

/// The reason for bytes that don't begin as `format` does, naming the
/// format they are in when it's the other one.
fn not_this_format(data: &[u8], format: Format) -> String {
    let start = first_bytes(data);
    let name = format.name();
    let other = match format {
        Format::Gzip => Format::Zstd,
        Format::Zstd => Format::Gzip,
    };
    if data.starts_with(other.magic()) {
        let other = other.name();
        format!("these bytes are {other}, not {name} (they begin {start}): pass '{other}'")
    } else {
        let magic = first_bytes(format.magic());
        format!("these bytes aren't {name}: {name} data begins {magic}, and these begin {start}")
    }
}

/// Up to the first four bytes, in hex, for a reason.
fn first_bytes(data: &[u8]) -> String {
    data.iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn trailing(count: usize, format: Format) -> String {
    let name = format.name();
    let bytes = if count == 1 {
        "byte follows"
    } else {
        "bytes follow"
    };
    let they = if count == 1 {
        "it isn't"
    } else {
        "they aren't"
    };
    format!("{count} {bytes} the end of the {name} data, and {they} {name}")
}

/// The reason for an error from a decoder, in Skate's words.
fn damaged(format: Format, error: &io::Error) -> String {
    let name = format.name();
    let text = error.to_string();
    if error.kind() == io::ErrorKind::UnexpectedEof {
        return match format {
            Format::Gzip => "the gzip data is cut short: it ends before its checksum".to_string(),
            Format::Zstd => {
                "the zstd data is cut short: it ends partway through a frame".to_string()
            }
        };
    }
    if text.contains("checksum") {
        return format!(
            "the {name} data is damaged: its checksum doesn't match what was decompressed"
        );
    }
    if text.contains("too much memory") {
        return "the zstd data asks for a window larger than 8 MiB, which Skate doesn't read: it was made with `zstd --long` or `--ultra`".to_string();
    }
    format!("the {name} data is damaged: it can't be decompressed")
}

#[cfg(test)]
mod tests;
