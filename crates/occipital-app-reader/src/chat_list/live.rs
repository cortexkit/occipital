//! What a runner's live events say, as entries: the step being written, and
//! the calls that run.
//!
//! A live block has the name and the place its stored part will have, so the
//! stored one takes over in place. The entries are worked out anew from what
//! was received each time, which leaves nothing to keep in step.

use std::collections::{BTreeMap, HashMap, HashSet};

use occipital_chat_list::{Entry, Kind, State};
use occipital_lang::chat::who;
use serde_json::{json, Map, Value};

use super::stored::{block_id, call_state, opening, place, slot};
use crate::say_text::SayText;
use crate::turn_end::{form, Form};

/// How many calls and names may stand before those that say nothing any more
/// are let go.
const KEPT: usize = 512;

/// What an event asks of the list beyond drawing it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// Nothing shown changed.
    Nothing,
    Draw,
    /// Words of the step being written came in. They can wait a moment for the
    /// next ones.
    Words,
    /// A message was stored: read what the history holds now.
    Read,
    /// The answer to a message that wasn't read yet began. Draw it, and then
    /// read what the history holds, which usually has that message already.
    Answers,
    /// The chat's state changed: read the head.
    Head,
    /// Events were lost: read the newest page and follow from there.
    Follow,
}

/// The live side of one chat.
#[derive(Debug, Default)]
pub struct Live {
    steps: Vec<Step>,
    /// What is known of each call from its events, by its message's first name
    /// and its id.
    calls: HashMap<(String, String), Map<String, Value>>,
    /// The messages of the calls of which something else is known since
    /// [`Self::changed`] was asked last, by first name.
    changed: HashSet<String>,
    /// Those of `calls` that an earlier subscription told of. They stand until
    /// this one had time to tell of them again.
    old_calls: HashSet<(String, String)>,
    /// The first names of the newest stored messages. Events that were on their
    /// way while their message was read say nothing new.
    read: HashSet<String>,
    /// The first name of each message that got another when it was stored.
    first_names: HashMap<String, String>,
    turn: Option<String>,
    stamps: Map<String, Value>,
    /// The tool the agent talks to the person through, by its plan. A run
    /// that names its reply method says it before this does.
    pub message_tool: Option<String>,
    /// The agent has no such tool, so all its plain text is for the person, also
    /// where the run names no method.
    pub speaks_in_text: bool,
    /// The word its plan has it end a turn with.
    pub closing_word: Option<String>,
    /// The runner promises that a model never gets what a stopped step hadn't
    /// finished (`stopped_reply`), so the list may show that part as such.
    pub shows_stopped: bool,
    /// A message was stored that hasn't been read yet. It can be the person's,
    /// so a step that begins now has no place until the read says what stands
    /// above it.
    behind: bool,
    /// The step just heard of began while no turn was known to run.
    began_idle: bool,
}

#[derive(Debug)]
struct Step {
    /// The name it was first heard under.
    name: String,
    /// The number its message is going to have, once that is known. The step
    /// isn't shown before.
    ordinal: Option<u64>,
    /// The person's message it answers, while that one's own number isn't known.
    answers: Option<Asked>,
    turn: Option<String>,
    stamps: Map<String, Value>,
    blocks: BTreeMap<u32, Block>,
    /// The runner announces this step's blocks, so none is missing before one
    /// that is announced.
    ordered: bool,
    /// An earlier subscription told of it. It stays on screen until this one
    /// had time to tell of it again.
    old: bool,
    end: StepEnd,
}

/// A message of the person that wasn't read from the history yet.
#[derive(Clone, Debug)]
pub struct Asked {
    pub id: String,
    /// Where it stands among the waiting messages.
    pub place: String,
}

/// Whether the run of a step that isn't stored has ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StepEnd {
    #[default]
    Running,
    /// Its run goes on, but the runner withdrew what was written (a
    /// `display_reset`). It does so at a stop as well, and only the event after
    /// it tells the two apart, so the words stand until then.
    Withdrawn,
    /// It has, and the step stays until what the run stored was read, which may
    /// hold it. `stopped` says that the person stopped it.
    Ended { stopped: bool },
    /// The runner didn't keep it, because the person stopped it. It can be read
    /// until the chat goes on.
    Stopped,
}

