//! The log: what a program tells whoever runs it, one entry per line.
//!
//! The app's `log(level, message)` and the runtime's own lines (a server
//! starting, a request answered, a failure and its trace) all go through
//! a [`Log`], so they share one format, one minimum level and one lock:
//!
//! ```text
//! 2026-11-09T14:02:59.004Z info    -            listening on 127.0.0.1:8080 (4 workers, production)
//! 2026-11-09T14:03:00.123Z debug   7f3a9c04e1b2 read 3 entries (src/index.sk8:98)
//! 2026-11-09T14:03:05.310Z error   0b44e1d97a2c POST /sign 500 41ms: `json.decode` failed: …
//! 2026-11-09T14:03:05.310Z error   0b44e1d97a2c   at respond (src/index.sk8:40:5)
//! ```
//!
//! Every column but the message has a fixed width, so the message always
//! starts at column 47 and `cut -c47-` gives the messages alone:
//!
//! - the time, RFC 3339 in UTC to the millisecond (24 characters), so
//!   lines sort as text and two servers' lines interleave correctly;
//! - the level, padded to 7 (`warning` is the longest);
//! - the request's reference, 12 hex digits, or `-` padded to 12 for a
//!   line outside any request;
//! - the message, escaped (see [`escape`]) and cut at
//!   [`MESSAGE_BYTES`], then where the app wrote it.
//!
//! A multi-line entry (a trace) repeats the prefix on every line and
//! indents the continuation by two spaces, so `grep <reference>`, a
//! collector that stores each line as a record (journald, Docker) and a
//! level filter never separate a trace from its entry.

use std::collections::hash_map::RandomState;
use std::fmt::Write as _;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

