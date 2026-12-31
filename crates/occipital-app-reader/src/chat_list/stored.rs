//! A stored message as entries.
//!
//! Each part a person sees becomes an entry of its own. Its content keeps the
//! members of today's row and part, so an app's decoders for them stay.

use occipital_chat_list::{Entry, Kind, State};
use occipital_lang::chat::who::{self, Speaker};
use serde_json::{json, Map, Value};

use crate::broca_entries::{JOINED, REPLY_MODEL};
use crate::source::Row;

/// What Chat Views knows of a message beside its row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// The turn it belongs to.
    pub turn: Option<String>,
    /// It is a module's message that woke the agent, and its record holds the
    /// person's answer to a question the agent filed (an ask).
    pub answers_ask: bool,
    /// The record its module wrote about such a message or a notice, by the
    /// member an app reads it under.
    pub record: Map<String, Value>,
    /// The agent has no tool to reach the person by (`say`), so a reply that names no
    /// method speaks to them in all its text.
    pub speaks_in_text: bool,
    /// The same of each message that the host stored in this one ([`JOINED`]),
    /// in their order.
    pub joined: Vec<Facts>,
}

/// The name of the message at `slot` of those a host stored in the message
/// `mid`, where no app gave it one.
pub fn joined_id(mid: &str, slot: usize) -> String {
    format!("{mid}#s{slot}")
}

/// The member of a notice without a record whose module promises one for each:
/// `true` while it can still come, `false` once it isn't expected any more. The
/// apps draw both as they draw a notice with its record, so that only words
/// change when it arrives or doesn't.
pub const AWAITS_RECORD: &str = "awaitsRecord";

/// How long a record is waited for. A notice older than this when it was first
/// seen, or that has stood longer, isn't expected to get one any more.
pub const RECORD_WAIT_MS: u64 = 60_000;

/// The member that holds a notice record, as its writer's view draws it.
pub const NOTICE_RECORD: &str = "noticeRecord";
/// The member that names the entries a voice call handed the agent.
pub const PASSED_ON: &str = "passedOn";
/// The name and version of the view a voice-call module writes a finished
/// call's record for. The call's own message, which tells the agent what was
/// said, is then drawn as the call.
const VOICE_CALL_VIEW: &str = ":call:1";

/// Whether `view`, a notice view's qualified key, is that of a finished voice
/// call. The apps draw the call themselves, so its record is served whether its
/// module's view is here or not.
pub fn is_voice_call(view: &str) -> bool {
    view.starts_with("nv1:") && view.ends_with(VOICE_CALL_VIEW)
}

/// The family Agent Coordination gives a wake that hands the agent what was said
/// on a finished voice call. The wake holds nothing else.
const VOICE_CALL_FAMILY: &str = "voice_call";

/// Whether `wake`, a wake's record, hands the agent a finished voice call.
pub fn wakes_with_call(wake: &Value) -> bool {
    let item = &wake["items"][0];
    item["kind"] == "notice" && item["refs"]["family"] == VOICE_CALL_FAMILY
}

impl Facts {
    /// Whether the message whose row `display` is tells the agent of a finished
    /// voice call: the voice-call module sent it, or Agent Coordination for it.
    pub fn tells_of_call(&self, display: &Value) -> bool {
        let handed =
            display["handOff"] == true || self.record.get("wake").is_some_and(wakes_with_call);
        handed && self.voice_call().is_some()
    }

    /// The record of the finished voice call this message tells the agent of.
    /// It counts only where [`Self::tells_of_call`] says so.
    pub fn voice_call(&self) -> Option<&Value> {
        let record = self.record.get(NOTICE_RECORD)?;
        let view = record["view"].as_str()?;
        is_voice_call(view).then_some(record)
    }
}

/// The place of a message's block: the message's number, then the block's.
pub fn place(ordinal: u64, slot: u32) -> String {
    format!("{ordinal:010}.{slot:05}")
}