#[derive(Debug, Default)]
struct Block {
    kind: String,
    /// The key of the stored part.
    part: String,
    text: String,
    /// Something of it came, beyond its announcement. A runner may announce a
    /// step's blocks all at once and write them one after the other.
    begun: bool,
    call: Option<String>,
    tool: Option<String>,
    say: Option<SayText>,
}

impl Live {
    /// Takes one event. `newest` is the number of the newest stored message.
    /// After [`Next::Read`] and the read, [`Self::caught_up`] has to follow.
    pub fn take(&mut self, envelope: &Value, newest: u64) -> Next {
        let gone = self.drop_withdrawn(envelope);
        let next = match self.event(envelope, newest) {
            Next::Nothing | Next::Words if gone => Next::Draw,
            next => next,
        };
        self.behind |= next == Next::Read;
        next
    }

    /// Lets go what a reset withdrew once an event says that the run goes on
    /// without it. Whether anything went.
    fn drop_withdrawn(&mut self, envelope: &Value) -> bool {
        let goes_on = matches!(
            envelope["event"]["type"].as_str(),
            Some(
                "block_started"
                    | "text_delta"
                    | "reasoning_delta"
                    | "tool_input_delta"
                    | "message_started"
                    | "run_started"
                    | "run_status"
            )
        );
        let before = self.steps.len();
        if goes_on {
            self.steps.retain(|step| step.end != StepEnd::Withdrawn);
        }
        self.steps.len() < before
    }

    /// Everything stored so far was read, up to the number `newest`.
    pub fn caught_up(&mut self, newest: u64) {
        self.behind = false;
        // A run stores what it keeps before it says that it ended. What is
        // left was cut off, and no model ever sees it.
        let shows = self.shows_stopped;
        self.steps.retain_mut(|step| match step.end {
            StepEnd::Running | StepEnd::Withdrawn => true,
            StepEnd::Ended { stopped } => {
                step.end = StepEnd::Stopped;
                stopped && shows
            }
            // Something was stored in its place.
            StepEnd::Stopped => step.ordinal.is_some_and(|at| at > newest),
        });
        let mut last = newest;
        for step in self.steps.iter_mut().filter(|step| !step.old) {
            // The message it answers still has no number, so neither has this
            // step, nor one after it.
            if step.answers.is_some() {
                break;
            }
            last = step.ordinal.unwrap_or(last.max(newest) + 1);
            step.ordinal = Some(last);
        }
    }

    /// Whether a turn began with only its first words to report it, since this
    /// method was last called. A runner may send those words before it says that
    /// it stored the message they answer.
    pub fn began_idle(&mut self) -> bool {
        std::mem::take(&mut self.began_idle)
    }

    /// The newest step answers this message, so it stands right below it.
    pub fn answers(&mut self, asked: Asked) {
        if let Some(step) = self.steps.last_mut() {
            step.ordinal = None;
            step.answers = Some(asked);
        }
    }

    /// The message without a number that a step here answers.
    pub fn answered(&self) -> Option<&Asked> {
        self.steps.iter().find_map(|step| step.answers.as_ref())
    }

    /// That message has its number now, or left the chat.
    pub fn numbered(&mut self) {
        self.steps.iter_mut().for_each(|step| step.answers = None);
    }

