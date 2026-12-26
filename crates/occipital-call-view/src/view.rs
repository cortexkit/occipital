//! What a page shows: a head, at most one button, and parts in reading order.
//! No part says how it is drawn.

use std::ops::Range;

use serde::Serialize;

use crate::{
    Text,
    diff::{DiffLine, PartHunk},
    outcome::{Outcome, Tone},
    pieces::{Piece, kept},
};

/// A heading and the ordered parts below it on a call's page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct View {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<Head>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    pub parts: Vec<Part>,
}

/// A single button beside the facts that opens something the app can read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Action {
    pub label: String,
    pub opens: Opens,
}

/// Where a View's button leads. Other destinations have no button yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "lowercase")]
pub enum Opens {
    Work(String),
    Ask(String),
    Link(String),
}

impl Action {
    /// Keep a button only for a destination this app understands and can name.
    pub fn from_ref(label: impl Into<String>, kind: &str, id: &str) -> Option<Self> {
        if id.trim().is_empty() {
            return None;
        }
        let opens = match kind {
            "work" => Opens::Work(id.into()),
            "ask" => Opens::Ask(id.into()),
            "link" => Opens::Link(id.into()),
            _ => return None,
        };
        Some(Self {
            label: label.into(),
            opens,
        })
    }
}

/// A tool-specific title, mark, subtitle and outcome in place of the generic ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Head {
    pub icon: Icon,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
}

/// A mark beside a heading, fact or row, independent of the drawing toolkit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    Command,
    Folder,
    Server,
    Timer,
    File,
    Image,
    Search,
    Change,
    Message,
    Room,
    Work,
    Rows,
    Archive,
    Control,
}

/// The mark on a state line describes what its words are about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKind {
    Running,
    Ended(CompletionMark),
    Accepted(CompletionMark),
    Failed,
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionMark {
    Check,
    Package,
}

impl StateKind {
    pub fn tone(self) -> Tone {
        match self {
            Self::Running | Self::Ended(_) | Self::Info => Tone::Muted,
            Self::Accepted(_) => Tone::Success,
            Self::Failed => Tone::Danger,
        }
    }
}

/// One visible section of the call's view, in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// A small caption, its inline facts, and the exact text its Copy takes.
    Caption {
        label: String,
        facts: Vec<String>,
        copies: Option<Text>,
    },
    /// A wrapped code card, with a gap between the start and end when folded.
    Output {
        text: Text,
        fold: Fold,
        format: Format,
    },
    /// A line of quiet facts, such as where a command ran.
    Facts(Vec<Fact>),
    /// The outcome of a call quoted inside another call's answer.
    Outcome(Outcome),
    /// A card of labelled facts, with a refusal above the rows when given.
    Table {
        rows: Vec<TableRow>,
        refusal: Option<Refusal>,
    },
    /// What happened, such as a refusal or a command moved to the background.
    State {
        kind: StateKind,
        words: Text,
        beside: Option<String>,
    },
    /// A quiet explanation, optionally with an information mark or a dashed outline.
    Hint { text: Text, style: HintStyle },
    /// Numbered lines of one file and a note when not all lines are shown.
    Lines {
        path: String,
        first: u64,
        lines: Vec<Text>,
        /// A requested range or a known omission, not just a long-file warning.
        some_of_file: bool,
        more: Option<String>,
    },
    /// Numbered lines whose positions can be separated, such as file symbols.
    LinesAt {
        path: String,
        label: String,
        rows: Vec<(u64, Text)>,
        more: Option<String>,
    },
    /// Search matches grouped by file, with the matches marked in the lines.
    Matches(Vec<FileMatches>),
    /// Search hits grouped by source instead of numbered file lines.
    SourceMatches(Vec<SourceMatches>),
    /// File cards showing the lines a call changed.
    Changes(Vec<Change>),
    /// A picture the call read or made, with the file name beneath it.
    Picture(StoredFile),
    /// Words in a Markdown card, such as a message or brief.
    Words { text: Text, fold: Option<WordsFold> },
    /// The sender and recipients, with an optional quiet delivery note.
    Parties {
        from: Party,
        to: Vec<Party>,
        note: Option<String>,
    },
    /// A list with a label, optional second line and status on each row.
    Rows(Vec<Row>),
}