/// The slot of a block whose runner doesn't order blocks, where `next` is the
/// one behind the block before it. Live, the thinking or the text before a
/// block may never be announced, so each kind leaves room for them, live and
/// stored alike.
pub fn slot(kind: Kind, next: u32) -> u32 {
    match kind {
        Kind::Thinking => next,
        Kind::Passage => next.max(1),
        _ => next.max(2),
    }
}

/// The first place of the message `ordinal`, before all its blocks.
pub fn first_place(ordinal: u64) -> String {
    format!("{ordinal:010}")
}

/// The number of the message that stands at `place`.
pub fn ordinal(place: &str) -> Option<u64> {
    place.get(..10)?.parse().ok()
}

/// The name of a block: its message's name and its order. Where the runner
/// doesn't order blocks, a call has its id instead and anything else its part's
/// key, which are what the live words and the stored part both carry. A letter
/// keeps the three apart.
pub fn block_id(message: &str, order: Option<u32>, call: Option<&str>, part: &str) -> String {
    match (order, call) {
        (Some(order), _) => format!("{message}#{order}"),
        (None, Some(call)) => format!("{message}#c{call}"),
        (None, None) => format!("{message}#k{part}"),
    }
}

/// The members of a row that say who wrote it and when, which an entry has
/// members of its own for, and those only a page needed.
const ROW_ONLY: [&str; 9] = [
    "messageId",
    "ordinal",
    "createdAtMs",
    "role",
    "parts",
    "text",
    "blockSummaries",
    "toolCalls",
    "clientMessageId",
];

/// The members of a part an entry has members of its own for.
const PART_ONLY: [&str; 3] = ["type", "partKey", "order"];

/// The members of an agent's row that belong to its step.
const STEP: [&str; 6] = [
    "completedAtMs",
    "completion",
    "modelFallback",
    "runnerEntry",
    "replyMethod",
    "error",
];

fn without(from: &Value, members: &[&str]) -> Map<String, Value> {
    let mut map = from.as_object().cloned().unwrap_or_default();
    map.retain(|name, _| !members.contains(&name.as_str()) && !name.starts_with('_'));
    map
}