    fn event(&mut self, envelope: &Value, newest: u64) -> Next {
        let event = &envelope["event"];
        let text = |name: &str| {
            let value = event.get(name).and_then(Value::as_str);
            value.filter(|value| !value.is_empty())
        };
        let message = text("mid").or_else(|| text("live_id"));
        let writes = matches!(
            event["type"].as_str(),
            Some("block_started" | "text_delta" | "reasoning_delta" | "tool_input_delta")
        );
        if writes && message.is_some_and(|message| self.read.contains(self.first_name(message))) {
            return Next::Nothing;
        }
        match (envelope["kind"].as_str(), event["type"].as_str()) {
            (Some("display"), Some("block_started")) => {
                let (Some(message), Some(order)) = (message, event["order"].as_u64()) else {
                    return Next::Nothing;
                };
                let step = self.step(message, newest);
                step.ordered = true;
                let block = step.blocks.entry(order as u32).or_default();
                block.kind = text("kind").unwrap_or("other").to_owned();
                block.call = text("tool_call_id")
                    .map(str::to_owned)
                    .or(block.call.take());
                block.tool = text("name").map(str::to_owned).or(block.tool.take());
                Next::Draw
            }
            (Some("display"), Some(kind @ ("text_delta" | "reasoning_delta"))) => {
                let (Some(message), Some(delta)) = (message, text("delta")) else {
                    return Next::Nothing;
                };
                let (kind, of) = match kind {
                    "text_delta" => ("text", Kind::Passage),
                    _ => ("reasoning", Kind::Thinking),
                };
                let part = text("part").unwrap_or_default();
                let step = self.step(message, newest);
                let order = event["order"].as_u64().map(|order| order as u32);
                let order = order.unwrap_or_else(|| step.unordered(of, |block| block.part == part));
                let block = step.blocks.entry(order).or_default();
                block.kind = kind.to_owned();
                block.begun = true;
                block.part = part.to_owned();
                block.text.push_str(delta);
                Next::Words
            }
            (Some("display"), Some("tool_input_delta")) => {
                let (Some(message), Some(call)) = (message, text("tool_call_id")) else {
                    return Next::Nothing;
                };
                let (part, tool) = (text("part"), text("tool_name"));
                let order = event["order"].as_u64().map(|order| order as u32);
                let planned = self.message_tool.clone();
                let step = self.step(message, newest);
                let talks = tool.is_some_and(|tool| step.talks_with(tool, planned.as_deref()));
                let is_known = |block: &Block| {
                    block.begun
                        && block.call.as_deref() == Some(call)
                        && (tool.is_none() || block.tool.is_some())
                };
                let known = step.blocks.values().any(is_known);
                let block = step.call(call, order);
                if let Some(part) = part {
                    block.part = part.to_owned();
                }
                if let Some(tool) = tool {
                    // The arguments begin, or begin again.
                    block.tool = Some(tool.to_owned());
                    block.text.clear();
                    block.say = talks.then(SayText::new);
                }
                match &mut block.say {
                    Some(say) => {
                        let words = say.feed(text("delta").unwrap_or_default());
                        block.text.push_str(&words);
                        Next::Words
                    }
                    // The call shows from here on, and settles what stands
                    // above it. Its arguments aren't shown as they come.
                    None if !known => Next::Draw,
                    None => Next::Nothing,
                }
            }
            (Some("display"), Some("run_status"))
            | (Some("control"), Some("model_changed" | "model_change_failed")) => Next::Head,
            (Some("display"), Some("display_gap")) => Next::Follow,
            (Some("control"), Some("message_started")) => {
                // Its end follows once it can be read.
                if let (Some(mid), Some(live)) = (text("mid"), text("live_id")) {
                    self.first_names.insert(mid.to_owned(), live.to_owned());
                }
                Next::Nothing
            }
            (Some("control"), Some("message_finished")) => Next::Read,
            (Some("control"), Some("tool_started")) => {
                let (Some(message), Some(call)) = (text("mid"), text("tool_call_id")) else {
                    return Next::Nothing;
                };
                let mut known = Map::new();
                known.insert("callId".into(), json!(call));
                for (from, to) in [
                    ("name", "tool"),
                    ("call_key", "callKey"),
                    ("schema_pin", "schemaPin"),
                ] {
                    if let Some(value) = text(from) {
                        known.insert(to.into(), json!(value));
                    }
                }
                if let Some(at) = event["started_at"].as_u64().filter(|at| *at > 0) {
                    known.insert("startedAtMs".into(), json!(at));
                }
                if event["arguments_truncated"] == true {
                    known.insert("argumentsTruncated".into(), json!(true));
                } else if let Some(input) = text("arguments")
                    .and_then(|arguments| serde_json::from_str::<Value>(arguments).ok())
                {
                    known.insert("input".into(), input);
                }
                let order = event["order"].as_u64().map(|order| order as u32);
                let key = self.call_key(message, call);
                let is_old = self.old_calls.remove(&key);
                let before = self.calls.remove(&key).filter(|_| !is_old);
                // Where the start of a call that has ended comes once more,
                // the call doesn't run again.
                for (member, value) in before.unwrap_or_default() {
                    known.entry(member).or_insert(value);
                }
                self.changed.insert(key.0.clone());
                self.calls.insert(key, known);
                if let Some(step) = self.known_step(message) {
                    let tool = text("name").map(str::to_owned);
                    let block = step.call(call, order);
                    block.tool = tool.or(block.tool.take());
                }
                Next::Draw
            }
            (Some("control"), Some("tool_finished")) => {
                let (Some(message), Some(call)) = (text("mid"), text("tool_call_id")) else {
                    return Next::Nothing;
                };
                let key = self.call_key(message, call);
                self.old_calls.remove(&key);
                self.changed.insert(key.0.clone());
                let known = self.calls.entry(key).or_default();
                if let Some(at) = event["finished_at"].as_u64().filter(|at| *at > 0) {
                    known.insert("finishedAtMs".into(), json!(at));
                }
                if let Some(bytes) = event["output_bytes"].as_u64() {
                    known.insert("outputBytes".into(), json!(bytes));
                }
                match text("outcome") {
                    None | Some("ok") => {}
                    Some("error") => {
                        known.insert("isError".into(), json!(true));
                    }
                    Some(reason) => {
                        known.insert("unanswered".into(), json!(reason));
                    }
                }
                Next::Draw
            }
            (Some("control"), Some("run_started")) => {
                self.go_on();
                self.turn = text("run_id").map(str::to_owned);
                self.stamps.clear();
                self.stamp(event);
                Next::Head
            }
            (
                Some("control"),
                Some("rich_ui_changed" | "reply_method_changed" | "turn_end_word_changed"),
            ) => {
                self.stamp(event);
                Next::Nothing
            }
            (Some("control"), Some("run_finished" | "run_paused")) => {
                let run = text("run_id");
                let stopped = text("reason") == Some("cancelled");
                for step in &mut self.steps {
                    let is_its = step.turn.is_none() || step.turn.as_deref() == run;
                    if is_its && matches!(step.end, StepEnd::Running | StepEnd::Withdrawn) {
                        step.end = StepEnd::Ended { stopped };
                    }
                }
                if self.turn.as_deref() == text("run_id") {
                    self.turn = None;
                }
                Next::Read
            }
            // The module keeps what a notice says, and that shows with its call.
            (Some("control"), Some("notice_delivered")) => Next::Nothing,
            (Some("control"), Some("tool_changed" | "session_refresh_failed")) => Next::Nothing,
            // A runner's own hint, which says nothing about the chat.
            _ if envelope.get("event").is_none_or(Value::is_null) => Next::Nothing,
            // `display_reset`, and an event this version doesn't know, which
            // the runner contract makes a reader take for one.
            _ => {
                // What an earlier subscription told of has its own end
                // ([`Self::replayed`]): every subscription begins with a reset.
                // And a step whose run is over isn't being written.
                let is_written = |step: &Step| !step.old && step.end == StepEnd::Running;
                if self.shows_stopped {
                    let written = self.steps.iter_mut().filter(|step| is_written(step));
                    written.for_each(|step| step.end = StepEnd::Withdrawn);
                    return Next::Nothing;
                }
                self.steps.retain(|step| !is_written(step));
                Next::Draw
            }
        }
    }

