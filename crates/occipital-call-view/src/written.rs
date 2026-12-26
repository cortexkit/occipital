//! The JSON form of a page's parts, as the apps that call through C read it.
//!
//! Each part names its kind in `kind`, so an app skips one it doesn't know,
//! and a member without a value is left out. These names are what the apps
//! read: a renamed Rust member must not change them.

use std::{collections::BTreeMap, ops::Range};

use serde::{Serialize, Serializer};

use crate::{
    Text,
    diff::{DiffLine, PartHunk, PartPlainLine},
    outcome::{Outcome, Tone},
    view::{
        Change, CompletionMark, Fact, FileMatches, Fold, Format, HintStyle, Icon, MatchLine,
        MatchText, Part, Party, Refusal, Row, SourceMatches, StateKind, StoredFile, TableRow,
        WordsFold,
    },
};

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum WrittenPart<'a> {
    Caption {
        label: &'a str,
        facts: &'a [String],
        #[serde(skip_serializing_if = "Option::is_none")]
        copies: Option<&'a Text>,
    },
    Output {
        text: &'a Text,
        #[serde(skip_serializing_if = "Option::is_none")]
        fold: Option<WrittenFold>,
        format: &'static str,
        /// The name whose language colours the source.
        #[serde(skip_serializing_if = "Option::is_none")]
        file: Option<&'static str>,
    },
    Facts {
        facts: &'a [Fact],
    },
    Outcome(&'a Outcome),
    Table {
        rows: &'a [TableRow],
        #[serde(skip_serializing_if = "Option::is_none")]
        refusal: Option<&'a Refusal>,
    },
    State {
        state: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        mark: Option<&'static str>,
        words: &'a Text,
        #[serde(skip_serializing_if = "Option::is_none")]
        beside: Option<&'a str>,
    },
    Hint {
        text: &'a Text,
        style: HintStyle,
    },
    Lines {
        path: &'a str,
        first: u64,
        lines: &'a [Text],
        #[serde(skip_serializing_if = "Option::is_none")]
        more: Option<&'a str>,
    },
    LinesAt {
        path: &'a str,
        label: &'a str,
        rows: Vec<WrittenLine<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        more: Option<&'a str>,
    },
    Matches {
        files: &'a [FileMatches],
    },
    SourceMatches {
        sources: &'a [SourceMatches],
    },
    Changes {
        changes: &'a [Change],
    },
    Picture(&'a StoredFile),
    Words {
        text: &'a Text,
        /// Only for a card that starts folded.
        #[serde(skip_serializing_if = "Option::is_none")]
        characters: Option<usize>,
    },
    Parties {
        from: &'a Party,
        to: &'a [Party],
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<&'a str>,
    },
    Rows {
        rows: &'a [Row],
    },
}

#[derive(Serialize)]
struct WrittenFold {
    head: usize,
    tail: usize,
}

#[derive(Serialize)]
struct WrittenLine<'a> {
    number: u64,
    text: &'a Text,
}

impl Serialize for Part {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Caption {
                label,
                facts,
                copies,
            } => WrittenPart::Caption {
                label,
                facts,
                copies: copies.as_ref(),
            },
            Self::Output { text, fold, format } => {
                let (format, file) = match format {
                    Format::Literal => ("literal", None),
                    Format::Json => ("json", None),
                    Format::Source(file) => ("source", Some(*file)),
                };
                WrittenPart::Output {
                    text,
                    fold: match *fold {
                        Fold::Whole => None,
                        Fold::Preview { head, tail } => Some(WrittenFold { head, tail }),
                    },
                    format,
                    file,
                }
            }
            Self::Facts(facts) => WrittenPart::Facts { facts },
            Self::Outcome(outcome) => WrittenPart::Outcome(outcome),
            Self::Table { rows, refusal } => WrittenPart::Table {
                rows,
                refusal: refusal.as_ref(),
            },
            Self::State {
                kind,
                words,
                beside,
            } => {
                let (state, mark) = match kind {
                    StateKind::Running => ("running", None),
                    StateKind::Ended(mark) => ("ended", Some(mark)),
                    StateKind::Accepted(mark) => ("accepted", Some(mark)),
                    StateKind::Failed => ("failed", None),
                    StateKind::Info => ("info", None),
                };
                WrittenPart::State {
                    state,
                    mark: mark.map(|mark| match mark {
                        CompletionMark::Check => "check",
                        CompletionMark::Package => "package",
                    }),
                    words,
                    beside: beside.as_deref(),
                }
            }
            Self::Hint { text, style } => WrittenPart::Hint {
                text,
                style: *style,
            },
            Self::Lines {
                path,
                first,
                lines,
                more,
                ..
            } => WrittenPart::Lines {
                path,
                first: *first,
                lines,
                more: more.as_deref(),
            },
            Self::LinesAt {
                path,
                label,
                rows,
                more,
            } => WrittenPart::LinesAt {
                path,
                label,
                rows: rows
                    .iter()
                    .map(|(number, text)| WrittenLine {
                        number: *number,
                        text,
                    })
                    .collect(),
                more: more.as_deref(),
            },
            Self::Matches(files) => WrittenPart::Matches { files },
            Self::SourceMatches(sources) => WrittenPart::SourceMatches { sources },
            Self::Changes(changes) => WrittenPart::Changes { changes },
            Self::Picture(file) => WrittenPart::Picture(file),
            Self::Words { text, fold } => WrittenPart::Words {
                text,
                characters: fold.as_ref().map(WordsFold::characters),
            },
            Self::Parties { from, to, note } => WrittenPart::Parties {
                from,
                to,
                note: note.as_deref(),
            },
            Self::Rows(rows) => WrittenPart::Rows { rows },
        }
        .serialize(serializer)
    }
}