/// The entries of one stored message, without versions.
pub fn entries(row: &Row, facts: &Facts) -> Vec<Entry> {
    let Some(ordinal) = row.ordinal else {
        return Vec::new();
    };
    let display = &row.display;
    let base = |id: String, kind: Kind, slot: u32| {
        let mut entry = Entry::new(id, kind);
        entry.place = place(ordinal, slot);
        entry.turn = facts.turn.clone();
        entry.message = Some(row.mid.clone());
        entry.ordinal = Some(ordinal);
        entry.at_ms = row.written_at;
        entry
    };
    if let Some(joined) = display[JOINED].as_array() {
        // A host stored several messages in one.
        let own = joined.iter().zip(0u32..).flat_map(|(message, slot)| {
            let own = Row {
                display: message.clone(),
                ..row.clone()
            };
            let facts = Facts {
                turn: facts.turn.clone(),
                ..facts.joined.get(slot as usize).cloned().unwrap_or_default()
            };
            let mut own = entries(&own, &facts);
            for entry in &mut own {
                entry.place = place(ordinal, slot);
                if entry.id == row.mid {
                    entry.id = joined_id(&row.mid, slot as usize);
                }
            }
            own
        });
        return own.collect();
    }
    if display["unreadable"] == true {
        let mut entry = base(row.mid.clone(), Kind::Unreadable, 0);
        entry.simple = true;
        entry.content = without(display, &ROW_ONLY);
        return vec![entry];
    }
    let kind = match who::speaker(display, facts.answers_ask) {
        Speaker::Agent => return step(row, facts, &base),
        Speaker::Person => Kind::Person,
        Speaker::HandOff | Speaker::Other if facts.tells_of_call(display) => Kind::VoiceCall,
        Speaker::HandOff => Kind::HandOff,
        Speaker::AskAnswer => Kind::AskAnswer,
        Speaker::Other if display["role"] == "user" && arrives(display) => Kind::Arrival,
        Speaker::Other if display["role"] == "system" => {
            let text = display["text"].as_str().unwrap_or_default();
            if blank(text) {
                return Vec::new();
            }
            let mut entry = base(row.mid.clone(), Kind::Instructions, 0);
            entry.content.insert("text".into(), json!(text));
            return vec![entry];
        }
        Speaker::Other => return Vec::new(),
    };
    let sent = |id: String, slot: u32, parts: Vec<Value>| {
        let mut entry = base(id, kind, slot);
        entry.simple = kind != Kind::Arrival;
        entry.content = without(display, &ROW_ONLY);
        entry.content.extend(facts.record.clone());
        let omitted = facts
            .voice_call()
            .map(|call| &call["data"]["omitted_lines"]);
        if kind == Kind::VoiceCall && omitted.and_then(Value::as_u64).unwrap_or(0) == 0 {
            // Its text repeats the record's words for the agent. A record is limited,
            // so that of a long call lacks the beginning, and only the text has all.
            return entry;
        }
        entry.content.insert("text".into(), json!(words(&parts)));
        entry.content.insert("parts".into(), json!(parts));
        entry
    };
    let parts = display["parts"].as_array().cloned().unwrap_or_default();
    let client = display["clientMessageId"].as_str();
    let frames = display["hostFrames"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if kind == Kind::Person && frames.len() > 1 {
        // A host stored several messages in one, each inside its own words.
        return frames
            .iter()
            .enumerate()
            .filter_map(|(index, frame)| {
                let key = frame["partKey"].as_str()?;
                let own = parts.iter().find(|part| part["partKey"] == key)?;
                let id = match frame["clientMessageId"].as_str() {
                    Some(client) => client.to_owned(),
                    None => block_id(&row.mid, None, None, key),
                };
                let slot = own["partIndex"]
                    .as_u64()
                    .map_or(index as u32, |at| at as u32);
                Some(sent(id, slot, vec![own.clone()]))
            })
            .collect();
    }
    let parts = match kind {
        // The host's own words around the person's aren't theirs.
        Kind::Person => parts.into_iter().filter(who::persons_own).collect(),
        _ => parts,
    };
    vec![sent(client.unwrap_or(&row.mid).to_owned(), 0, parts)]
}

/// The app's names for the person's messages that this stored one holds. A host
/// can store several in one.
pub(super) fn app_names(display: &Value) -> impl Iterator<Item = &str> {
    let several = [JOINED, "hostFrames"].into_iter();
    let several = several.flat_map(|name| display[name].as_array().into_iter().flatten());
    std::iter::once(display)
        .chain(several)
        .filter_map(|message| message["clientMessageId"].as_str())
}

fn words(parts: &[Value]) -> String {
    let texts: Vec<&str> = parts
        .iter()
        .filter(|part| matches!(part["type"].as_str(), Some("text" | "injected")))
        .filter_map(|part| part["text"].as_str())
        .collect();
    texts.join("\n")
}

/// Whether a row that isn't the person's holds what arrived from someone else,
/// or a note the host program wrote there itself.
fn arrives(row: &Value) -> bool {
    let mut parts = row["parts"].as_array().into_iter().flatten();
    parts.any(|part| part["host"] == true)
        || row.get("notice").is_some()
        || ["speaksFor", "sentBy", "origin"]
            .iter()
            .any(|mark| row.get(*mark).is_some())
}

/// A sender may reuse its counters after a harness switch. The call's first
/// entry name is stable from live display through storage. Hash the tuple to
/// bound the identifier and keep slashes in any one member unambiguous.
pub(super) fn rider_id(call: &str, sender: &str, send: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for field in [call, sender, send] {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    format!("rode/{:x}", hash.finalize())
}

/// Each notice stands behind the last call that had begun when its own call
/// ended. The call keeps only the number of notices that rode its result.
/// A call that hasn't ended yet keeps its notices back.
pub(super) fn riders(entries: &mut Vec<Entry>) {
    let time = |entry: &Entry, member: &str| entry.content.get(member).and_then(Value::as_u64);
    let step = |place: &str| place.get(..10).map(str::to_owned);
    let mut arrivals = Vec::new();
    for at in 0..entries.len() {
        let Some(Value::Array(notices)) = entries[at].content.remove("notices") else {
            continue;
        };
        let call = &entries[at];
        if matches!(call.state, State::Writing | State::Running) {
            continue;
        }
        let ended = time(call, "finishedAtMs");
        let began = |entry: &&Entry| {
            step(&entry.place) == step(&call.place)
                && matches!((time(entry, "startedAtMs"), ended), (Some(from), Some(to)) if from <= to)
        };
        let behind = entries.iter().filter(began).map(|entry| &entry.place);
        let behind = behind.max().unwrap_or(&call.place).max(&call.place);
        let own = call.place.get(11..).unwrap_or_default();
        for (index, notice) in notices.iter().enumerate() {
            let word = |member: &str| notice[member].as_str().unwrap_or_default();
            let items = notice["wake"]["items"].as_array();
            let answers =
                items.is_some_and(|items| items.iter().any(|item| item["kind"] == "ask_answer"));
            let kind = match answers {
                true => Kind::AskAnswer,
                false => Kind::Arrival,
            };
            let id = rider_id(&call.id, word("sender"), word("sendId"));
            let mut entry = Entry::new(id, kind);
            // Later ends come below earlier ones.
            let ended = ended.unwrap_or(0);
            entry.place = format!("{behind}.{ended:013}.{own}.{index:03}");
            entry.simple = answers;
            entry.turn.clone_from(&call.turn);
            entry.message.clone_from(&call.message);
            entry.ordinal = call.ordinal;
            entry.at_ms = ended_at(ended).or(call.at_ms);
            let mut content = Map::new();
            content.insert("text".into(), notice["text"].clone());
            content.insert("rode".into(), json!(call.id));
            content.insert(
                "notice".into(),
                json!({"sender": notice["sender"], "deliveredAs": notice["deliveredAs"]}),
            );
            for member in ["speaksFor", "wake", "noticeRecord"] {
                if let Some(value) = notice.get(member) {
                    content.insert(member.into(), value.clone());
                }
            }
            if let Some(awaits) = notice[AWAITS_RECORD].as_bool() {
                // One that rode long before this module first saw it is old.
                let seen = notice["seenAtMs"].as_u64().unwrap_or(u64::MAX);
                let awaits = awaits && seen.saturating_sub(ended) < RECORD_WAIT_MS;
                content.insert(AWAITS_RECORD.into(), json!(awaits));
            }
            entry.content = content;
            arrivals.push(entry);
        }
        entries[at]
            .content
            .insert("rode".into(), json!(notices.len()));
    }
    entries.extend(arrivals);
}

fn ended_at(ended: u64) -> Option<i64> {
    i64::try_from(ended).ok().filter(|at| *at > 0)
}

/// The entries of a reply.
fn step(row: &Row, known: &Facts, base: &impl Fn(String, Kind, u32) -> Entry) -> Vec<Entry> {
    let display = &row.display;
    let mut facts = display.as_object().cloned().unwrap_or_default();
    facts.retain(|name, _| STEP.contains(&name.as_str()));
    if let Some(model) = display.get(REPLY_MODEL) {
        facts.insert("model".into(), model.clone());
    }
    let message = base(String::new(), Kind::Other, 0)
        .message
        .unwrap_or_default();
    let speaks = speaks_in_text(display, known.speaks_in_text);
    let parts = display["parts"].as_array().map_or(&[][..], Vec::as_slice);
    let mut entries = Vec::new();
    let mut closed = false;
    let mut next = 0;
    for part in parts {
        let order = part["order"].as_u64().map(|order| order as u32);
        let key = part["partKey"].as_str().unwrap_or_default();
        let id = block_id(&message, order, part["callId"].as_str(), key);
        let mut content = without(part, &PART_ONLY);
        let kind = match part["type"].as_str() {
            Some("reasoning") => Kind::Thinking,
            Some("message") => Kind::Say,
            Some("tool") => Kind::Call,
            Some("unreadable") => Kind::Unreadable,
            Some("file") => Kind::File,
            Some("text") if part["text"].as_str().is_some_and(blank) => {
                // Only the line that closed the turn stood here.
                closed |= part["closingRemoved"] == true;
                continue;
            }
            Some("text") => Kind::Passage,
            _ => continue,
        };
        let slot = order.unwrap_or_else(|| slot(kind, next));
        next = slot + 1;
        let mut entry = base(id, kind, slot);
        entry.part = Some(key.to_owned());
        match kind {
            Kind::Call => {
                entry.state = call_state(part);
                if crate::simple::files_ask(part) {
                    content.insert("ask".into(), json!(true));
                    entry.simple = true;
                }
            }
            Kind::Say => {
                entry.simple = true;
                if let Some(at) = part.get(crate::say::BEGAN) {
                    content.insert("startedAtMs".into(), at.clone());
                }
                if content.remove("pending").is_some() {
                    entry.state = State::Running;
                }
                if let Some(rich) = display.get("richUi") {
                    content.insert("richUi".into(), rich.clone());
                }
            }
            Kind::Passage => {
                if let Some(text) = part["text"].as_str() {
                    content.insert("text".into(), json!(opening(text)));
                }
                for member in ["richUi", "network"] {
                    if let Some(value) = display.get(member) {
                        content.insert(member.into(), value.clone());
                    }
                }
                if speaks {
                    content.insert("final".into(), json!(true));
                    entry.simple = true;
                }
            }
            _ => {}
        }
        let result = row
            .results
            .iter()
            .find(|(call, _)| part["callId"] == **call);
        if let Some((_, mid)) = result {
            content.insert("resultMessage".into(), json!(mid));
        }
        if !facts.is_empty() {
            content.insert("step".into(), facts.clone().into());
        }
        entry.content = content;
        entries.push(entry);
    }
    if entries.is_empty() {
        let kind = match closed {
            true => Kind::Closing,
            false => Kind::Empty,
        };
        let mut entry = base(message, kind, 0);
        if !facts.is_empty() {
            entry.content.insert("step".into(), facts.into());
        }
        entries.push(entry);
    }
    entries
}

/// A passage from its first line with words on. Some hosts begin a reply after
/// a call with empty lines while it is written and store it without them, so
/// both forms leave them out.
pub(super) fn opening(text: &str) -> &str {
    text.trim_start_matches(['\n', '\r'])
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// Whether a reply's plain text speaks to the person: by its recorded method, or,
/// with none recorded, when it ends a turn that sent no `say` message. Where the
/// agent has `no_say`, every reply does, except in a turn from when it had it.
fn speaks_in_text(display: &Value, no_say: bool) -> bool {
    let said = &display[crate::turns::SAID];
    let unknown = match no_say {
        true => *said != true,
        false => display[crate::turns::TURN_FINAL] == true && *said == false,
    };
    occipital_lang::chat::speaks_by_method(display, unknown)
}

/// How far a call is, by what its part says. One that got no answer, for
/// instance because the person stopped the turn, didn't fail: the error stored
/// for it is only what the runner told the model.
pub(super) fn call_state(part: &Value) -> State {
    let is = |member: &str| part.get(member).is_some_and(|value| !value.is_null());
    if is("unanswered") {
        State::Unanswered
    } else if part["isError"] == true {
        State::Failed
    } else if is("finishedAtMs") || is("outputBytes") || part["providerExecuted"] == true {
        State::Settled
    } else {
        State::Running
    }
}