    fn stamp(&mut self, event: &Value) {
        if let Some(rich) = event.get("rich_ui") {
            self.stamps.remove("richUi");
            if let Some(rich) = crate::broca_entries::rich_ui(rich) {
                self.stamps.insert("richUi".into(), rich);
            }
        }
        if let Some(method) = event.get("reply_method") {
            self.stamps.remove("replyMethod");
            if let Some(method) = crate::reply_method::method(method) {
                self.stamps.insert("replyMethod".into(), json!(method));
            }
        }
        // `null` says that the run's plan has no word.
        if let Some(word) = event.get("turn_end_word") {
            self.closing_word = word.as_str().map(str::to_owned);
        }
    }

    fn known_step(&mut self, message: &str) -> Option<&mut Step> {
        let name = self
            .first_names
            .get(message)
            .map_or(message, String::as_str);
        self.steps.iter_mut().find(|step| step.name == name)
    }

    fn step(&mut self, message: &str, newest: u64) -> &mut Step {
        let name = self
            .first_names
            .get(message)
            .map_or(message, String::as_str)
            .to_owned();
        // What it was before comes again from its beginning.
        self.steps.retain(|step| !step.old || step.name != name);
        let at = self.steps.iter().position(|step| step.name == name);
        if at.is_none() {
            self.go_on();
        }
        let at = at.unwrap_or_else(|| {
            let last = match self.steps.iter().rfind(|step| !step.old) {
                Some(step) => step.ordinal,
                None => Some(newest),
            };
            let is_first = self.steps.iter().all(|step| step.old);
            self.began_idle = is_first && !self.behind && self.turn.is_none();
            self.steps.push(Step {
                name,
                ordinal: last
                    .filter(|_| !self.behind)
                    .map(|last| last.max(newest) + 1),
                answers: None,
                turn: self.turn.clone(),
                stamps: self.stamps.clone(),
                blocks: BTreeMap::new(),
                ordered: false,
                old: false,
                end: StepEnd::Running,
            });
            self.steps.len() - 1
        });
        &mut self.steps[at]
    }

