//! One tool call and what an app knows of it.

use serde_json::Value;

use crate::{Text, Zone, sizes::size};

/// Everything a page is made of. All of it is held already: nothing here opens
/// another read.
///
/// `tool`, `input` and `output` are what every call has ([`Call::new`]), and
/// the other members say nothing until they are set.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    /// The recorded name, with any prefix a harness gave it.
    pub tool: &'a str,
    pub input: &'a RawValue,
    pub output: &'a RawValue,
    /// How the call ended, such as "completed" or "error". Like `unanswered`,
    /// it can be a word that no builder knows.
    pub status: Option<&'a str>,
    pub is_error: Option<bool>,
    /// Why the call ended without an answer, such as "interrupted".
    pub unanswered: Option<&'a str>,
    /// When the call began running and when its answer was recorded, in Unix
    /// milliseconds.
    pub started_at_ms: Option<u64>,
    pub finished_at_ms: Option<u64>,
    /// The files the call returned beside its text.
    pub media: &'a [Media],
    /// What the tool's module keeps of the call: from when it started, from
    /// when it ended, and at length.
    pub record: Option<&'a Value>,
    pub completion: Option<&'a Value>,
    pub detail: Option<&'a Value>,
    /// Whether the call still runs, by the chat's list: a transcript can't
    /// tell a call that runs from one whose end nobody recorded.
    pub runs: bool,
    /// The app's head counts by the second how long it has run. Nothing else
    /// on the page says it then: by the page's clock, which goes by the minute,
    /// it would be another number.
    pub counted: bool,
    /// The name of the Fonso whose call it is, and its id, when the app knows
    /// them.
    pub author: Option<&'a str>,
    pub author_id: Option<&'a str>,
    /// Whether the app is still reading the whole call: its full input and
    /// result, which a chat's own copy can shorten or leave out. While it is,
    /// a tool with a builder builds nothing from the shorter copy
    /// ([`Shown::Reading`](crate::Shown::Reading)).
    pub reading_whole: bool,
    /// For a command: what the shell module says of it now.
    pub shell: Option<ShellRow<'a>>,
    /// The present moment in Unix milliseconds, and the zone in which a time
    /// of day is worded.
    pub now: u64,
    pub zone: Zone,
    /// The name the app shows for a Fonso, given the id a call names it by,
    /// when the app knows that Fonso. People rename Fonsos, so names go in
    /// with each call.
    pub name_of: &'a dyn Fn(&str) -> Option<String>,
    pub page: ModulePage,
    /// Whether the crate's own page goes before the module's for the tools in
    /// [`BUILDER_FIRST`](crate::BUILDER_FIRST). An app whose reader for
    /// module pages knows newer parts than these builders have leaves it off
    /// for a page that holds one.
    pub builder_first: bool,
}

impl<'a> Call<'a> {
    pub fn new(tool: &'a str, input: &'a RawValue, output: &'a RawValue) -> Self {
        Self {
            tool,
            input,
            output,
            status: None,
            is_error: None,
            unanswered: None,
            started_at_ms: None,
            finished_at_ms: None,
            media: &[],
            record: None,
            completion: None,
            detail: None,
            runs: false,
            counted: false,
            author: None,
            author_id: None,
            reading_whole: false,
            shell: None,
            now: 0,
            zone: Zone::Utc,
            name_of: &|_| None,
            page: ModulePage::None,
            builder_first: false,
        }
    }
}

/// What the app knows of the page that the tool's module wrote for the call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModulePage {
    /// There is none, or it can't be drawn.
    #[default]
    None,
    /// The reads that say if there is one, and what it shows, are still due.
    Reading,
    Drawable,
}

/// A call's input or output as an app holds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawValue {
    /// Missing when nothing is held.
    pub text: Option<Text>,
    /// The size of the whole value, when the reader knows it. It is more than
    /// `text` has when only a part is held.
    pub bytes: Option<u64>,
    /// Whether the reader cut something out of `text`.
    pub shortened: bool,
}

impl RawValue {
    pub fn size(&self) -> String {
        self.bytes.map_or_else(|| "Not reported".into(), size)
    }

    pub(crate) fn as_deref(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Whether less is held than there is.
    pub(crate) fn cut_short(&self) -> bool {
        self.shortened
            || self
                .as_deref()
                .is_some_and(|text| self.bytes.is_some_and(|n| n > text.len() as u64))
    }
}

/// A file a call returned. It has no bytes: each app reads a picture in its
/// own way, by its digest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Media {
    pub name: Option<String>,
    pub mime: Option<String>,
    /// How large the file is.
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    /// A picture's size in pixels, when the reader knows it.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// What an app knows of the row that the shell module, called AFT, keeps for
/// the command a call runs or follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellRow<'a> {
    /// The command list was asked for and hasn't answered, so whether AFT
    /// keeps a row for the call, which would say how its command went, is
    /// not known yet.
    Awaited,
    /// The row, and what the command printed while the app read it.
    Held(LiveShell<'a>),
}

impl<'a> ShellRow<'a> {
    pub fn held(self) -> Option<LiveShell<'a>> {
        match self {
            Self::Awaited => None,
            Self::Held(shell) => Some(shell),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveShell<'a> {
    pub row: &'a CommandRow,
    pub text: &'a Text,
}

/// The facts of a command's row that a page words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandRow {
    pub task_id: String,
    pub background: bool,
    /// Neither running nor ended is a command that a build server hasn't
    /// started yet.
    pub running: bool,
    pub ending: Option<Ending>,
    /// Whether a person stopped the command from an app, whatever its end then
    /// was.
    pub stopped_by_person: bool,
    pub started_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Code(i64),
    Stopped,
    TimedOut,
    Unknown,
}
