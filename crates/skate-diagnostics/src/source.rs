//! Source files and spans: where diagnostics point.

use std::ops::Range;

/// Identifies a file within a [`Files`] collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(u32);

/// A byte range within one source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: FileId,
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn range(self) -> Range<usize> {
        self.start..self.end
    }

    /// An empty span at this span's start.
    pub fn start_point(self) -> Span {
        Span {
            end: self.start,
            ..self
        }
    }

    /// An empty span at this span's end.
    pub fn end_point(self) -> Span {
        Span {
            start: self.end,
            ..self
        }
    }
}

/// A line and column, both counted from 1. Columns count Unicode scalar
/// values (characters), not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

/// One source file: its display name (normally a path relative to the
/// project) and its text.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    line_starts: Vec<usize>,
}

impl SourceFile {
    fn new(name: String, text: String) -> Self {
        let line_starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(index, _)| index + 1))
            .collect();
        SourceFile {
            name,
            text,
            line_starts,
        }
    }

    /// The position of a byte offset. Offsets past the end clamp to the
    /// end; offsets inside a multi-byte character count as that character.
    pub fn position(&self, offset: usize) -> Position {
        let offset = offset.min(self.text.len());
        let line_index = self.line_starts.partition_point(|&start| start <= offset) - 1;
        let line_start = self.line_starts[line_index];
        let column = self.text[line_start..]
            .char_indices()
            .take_while(|(index, _)| line_start + index < offset)
            .count();
        Position {
            line: line_index + 1,
            column: column + 1,
        }
    }

    /// The byte offset of a position, [`position`](Self::position)'s
    /// inverse: a 1-based line and column, the column in characters.
    /// `None` when the file has no such line, or the line no such column.
    pub fn offset(&self, position: Position) -> Option<usize> {
        let start = *self.line_starts.get(position.line.checked_sub(1)?)?;
        let end = self
            .line_starts
            .get(position.line)
            .copied()
            .unwrap_or(self.text.len());
        let line = &self.text[start..end];
        let column = position.column.checked_sub(1)?;
        match line.char_indices().nth(column) {
            Some((at, _)) => Some(start + at),
            // Just past the last character, as an end of file can be.
            None if line.chars().count() == column => Some(end),
            None => None,
        }
    }
}

/// The source files diagnostics can point into.
#[derive(Debug, Clone, Default)]
pub struct Files {
    files: Vec<SourceFile>,
}

impl Files {
    pub fn new() -> Self {
        Files::default()
    }

    pub fn add(&mut self, name: impl Into<String>, text: impl Into<String>) -> FileId {
        let id = FileId(u32::try_from(self.files.len()).expect("fewer than 2^32 files"));
        self.files.push(SourceFile::new(name.into(), text.into()));
        id
    }

    pub fn get(&self, id: FileId) -> &SourceFile {
        &self.files[id.0 as usize]
    }

    /// The file of this display name, if there is one.
    pub fn find(&self, name: &str) -> Option<FileId> {
        self.files
            .iter()
            .position(|file| file.name == name)
            .map(|at| FileId(u32::try_from(at).expect("fewer than 2^32 files")))
    }

    /// A span in `file` covering `range` (byte offsets).
    pub fn span(&self, file: FileId, range: Range<usize>) -> Span {
        debug_assert!(range.start <= range.end && range.end <= self.get(file).text.len());
        Span {
            file,
            start: range.start,
            end: range.end,
        }
    }
}