    /// The runner seeds a reader that joins a running turn from its head.
    pub fn join(&mut self, turn: Option<String>, rich_ui: Option<Value>, method: Option<&str>) {
        if turn.is_some() {
            // It may have begun while nobody followed the chat.
            self.go_on();
        }
        self.turn = turn;
        self.stamps.clear();
        if let Some(rich) = rich_ui {
            self.stamps.insert("richUi".into(), rich);
        }
        if let Some(method) = method {
            self.stamps.insert("replyMethod".into(), json!(method));
        }
    }

    /// The runner says that the stored message `mid` was `first` while it was
    /// written.
    pub fn named(&mut self, mid: &str, first: &str) {
        self.first_names.insert(mid.to_owned(), first.to_owned());
    }

    /// The first name of the stored message `mid`.
    pub fn first_name<'a>(&'a self, mid: &'a str) -> &'a str {
        self.first_names.get(mid).map_or(mid, String::as_str)
    }

    pub fn turn(&self) -> Option<&str> {
        self.turn.as_deref()
    }

    /// The message `mid` can be read now, so its stored row says what it is.
    pub fn stored(&mut self, mid: &str) {
        let name = self.first_name(mid).to_owned();
        self.steps.retain(|step| step.name != name);
    }

    /// The chat goes on, so the unfinished part of a stopped step goes.
    pub fn go_on(&mut self) {
        self.steps.retain(|step| step.end != StepEnd::Stopped);
    }

    /// A new subscription begins, and the running step comes again. What is on
    /// screen stands until [`Self::replayed`], or as long as there is trouble.
    pub fn forget(&mut self) {
        self.behind = true;
        let comes_again = |step: &&mut Step| step.end != StepEnd::Stopped;
        self.steps
            .iter_mut()
            .filter(comes_again)
            .for_each(|step| step.old = true);
        self.old_calls = self.calls.keys().cloned().collect();
    }

    /// What didn't come again since [`Self::forget`] isn't live any more.
    pub fn replayed(&mut self) {
        self.steps.retain(|step| !step.old);
        for key in self.old_calls.drain() {
            self.calls.remove(&key);
            self.changed.insert(key.0);
        }
    }

    /// The first names of the messages whose stored calls [`Self::complete`]
    /// completes in another way than when this was asked last.
    pub fn changed(&mut self) -> HashSet<String> {
        std::mem::take(&mut self.changed)
    }

