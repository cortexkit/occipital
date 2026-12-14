//! A call's words, from its view's `summary`: what it
//! did, what it does while it runs, what it acted on, and what kind of work
//! it counts as.
//!
//! A provider names the facts; the words and how a phrase is formed from
//! them are worded here, the same way for every app. Values come only from
//! the call's record, or its start record while it has no record: never from
//! its input, which reaches an app shortened.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The kind of work a call counts as. The level table names them by its own
/// kind ids ([`WorkKind::level_kind`]).
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WorkKind {
    /// Running a command.
    Command,
    /// Changing files.
    Edit,
    /// Reading and searching.
    Read,
    /// Starting or steering a worker.
    Worker,
    /// A message the agent sends another agent.
    Message,
    /// Keeping its own notes, board or memory in order.
    Housekeeping,
    /// Anything else.
    #[default]
    Other,
}

impl WorkKind {
    fn from_summary(kind: Option<&str>) -> Self {
        match kind {
            Some("command") => Self::Command,
            Some("edit") => Self::Edit,
            Some("read") => Self::Read,
            Some("worker") => Self::Worker,
            Some("message") => Self::Message,
            Some("housekeeping") => Self::Housekeeping,
            // `other`, absent, or a kind a later contract adds.
            _ => Self::Other,
        }
    }

    /// The level table's kind id for this work.
    pub fn level_kind(self) -> &'static str {
        match self {
            Self::Command => "commands",
            Self::Edit => "edits",
            Self::Read => "reads",
            Self::Worker => "workers",
            Self::Message => "sent",
            Self::Housekeeping => "housekeeping",
            Self::Other => "other",
        }
    }
}

/// A call's words.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Words {
    /// The kind of work the call counts as.
    #[serde(default)]
    pub kind: WorkKind,
    /// What was done, in the past tense: "Read".
    pub verb: String,
    /// The same while the call runs: "Reading".
    pub now: String,
    /// The thing acted on, one and many: "file", "files". Both or neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one: Option<String>,
    /// The thing acted on, for more than one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub many: Option<String>,
    /// The things this call acted on, so a stretch counts each once. Empty
    /// counts the call once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same: Vec<String>,
    /// What the running call acts on, in words, for the moving line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// How many more things than `what` the call acts on.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub what_more: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The words of a call of `tool`, from its view's `summary` (a list of
/// cases, as `display.views` serves it) and its `record`, or its `start`
/// record while it has none. A call no case holds for, or a tool with no
/// summary, counts as other work, worded with the tool's name.
pub fn call_words(
    tool: &str,
    summary: Option<&Value>,
    record: Option<&Value>,
    start: Option<&Value>,
) -> Words {
    let facts = record.filter(|record| record.is_object()).or(start);
    let field = |name: &str| facts.map_or(&Value::Null, |facts| &facts[name]);
    let case = summary
        .and_then(Value::as_array)
        .and_then(|cases| cases.iter().find(|case| holds(case, &field)));
    let Some(case) = case else {
        return Words {
            verb: format!("Used {tool}"),
            now: format!("Using {tool}"),
            ..Words::default()
        };
    };
    let text = |name: &str| case[name].as_str().map(str::to_owned);
    let (one, many) = match (text("one"), text("many")) {
        (Some(one), Some(many)) => (Some(one), Some(many)),
        _ => (None, None),
    };
    let same = case["same"]
        .as_str()
        .map(|name| values(field(name)))
        .unwrap_or_default();
    let (what, what_more) = match case["what"]["field"].as_str() {
        Some(name) => {
            let found = values(field(name));
            let file_name = case["what"]["form"] == "file_name";
            let first = found.first().map(|value| {
                if file_name {
                    value.rsplit('/').next().unwrap_or(value).to_owned()
                } else {
                    value.clone()
                }
            });
            let more = u32::try_from(found.len().saturating_sub(1)).unwrap_or(u32::MAX);
            (first, more)
        }
        None => (None, 0),
    };
    Words {
        kind: WorkKind::from_summary(case["kind"].as_str()),
        verb: text("verb").unwrap_or_else(|| format!("Used {tool}")),
        now: text("now").unwrap_or_else(|| format!("Using {tool}")),
        one,
        many,
        same,
        what,
        what_more,
    }
}

/// Whether a case's `when` holds: its record field equals `is`, or one of
/// its values when `is` is a list; a field holding a list holds when any of
/// its values does. A case without `when` always holds.
fn holds<'a>(case: &Value, field: &impl Fn(&str) -> &'a Value) -> bool {
    let Some(when) = case.get("when") else {
        return true;
    };
    let Some(name) = when["field"].as_str() else {
        return false;
    };
    let wanted: Vec<&Value> = match &when["is"] {
        Value::Array(values) => values.iter().collect(),
        value => vec![value],
    };
    let have: Vec<&Value> = match field(name) {
        Value::Array(values) => values.iter().collect(),
        Value::Null => vec![],
        value => vec![value],
    };
    have.iter().any(|value| wanted.contains(value))
}

/// A field's values as text: one for a scalar, each for a list, none for an
/// absent or empty value.
fn values(value: &Value) -> Vec<String> {
    let text = |value: &Value| match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    };
    match value {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        value => text(value).into_iter().collect(),
    }
}
