//! The lines a call changed in a file.

use std::{collections::BTreeMap, ops::Range};

/// A section of a file change with line numbers only where both starts were
/// reported. Unclassified text is kept without inventing a change sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartHunk {
    pub hunk: Hunk,
    pub numbered: bool,
    pub title: String,
    pub plain: Vec<PartPlainLine>,
    /// Explicit marks on diff lines, by index in `hunk.lines`, as UTF-8 byte
    /// ranges. They stand in place of the line's own changed words.
    pub marks: BTreeMap<usize, Vec<Range<usize>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartPlainLine {
    /// Number of diff lines that precede this plain line.
    pub before: usize,
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The starting line in the old file, from 1 (0 for the absent side).
    pub old_start: u32,
    /// The starting line in the new file, from 1 (0 for the absent side).
    pub new_start: u32,
    /// The trimmed text after the second `@@`, usually the enclosing function.
    pub section: Option<String>,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffLine {
    /// An unchanged line, with its number in the old and the new file.
    Same { old: u32, new: u32, text: String },
    /// `words` are byte ranges of changes against the paired line, if any.
    Removed {
        old: u32,
        text: String,
        words: Vec<Range<usize>>,
    },
    /// `words` are byte ranges of changes against the paired line, if any.
    Added {
        new: u32,
        text: String,
        words: Vec<Range<usize>>,
    },
}