    /// Keeps only what still says something. `newest` are the mids of the
    /// newest stored messages, and `held` those of all that are held.
    pub fn prune<'a>(
        &mut self,
        newest: impl Iterator<Item = &'a str>,
        held: impl Iterator<Item = &'a str>,
    ) {
        self.read = newest.map(|mid| self.first_name(mid).to_owned()).collect();
        if self.calls.len().max(self.first_names.len()) < KEPT {
            return;
        }
        let held: HashSet<&str> = held.collect();
        let names: HashSet<String> = held
            .iter()
            .map(|mid| self.first_name(mid).to_owned())
            .collect();
        let live: HashSet<&str> = self.steps.iter().map(|step| step.name.as_str()).collect();
        self.calls.retain(|(name, _), known| {
            // An older message's row has the times of a call that ended.
            let stays = live.contains(name.as_str())
                || self.read.contains(name)
                || (names.contains(name) && !known.contains_key("finishedAtMs"));
            if !stays {
                self.changed.insert(name.clone());
            }
            stays
        });
        self.first_names
            .retain(|mid, name| held.contains(mid.as_str()) || live.contains(name.as_str()));
    }

    #[cfg(test)]
    pub(super) fn kept(&self) -> usize {
        self.calls.len()
    }

    fn call_key(&self, message: &str, call: &str) -> (String, String) {
        (self.first_name(message).to_owned(), call.to_owned())
    }

    /// Adds to the part of a stored call what its events said since the row
    /// was read. What the row itself says stands.
    pub fn complete(&self, mid: &str, part: &mut Value) {
        let Some(call) = part["callId"].as_str() else {
            return;
        };
        let Some(known) = self.calls.get(&self.call_key(mid, call)) else {
            return;
        };
        for (member, value) in known {
            if part.get(member).is_none_or(Value::is_null) {
                part[member] = value.clone();
            }
        }
    }

    /// The step being written, as entries.
    pub fn entries(&self) -> Vec<Entry> {
        self.steps
            .iter()
            .enumerate()
            .flat_map(|(at, step)| {
                let later = self.steps[at + 1..].iter();
                let passed = later
                    .flat_map(|step| step.blocks.values())
                    .any(|block| block.begun);
                self.step_entries(step, passed)
            })
            .collect()
    }

    /// The step's entries. `passed` says that a later step is being written.
    fn step_entries(&self, step: &Step, passed: bool) -> Vec<Entry> {
        let mut out = Vec::new();
        let place_of = |order: u32| match (&step.answers, step.ordinal) {
            (Some(asked), _) => Some(format!("{}.{order:05}", asked.place)),
            (None, ordinal) => ordinal.map(|ordinal| place(ordinal, order)),
        };
        let stopped = step.end == StepEnd::Stopped;
        // A block is finished once the one behind it is being written.
        let writes = step
            .blocks
            .iter()
            .rev()
            .find(|(_, block)| block.begun)
            .map(|(order, _)| *order)
            .filter(|_| !passed);
        let last = step
            .blocks
            .iter()
            .rev()
            .find(|(_, block)| block.kind != "reasoning")
            .map(|(order, _)| *order);
        let method = step.stamps.get("replyMethod").and_then(Value::as_str);
        let speaks = method.map_or(self.speaks_in_text, |method| method == "text");
        let mut next = 0;
        for (order, block) in &step.blocks {
            let Some(place) = place_of(*order) else {
                break;
            };
            // What stands behind a block that isn't known yet waits for it.
            if step.ordered && *order != next {
                break;
            }
            next = order + 1;
            // Whether nothing behind it was begun: words may still come here,
            // and whatever stood below would be pushed down by them.
            let open = writes.map_or(!passed, |writes| *order >= writes);
            // A file is drawn once its message is stored.
            if block.kind == "file" {
                break;
            }
            let mut content = Map::new();
            let known;
            let words = match open {
                _ if stopped => State::Stopped,
                true => State::Writing,
                false => State::Settled,
            };
            let (kind, state) = match block.kind.as_str() {
                "reasoning" => (Kind::Thinking, words),
                "text" => (Kind::Passage, words),
                "tool_call" => {
                    let Some(tool) = &block.tool else { break };
                    let call = block.call.clone().unwrap_or_default();
                    known = self.calls.get(&(step.name.clone(), call.clone()));
                    content.insert("callId".into(), json!(call));
                    content.insert("tool".into(), json!(tool));
                    content.extend(known.cloned().unwrap_or_default());
                    // One that failed or got no answer told the person nothing: it's
                    // a call, as its stored row will say.
                    let failed = known.is_some_and(|known| {
                        known.get("isError") == Some(&json!(true))
                            || known.contains_key("unanswered")
                    });
                    if step.talks_with(tool, self.message_tool.as_deref()) && !failed {
                        (Kind::Say, words)
                    } else if stopped {
                        // It never ran.
                        continue;
                    } else {
                        let part = Value::Object(content.clone());
                        match known {
                            Some(_) => (Kind::Call, call_state(&part)),
                            None => (Kind::Call, State::Writing),
                        }
                    }
                }
                _ => continue,
            };
            // Its words when nobody knew yet, as they came, that it's a message.
            let whole = content
                .get("input")
                .and_then(|input| input["text"].as_str());
            let whole = whole.unwrap_or_default().to_owned();
            let mut text = match kind {
                Kind::Passage => opening(untagged(&block.text)),
                Kind::Say if block.text.is_empty() => &whole,
                _ => block.text.as_str(),
            };
            if kind == Kind::Passage && last == Some(*order) {
                if let Some(word) = &self.closing_word {
                    text = &text[..closing_from(text, word)];
                }
            }
            if kind != Kind::Call {
                // A block without words yet is nothing to see.
                if text.trim().is_empty() {
                    if open && !stopped {
                        break;
                    }
                    continue;
                }
                content.remove("input");
                content.insert("text".into(), json!(text));
            }
            let id = block_id(
                &step.name,
                step.ordered.then_some(*order),
                block.call.as_deref(),
                &block.part,
            );
            let mut entry = Entry::new(id, kind);
            entry.state = state;
            entry.place = place;
            entry.turn = step.turn.clone();
            entry.message = Some(step.name.clone());
            if !block.part.is_empty() {
                entry.part = Some(block.part.clone());
            }
            if matches!(kind, Kind::Passage | Kind::Say) {
                if let Some(rich) = step.stamps.get("richUi") {
                    content.insert("richUi".into(), rich.clone());
                }
            }
            match kind {
                Kind::Passage => {
                    if speaks {
                        content.insert("final".into(), json!(true));
                        entry.simple = true;
                    }
                }
                Kind::Say => entry.simple = true,
                Kind::Call => {
                    let mut part = Value::Object(content.clone());
                    part["type"] = json!("tool");
                    if part.get("input").is_some() && who::said_to_person(&part) {
                        content.insert("ask".into(), json!(true));
                        entry.simple = true;
                    }
                }
                _ => {}
            }
            if let Some(method) = step.stamps.get("replyMethod") {
                content.insert("step".into(), json!({"replyMethod": method}));
            }
            entry.content = content;
            out.push(entry);
            if open && !block.begun && !stopped {
                break;
            }
        }
        out
    }
}