/// Byte ranges as `[start, end]`.
fn spans(ranges: &[Range<usize>]) -> Vec<[usize; 2]> {
    ranges
        .iter()
        .map(|range| [range.start, range.end])
        .collect()
}

/// The same, left out when there are none.
fn some_spans(ranges: &[Range<usize>]) -> Option<Vec<[usize; 2]>> {
    (!ranges.is_empty()).then(|| spans(ranges))
}

impl Serialize for MatchLine {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Written<'a> {
            number: u64,
            text: &'a Text,
            spans: Vec<[usize; 2]>,
        }
        Written {
            number: self.number,
            text: &self.text,
            spans: spans(&self.spans),
        }
        .serialize(serializer)
    }
}

impl Serialize for MatchText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Written<'a> {
            text: &'a Text,
            spans: Vec<[usize; 2]>,
        }
        Written {
            text: &self.text,
            spans: spans(&self.spans),
        }
        .serialize(serializer)
    }
}

impl Serialize for SourceMatches {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Written<'a> {
            icon: Icon,
            name: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            agent: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            detail: Option<&'a str>,
            lines: &'a [MatchText],
        }
        Written {
            icon: self.icon,
            name: &self.name,
            agent: self.agent.as_deref(),
            detail: self.detail.as_deref(),
            lines: &self.lines,
        }
        .serialize(serializer)
    }
}

impl Serialize for StoredFile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Written<'a> {
            name: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            detail: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            mime: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            sha256: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            width: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            height: Option<u32>,
        }
        Written {
            name: &self.name,
            detail: self.detail.as_deref(),
            mime: self.mime.as_deref(),
            sha256: self.sha256.as_deref(),
            width: self.width,
            height: self.height,
        }
        .serialize(serializer)
    }
}

impl Serialize for Row {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct State<'a> {
            tone: Tone,
            text: &'a str,
        }
        #[derive(Serialize)]
        struct Written<'a> {
            label: &'a Text,
            #[serde(skip_serializing_if = "Option::is_none")]
            agent: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            detail: Option<&'a Text>,
            #[serde(skip_serializing_if = "Option::is_none")]
            state: Option<State<'a>>,
        }
        Written {
            label: &self.label,
            agent: self.agent.as_deref(),
            detail: self.detail.as_ref(),
            state: self
                .state
                .as_ref()
                .map(|(tone, text)| State { tone: *tone, text }),
        }
        .serialize(serializer)
    }
}

impl Serialize for Change {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Written<'a> {
            path: &'a str,
            hunks: Vec<WrittenHunk<'a>>,
        }
        Written {
            path: &self.path,
            hunks: self.hunks.iter().map(WrittenHunk::of).collect(),
        }
        .serialize(serializer)
    }
}

#[derive(Serialize)]
struct WrittenHunk<'a> {
    title: &'a str,
    numbered: bool,
    lines: Vec<WrittenDiffLine<'a>>,
    plain: Vec<WrittenPlainLine<'a>>,
}

#[derive(Serialize)]
struct WrittenDiffLine<'a> {
    change: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    old: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new: Option<u32>,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    marks: Option<Vec<[usize; 2]>>,
}

