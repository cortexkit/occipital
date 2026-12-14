//! The levels of detail a chat reads at, and the table of kinds they set.
//!
//! The table is `chat/chat-levels.json`, the table both apps read today,
//! carried unchanged: its kinds in order (`thinking`,
//! `commentary`, `commands`, `edits`, `reads`, `workers`, `sent`, `arrivals`,
//! `rides`, `housekeeping`, `other`), each level's settings for every kind,
//! how each level draws its stretches, and the level a new chat opens with.
//! A change to the table is a release of this library.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The level table as both apps read it.
pub const LEVELS_JSON: &str = include_str!("../../chat/chat-levels.json");

/// How one kind of thing shows.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KindSettings {
    /// It shows at all. A thing that doesn't show ends nothing.
    pub show: bool,
    /// It belongs to the stretch of work around it. Otherwise it stands in
    /// the chat by itself.
    pub group: bool,
    /// It is kept to its short form. The apps draw it; the fold doesn't
    /// read it.
    pub short: bool,
}

/// How a chat draws its stretches of work.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Stretches {
    /// Not at all.
    Hidden,
    /// Each as its one line, except the one the agent works in, which is
    /// open.
    Collapsed,
    /// The newest open, older ones as their line.
    Older,
    /// All in full.
    Open,
}

/// The settings a chat is folded under: how each kind shows, by the table's
/// kind ids, and how stretches draw. A kind the settings don't name shows,
/// grouped.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    /// How each kind shows, by the table's kind ids.
    pub kinds: BTreeMap<String, KindSettings>,
    /// How stretches draw.
    pub stretches: Stretches,
}

impl Settings {
    /// How the kind `id` shows.
    pub fn kind(&self, id: &str) -> KindSettings {
        self.kinds.get(id).copied().unwrap_or(KindSettings {
            show: true,
            group: true,
            short: false,
        })
    }

    /// The settings of the table's level `id`, as a new chat at that level
    /// starts with them.
    pub fn level(id: &str) -> Option<Self> {
        let table = levels()?;
        table
            .levels
            .into_iter()
            .find(|level| level.id == id)
            .map(|level| Self {
                kinds: level.defaults,
                stretches: level.stretches,
            })
    }
}

/// One kind in the table.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Kind {
    /// The kind's id, as settings name it.
    pub id: String,
    /// What the settings panel calls it.
    pub label: String,
    /// What its short form is, or none when it has no short form.
    pub short_form: Option<String>,
    /// It can stand outside the stretch of work it happened in. What comes
    /// with a call's result can't: it goes where its call goes.
    pub can_stand_apart: bool,
}

/// One level in the table.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Level {
    /// The level's id.
    pub id: String,
    /// Its name in the picker.
    pub name: String,
    /// The sentence that says what it shows, with `{agent}` where it names
    /// the chat's agent.
    pub sentence: String,
    /// How each kind shows at this level.
    pub defaults: BTreeMap<String, KindSettings>,
    /// How its stretches draw.
    pub stretches: Stretches,
    /// The agent's messages are in bubbles, as in a messaging app.
    pub bubbles: bool,
    /// How long each call took.
    pub time: bool,
    /// What each result costs, in tokens.
    pub tokens: bool,
    /// The mark on a call's result that Magic Context will drop from the
    /// model's context.
    pub seal: bool,
    /// Lines between calls.
    pub lines: bool,
}

/// The level table: the members the fold reads. The apps read the rest of
/// [`LEVELS_JSON`] (labels for stretches and widths) themselves.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Table {
    /// The kinds, in the table's order.
    pub kinds: Vec<Kind>,
    /// The levels, from least to most detail.
    pub levels: Vec<Level>,
    /// The level a new chat opens with.
    pub default_level: String,
}

/// The level table, or `None` if the table this library carries doesn't
/// read, which its tests rule out.
pub fn levels() -> Option<Table> {
    serde_json::from_str(LEVELS_JSON).ok()
}
