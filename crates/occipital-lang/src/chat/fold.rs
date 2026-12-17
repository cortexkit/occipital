//! A chat's items folded under its settings: what stands in the chat, and
//! each stretch of work gathered into one.
//!
//! A stretch is what the agent does between two things that stand in the
//! chat: its calls, its thinking, and whatever else the settings fold in with
//! them. The settings say, for each kind, whether it shows at all, whether it
//! belongs to the stretch or stands by itself, and whether it is kept short.
//! A thing that doesn't show ends nothing, so the stretches on either side of
//! it are one. The person's message still waiting to be sent ends nothing
//! either; it stands at the chat's end.
//!
//! [`Fold`] keeps a chat's items, the words of its calls and its settings,
//! and each change answers only the entries from the earliest one that
//! changed, so an app never sends the settled chat back and forth.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::items::{Item, ItemKind};
use super::levels::{Settings, Stretches};
use super::words::Words;

/// How a stretch stands, before the person opens or shuts it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum How {
    /// Shut to its line; a press opens it.
    Line,
    /// Open under its line; a press shuts it.
    Open,
    /// In full, with no line.
    Full,
}

/// One stretch of work.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Stretch {
    /// `run:` and its first item's id. The person's open or shut choice is
    /// kept by it; `renamed` says when it changes.
    pub id: String,
    /// How it stands before the person opens or shuts it.
    pub how: How,
    /// The chat's newest stretch that says anything.
    pub newest: bool,
    /// The agent works in it now.
    pub working: bool,
    /// Its items, in order.
    pub items: Vec<String>,
    /// What it did, by kind in the order each first happened: "Read 3
    /// files", "Ran a command", "Updated the board 2 times", "4 arrived". The
    /// app shows as many whole phrases as fit.
    pub phrases: Vec<String>,
    /// How many of its calls failed.
    pub failed: u32,
    /// How many things arrived in it.
    pub arrivals: u32,
    /// When its first call started, in Unix-epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_ms: Option<i64>,
    /// When its last call ended, in Unix-epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ms: Option<i64>,
    /// The app holds the stretch from its start. A stretch that begins where
    /// the rows the app holds begin, or after a gap in them, may have started
    /// earlier: the app reads further back or leaves it open, and never shows
    /// its line as the whole of it.
    pub start_held: bool,
}

/// One thing the chat draws, top to bottom.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Entry {
    /// An item that stands by itself.
    Item {
        /// The item's id.
        id: String,
    },
    /// Calls or thinking that stand in the chat by themselves, outside any
    /// stretch, drawn together.
    Apart {
        /// `apart:` and its first item's id.
        id: String,
        /// Its items, in order.
        items: Vec<String>,
    },
    /// A stretch of work.
    Stretch(Stretch),
}

/// A stretch whose id changed, so the app moves the person's choice for it.
///
/// Several stretches can join one, so several entries can name the same
/// `to`; they come in chat order. A stretch whose id was a stretch before
/// keeps the person's own choice for it. Otherwise it takes the choice of the
/// first entry naming it, the earliest stretch that joined it, or none when
/// that one had none.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Renamed {
    /// The id the app keeps the choice under.
    pub from: String,
    /// The stretch's id now.
    pub to: String,
}

/// What a change did: the chat's entries from `from` on, which replace the
/// app's entries from that position, and the stretches renamed.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    /// The position of the first entry that changed.
    pub from: usize,
    /// The entries from `from` to the chat's end.
    pub entries: Vec<Entry>,
    /// The stretches whose ids changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed: Vec<Renamed>,
}

/// A row's items, which replace that row's items where they stand, or join
/// the chat's end when it holds none of them yet.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageItems {
    /// The row's message id.
    pub message_id: String,
    /// Its items, from [`super::items`].
    pub items: Vec<Item>,
}

/// A Pi reply's live id and the stored id it was given.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rekey {
    /// The id the reply streamed under.
    #[serde(rename = "liveID")]
    pub live_id: String,
    /// The id it is stored under.
    #[serde(rename = "messageID")]
    pub message_id: String,
}