/// Runs of consecutive lines in display order. A gap has no text for the
/// lexer, so a token open on one side of it must not carry across to the other.
pub fn source_runs(numbers: impl IntoIterator<Item = u64>) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut end = 0;
    let mut previous = None;
    for number in numbers {
        if previous.is_some() && previous != number.checked_sub(1) {
            runs.push(start..end);
            start = end;
        }
        end += 1;
        previous = Some(number);
    }
    if start < end {
        runs.push(start..end);
    }
    runs
}

/// Somebody a page names. `agent` is the id of a Fonso, by which an app shows
/// its picture; it is there only when the call holds one, and is never guessed
/// from a name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Party {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// A small icon or field name beside a fact's value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fact {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub text: String,
    /// The complete value when the displayed text is only a short form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copies: Option<String>,
}

/// A fact's quiet name, wrapping value and optional short code at the right.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TableRow {
    pub name: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// The reason a call did not act, above the facts about what it tried to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub title: Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Text>,
}

/// The treatment of a quiet note beneath or in place of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HintStyle {
    Quiet,
    Info,
    Dashed,
}

/// The number of characters in a Markdown card with a collapsed preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordsFold {
    characters: usize,
}

impl WordsFold {
    pub const ABOVE: usize = 800;

    fn for_text(text: &str) -> Option<Self> {
        // Briefs and transcripts over 800 Unicode scalar values start folded.
        // Neither the fold choice nor its count depends on the window width.
        let characters = text.chars().count();
        (characters > Self::ABOVE).then_some(Self { characters })
    }

    pub fn characters(&self) -> usize {
        self.characters
    }

    pub fn caption(&self) -> String {
        let digits = self.characters.to_string();
        let mut caption = String::new();
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                caption.push(',');
            }
            caption.push(digit);
        }
        caption.push_str(" characters");
        caption
    }
}

/// How the code card keeps the beginning and end of long text in sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Whole,
    Preview { head: usize, tail: usize },
}

impl Fold {
    pub const OUTPUT: Self = Self::Preview { head: 17, tail: 7 };

    pub fn pieces(self, text: &str, expanded: bool) -> Vec<Piece<'_>> {
        match (self, expanded) {
            (Self::Preview { head, tail }, false) => kept(text, head, tail),
            _ => vec![Piece::Text(0..text.len(), text)],
        }
    }
}

/// How the code card treats the text it displays.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Format {
    Literal,
    Json,
    /// Colour the source using the language of this filename.
    Source(&'static str),
}

/// A search result card headed by a file path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileMatches {
    pub path: String,
    pub lines: Vec<MatchLine>,
}

/// The source line, its number and the byte ranges visibly marked as matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchLine {
    pub number: u64,
    pub text: Text,
    pub spans: Vec<Range<usize>>,
}

/// A card for hits in one source, such as a message, memory, note or commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceMatches {
    pub icon: Icon,
    pub name: String,
    /// The id of the Fonso this source is, when the call holds it.
    pub agent: Option<String>,
    pub detail: Option<String>,
    pub lines: Vec<MatchText>,
}

/// One unnumbered excerpt, with the matching UTF-8 byte ranges marked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchText {
    pub text: Text,
    pub spans: Vec<Range<usize>>,
}

/// One changed file and its numbered or unnumbered sections of changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub hunks: Vec<PartHunk>,
}

/// A named picture and the reference a transcript gives for fetching it. It
/// has no bytes: each app reads them in its own way, by the digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    pub name: String,
    pub detail: Option<String>,
    pub mime: Option<String>,
    pub sha256: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// The most pictures of one call whose thumbnails a dialog may read.
