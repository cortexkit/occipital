//! A row as the items the chat is folded from.
//!
//! An app turns each row into its items once, when it stores the row, and
//! keeps them: an item holds only what the fold needs, never the row's text,
//! input or media. Items it doesn't get from rows it makes itself: the
//! person's message still waiting to be sent (`queued`), a notice riding a
//! call's result (`ride`), and a `gap` where the rows it holds break.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::who::{self, Speaker};

/// What Chat Views says about a row beyond the row itself.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RowFacts {
    /// For a row that ends a turn whose reply method is unknown, whether the
    /// turn sent a `say` message: the row's entry in Chat Views' `turnSaid`.
    /// `None` while Chat Views hasn't decided it, which is never `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_said: Option<bool>,
    /// The row is a wake whose record holds the person's answer to an ask
    /// (`session.wake_records`).
    #[serde(default)]
    pub answers_ask: bool,
}

/// What an item is.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    /// The person's own message.
    Person,
    /// What a voice call hands the agent.
    HandOff,
    /// The agent's message to the person, through `say`.
    Say,
    /// An ask the agent filed.
    Ask,
    /// The person's answer to an ask.
    AskAnswer,
    /// The agent's words to the person in a row that speaks in text
    /// ([`speaks_in_text`]): each of its text parts with words, wherever it
    /// sits in the turn.
    Final,
    /// A reply part that only closed its turn: Chat Views left its closing
    /// line out (`closingRemoved`) and nothing is left of it. Never shown.
    TurnEnd,
    /// The agent's reasoning.
    Thinking,
    /// The agent's text in a row that doesn't speak in text: one that talks
    /// through `say`, or one whose way of answering isn't known.
    Commentary,
    /// A tool call.
    Call,
    /// What arrives from others: another agent's message, a module's notice,
    /// a worker's result.
    Arrival,
    /// A notice that came with a call's result. It goes where its call goes.
    Ride,
    /// The person's message still waiting to be sent. It never ends a
    /// stretch.
    Queued,
    /// A message or a part that couldn't be read. It always shows.
    Unreadable,
    /// Where the rows an app holds break: the rows before and after it aren't
    /// next to each other. Never shown; a stretch that meets it isn't held
    /// from its start.
    Gap,
}

/// A call's facts the fold needs.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallItem {
    /// The call's key, which `call_words` answers are keyed by. A call
    /// without one is keyed by its item id.
    pub key: String,
    /// The tool's name, for a call whose provider gives no words.
    pub tool: String,
    /// The call failed, or was never answered.
    #[serde(default)]
    pub failed: bool,
    /// The call has no result yet.
    #[serde(default)]
    pub running: bool,
    /// When the call started, in Unix-epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    /// When it ended, in Unix-epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<i64>,
}

/// One thing in a chat.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Item {
    /// Stable across a live block becoming its stored part and older pages
    /// being added: a call's key, a part's message id and its position, or a
    /// row's message id.
    pub id: String,
    /// What the item is.
    pub kind: ItemKind,
    /// The row it came from, so a Pi reply renamed when it is stored renames
    /// its items too. Empty for an item an app made.
    #[serde(default)]
    pub message_id: String,
    /// For a `call`, its facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallItem>,
    /// For a `ride`, the key of the call it came with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
}

impl Item {
    fn new(id: String, kind: ItemKind, message_id: &str) -> Self {
        Self {
            id,
            kind,
            message_id: message_id.to_owned(),
            call: None,
            of: None,
        }
    }
}

/// The items of one row as Chat Views serves it.
pub fn items(row: &Value, facts: RowFacts) -> Vec<Item> {
    let message_id = row["messageId"].as_str().unwrap_or_default();
    let whole = |kind| vec![Item::new(message_id.to_owned(), kind, message_id)];
    if row["unreadable"] == true {
        return whole(ItemKind::Unreadable);
    }
    match who::speaker(row, facts.answers_ask) {
        Speaker::Person => whole(ItemKind::Person),
        Speaker::HandOff => whole(ItemKind::HandOff),
        Speaker::AskAnswer => whole(ItemKind::AskAnswer),
        Speaker::Agent => agent_items(row, message_id, facts),
        // A user row that is no one's words left, such as one holding only
        // what a host wrote, is nothing to show.
        Speaker::Other if row["role"] == "user" && !arrives(row) => vec![],
        Speaker::Other if row["role"] == "user" => whole(ItemKind::Arrival),
        Speaker::Other => vec![],
    }
}