/// A change to a chat. Each member is optional and applied in this order.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    /// The whole chat's items, replacing what the fold holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<Vec<Item>>,
    /// Items of an older page, before what the fold holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prepend: Vec<Item>,
    /// A live reply's id renamed to its stored id (the feed's `rekey`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekey: Option<Rekey>,
    /// Rows whose items changed or arrived.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<MessageItems>,
    /// Items after what the fold holds: the person's queued messages, rides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub append: Vec<Item>,
    /// Items to take out, by id: a queued message once it is sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
    /// Calls' words, by call key, new or changed: a record or a start record
    /// arrived, or a view's summary did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub words: BTreeMap<String, Words>,
    /// The settings the chat is folded under now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    /// The agent works now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<bool>,
    /// The first item the fold holds is the chat's first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaches_start: Option<bool>,
}

/// A chat's items, words and settings, and the entries they fold to.
#[derive(Clone, Debug)]
pub struct Fold {
    items: Vec<Item>,
    words: HashMap<String, Words>,
    settings: Settings,
    working: bool,
    reaches_start: bool,
    entries: Vec<Entry>,
}

impl Fold {
    /// An empty chat under `settings`.
    pub fn new(settings: Settings) -> Self {
        Self {
            items: Vec::new(),
            words: HashMap::new(),
            settings,
            working: false,
            reaches_start: false,
            entries: Vec::new(),
        }
    }

    /// The chat's entries as they stand.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Apply `change` and answer the entries from the earliest that changed.
    pub fn update(&mut self, change: Change) -> Update {
        if let Some(items) = change.replace {
            self.items = items;
        }
        if !change.prepend.is_empty() {
            let mut items = change.prepend;
            items.append(&mut self.items);
            self.items = items;
        }
        let aliases = match change.rekey {
            Some(rekey) => self.rekey(&rekey),
            None => HashMap::new(),
        };
        for message in change.messages {
            self.set_message(message);
        }
        self.items.extend(change.append);
        if !change.remove.is_empty() {
            let gone: HashSet<String> = change.remove.into_iter().collect();
            self.items.retain(|item| !gone.contains(&item.id));
        }
        self.words.extend(change.words);
        if let Some(settings) = change.settings {
            self.settings = settings;
        }
        if let Some(working) = change.working {
            self.working = working;
        }
        if let Some(reaches) = change.reaches_start {
            self.reaches_start = reaches;
        }
        let entries = fold(
            &self.items,
            &self.words,
            &self.settings,
            self.working,
            self.reaches_start,
        );
        let from = self
            .entries
            .iter()
            .zip(&entries)
            .position(|(old, new)| old != new)
            .unwrap_or(self.entries.len().min(entries.len()));
        let renamed = renamed(&self.entries, &entries, &aliases);
        self.entries = entries;
        Update {
            from,
            entries: self.entries[from..].to_vec(),
            renamed,
        }
    }

    /// A Pi reply streams under a live id and is stored under another: its
    /// items take the stored id, and a part's id the stored id's prefix.
    /// Answers each item id it changed, old to new.
    fn rekey(&mut self, rekey: &Rekey) -> HashMap<String, String> {
        let live_prefix = format!("{}#", rekey.live_id);
        let mut aliases = HashMap::new();
        for item in &mut self.items {
            if item.message_id != rekey.live_id {
                continue;
            }
            item.message_id = rekey.message_id.clone();
            let id = if item.id == rekey.live_id {
                rekey.message_id.clone()
            } else if let Some(rest) = item.id.strip_prefix(&live_prefix) {
                format!("{}#{rest}", rekey.message_id)
            } else {
                continue;
            };
            aliases.insert(std::mem::replace(&mut item.id, id.clone()), id);
        }
        aliases
    }

