//! Conversions between Skate's positions and diagnostics and the
//! protocol's: LSP positions count lines and UTF-16 code units.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use lsp_types::{
    DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString, Position, Uri,
};
use skate_diagnostics::{Diagnostic, FileId, Files, Level};

/// Line starts of a text, for converting byte offsets to positions.
pub struct LineIndex<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        LineIndex { text, starts }
    }

    pub fn position(&self, offset: usize) -> Position {
        let offset = offset.min(self.text.len());
        let line = self.starts.partition_point(|&start| start <= offset) - 1;
        let start = self.starts[line];
        let character: usize = self.text[start..offset].chars().map(char::len_utf16).sum();
        Position {
            line: line as u32,
            character: character as u32,
        }
    }

    pub fn range(&self, range: Range<usize>) -> lsp_types::Range {
        lsp_types::Range {
            start: self.position(range.start),
            end: self.position(range.end),
        }
    }

    pub fn offset(&self, position: Position) -> usize {
        let Some(&start) = self.starts.get(position.line as usize) else {
            return self.text.len();
        };
        let mut units = 0;
        for (i, c) in self.text[start..].char_indices() {
            if units >= position.character as usize || c == '\n' {
                return start + i;
            }
            units += c.len_utf16();
        }
        self.text.len()
    }
}

/// The path of a `file:` URI.
pub fn path(uri: &Uri) -> Option<PathBuf> {
    let text = uri.as_str().strip_prefix("file://")?;
    let mut bytes = Vec::new();
    let raw = text.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            let hex = std::str::from_utf8(&raw[i + 1..i + 3]).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    Some(path.canonicalize().unwrap_or(path))
}

/// The `file:` URI of a path.
pub fn uri(path: &Path) -> Option<Uri> {
    let mut text = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            text.push(byte as char);
        } else {
            text.push_str(&format!("%{byte:02X}"));
        }
    }
    Uri::from_str(&text).ok()
}

/// A Skate diagnostic as the protocol's: notes go into the message,
/// secondary labels become related information, and help with edits is
/// summarised (the edits themselves come later as code actions).
pub fn diagnostic(
    diagnostic: &Diagnostic,
    index: &LineIndex<'_>,
    files: &Files,
    paths: &HashMap<FileId, PathBuf>,
) -> lsp_types::Diagnostic {
    let range = diagnostic
        .primary_span()
        .map(|span| index.range(span.range()))
        .unwrap_or_default();
    let mut message = diagnostic.message.clone();
    for note in &diagnostic.notes {
        message.push_str("\n\n");
        message.push_str(note);
    }
    for help in &diagnostic.help {
        message.push_str("\n\nhelp: ");
        message.push_str(&help.message);
    }
    let related: Vec<DiagnosticRelatedInformation> = diagnostic
        .labels
        .iter()
        .filter(|label| !label.primary)
        .filter_map(|label| {
            let path = paths.get(&label.span.file)?;
            let file_index = LineIndex::new(&files.get(label.span.file).text);
            Some(DiagnosticRelatedInformation {
                location: Location {
                    uri: uri(path)?,
                    range: file_index.range(label.span.range()),
                },
                message: label.message.clone(),
            })
        })
        .collect();
    lsp_types::Diagnostic {
        range,
        severity: Some(match diagnostic.level {
            Level::Error => DiagnosticSeverity::ERROR,
            Level::Warning => DiagnosticSeverity::WARNING,
            Level::Notice => DiagnosticSeverity::HINT,
        }),
        code: Some(NumberOrString::String(diagnostic.code.clone())),
        source: Some("skate".to_string()),
        message,
        related_information: (!related.is_empty()).then_some(related),
        ..lsp_types::Diagnostic::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16_units() {
        let text = "a\n😀b\n";
        let index = LineIndex::new(text);
        // `b` is after a 4-byte, 2-unit character.
        let b = text.find('b').unwrap();
        assert_eq!(
            index.position(b),
            Position {
                line: 1,
                character: 2
            }
        );
        assert_eq!(
            index.offset(Position {
                line: 1,
                character: 2
            }),
            b
        );
    }

    #[test]
    fn uris_round_trip() {
        let path = PathBuf::from("/tmp/a dir/x.sk8");
        let uri = uri(&path).unwrap();
        assert_eq!(uri.as_str(), "file:///tmp/a%20dir/x.sk8");
        assert_eq!(super::path(&uri).unwrap(), path);
    }
}