/// How much an entry matters. A profile's `log.minimum_level` says which
/// reach the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl Level {
    /// The level as the log and `skate.toml` write it.
    pub fn name(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

/// The width of the level column: `warning`'s.
const LEVEL_WIDTH: usize = 7;

/// A request's reference: 12 hex digits, made when the request starts and
/// written on every entry the request makes, and on a production 500 page,
/// so a reference a user reports leads to all of the request's entries.
///
/// References are random, so two can be the same. With six digits, the
/// chance of a repeat reaches one half after about 4,800 references;
/// with twelve, after about 20 million. A reference isn't a secret and
/// grants nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference(String);

/// The width of the reference column.
const REFERENCE_WIDTH: usize = 12;

/// The most of a message, or of one line of an entry's detail, a line
/// holds, in bytes as written (escapes included): 8KB. The rest is left
/// out and the line says so, ending `…(cut: 1048576 bytes)` with the
/// whole message's length, so one value logged by mistake (a body, a
/// file) can't fill the disk or bury the lines around it.
pub const MESSAGE_BYTES: usize = 8192;

impl Reference {
    /// A new, likely unique reference.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Reference {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
        Reference(format!("{:012x}", hasher.finish() & 0xffff_ffff_ffff))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Reference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One entry, before it's written.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    pub level: Level,
    /// The request it belongs to, if any.
    pub reference: Option<&'a Reference>,
    /// The first line: what happened.
    pub message: &'a str,
    /// Where the app wrote it, `src/index.sk8:98`; the runtime's own
    /// lines have none.
    pub position: Option<&'a str>,
    /// Lines that belong to the entry: a trace, one location each.
    pub detail: &'a [String],
}

impl<'a> Entry<'a> {
    /// An entry with only a level and a message.
    pub fn new(level: Level, message: &'a str) -> Entry<'a> {
        Entry {
            level,
            reference: None,
            message,
            position: None,
            detail: &[],
        }
    }

    pub fn reference(self, reference: &'a Reference) -> Entry<'a> {
        Entry {
            reference: Some(reference),
            ..self
        }
    }

    pub fn detail(self, detail: &'a [String]) -> Entry<'a> {
        Entry { detail, ..self }
    }
}

/// The entry's lines as the log writes them, each ending in `\n`.
pub fn format(time: jiff::Timestamp, entry: &Entry<'_>) -> String {
    let mut prefix = String::with_capacity(46);
    // Always three digits, so the column never moves: `.004`, not `.4`.
    let _ = write!(
        prefix,
        "{}.{:03}Z {:<LEVEL_WIDTH$} {:<REFERENCE_WIDTH$} ",
        time.strftime("%Y-%m-%dT%H:%M:%S"),
        time.subsec_millisecond(),
        entry.level.name(),
        entry.reference.map_or("-", Reference::as_str),
    );
    let mut out = prefix.clone();
    escape_within(entry.message, &mut out);
    if let Some(position) = entry.position {
        out.push_str(" (");
        escape(position, &mut out);
        out.push(')');
    }
    out.push('\n');
    for line in entry.detail {
        out.push_str(&prefix);
        out.push_str("  ");
        escape_within(line, &mut out);
        out.push('\n');
    }
    out
}

/// `text` escaped onto `out`, cut where its escaped form would pass
/// [`MESSAGE_BYTES`], never inside an escape or a character, and then
/// marked with the whole text's length.
fn escape_within(text: &str, out: &mut String) {
    let start = out.len();
    let mut one = String::new();
    for (at, c) in text.char_indices() {
        one.clear();
        escape(&text[at..at + c.len_utf8()], &mut one);
        if out.len() - start + one.len() > MESSAGE_BYTES {
            let _ = write!(out, "…(cut: {} bytes)", text.len());
            return;
        }
        out.push_str(&one);
    }
}

/// Writes `text` so that it can't break the one-entry-per-line promise,
/// forge an entry or hide one (log injection, CWE-117; terminal
/// injection, CWE-150), following Apache httpd:
///
/// - newline, carriage return and tab as `\n`, `\r` and `\t`;
/// - the other C0 controls, DEL and the C1 controls as `\u{…}` (ESC
///   starts a terminal's colour and cursor codes, and some terminals take
///   U+009B for ESC `[`);
/// - the bidirectional overrides and isolates, and the left-to-right
///   and right-to-left marks, as `\u{…}`, since they can make a line
///   display in a different order from what it holds;
/// - the line and paragraph separators (U+2028, U+2029) as `\u{…}`,
///   which some viewers and JavaScript-based tools break a line at;
/// - a backslash doubled, so a `\n` the app wrote can't be mistaken for an
///   escaped newline and the text can be restored exactly.
///
/// Everything else passes through, so text in any script stays readable.
/// The `\u{…}` spelling is Skate's own string escape: a message is text,
/// so it names a character, not a byte as Apache's `\xhh` does.
pub fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\\' => out.push_str("\\\\"),
            '\u{0}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
}

/// The lock a whole line written to standard output or standard error
/// is written under, by the log and by `@skate.io`'s streams alike, so
/// neither splits the other's line when both reach one terminal.
pub fn lines() -> std::sync::MutexGuard<'static, ()> {
    static LINES: Mutex<()> = Mutex::new(());
    LINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where entries go, and from which level.
pub struct Log {
    /// A [`Level`] as its position, so a reload can change it while
    /// workers write.
    minimum: AtomicU8,
    out: Mutex<Box<dyn Write + Send>>,
}

impl Log {
    /// The log on standard error.
    pub fn stderr(minimum: Level) -> Log {
        Log::to(Box::new(std::io::stderr()), minimum)
    }

    /// The log on any writer: a test's buffer.
    pub fn to(out: Box<dyn Write + Send>, minimum: Level) -> Log {
        Log {
            minimum: AtomicU8::new(minimum as u8),
            out: Mutex::new(out),
        }
    }

    /// Whether an entry at `level` would be written, so a caller can skip
    /// building one that wouldn't.
    pub fn enabled(&self, level: Level) -> bool {
        level as u8 >= self.minimum.load(Ordering::Relaxed)
    }

    /// Writes entries from `minimum` up from now on: a server's reload
    /// applies a changed `log.minimum_level` with it.
    pub fn set_minimum(&self, minimum: Level) {
        self.minimum.store(minimum as u8, Ordering::Relaxed);
    }

    /// Writes the entry now, unless it's below the minimum level.
    ///
    /// One write per entry under a lock, so entries from different workers
    /// never interleave, and at once rather than when the request ends, so
    /// a request that hangs or is killed has left its lines. A log that
    /// can't be written isn't something a request should fail on, so an
    /// error writing is dropped.
    pub fn write(&self, entry: &Entry<'_>) {
        if !self.enabled(entry.level) {
            return;
        }
        let text = format(jiff::Timestamp::now(), entry);
        let _line = lines();
        let mut out = self
            .out
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }

    /// Writes an entry with only a level and a message.
    pub fn line(&self, level: Level, message: &str) {
        self.write(&Entry::new(level, message));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> jiff::Timestamp {
        text.parse().unwrap()
    }

    fn reference(text: &str) -> Reference {
        Reference(text.to_string())
    }

    #[test]
    fn a_line_outside_a_request_has_a_dash_for_its_reference() {
        let line = format(
            at("2026-11-09T14:02:59.004Z"),
            &Entry::new(Level::Info, "listening on 127.0.0.1:8080"),
        );
        assert_eq!(
            line,
            "2026-11-09T14:02:59.004Z info    -            listening on 127.0.0.1:8080\n"
        );
    }

    #[test]
    fn every_column_has_a_fixed_width_so_the_message_starts_at_column_47() {
        let r = reference("7f3a9c04e1b2");
        for level in [Level::Debug, Level::Info, Level::Warning, Level::Error] {
            for entry in [Entry::new(level, "m"), Entry::new(level, "m").reference(&r)] {
                let line = format(at("2026-11-09T14:03:00.120Z"), &entry);
                assert_eq!(line.find('m'), Some(46), "{line:?}");
            }
        }
    }

    #[test]
    fn the_time_is_utc_to_the_millisecond_with_three_digits() {
        // `.120` and `.004`, not `.12` and `.4`; a whole second is `.000`;
        // an instant with microseconds is cut to the millisecond, not
        // rounded, so a line never claims a later time than it was made.
        for (instant, written) in [
            ("2026-11-09T14:03:00.12Z", "2026-11-09T14:03:00.120Z"),
            ("2026-11-09T14:03:00.004Z", "2026-11-09T14:03:00.004Z"),
            ("2026-11-09T14:03:00Z", "2026-11-09T14:03:00.000Z"),
            ("2026-11-09T14:03:00.999999Z", "2026-11-09T14:03:00.999Z"),
            ("2026-11-09T09:03:00.5-05:00", "2026-11-09T14:03:00.500Z"),
        ] {
            let line = format(at(instant), &Entry::new(Level::Info, "m"));
            assert_eq!(&line[..24], written, "{instant}");
        }
    }

    #[test]
    fn the_app_s_position_follows_the_message() {
        let r = reference("7f3a9c04e1b2");
        let entry = Entry {
            position: Some("src/index.sk8:98"),
            ..Entry::new(Level::Debug, "read 3 entries").reference(&r)
        };
        assert_eq!(
            format(at("2026-11-09T14:03:00.123Z"), &entry),
            "2026-11-09T14:03:00.123Z debug   7f3a9c04e1b2 read 3 entries (src/index.sk8:98)\n"
        );
    }

    #[test]
    fn every_line_of_a_trace_carries_the_prefix() {
        let r = reference("0b44e1d97a2c");
        let detail = [
            String::from("at respond (src/index.sk8:40:5)"),
            String::from("at main (src/index.sk8:12:9)"),
        ];
        let entry = Entry::new(Level::Error, "POST /sign 500 41ms: stopped")
            .reference(&r)
            .detail(&detail);
        assert_eq!(
            format(at("2026-11-09T14:03:05.310Z"), &entry),
            "2026-11-09T14:03:05.310Z error   0b44e1d97a2c POST /sign 500 41ms: stopped\n\
             2026-11-09T14:03:05.310Z error   0b44e1d97a2c   at respond (src/index.sk8:40:5)\n\
             2026-11-09T14:03:05.310Z error   0b44e1d97a2c   at main (src/index.sk8:12:9)\n"
        );
    }

    #[test]
    fn every_character_that_could_break_a_line_or_a_terminal_is_escaped() {
        // One of each class beside its neighbours that pass through: the
        // first and last of each escaped range, and the characters just
        // outside it.
        let cases = [
            ("\n", "\\n"),
            ("\r", "\\r"),
            ("\t", "\\t"),
            ("\\", "\\\\"),
            ("\\n", "\\\\n"),
            ("\u{0}", "\\u{0}"),
            ("\u{1b}[31m", "\\u{1b}[31m"),
            ("\u{1f}", "\\u{1f}"),
            (" ", " "),
            ("~", "~"),
            ("\u{7f}", "\\u{7f}"),
            ("\u{80}", "\\u{80}"),
            ("\u{9b}", "\\u{9b}"),
            ("\u{9f}", "\\u{9f}"),
            ("\u{a0}", "\u{a0}"),
            ("\u{200d}", "\u{200d}"),
            ("\u{200e}", "\\u{200e}"),
            ("\u{200f}", "\\u{200f}"),
            ("\u{2010}", "\u{2010}"),
            ("\u{2027}", "\u{2027}"),
            ("\u{2028}", "\\u{2028}"),
            ("\u{2029}", "\\u{2029}"),
            ("\u{202a}", "\\u{202a}"),
            ("\u{202e}", "\\u{202e}"),
            ("\u{202f}", "\u{202f}"),
            ("\u{2065}", "\u{2065}"),
            ("\u{2066}", "\\u{2066}"),
            ("\u{2069}", "\\u{2069}"),
            ("\u{206a}", "\u{206a}"),
            ("é 日本 😀 \"quoted\"", "é 日本 😀 \"quoted\""),
        ];
        for (text, written) in cases {
            let mut out = String::new();
            escape(text, &mut out);
            assert_eq!(out, written, "{text:?}");
        }
    }

    /// A message is cut where its written form would pass the limit:
    /// one exactly at it is whole, one a byte over is cut, and an escape
    /// or a character that would cross it is left out whole.
    #[test]
    fn a_message_is_cut_at_the_limit_with_its_length() {
        let written = |message: &str| {
            let mut out = String::new();
            escape_within(message, &mut out);
            out
        };
        let exact = "a".repeat(MESSAGE_BYTES);
        assert_eq!(written(&exact), exact);
        let over = "a".repeat(MESSAGE_BYTES + 1);
        assert_eq!(
            written(&over),
            format!("{}…(cut: {} bytes)", exact, MESSAGE_BYTES + 1)
        );
        // `\n` is written as two bytes, which one byte of room can't hold.
        let escaped = format!("{}\n", "a".repeat(MESSAGE_BYTES - 1));
        assert_eq!(
            written(&escaped),
            format!(
                "{}…(cut: {} bytes)",
                "a".repeat(MESSAGE_BYTES - 1),
                MESSAGE_BYTES
            )
        );
        // `é` is two bytes, and isn't split.
        let wide = format!("{}é", "a".repeat(MESSAGE_BYTES - 1));
        assert!(written(&wide).starts_with(&format!("{}…", "a".repeat(MESSAGE_BYTES - 1))));
        // Each line of a trace is cut on its own.
        let detail = [over.clone()];
        let line = format(
            at("2026-11-09T14:03:00.123Z"),
            &Entry::new(Level::Error, "failed").detail(&detail),
        );
        assert!(
            line.contains(&format!("…(cut: {} bytes)\n", MESSAGE_BYTES + 1)),
            "{line}"
        );
    }

    #[test]
    fn a_forged_line_stays_inside_its_entry() {
        let r = reference("7f3a9c04e1b2");
        let name = "bob\n2026-11-09T14:03:00.000Z error   000000000000 forged";
        let message = format!("signed up: {name}");
        let line = format(
            at("2026-11-09T14:03:00.123Z"),
            &Entry::new(Level::Info, &message).reference(&r),
        );
        assert_eq!(line.matches('\n').count(), 1, "{line:?}");
        assert!(line.contains("signed up: bob\\n2026-"), "{line:?}");
    }

    #[test]
    fn entries_below_the_minimum_level_are_dropped() {
        #[derive(Clone, Default)]
        struct Shared(std::sync::Arc<Mutex<Vec<u8>>>);
        impl Write for Shared {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let shared = Shared::default();
        let log = Log::to(Box::new(shared.clone()), Level::Info);
        log.line(Level::Debug, "dropped");
        log.line(Level::Info, "kept info");
        log.line(Level::Warning, "kept warning");
        log.line(Level::Error, "kept error");
        let written = String::from_utf8(shared.0.lock().unwrap().clone()).unwrap();
        let messages: Vec<&str> = written.lines().map(|line| &line[46..]).collect();
        assert_eq!(messages, ["kept info", "kept warning", "kept error"]);
        assert!(!log.enabled(Level::Debug));
        assert!(log.enabled(Level::Info));
    }

    /// A reload changes the level of a log the workers already write to:
    /// up drops what was written, down lets through what wasn't.
    #[test]
    fn the_minimum_level_can_change_while_the_log_is_in_use() {
        #[derive(Clone, Default)]
        struct Shared(std::sync::Arc<Mutex<Vec<u8>>>);
        impl Write for Shared {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let shared = Shared::default();
        let log = Log::to(Box::new(shared.clone()), Level::Info);
        log.line(Level::Info, "info at info");
        log.set_minimum(Level::Warning);
        log.line(Level::Info, "info at warning");
        log.line(Level::Warning, "warning at warning");
        log.set_minimum(Level::Debug);
        log.line(Level::Debug, "debug at debug");
        let written = String::from_utf8(shared.0.lock().unwrap().clone()).unwrap();
        let messages: Vec<&str> = written.lines().map(|line| &line[46..]).collect();
        assert_eq!(
            messages,
            ["info at info", "warning at warning", "debug at debug"]
        );
    }

    #[test]
    fn references_are_twelve_hex_digits_and_differ() {
        let references: Vec<Reference> = (0..1000).map(|_| Reference::new()).collect();
        for r in &references {
            assert_eq!(r.as_str().len(), 12, "{r}");
            assert!(
                r.as_str()
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
        }
        let distinct: std::collections::HashSet<&str> =
            references.iter().map(Reference::as_str).collect();
        assert_eq!(distinct.len(), references.len());
    }
}