    /// Replace a row's items where they stand, or add them at the chat's end,
    /// before the person's queued messages.
    fn set_message(&mut self, message: MessageItems) {
        let first = self
            .items
            .iter()
            .position(|item| item.message_id == message.message_id);
        match first {
            Some(at) => {
                self.items
                    .retain(|item| item.message_id != message.message_id);
                let at = at.min(self.items.len());
                self.items.splice(at..at, message.items);
            }
            None => {
                let at = self
                    .items
                    .iter()
                    .position(|item| item.kind == ItemKind::Queued)
                    .unwrap_or(self.items.len());
                self.items.splice(at..at, message.items);
            }
        }
    }
}

/// What stands in the chat while folding: an item, calls standing apart, or a
/// stretch's items.
enum Stands {
    Item(usize),
    Apart(Vec<usize>),
    Stretch { items: Vec<usize>, held: bool },
}

/// Where a call went, for the notices that came with its result.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Went {
    Folded,
    Apart,
    Hidden,
}

fn fold(
    items: &[Item],
    words: &HashMap<String, Words>,
    settings: &Settings,
    working: bool,
    reaches_start: bool,
) -> Vec<Entry> {
    let mut out: Vec<Stands> = Vec::new();
    let mut queued: Vec<usize> = Vec::new();
    let mut went: HashMap<&str, Went> = HashMap::new();
    // Whether a stretch starting now starts where the app's rows show it
    // starting: false at the front of rows that don't reach the chat's
    // start, and after a gap, until something stands.
    let mut boundary_known = reaches_start;
    let fold_in = |out: &mut Vec<Stands>, at: usize, known: bool| {
        if let Some(Stands::Stretch { items, .. }) = out.last_mut() {
            items.push(at);
            return;
        }
        out.push(Stands::Stretch {
            items: vec![at],
            held: known,
        });
    };
    let stand_apart = |out: &mut Vec<Stands>, at: usize| {
        if let Some(Stands::Apart(items)) = out.last_mut() {
            items.push(at);
            return;
        }
        out.push(Stands::Apart(vec![at]));
    };
    for (at, item) in items.iter().enumerate() {
        let group_kind = match item.kind {
            ItemKind::Gap => {
                // Rows on either side of a gap aren't next to each other.
                if matches!(out.last(), Some(Stands::Stretch { .. })) {
                    out.push(Stands::Apart(Vec::new()));
                }
                boundary_known = false;
                continue;
            }
            ItemKind::Queued => {
                queued.push(at);
                continue;
            }
            ItemKind::TurnEnd => continue,
            ItemKind::Person
            | ItemKind::HandOff
            | ItemKind::Say
            | ItemKind::Ask
            | ItemKind::AskAnswer
            | ItemKind::Final
            | ItemKind::Unreadable => {
                out.push(Stands::Item(at));
                boundary_known = true;
                continue;
            }
            ItemKind::Ride => {
                let call = item.of.as_deref().and_then(|key| went.get(key)).copied();
                if settings.kind("rides").show {
                    match call {
                        Some(Went::Folded) => fold_in(&mut out, at, boundary_known),
                        Some(Went::Apart) => stand_apart(&mut out, at),
                        _ => {}
                    }
                }
                continue;
            }
            ItemKind::Thinking => "thinking",
            ItemKind::Commentary => "commentary",
            ItemKind::Arrival => "arrivals",
            ItemKind::Call => words
                .get(call_key(item))
                .map_or("other", |words| words.kind.level_kind()),
        };
        let kind = settings.kind(group_kind);
        let call = item.kind == ItemKind::Call;
        if !kind.show {
            if call {
                went.insert(call_key(item), Went::Hidden);
            }
            continue;
        }
        // A chat that hides its stretches still shows the kinds it shows,
        // each where it happened: Group waits until stretches show, and the
        // stored setting stays as it is.
        if kind.group && settings.stretches != Stretches::Hidden {
            fold_in(&mut out, at, boundary_known);
            if call {
                went.insert(call_key(item), Went::Folded);
            }
        } else if matches!(item.kind, ItemKind::Call | ItemKind::Thinking) {
            stand_apart(&mut out, at);
            boundary_known = true;
            if call {
                went.insert(call_key(item), Went::Apart);
            }
        } else {
            out.push(Stands::Item(at));
            boundary_known = true;
        }
    }

    // The stretches with something to say, and the newest of them.
    let summed: Vec<Option<Summed>> = out
        .iter()
        .map(|stands| match stands {
            Stands::Stretch { items: atoms, .. } => Some(summed(items, atoms, words)),
            _ => None,
        })
        .collect();
    let newest = summed
        .iter()
        .rposition(|sum| sum.as_ref().is_some_and(|sum| !sum.phrases.is_empty()));
    // The stretch the agent works in: the one the chat ends on.
    let end = out
        .iter()
        .rposition(|stands| !matches!(stands, Stands::Apart(items) if items.is_empty()));
    let running = end.filter(|end| working && matches!(out[*end], Stands::Stretch { .. }));

    let mut entries = Vec::new();
    for (at, (stands, sum)) in out.into_iter().zip(summed).enumerate() {
        match stands {
            Stands::Item(index) => entries.push(Entry::Item {
                id: items[index].id.clone(),
            }),
            Stands::Apart(atoms) if atoms.is_empty() => {}
            Stands::Apart(atoms) => entries.push(Entry::Apart {
                id: format!("apart:{}", items[atoms[0]].id),
                items: atoms.iter().map(|index| items[*index].id.clone()).collect(),
            }),
            Stands::Stretch { items: atoms, held } => {
                let Some(sum) = sum else {
                    continue;
                };
                // Notes with no work beside them have nothing to sum up, so
                // they stand in place, with no heading.
                if sum.only_commentary {
                    entries.extend(atoms.iter().map(|index| Entry::Item {
                        id: items[*index].id.clone(),
                    }));
                    continue;
                }
                if sum.phrases.is_empty() {
                    continue;
                }
                let is_newest = newest == Some(at);
                let is_running = running == Some(at);
                let how = match settings.stretches {
                    Stretches::Hidden => continue,
                    Stretches::Collapsed if is_running => How::Open,
                    Stretches::Collapsed => How::Line,
                    Stretches::Older if is_newest => How::Open,
                    Stretches::Older => How::Line,
                    Stretches::Open => How::Full,
                };
                entries.push(Entry::Stretch(Stretch {
                    id: format!("run:{}", items[atoms[0]].id),
                    how,
                    newest: is_newest,
                    working: is_running,
                    items: atoms.iter().map(|index| items[*index].id.clone()).collect(),
                    phrases: sum.phrases,
                    failed: sum.failed,
                    arrivals: sum.arrivals,
                    first_ms: sum.first_ms,
                    last_ms: sum.last_ms,
                    start_held: held,
                }));
            }
        }
    }
    entries.extend(queued.into_iter().map(|index| Entry::Item {
        id: items[index].id.clone(),
    }));
    entries
}