impl Step {
    /// Whether a call of `tool` is the agent's message to the person: by the
    /// reply method its run was started with, as its stored row will say, or
    /// by the plan's `message_tool`.
    fn talks_with(&self, tool: &str, message_tool: Option<&str>) -> bool {
        let method = self.stamps.get("replyMethod").and_then(Value::as_str);
        tool == crate::say::TOOL && method == Some(crate::reply_method::SAY)
            || Some(tool) == message_tool
    }

    /// The slot of a block the runner names no order for: the one it has, or
    /// the next.
    fn unordered(&self, kind: Kind, is: impl Fn(&Block) -> bool) -> u32 {
        let held = self.blocks.iter().find(|(_, block)| is(block));
        let next = self.blocks.keys().last().map_or(0, |last| last + 1);
        held.map_or_else(|| slot(kind, next), |(order, _)| *order)
    }

    /// The block of `call`: at `order` where the runner names it, else behind
    /// the thinking, the text and the calls before it.
    fn call(&mut self, call: &str, order: Option<u32>) -> &mut Block {
        let order = order.unwrap_or_else(|| {
            self.unordered(Kind::Call, |block| block.call.as_deref() == Some(call))
        });
        let block = self.blocks.entry(order).or_default();
        block.kind = "tool_call".into();
        block.begun = true;
        block.call = Some(call.to_owned());
        block
    }
}

/// A reply's words without the message number (`§12§`) that a model may copy to
/// its beginning from what it was shown. Runners take it out of what they store,
/// and one that doesn't take it out of live words would have it stand there until
/// then. Nothing is shown while the beginning can still become such a number.
fn untagged(text: &str) -> &str {
    let mut rest = text;
    while let Some(after) = rest.trim_start().strip_prefix('§') {
        let number = after.trim_start_matches(|c: char| c.is_ascii_digit());
        if number.is_empty() {
            return "";
        }
        match number.strip_prefix('§') {
            Some(words) if number.len() < after.len() => rest = words.trim_start(),
            _ => break,
        }
    }
    rest
}

/// Where the line begins that could still become the one that only closes the
/// turn; the text's end when its last line can't.
fn closing_from(text: &str, word: &str) -> usize {
    let content = text.trim_end();
    let line = content.rfind('\n').map_or(0, |at| at + 1);
    let ended = text[content.len()..].contains('\n');
    let could = match ended {
        true => form(&content[line..], word) == Form::Full,
        false => form(&text[line..], word) != Form::No,
    };
    match could && !content.is_empty() {
        true => line,
        false => text.len(),
    }
}