/// Whether a `user` row that isn't the person's holds what arrived from
/// someone else: a notice, or a message another agent or a module sent.
fn arrives(row: &Value) -> bool {
    row.get("notice").is_some()
        || ["speaksFor", "sentBy", "origin"]
            .iter()
            .any(|mark| row.get(*mark).is_some())
}

/// Whether the agent's row `row` speaks to the person in its plain text, so
/// every text part it holds is shown at every level, by how the row was
/// written: its recorded reply method (`replyMethod`) is `text`. A row that
/// records none (older history) speaks in text only when it ends a turn that
/// sent no `say` message (`facts.turn_said`), the one row whose way of
/// answering is known. The chat's method today never decides an old row.
pub fn speaks_in_text(row: &Value, facts: RowFacts) -> bool {
    let ends_silent_turn = row["turnFinal"] == true && facts.turn_said == Some(false);
    speaks_by_method(row, ends_silent_turn)
}

/// As [`speaks_in_text`], for a row whose turn is told apart from it:
/// `ends_silent_turn` says that the row ends a turn that sent no `say` message.
pub fn speaks_by_method(row: &Value, ends_silent_turn: bool) -> bool {
    match row.get("replyMethod").and_then(Value::as_str) {
        Some(method) => method == "text",
        None => ends_silent_turn,
    }
}

fn agent_items(row: &Value, message_id: &str, facts: RowFacts) -> Vec<Item> {
    let parts = row["parts"].as_array().map_or(&[][..], Vec::as_slice);
    let in_text = speaks_in_text(row, facts);
    let mut items = Vec::new();
    for part in parts {
        let id = part_id(message_id, part);
        let kind = match part["type"].as_str() {
            Some("reasoning") => ItemKind::Thinking,
            Some("message") => ItemKind::Say,
            Some("unreadable") => ItemKind::Unreadable,
            Some("text") if only_closed(part) => ItemKind::TurnEnd,
            // A block with no words yet, such as one just announced, stands
            // as nothing; it becomes an item once words arrive.
            Some("text") if in_text && !has_words(part) => continue,
            Some("text") if in_text => ItemKind::Final,
            Some("text") => ItemKind::Commentary,
            Some("tool") if who::said_to_person(part) => ItemKind::Ask,
            Some("tool") => {
                let mut item = Item::new(call_id(message_id, part), ItemKind::Call, message_id);
                item.call = Some(call(part, &item.id));
                items.push(item);
                continue;
            }
            // A host's bookkeeping, a file the reply carries, or a part this
            // build doesn't know: nothing the fold counts.
            _ => continue,
        };
        items.push(Item::new(id, kind, message_id));
    }
    items
}

/// Whether a text part holds any words.
fn has_words(part: &Value) -> bool {
    part["text"]
        .as_str()
        .is_some_and(|text| !text.trim().is_empty())
}

/// Whether `part` is text Chat Views left only the closing line out of, with
/// nothing before it.
fn only_closed(part: &Value) -> bool {
    part["closingRemoved"] == true
        && part["text"]
            .as_str()
            .is_none_or(|text| text.trim().is_empty())
}

/// A part's id: its message's id and its position in the ordered feed, or its
/// part key when the runner orders nothing. A live block and the stored part
/// that replaces it have the same message id and position.
fn part_id(message_id: &str, part: &Value) -> String {
    match part["order"].as_u64() {
        Some(order) => format!("{message_id}#{order}"),
        None => format!(
            "{message_id}#k{}",
            part["partKey"].as_str().unwrap_or_default()
        ),
    }
}

/// A call's id: its key, which stays the same from live to stored and across
/// moves, or its part's id when the runner gives none.
fn call_id(message_id: &str, part: &Value) -> String {
    match part["callKey"].as_str().filter(|key| !key.is_empty()) {
        Some(key) => key.to_owned(),
        None => part_id(message_id, part),
    }
}

fn call(part: &Value, id: &str) -> CallItem {
    let time = |name: &str| part[name].as_i64();
    CallItem {
        key: id.to_owned(),
        tool: part["tool"].as_str().unwrap_or_default().to_owned(),
        failed: part["isError"] == true || part.get("unanswered").is_some(),
        running: time("finishedAtMs").is_none()
            && part.get("outputBytes").is_none()
            && part.get("unanswered").is_none()
            && part["isError"] != true,
        started_at_ms: time("startedAtMs"),
        finished_at_ms: time("finishedAtMs"),
    }
}
