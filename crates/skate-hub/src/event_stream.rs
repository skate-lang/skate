//! The `text/event-stream` format (the HTML standard's server-sent
//! events, §9.2), as the runtime writes it and as `@skate.test`'s client
//! reads it back (decisions: *WebSockets and pub/sub*, 30).
//!
//! The server writes a `retry:` first, of 1 to 5 seconds and different
//! for each stream, so that browsers reconnecting after a reload don't
//! all come back in the same instant; then each message as one `data:`
//! line per line of its text and a blank line; and, when nothing has
//! been written for `eventStreams.ping`, a comment line, which a browser
//! ignores. No `event:` and no `id:`: nothing is stored, so there is
//! nothing to resume from.

/// The keep-alive: a comment line, and the blank line that ends it.
pub const KEEP_ALIVE: &str = ":\n\n";

/// How long a browser waits to reconnect to the stream `id` once it
/// ends, in milliseconds: from 1,000 to 5,000, spread evenly over the
/// streams in the order they open, so no two of 4,001 streams opened
/// one after another wait the same.
pub fn retry(id: u64) -> u64 {
    // A multiplier with no factor in common with 4,001 (a prime) visits
    // every value once in any 4,001 ids in a row, in a scattered order.
    1000 + id.wrapping_mul(2_654_435_761) % 4001
}

/// The stream's first lines: how long to wait before reconnecting.
pub fn preamble(id: u64) -> String {
    format!("retry: {}\n\n", retry(id))
}

/// `text` as one event: a `data:` line for each of its lines, and a
/// blank line. A line ends at `\r\n`, `\r` or `\n`, as a reader splits
/// them, so each arrives as `\n`; a text ending in a line break keeps it,
/// as an empty last line.
pub fn event(text: &str, out: &mut String) {
    let mut rest = text;
    loop {
        let end = rest.find(['\r', '\n']);
        let (line, next) = match end {
            None => (rest, None),
            Some(at) => {
                let skip = if rest[at..].starts_with("\r\n") { 2 } else { 1 };
                (&rest[..at], Some(&rest[at + skip..]))
            }
        };
        out.push_str("data: ");
        out.push_str(line);
        out.push('\n');
        match next {
            Some(next) => rest = next,
            None => break,
        }
    }
    out.push('\n');
}

/// Reads an event stream as a browser's `EventSource` does, giving each
/// message's data: what `@skate.test`'s client says it received, so a
/// test sees the format's own round trip.
#[derive(Debug, Default)]
pub struct Reader {
    /// Text read that doesn't yet end a line.
    pending: String,
    /// The last line ended with `\r`: a `\n` next is part of that end.
    after_cr: bool,
    data: String,
    /// Every message dispatched, oldest first.
    pub messages: Vec<String>,
    /// The last `retry:` read, in milliseconds.
    pub retry: Option<u64>,
}

impl Reader {
    pub fn new() -> Reader {
        Reader::default()
    }

    /// Reads `text`, which may end mid-line.
    pub fn read(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' if self.after_cr => self.after_cr = false,
                '\r' | '\n' => {
                    self.after_cr = c == '\r';
                    let line = std::mem::take(&mut self.pending);
                    self.line(&line);
                }
                _ => {
                    self.after_cr = false;
                    self.pending.push(c);
                }
            }
        }
    }

    fn line(&mut self, line: &str) {
        if line.is_empty() {
            // Dispatch: nothing is dispatched for no `data:` at all, and
            // the line break after the last line isn't part of the data.
            if !self.data.is_empty() {
                let mut data = std::mem::take(&mut self.data);
                data.pop();
                self.messages.push(data);
            }
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                self.retry = value.parse().ok();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(text: &str) -> String {
        let mut out = String::new();
        event(text, &mut out);
        out
    }

    fn read(stream: &str) -> Vec<String> {
        let mut reader = Reader::new();
        reader.read(stream);
        reader.messages
    }

    /// A line each, and a blank line after: `a\nb` is one event of two
    /// lines, not two events; `a\n` keeps its empty last line, so the
    /// reader gives back the break rather than losing it.
    #[test]
    fn each_line_of_a_message_is_a_data_line() {
        assert_eq!(written("a\nb"), "data: a\ndata: b\n\n");
        assert_eq!(written("a\n"), "data: a\ndata: \n\n");
        assert_eq!(written(""), "data: \n\n");
        assert_eq!(written("x\r\ny\rz"), "data: x\ndata: y\ndata: z\n\n");
        assert_eq!(read(&written("a\nb")), ["a\nb"]);
        assert_eq!(read(&written("a\n")), ["a\n"]);
        assert_eq!(read(&written("")), [""]);
        // Every line break arrives as `\n`.
        assert_eq!(read(&written("x\r\ny\rz")), ["x\ny\nz"]);
    }

    /// The space after `data:` is the format's, so a line that starts
    /// with a space or a colon keeps it.
    #[test]
    fn a_line_keeps_its_own_spaces_and_colons() {
        for text in [" lead", "  two", ":colon", "a: b", "{\"done\":3}"] {
            assert_eq!(read(&written(text)), [text], "{text:?}");
        }
    }

    /// What a browser does with what the server writes besides events:
    /// the preamble's `retry:` sets the wait and dispatches nothing, and
    /// the keep-alive is ignored.
    #[test]
    fn the_preamble_and_the_keep_alive_dispatch_nothing() {
        let mut reader = Reader::new();
        reader.read(&preamble(7));
        reader.read(KEEP_ALIVE);
        reader.read(&written("one"));
        reader.read(KEEP_ALIVE);
        assert_eq!(reader.messages, ["one"]);
        assert_eq!(reader.retry, Some(retry(7)));
    }

    /// Read in pieces, wherever they break, it's the same: a `\r\n`
    /// split between two reads is one line end.
    #[test]
    fn a_stream_read_in_pieces_reads_the_same() {
        let stream = "retry: 2000\r\n\r\ndata: a\r\ndata: b\r\n\r\n:\r\n\r\ndata: c\n\n";
        for at in 0..stream.len() {
            let mut reader = Reader::new();
            reader.read(&stream[..at]);
            reader.read(&stream[at..]);
            assert_eq!(reader.messages, ["a\nb", "c"], "split at {at}");
        }
    }

    /// From 1 to 5 seconds, and different for every one of 4,001 streams
    /// opened in a row.
    #[test]
    fn a_retry_is_one_to_five_seconds_and_each_streams_own() {
        let waits: std::collections::HashSet<u64> = (1..=4001).map(retry).collect();
        assert_eq!(waits.len(), 4001);
        assert!(waits.iter().all(|wait| (1000..=5000).contains(wait)));
        assert_ne!(retry(1), retry(2));
    }
}
