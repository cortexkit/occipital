//! What Chat Views serves.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One thing in a chat: a passage, a thought, a call, a message.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Entry {
    /// Given when the entry begins, never changed. An app's key for a view is
    /// `id` with `kind`: a repeated attempt at a reply can put another kind
    /// under the same id, and that's a new thing on screen.
    pub id: String,
    /// The entry's version, a number counted over the whole chat. It can rise
    /// without a change.
    pub rev: u64,
    pub kind: Kind,
    /// Where the entry stands: entries sort by it, byte by byte. It never
    /// changes, but for a message that waits: that one stands below everything
    /// and gets its place once, when the agent reads it. The chat's own state
    /// stands last of all. Empty on a withdrawn entry.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(default, skip_serializing_if = "State::is_settled")]
    pub state: State,
    /// The Simple view shows it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simple: bool,
    /// The turn it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    /// The stored message that holds it, which alerts, search and links name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// That message's number in the history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<u64>,
    /// The key of the message's part, for an entry that is one part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// When it began, in Unix-epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
    /// What is drawn, by kind. `text` is what a [`Growth`] adds to.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub content: Map<String, Value>,
}

impl Answer {
    /// A watch's notice without entries: everything up to `as_of` was told.
    pub fn told(log: &str, view: View, after: u64, as_of: u64) -> Self {
        Self {
            log: log.to_owned(),
            as_of,
            after: Some(after),
            view,
            ..Self::default()
        }
    }
}

impl Entry {
    pub fn new(id: impl Into<String>, kind: Kind) -> Self {
        Self {
            id: id.into(),
            kind,
            ..Self::default()
        }
    }

    pub fn is_withdrawn(&self) -> bool {
        self.state == State::Withdrawn
    }

    /// The entry's words, for a kind that has any.
    pub fn text(&self) -> Option<&str> {
        self.content.get("text").and_then(Value::as_str)
    }

    /// The entry is the same but for its version.
    pub fn same_as(&self, other: &Self) -> bool {
        self.rev == other.rev || {
            let mut other = other.clone();
            other.rev = self.rev;
            *self == other
        }
    }
}

/// What an entry is. A kind this version doesn't know reads as `Other`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Kind {
    /// The person's message.
    Person,
    /// What a voice call hands the agent.
    HandOff,
    /// A finished voice call with the agent. `content.noticeRecord` holds how
    /// long it was and what was said, `content.passedOn` the ids of the
    /// entries it handed the agent.
    VoiceCall,
    /// The person's answer to an ask.
    AskAnswer,
    /// What came from others: another agent, a module, a worker.
    Arrival,
    /// The agent's message to the person, through `say`.
    Say,
    /// The agent's text. `content.final` says that it speaks to the person.
    Passage,
    Thinking,
    /// A tool call. `content.ask` says that it filed an ask.
    Call,
    /// A file that a reply holds.
    File,
    /// A step that ended without anything to show. `content` says why.
    Empty,
    /// A step that only closed its turn. A chat draws nothing for it; a list
    /// of steps counts it.
    Closing,
    /// What a run was told before its first message. A chat draws nothing for
    /// it; a run's own page does. Its words come shortened.
    Instructions,
    /// A message or part that can't be read.
    Unreadable,
    /// The chat's own state. There is one, with the id `chat`.
    Chat,
    #[default]
    #[serde(other)]
    Other,
}

/// How far an entry is. A state this version doesn't know reads as `Other`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum State {
    /// Nothing more is expected of it. It isn't written on the wire.
    #[default]
    Settled,
    /// A message that no agent has read yet.
    Waiting,
    /// A message the runner can't say arrived.
    Unknown,
    /// A message that will not be delivered. `content.reason` says why.
    Refused,
    /// Words that are still being written.
    Writing,
    /// Words the person stopped the agent at. No model gets them, and they go
    /// as soon as the chat goes on.
    Stopped,
    /// A call whose result isn't there yet.
    Running,
    /// A call that failed.
    Failed,
    /// A call whose turn ended without a result.
    Unanswered,
    /// Taken back. The entry has no content.
    Withdrawn,
    #[serde(other)]
    Other,
}

impl State {
    fn is_settled(&self) -> bool {
        *self == Self::Settled
    }
}

/// Which entries an answer speaks about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum View {
    #[default]
    Full,
    /// Only entries with `simple`.
    Simple,
}

/// "From here to there this is everything."
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Stretch {
    /// The first place it covers. Absent: from the chat's beginning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The first place it doesn't cover any more. Absent: to the chat's end,
    /// where the waiting messages and the chat's own state stand, too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// How much of the turn it begins in stands above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<Above>,
}

impl Stretch {
    pub fn new(from: Option<String>, before: Option<String>) -> Self {
        Self {
            from,
            before,
            above: None,
        }
    }

    /// Whether it covers an entry that stands at `place`.
    pub fn covers(&self, place: &str) -> bool {
        self.from.as_deref().is_none_or(|from| from <= place)
            && self.before.as_deref().is_none_or(|before| place < before)
    }
}

/// The part of a turn that stands above a stretch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Above {
    pub turn: String,
    /// How many entries. Absent when the turn is too long to count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<u32>,
}

/// Words that were added to an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Growth {
    pub id: String,
    /// The version the entry has with these words.
    pub rev: u64,
    /// The version they are added to. An app that holds another one asks for
    /// the entry.
    pub onto: u64,
    pub text: String,
}

impl Growth {
    pub fn new(id: impl Into<String>, rev: u64, onto: u64, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            rev,
            onto,
            text: text.into(),
        }
    }
}

/// Everything Chat Views says about a chat has this one form.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Answer {
    /// Who counts. Versions and places count only under one name.
    pub log: String,
    /// The number this answer stands at.
    pub as_of: u64,
    /// The computer's time, in Unix-epoch milliseconds. Every time in an entry
    /// is by this clock.
    #[serde(default)]
    pub at_ms: i64,
    /// The number of the notice before it. On a watch's opening: the app's own
    /// number, when the answer goes on from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    #[serde(default)]
    pub view: View,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stretches: Vec<Stretch>,
    /// Read one by one: an entry this version can't read is of the kind
    /// `Other`, and the others stand.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_by_one"
    )]
    pub entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub growth: Vec<Growth>,
    /// Names the app asked for and this chat never had.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never_seen: Vec<String>,
}

fn one_by_one<'de, D: serde::Deserializer<'de>>(read: D) -> Result<Vec<Entry>, D::Error> {
    let entries = Vec::<Value>::deserialize(read)?;
    Ok(entries.into_iter().filter_map(entry).collect())
}

/// Reads an entry, or at least which one it is and where it stands. One without
/// a name or a version can't be told from the others, and is left out.
fn entry(value: Value) -> Option<Entry> {
    let id = value.get("id")?.as_str()?.to_owned();
    let rev = value.get("rev")?.as_u64()?;
    let place = value.get("place").and_then(Value::as_str);
    let mut unread = Entry::new(id, Kind::Other);
    unread.rev = rev;
    unread.place = place.unwrap_or_default().to_owned();
    unread.state = State::Other;
    unread.simple = true;
    Some(serde_json::from_value(value).unwrap_or(unread))
}