pub const PICTURE_READ_LIMIT: usize = 8;

/// Which picture parts can have a frame or thumbnail, and how many later
/// pictures are represented by their details alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PictureBudget {
    pub drawn: Vec<usize>,
    pub not_shown: usize,
}

/// Limits thumbnail reads and picture frames to the first eight pictures.
pub fn picture_budget(view: &View) -> PictureBudget {
    let mut drawn: Vec<_> = view
        .parts
        .iter()
        .enumerate()
        .filter_map(|(at, part)| matches!(part, Part::Picture(_)).then_some(at))
        .collect();
    let not_shown = drawn.len().saturating_sub(PICTURE_READ_LIMIT);
    drawn.truncate(PICTURE_READ_LIMIT);
    PictureBudget { drawn, not_shown }
}

/// A list entry and the words and tone of its status at the row's end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: Text,
    /// The id of the Fonso this row is, when the call holds it.
    pub agent: Option<String>,
    pub detail: Option<Text>,
    pub state: Option<(Tone, String)>,
}

impl View {
    pub(crate) fn table(&mut self, rows: Vec<TableRow>) {
        self.parts.extend(crate::fields::table(rows, None));
    }

    /// Leave out of the tables what the head already says, and out of the page
    /// what is empty.
    pub(crate) fn readable_parts(&mut self) {
        let head = self.head.as_ref();
        self.parts.retain_mut(|part| match part {
            Part::Table { rows, refusal } => {
                rows.retain(|row| {
                    let value = row.text.trim();
                    head.is_none_or(|head| {
                        value != head.title.trim()
                            && head.beside.as_deref().map(str::trim) != Some(value)
                    })
                });
                for row in rows.iter_mut() {
                    // A literal string can start with a bracket without being structured data.
                    if row.text.trim_start().starts_with(['[', '{']) {
                        row.text = format!("“{}”", row.text);
                    }
                }
                !rows.is_empty() || refusal.is_some()
            }
            Part::Facts(facts) => !facts.is_empty(),
            Part::Rows(rows) => !rows.is_empty(),
            _ => true,
        });
    }

    /// Copy the view in reading order, without repeating the text copied by a caption.
    pub fn copy_text(&self) -> Option<String> {
        let text = self
            .parts
            .iter()
            .map(Part::body_text)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        (!text.is_empty()).then_some(text)
    }
}

impl Part {
    pub fn state(kind: StateKind, words: impl Into<Text>, beside: Option<String>) -> Self {
        Self::State {
            kind,
            words: words.into(),
            beside,
        }
    }

    /// Keep all the words even when the card starts folded.
    pub fn words(text: impl Into<Text>) -> Self {
        let text = text.into();
        let fold = WordsFold::for_text(&text);
        Self::Words { text, fold }
    }

    /// Words that identify a part even when it holds no text or rows.
    pub fn speak(&self) -> String {
        let body = self.body_text();
        if !body.trim().is_empty() {
            return body;
        }
        match self {
            Self::Caption { .. } => "Section",
            Self::Output { .. } => "Output",
            Self::Facts(_) => "Facts",
            Self::Outcome(_) => "Outcome",
            Self::Table { .. } => "Table of facts",
            Self::State { .. } => "Status",
            Self::Hint { .. } => "Note",
            Self::Lines { .. } | Self::LinesAt { .. } => "File lines",
            Self::Matches(_) | Self::SourceMatches(_) => "Matches",
            Self::Changes(_) => "Changes",
            Self::Picture(_) => "Picture",
            Self::Words { .. } => "Words",
            Self::Parties { .. } => "Parties",
            Self::Rows(_) => "Rows",
        }
        .into()
    }

    /// Exact text for a caption's Copy button, or this part's own text.
    pub fn copy_text(&self) -> String {
        match self {
            Self::Caption {
                copies: Some(text), ..
            } => text.to_string(),
            _ => self.body_text(),
        }
    }