#[derive(Serialize)]
struct WrittenPlainLine<'a> {
    before: usize,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    marks: Option<Vec<[usize; 2]>>,
}

impl<'a> WrittenHunk<'a> {
    fn of(hunk: &'a PartHunk) -> Self {
        Self {
            title: &hunk.title,
            numbered: hunk.numbered,
            lines: hunk
                .hunk
                .lines
                .iter()
                .enumerate()
                .map(|(at, line)| WrittenDiffLine::of(line, at, &hunk.marks, hunk.numbered))
                .collect(),
            plain: hunk
                .plain
                .iter()
                .map(
                    |PartPlainLine {
                         before,
                         text,
                         marks,
                     }| WrittenPlainLine {
                        before: *before,
                        text,
                        marks: some_spans(marks),
                    },
                )
                .collect(),
        }
    }
}

impl<'a> WrittenDiffLine<'a> {
    fn of(
        line: &'a DiffLine,
        at: usize,
        marks: &BTreeMap<usize, Vec<Range<usize>>>,
        numbered: bool,
    ) -> Self {
        let (change, old, new, text, words) = match line {
            DiffLine::Same { old, new, text } => ("same", Some(*old), Some(*new), text, None),
            DiffLine::Removed { old, text, words } => {
                ("removed", Some(*old), None, text, Some(words))
            }
            DiffLine::Added { new, text, words } => ("added", None, Some(*new), text, Some(words)),
        };
        Self {
            change,
            // Without its reported starts a hunk counts from 1, which is no
            // number of the file.
            old: old.filter(|_| numbered),
            new: new.filter(|_| numbered),
            text,
            marks: marks
                .get(&at)
                .or(words)
                .and_then(|ranges| some_spans(ranges)),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, to_value};

    use super::*;
    use crate::Hunk;

    /// The samples under `tests/calls` hold the other kinds. No builder makes
    /// these, only the desktop's reader of a module's page.
    #[test]
    fn a_change_carries_numbers_only_where_they_were_reported() {
        let marked = |range: Range<usize>| vec![range];
        let hunk = |numbered| PartHunk {
            hunk: Hunk {
                old_start: 7,
                new_start: 7,
                section: None,
                lines: vec![
                    DiffLine::Same {
                        old: 7,
                        new: 7,
                        text: "rain".into(),
                    },
                    DiffLine::Removed {
                        old: 8,
                        text: "wind 1".into(),
                        words: marked(5..6),
                    },
                    DiffLine::Added {
                        new: 8,
                        text: "wind 2".into(),
                        words: marked(5..6),
                    },
                ],
            },
            numbered,
            title: "Readings".into(),
            plain: vec![PartPlainLine {
                before: 3,
                text: "The end.".into(),
                marks: vec![],
            }],
            // A page's own marks stand in place of the changed words.
            marks: BTreeMap::from([(2, marked(0..4))]),
        };
        let part = |numbered| {
            to_value(Part::Changes(vec![Change {
                path: "station.csv".into(),
                hunks: vec![hunk(numbered)],
            }]))
            .unwrap()
        };
        assert_eq!(
            part(true),
            json!({"kind": "changes", "changes": [{"path": "station.csv", "hunks": [{
                "title": "Readings", "numbered": true,
                "lines": [
                    {"change": "same", "old": 7, "new": 7, "text": "rain"},
                    {"change": "removed", "old": 8, "text": "wind 1", "marks": [[5, 6]]},
                    {"change": "added", "new": 8, "text": "wind 2", "marks": [[0, 4]]},
                ],
                "plain": [{"before": 3, "text": "The end."}],
            }]}]})
        );
        assert_eq!(
            part(false)["changes"][0]["hunks"][0]["lines"][0],
            json!({"change": "same", "text": "rain"})
        );
    }

    #[test]
    fn a_source_that_is_a_fonso_has_its_id() {
        let part = Part::SourceMatches(vec![SourceMatches {
            icon: Icon::Message,
            name: "WREN".into(),
            agent: Some("agent_0123456789abcdef".into()),
            detail: None,
            lines: vec![],
        }]);
        assert_eq!(
            to_value(part).unwrap(),
            json!({"kind": "sourceMatches", "sources": [
                {"icon": "message", "name": "WREN", "agent": "agent_0123456789abcdef", "lines": []}
            ]})
        );
    }
}