fn call_key(item: &Item) -> &str {
    item.call
        .as_ref()
        .map_or(item.id.as_str(), |call| call.key.as_str())
}

/// What a stretch did.
struct Summed {
    phrases: Vec<String>,
    /// The stretch holds the agent's notes and nothing else: no call, no
    /// thinking, nothing that arrived.
    only_commentary: bool,
    failed: u32,
    arrivals: u32,
    first_ms: Option<i64>,
    last_ms: Option<i64>,
}

/// A stretch's phrases: each call counted under its words, calls with the
/// same verb and thing as one kind whatever tool made them, each thing they
/// name once; then what arrived; and "Thought" for a stretch that only
/// thought. A stretch of notes alone has no phrase (`only_commentary`).
fn summed(items: &[Item], atoms: &[usize], words: &HashMap<String, Words>) -> Summed {
    struct Done {
        verb: String,
        noun: Option<(String, String)>,
        things: HashSet<String>,
        unnamed: u32,
    }
    let mut kinds: Vec<Done> = Vec::new();
    let (mut failed, mut arrivals, mut thought, mut commented) = (0u32, 0u32, false, 0u32);
    let (mut first_ms, mut last_ms): (Option<i64>, Option<i64>) = (None, None);
    for index in atoms {
        let item = &items[*index];
        match item.kind {
            ItemKind::Arrival => arrivals = arrivals.saturating_add(1),
            ItemKind::Thinking => thought = true,
            ItemKind::Commentary => commented = commented.saturating_add(1),
            ItemKind::Call => {
                let fallback;
                let words = match words.get(call_key(item)) {
                    Some(words) => words,
                    None => {
                        let tool = item.call.as_ref().map_or("", |call| call.tool.as_str());
                        fallback = super::words::call_words(tool, None, None, None);
                        &fallback
                    }
                };
                let noun = words.one.clone().zip(words.many.clone());
                let at = match kinds
                    .iter()
                    .position(|done| done.verb == words.verb && done.noun == noun)
                {
                    Some(at) => at,
                    None => {
                        kinds.push(Done {
                            verb: words.verb.clone(),
                            noun,
                            things: HashSet::new(),
                            unnamed: 0,
                        });
                        kinds.len() - 1
                    }
                };
                if words.same.is_empty() {
                    kinds[at].unnamed = kinds[at].unnamed.saturating_add(1);
                } else {
                    kinds[at].things.extend(words.same.iter().cloned());
                }
                if let Some(call) = &item.call {
                    failed = failed.saturating_add(u32::from(call.failed));
                    if let Some(start) = call.started_at_ms {
                        first_ms = Some(first_ms.map_or(start, |first| first.min(start)));
                    }
                    if let Some(end) = call.finished_at_ms {
                        last_ms = Some(last_ms.map_or(end, |last| last.max(end)));
                    }
                }
            }
            _ => {}
        }
    }
    let mut phrases: Vec<String> = kinds
        .iter()
        .map(|done| {
            let n = u32::try_from(done.things.len())
                .unwrap_or(u32::MAX)
                .saturating_add(done.unnamed);
            match &done.noun {
                None if n > 1 => format!("{} {n} times", done.verb),
                None => done.verb.clone(),
                Some((one, _)) if n == 1 => format!("{} 1 {one}", done.verb),
                Some((_, many)) => format!("{} {n} {many}", done.verb),
            }
        })
        .collect();
    if arrivals > 0 {
        phrases.push(format!("{arrivals} arrived"));
    }
    if phrases.is_empty() && thought {
        phrases.push("Thought".into());
    }
    Summed {
        only_commentary: phrases.is_empty() && commented > 0,
        phrases,
        failed,
        arrivals,
        first_ms,
        last_ms,
    }
}

/// Stretches whose first item changed: an older page joined their front, or
/// their first item was renamed (`aliases`, old item id to new). A new
/// stretch that holds an old stretch's first item takes over that stretch's
/// choice.
fn renamed(old: &[Entry], new: &[Entry], aliases: &HashMap<String, String>) -> Vec<Renamed> {
    let stretches = |entries: &[Entry]| -> Vec<(String, Vec<String>)> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Stretch(stretch) => Some((stretch.id.clone(), stretch.items.clone())),
                _ => None,
            })
            .collect()
    };
    let (old, new) = (stretches(old), stretches(new));
    let new_ids: HashSet<&str> = new.iter().map(|(id, _)| id.as_str()).collect();
    let mut renamed = Vec::new();
    for (old_id, old_items) in &old {
        if new_ids.contains(old_id.as_str()) {
            continue;
        }
        let Some(first) = old_items.first() else {
            continue;
        };
        let first = aliases.get(first).unwrap_or(first);
        let to = new.iter().find(|(_, items)| items.contains(first));
        if let Some((to, _)) = to {
            renamed.push(Renamed {
                from: old_id.clone(),
                to: to.clone(),
            });
        }
    }
    renamed
}