    fn body_text(&self) -> String {
        match self {
            Self::Caption { label, facts, .. } => join(std::iter::once(label).chain(facts), " · "),
            Self::Output { text, .. } | Self::Words { text, .. } | Self::Hint { text, .. } => {
                text.to_string()
            }
            Self::Facts(facts) => facts
                .iter()
                .map(Fact::words)
                .collect::<Vec<_>>()
                .join(" · "),
            Self::Outcome(outcome) => outcome.label.to_string(),
            Self::Table { rows, refusal } => refusal
                .iter()
                .map(|reason| join(std::iter::once(&reason.title).chain(&reason.detail), "\n"))
                .chain(rows.iter().map(|row| {
                    let fact = format!("{}: {}", row.name, row.text);
                    join(std::iter::once(&fact).chain(&row.code), " · ")
                }))
                .collect::<Vec<_>>()
                .join("\n"),
            Self::State { words, beside, .. } => join(
                std::iter::once(words.as_str()).chain(beside.as_deref()),
                " · ",
            ),
            Self::Lines {
                path,
                first,
                lines,
                more,
                ..
            } => std::iter::once(path.clone())
                .chain(
                    lines
                        .iter()
                        .enumerate()
                        .map(|(i, text)| format!("{} {text}", first.saturating_add(i as u64))),
                )
                .chain(more.iter().cloned())
                .collect::<Vec<_>>()
                .join("\n"),
            Self::LinesAt {
                path,
                label,
                rows,
                more,
            } => std::iter::once(path.clone())
                .chain(std::iter::once(label.clone()))
                .chain(
                    rows.iter()
                        .map(|(number, text)| format!("{number}: {text}")),
                )
                .chain(more.iter().cloned())
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Matches(files) => files
                .iter()
                .flat_map(|file| {
                    std::iter::once(file.path.clone()).chain(
                        file.lines
                            .iter()
                            .map(|line| format!("{} {}", line.number, line.text)),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::SourceMatches(sources) => sources
                .iter()
                .flat_map(|source| {
                    std::iter::once(join(
                        std::iter::once(&source.name).chain(&source.detail),
                        " · ",
                    ))
                    .chain(source.lines.iter().map(|line| line.text.to_string()))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Changes(changes) => changes
                .iter()
                .flat_map(|change| {
                    std::iter::once(change.path.clone()).chain(change.hunks.iter().flat_map(
                        |hunk| {
                            hunk.hunk
                                .lines
                                .iter()
                                .map(|line| match line {
                                    DiffLine::Same { text, .. } => format!(" {text}"),
                                    DiffLine::Added { text, .. } => format!("+{text}"),
                                    DiffLine::Removed { text, .. } => format!("-{text}"),
                                })
                                .chain(hunk.plain.iter().map(|line| line.text.clone()))
                        },
                    ))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Picture(file) => join(std::iter::once(&file.name).chain(&file.detail), " · "),
            Self::Parties { from, to, note } => {
                [
                    join(std::iter::once(&from.name), ""),
                    join(to.iter().map(|party| &party.name), ", "),
                ]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" to ")
                    + &note
                        .as_ref()
                        .map_or_else(String::new, |text| format!("\n{text}"))
            }
            Self::Rows(rows) => rows
                .iter()
                .map(|row| {
                    join(
                        std::iter::once(row.label.as_str())
                            .chain(row.detail.as_deref())
                            .chain(row.state.iter().map(|(_, words)| words.as_str())),
                        " · ",
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

impl Fact {
    pub fn words(&self) -> String {
        match &self.label {
            Some(label) => format!("{label}: {}", self.text),
            None => self.text.clone(),
        }
    }
}

fn join<T: AsRef<str>>(words: impl IntoIterator<Item = T>, separator: &str) -> String {
    let words = words.into_iter().collect::<Vec<_>>();
    words
        .iter()
        .map(AsRef::as_ref)
        .filter(|word| !word.trim().is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}
