//! A chat as one list, as the apps get it (`occipital-chat-list`).
//!
//! The list is worked out anew whenever something happened: from the stored
//! messages held here, the live side, the messages that wait and the chat's
//! state. What differs from the list before gets a higher version, and that is
//! what the open watches are told. So nothing has to be matched or timed, and
//! two ways to the same state give the same list.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use occipital_chat_list::{Above, Answer, Entry, Growth, Kind, State, Stretch, View};
use serde_json::{Map, Value};

use crate::broca_entries::LIVE_ID;
use crate::source::Row;

pub mod live;
pub mod stored;

use live::{Live, Next};
use stored::{first_place, Facts};

/// The most entries and bytes one answer holds.
pub const MOST_ENTRIES: usize = 200;
pub const ENTRIES: usize = 30;
pub const MOST_BYTES: usize = 256 * 1024;
/// The most bytes of an entry's words that come with it. The rest is read when
/// a person asks for it.
pub const MOST_WORDS: usize = 128 * 1024;
/// The same for a run's instructions, which can be very long and which hardly
/// anybody opens.
const MOST_INSTRUCTIONS: usize = 2 * 1024;
/// How many bytes the waiting messages may have together, since every page
/// brings them all beside its entries. With more, each is cut to its share. That
/// should hardly ever happen: an app may offer to send such a message again with
/// the words it was given.
const MOST_WAITING: usize = 512 * 1024;

/// How many stored messages are held, and to how many they are cut back.
const HELD: usize = 1_500;
const CUT_TO: usize = 1_000;
/// Live events can still be on their way for so many of the newest messages.
const NEWEST: usize = 200;
/// How many changes a watch can be behind and still go on.
const WITHDRAWN: usize = 4_096;

/// One stored message with what is known beside it.
#[derive(Clone, Debug)]
pub struct Message {
    pub row: Row,
    pub facts: Facts,
}

/// One chat's list.
#[derive(Debug)]
pub struct ChatList {
    /// Who counts: the runner's log, so a new one names a new list.
    log: String,
    /// The number of the last change.
    n: u64,
    /// The first number a watch can go on from.
    since: u64,
    messages: BTreeMap<u64, Message>,
    /// The number the messages held here begin at, and that of the runner's
    /// newest one. Either can be a message no app shows.
    first: u64,
    last: u64,
    /// Nothing stands before the messages held here.
    from_start: bool,
    older_unavailable: Option<Value>,
    /// Messages that apps may show were let go while nobody had the chat open.
    /// When the runner changes a stored one, it can't be compared any more.
    let_go: bool,
    live: Live,
    /// Nothing but the words of the step being written, and the chat's own
    /// state, can differ from what was told last. Then the stored messages
    /// needn't be worked out again, which a long chat would do several times a
    /// second.
    only_words: bool,
    /// The stored messages whose entries stand in [`Self::told`] as working
    /// them out anew would give them, by number.
    settled: HashMap<u64, Settled>,
    /// The stored messages with a call whose end isn't stored.
    open: BTreeSet<u64>,
    /// The live entries as they were last told, by name.
    live_names: HashSet<String>,
    /// The last call that runs in a stored message.
    stored_running: Option<Entry>,
    // Keep only the summary fields. A word update must not scan the chat
    // or copy a finished tool's arguments into a Simple view.
    stored_last: Option<(String, Map<String, Value>)>,
    /// What is kept beside the chat for each call, by its key: its record, its
    /// notices.
    calls: HashMap<String, Map<String, Value>>,
    waiting: Vec<Entry>,
    /// Messages that no longer wait and whose stored row wasn't read yet.
    delivered: Vec<Entry>,
    chat: Map<String, Value>,
    /// The list as it was last told, by name.
    told: HashMap<String, Entry>,
    /// The first place of each entry that began live.
    places: HashMap<String, String>,
    withdrawn: VecDeque<(u64, String, bool)>,
    /// What didn't stay as it should have, since somebody last asked.
    unsteady: Vec<Unsteady>,
}

/// What a stored message gave when it was worked out last.
#[derive(Debug)]
struct Settled {
    /// What the message was called while it was written.
    name: String,
    /// The names of its entries.
    ids: Vec<String>,
    /// The keys of its calls.
    keys: Vec<String>,
}

/// An entry that broke the list's promise to whoever looks at it: what is on
/// screen keeps its name and its place, and nothing comes in above it. Nothing
/// is mended by this; it is for the log, so that a fault in a real chat is
/// found without anybody having to see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsteady {
    pub what: &'static str,
    pub id: String,
    pub kind: Kind,
}

/// What changed at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    as_of: u64,
    entries: Vec<Entry>,
    growth: Vec<Growth>,
    /// The entries the Simple view shows or showed before.
    simple: HashSet<String>,
}

impl ChatList {
    /// A list that counts from `first`, which is higher than any number given
    /// for this chat before.
    pub fn new(log: String, first: u64) -> Self {
        Self {
            log,
            n: first,
            since: first,
            messages: BTreeMap::new(),
            first: 0,
            last: 0,
            from_start: false,
            older_unavailable: None,
            let_go: false,
            live: Live::default(),
            only_words: false,
            settled: HashMap::new(),
            open: BTreeSet::new(),
            live_names: HashSet::new(),
            stored_running: None,
            stored_last: None,
            calls: HashMap::new(),
            waiting: Vec::new(),
            delivered: Vec::new(),
            chat: Map::new(),
            told: HashMap::new(),
            places: HashMap::new(),
            withdrawn: VecDeque::new(),
            unsteady: Vec::new(),
        }
    }

    pub fn log(&self) -> &str {
        &self.log
    }

    pub fn live(&self) -> &Live {
        &self.live
    }

    /// The live side, which goes on when another list takes this one's place.
    pub fn into_live(self) -> Live {
        self.live
    }

    pub fn live_mut(&mut self) -> &mut Live {
        self.only_words = false;
        &mut self.live
    }

    /// Takes one of the runner's live events.
    pub fn take(&mut self, envelope: &Value) -> Next {
        let next = self.live.take(envelope, self.last);
        self.only_words &= matches!(next, Next::Words | Next::Nothing);
        // A turn's first words can overtake the event that says that the message
        // they answer was stored. Runners store it before they ask the model, so
        // reading now finds it, and the answer comes in below it at once.
        // Placed without looking, it would stand above it for good.
        if let Some(heard) = self.live.began_turn() {
            if !heard || self.waits_unread() {
                self.live.look_first();
                return Next::Read;
            }
        }
        next
    }

    /// Whether a message of the person that reached the runner can't be read in
    /// the chat yet.
    fn waits_unread(&self) -> bool {
        let sent = self.waiting.iter().chain(&self.delivered);
        let sent: Vec<Entry> = sent
            .filter(|entry| entry.state == State::Waiting && !entry.content.contains_key("held"))
            .cloned()
            .collect();
        self.stored(&sent).len() < sent.len()
    }

    pub fn n(&self) -> u64 {
        self.n
    }

    /// The number of the newest stored message, which the step being written
    /// comes after. It can be one that no app shows, such as a plan's text.
    pub fn newest(&self) -> u64 {
        self.last
    }

    /// The running step had time to come again under a new subscription.
    pub fn replayed(&mut self) {
        self.only_words = false;
        self.live.replayed();
    }

    /// Takes the number of the runner's newest message, as its head names it.
    pub fn last(&mut self, ordinal: u64) {
        self.last = ordinal;
    }

    /// The number the messages held here begin at.
    pub fn oldest(&self) -> Option<u64> {
        (self.first > 0).then_some(self.first)
    }

    pub fn from_start(&self) -> bool {
        self.from_start
    }

    pub fn sealed_through(&self) -> Option<u64> {
        self.older_unavailable
            .as_ref()?
            .get("sealedThrough")?
            .as_u64()
    }

    /// The list ends at the gap, not necessarily at the start of history.
    /// Keep a cursor while there are still readable entries above this page.
    pub fn mark_gap(&mut self, detail: Value) {
        self.older_unavailable = Some(detail);
    }

    /// The first message that can still change: the oldest with a call whose
    /// end isn't stored, or the newest.
    pub fn open_from(&self) -> Option<u64> {
        let open = self.open.first().copied();
        open.or_else(|| self.messages.keys().next_back().copied())
    }

    fn hold(&mut self, ordinal: u64, message: Message) {
        let entries = stored::entries(&message.row, &message.facts);
        match entries.iter().any(|entry| entry.state == State::Running) {
            true => self.open.insert(ordinal),
            false => self.open.remove(&ordinal),
        };
        self.settled.remove(&ordinal);
        self.messages.insert(ordinal, message);
    }

    /// Lets go what is known of messages that aren't held any more.
    fn forget_unheld(&mut self) {
        let held = &self.messages;
        self.settled.retain(|ordinal, _| held.contains_key(ordinal));
        self.open.retain(|ordinal| held.contains_key(ordinal));
    }

    /// Whether these messages have other numbers than the ones held here, so
    /// that the places given so far say nothing any more.
    pub fn renumbered(&self, messages: &[Message]) -> bool {
        let new: HashMap<&str, Option<u64>> = messages
            .iter()
            .map(|message| (message.row.mid.as_str(), message.row.ordinal))
            .collect();
        self.messages.values().any(|held| {
            new.get(held.row.mid.as_str())
                .is_some_and(|ordinal| *ordinal != held.row.ordinal)
        })
    }

    /// Takes the newest stored messages, read from `from` on without a gap.
    /// `last` is the
    /// number of the history's newest one, shown or not. `start` says that
    /// nothing stands before them.
    ///
    /// `false` when messages between these and the ones held before are
    /// missing. Then the older ones are let go, and a watch can't go on: a
    /// notice has no way to say that something is missing in the middle.
    pub fn read(&mut self, from: u64, last: u64, messages: Vec<Message>, start: bool) -> bool {
        self.only_words = false;
        // Messages before a gap can't stay: what stands between isn't known. A
        // chat that was empty has nothing held, and yet its beginning.
        let gap = self.first > 0 && from > self.last + 1;
        self.messages.retain(|ordinal, _| *ordinal < from && !gap);
        if self.first == 0 || gap || from < self.first {
            self.first = from;
        }
        self.from_start = start || (self.from_start && !gap);
        for message in messages {
            let Some(ordinal) = message.row.ordinal else {
                continue;
            };
            if let Some(first) = message.row.display[LIVE_ID].as_str() {
                self.live.named(&message.row.mid, first);
            }
            self.live.stored(&message.row.mid);
            self.hold(ordinal, message);
        }
        self.last = last;
        self.live.caught_up(last);
        if self.messages.len() > HELD {
            self.cut_to(CUT_TO);
        }
        self.forget_unheld();
        fn mids(messages: &BTreeMap<u64, Message>) -> impl Iterator<Item = &str> {
            let messages = messages.values().rev();
            messages.map(|message| message.row.mid.as_str())
        }
        let held = mids(&self.messages);
        self.live.prune(mids(&self.messages).take(NEWEST), held);
        if gap {
            self.restart_from(self.n);
        }
        !gap
    }

    /// Nobody has the chat open. The newest messages are kept, so that it opens
    /// at once, and those further back are read again when somebody asks.
    pub fn rest(&mut self) {
        self.let_go |= self.messages.len() > NEWEST;
        self.cut_to(NEWEST);
        self.forget_unheld();
    }

    /// Whether [`Self::rest`] let messages of this list go.
    pub fn has_let_go(&self) -> bool {
        self.let_go
    }

    /// Lets go of the oldest messages until no more than `most` are held.
    fn cut_to(&mut self, most: usize) {
        if self.messages.len() <= most {
            return;
        }
        self.only_words = false;
        while self.messages.len() > most {
            self.messages.pop_first();
        }
        self.first = self.messages.keys().next().copied().unwrap_or(self.first);
        self.from_start = false;
        self.prune_calls();
    }

    /// Lets go what is kept for calls that aren't held any more.
    fn prune_calls(&mut self) {
        let parts = self.messages.values();
        let parts = parts.filter_map(|message| message.row.display["parts"].as_array());
        let mut keys: HashSet<&str> = parts
            .flatten()
            .filter_map(|part| part["callKey"].as_str())
            .collect();
        let live = self.live.entries();
        let live = live.iter().filter_map(|entry| entry.content.get("callKey"));
        keys.extend(live.filter_map(Value::as_str));
        self.calls.retain(|key, _| keys.contains(key.as_str()));
    }

    /// Whether so many messages are held that a read further back shouldn't
    /// add more. [`Self::above`] serves those.
    pub fn is_full(&self) -> bool {
        self.messages.len() >= HELD
    }

    /// Which of these rows, read from `from` up to `end`, differ from what is
    /// held there. `None` when a message has another number now.
    pub fn differing(&self, from: u64, end: u64, rows: Vec<Row>) -> Option<Vec<Row>> {
        let held: HashMap<&str, &Message> = self
            .messages
            .values()
            .map(|message| (message.row.mid.as_str(), message))
            .collect();
        let is_moved = |row: &Row| {
            let held = held.get(row.mid.as_str());
            held.is_some_and(|held| held.row.ordinal != row.ordinal)
        };
        if rows.iter().any(is_moved) {
            return None;
        }
        let is_same = |row: &Row| {
            let held = held.get(row.mid.as_str());
            held.is_some_and(|held| held.row.display == row.display)
        };
        let in_range = |row: &Row| row.ordinal.is_some_and(|at| (from..end).contains(&at));
        let rows = rows.into_iter().filter(|row| in_range(row));
        Some(rows.filter(|row| !is_same(row)).collect())
    }

    /// Takes messages that were rewritten, among those numbered `from` up to
    /// `end`. `there` are the numbers that still have a message.
    pub fn rewrite(&mut self, from: u64, end: u64, there: &HashSet<u64>, messages: Vec<Message>) {
        self.only_words = false;
        self.messages
            .retain(|ordinal, _| !(from..end).contains(ordinal) || there.contains(ordinal));
        for message in messages {
            if let Some(ordinal) = message.row.ordinal {
                self.hold(ordinal, message);
            }
        }
        self.forget_unheld();
    }

    /// Takes the messages from `from` up to the oldest one held here. No watch
    /// is told: an app gets them when it asks.
    pub fn extend(&mut self, from: u64, messages: Vec<Message>, start: bool) {
        self.only_words = false;
        self.from_start |= start;
        self.first = from;
        for message in messages {
            let Some(ordinal) = message.row.ordinal else {
                continue;
            };
            for mut entry in self.message_entries(&message) {
                shorten(&mut entry);
                self.keep_place(&mut entry);
                entry.rev = self.n;
                self.told.entry(entry.id.clone()).or_insert(entry);
            }
            if !self.messages.contains_key(&ordinal) {
                self.hold(ordinal, message);
            }
        }
    }

    /// Takes what is kept beside the chat for the call `key`.
    pub fn call(&mut self, key: String, facts: Map<String, Value>) {
        if self.calls.get(&key) == Some(&facts) {
            return;
        }
        self.only_words = false;
        self.settled
            .retain(|_, message| !message.keys.contains(&key));
        self.calls.insert(key, facts);
    }

    /// Works something out with these facts of calls that may not be held here.
    pub fn beside<T>(
        &mut self,
        calls: &[(String, Map<String, Value>)],
        work: impl FnOnce(&Self) -> T,
    ) -> T {
        let mut before = Vec::new();
        for (key, facts) in calls {
            before.push((key, self.calls.insert(key.clone(), facts.clone())));
        }
        let done = work(self);
        for (key, facts) in before.into_iter().rev() {
            match facts {
                Some(facts) => self.calls.insert(key.clone(), facts),
                None => self.calls.remove(key),
            };
        }
        done
    }

    /// The name of the entry this message has for the call `key`.
    pub fn name_of_call(&self, row: &Row, key: &str) -> Option<String> {
        let message = Message {
            row: row.clone(),
            facts: Facts::default(),
        };
        let mut entries = self.message_entries(&message).into_iter();
        let entry = entries.find(|entry| {
            matches!(entry.kind, Kind::Call | Kind::Say)
                && entry.content.get("callKey").and_then(Value::as_str) == Some(key)
        });
        entry.map(|entry| entry.id)
    }

    /// The keys of the calls in the list that `asks` picks by their content.
    pub fn calls(&self, asks: impl Fn(&Map<String, Value>) -> bool) -> Vec<String> {
        self.told
            .values()
            .filter(|entry| asks(&entry.content))
            .filter_map(|entry| entry.content.get("callKey")?.as_str().map(str::to_owned))
            .collect()
    }

    /// The keys of the calls held here with a notice that rode one's result and
    /// that `asks` picks.
    pub fn calls_ridden(&self, asks: impl Fn(&Value) -> bool) -> Vec<String> {
        let ridden = self.calls.iter().filter(|(_, facts)| {
            let mut notices = facts
                .get("notices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            notices.any(&asks)
        });
        ridden.map(|(key, _)| key.clone()).collect()
    }

    /// Whether a notice here still waits for its record.
    pub fn awaits_records(&self) -> bool {
        let waits =
            |facts: &Facts| facts.record.get(stored::AWAITS_RECORD) == Some(&Value::Bool(true));
        self.messages
            .values()
            .any(|message| waits(&message.facts) || message.facts.joined.iter().any(waits))
            || !self
                .calls_ridden(|notice| notice[stored::AWAITS_RECORD] == true)
                .is_empty()
    }

    /// The number of the stored message that the agent said with the call `key`.
    /// What is kept about such a call is part of its row.
    pub fn said_with(&self, key: &str) -> Option<u64> {
        let mut entries = self.told.values();
        entries.find_map(|entry| {
            let is_it = entry.kind == Kind::Say
                && entry.state == State::Settled
                && entry.content.get("callKey").is_some_and(|held| held == key);
            entry.ordinal.filter(|_| is_it)
        })
    }

    /// Counts on from above `n`, which an app was given before this list was
    /// made: the clock it began from was set back.
    pub fn raise(&mut self, n: u64) {
        if n <= self.n {
            return;
        }
        self.only_words = false;
        self.restart_from(n);
        self.told.clear();
        self.settled.clear();
        self.withdrawn.clear();
    }

    /// Nobody can go on from a number up to `n`: what changed since isn't
    /// known. An app that names one gets the newest entries anew.
    fn restart_from(&mut self, n: u64) {
        self.n = n + 1;
        self.since = self.n;
    }

    /// The entry of the call `key`, by name.
    pub fn call_entry(&self, key: &str) -> Option<String> {
        let mut entries = self.told.values();
        let is_it = |entry: &&Entry| {
            matches!(entry.kind, Kind::Call | Kind::Say)
                && entry.content.get("callKey").and_then(Value::as_str) == Some(key)
        };
        entries.find(is_it).map(|entry| entry.id.clone())
    }

    /// Whether the message is held here.
    pub fn holds(&self, mid: &str) -> bool {
        self.messages.values().any(|message| message.row.mid == mid)
    }

    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        self.messages.values()
    }

    /// The person's messages that aren't stored yet, in the order of sending.
    /// One that waited and is gone now was delivered. It stays until its stored
    /// row can be read, or it would vanish for a moment; `true` says that this
    /// read is needed.
    pub fn waiting(&mut self, waiting: Vec<Entry>) -> bool {
        self.only_words = false;
        // A runner may say late that it delivered a message that can be read
        // already.
        let stored = self.stored(&waiting);
        let is_new = |entry: &Entry| entry.state == State::Waiting && !stored.contains(&entry.id);
        if waiting.iter().any(is_new) {
            self.live.go_on();
        }
        let waits = |id: &str| waiting.iter().any(|entry| entry.id == id);
        self.delivered.retain(|entry| !waits(&entry.id));
        let before = self.delivered.len();
        let gone = std::mem::take(&mut self.waiting).into_iter();
        self.delivered
            .extend(gone.filter(|entry| entry.state == State::Waiting && !waits(&entry.id)));
        self.waiting = waiting;
        self.delivered.len() > before
    }

    /// Which of these waiting messages stand among the stored ones held here.
    fn stored(&self, waiting: &[Entry]) -> HashSet<String> {
        if waiting.is_empty() {
            return HashSet::new();
        }
        let mut waits: HashSet<&str> = waiting.iter().map(|entry| entry.id.as_str()).collect();
        let mut stored = HashSet::new();
        for message in self.messages.values().rev() {
            for name in stored::app_names(&message.row.display) {
                if waits.remove(name) {
                    stored.insert(name.to_owned());
                }
            }
        }
        stored
    }

    /// The messages on the waiting list that can be read in the chat already.
    pub fn stored_waiting(&self) -> Vec<String> {
        let mut stored = self.stored(&self.waiting);
        let held = self.waiting.iter();
        for entry in held.filter(|entry| entry.content.contains_key("held")) {
            stored.remove(&entry.id);
        }
        stored.into_iter().collect()
    }

    /// The delivered messages that were kept so far, to name in
    /// [`Self::arrived`] after a read that begins now.
    pub fn delivered(&self) -> Vec<String> {
        self.delivered
            .iter()
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// The person's messages that wait, and those delivered but not read yet.
    pub fn unstored(&self) -> Vec<String> {
        let all = self.waiting.iter().chain(&self.delivered);
        all.map(|entry| entry.id.clone()).collect()
    }

    /// The stored rows of these delivered messages were read, or none will come.
    pub fn arrived(&mut self, ids: &[String]) {
        self.only_words = false;
        self.delivered.retain(|entry| !ids.contains(&entry.id));
    }

    /// The chat's own state. It ends what [`Self::trouble`] said.
    pub fn chat(&mut self, chat: Map<String, Value>) {
        self.chat = chat;
    }

    /// Says why the chat can't be followed at the moment: the refusal's code,
    /// and its detail, which names a runner that isn't running.
    pub fn trouble(&mut self, code: &str, detail: Option<&Value>) {
        self.chat.insert("trouble".into(), code.into());
        match detail {
            Some(detail) => self.chat.insert("troubleDetail".into(), detail.clone()),
            None => self.chat.remove("troubleDetail"),
        };
    }

    /// The entries that can have changed, as they are now, without versions.
    /// The names of those that can't go to `named`.
    fn drawn(&mut self, named: &mut HashSet<String>) -> Vec<Entry> {
        let mut entries = Vec::new();
        let mut waiting = Vec::new();
        if !self.only_words {
            entries = self.drawn_stored(named);
            let still = named.iter().filter_map(|id| self.told.get(id));
            let calls = still.chain(&entries);
            self.stored_running = running(calls.clone()).cloned();
            self.stored_last = last_call(calls, self.live.turn())
                .and_then(|call| Some((call.turn.clone()?, call_summary(call))));
            let mut stored: HashSet<&str> = named.iter().map(String::as_str).collect();
            stored.extend(entries.iter().map(|entry| entry.id.as_str()));
            let waits = self.waiting.iter().chain(&self.delivered);
            waiting.extend(
                waits
                    .filter(|entry| !stored.contains(entry.id.as_str()))
                    .cloned(),
            );
            fit_waiting(&mut waiting);
        }
        let live = self.with_kept(self.live.entries());
        let mut chat = Entry::new("chat", Kind::Chat);
        chat.place = "~~".into();
        chat.simple = true;
        chat.content = self.chat.clone();
        if let Some(detail) = &self.older_unavailable {
            chat.content
                .insert("olderUnavailable".into(), detail.clone());
        }
        // A live call always stands below the stored ones.
        if let Some(call) = running(&live).or(self.stored_running.as_ref()) {
            let mut content = call.content.clone();
            content.retain(|name, _| name != "step");
            content.insert("id".into(), call.id.clone().into());
            chat.content.insert("running".into(), content.into());
        } else if let Some(turn) = self.live.turn() {
            let summary = last_call(live.iter(), Some(turn))
                .map(call_summary)
                .or_else(|| {
                    let (stored_turn, summary) = self.stored_last.as_ref()?;
                    (stored_turn == turn).then(|| summary.clone())
                });
            if let Some(summary) = summary {
                chat.content.insert("lastCall".into(), summary.into());
            }
        }
        self.live_names = live.iter().map(|entry| entry.id.clone()).collect();
        entries.extend(live);
        entries.extend(waiting);
        entries.push(chat);
        entries.iter_mut().for_each(shorten);
        entries
    }

    /// The entries of the stored messages that aren't settled, which settles
    /// them. The names of the others' entries go to `named`.
    fn drawn_stored(&mut self, named: &mut HashSet<String>) -> Vec<Entry> {
        let changed = self.live.changed();
        let mut entries = Vec::new();
        let mut settled = Vec::new();
        for (ordinal, message) in &self.messages {
            let first = self.first_name(message);
            if let Some(before) = self.settled.get(ordinal) {
                if before.name == first && !changed.contains(first) {
                    named.extend(before.ids.iter().cloned());
                    continue;
                }
            }
            let own = self.message_entries(message);
            let keys = own.iter().filter_map(|entry| entry.content.get("callKey"));
            let now = Settled {
                name: first.to_owned(),
                ids: own.iter().map(|entry| entry.id.clone()).collect(),
                keys: keys.filter_map(Value::as_str).map(str::to_owned).collect(),
            };
            settled.push((*ordinal, now));
            entries.extend(own);
        }
        self.settled.extend(settled);
        entries
    }

    /// What a stored message was called while it was written.
    fn first_name<'a>(&'a self, message: &'a Message) -> &'a str {
        let name = message.row.display[LIVE_ID].as_str();
        name.unwrap_or_else(|| self.live.first_name(&message.row.mid))
    }

    /// The words of the entry `id` from byte `from` on, at most
    /// [`MOST_WORDS`], and how many bytes it has.
    pub fn words(&self, id: &str, from: usize) -> Option<(String, usize)> {
        let told = self.told.get(id)?;
        let whole = match told.ordinal.and_then(|at| self.messages.get(&at)) {
            Some(message) => self.message_entries(message),
            None if told.place.starts_with('~') => self.waiting.clone(),
            None => self.live.entries(),
        };
        words_of(whole, id, from)
    }

    /// As [`Self::words`], of an entry of messages apart from those held here.
    pub fn words_apart(
        &self,
        messages: &[Message],
        id: &str,
        from: usize,
    ) -> Option<(String, usize)> {
        let entries = messages.iter().flat_map(|one| self.message_entries(one));
        words_of(entries.collect(), id, from)
    }

    /// Whether `name` names this message or an entry of it.
    pub fn is_called(&self, row: &Row, name: &str) -> bool {
        let message = Message {
            row: row.clone(),
            facts: Facts::default(),
        };
        row.mid == name
            || self
                .message_entries(&message)
                .iter()
                .any(|entry| entry.id == name || entry.message.as_deref() == Some(name))
    }

    /// The entries of a stored message, with what the live side adds: the
    /// message's first name and what its calls did since it was read.
    fn message_entries(&self, message: &Message) -> Vec<Entry> {
        let mid = &message.row.mid;
        let name = self.first_name(message);
        let mut row = message.row.clone();
        if let Some(parts) = row.display["parts"].as_array_mut() {
            for part in parts.iter_mut().filter(|part| part["type"] == "tool") {
                self.live.complete(mid, part);
            }
        }
        let mut entries = self.with_kept(stored::entries(&row, &message.facts));
        if name != mid {
            for entry in &mut entries {
                if let Some(rest) = entry.id.strip_prefix(mid.as_str()) {
                    entry.id = format!("{name}{rest}");
                }
            }
        }
        entries
    }

    /// Adds what [`Self::calls`] has for each call, such as its record, and an
    /// entry for each notice that came with a call's result.
    fn with_kept(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        for entry in &mut entries {
            let kept = entry.content.get("callKey").and_then(Value::as_str);
            if let Some(kept) = kept.and_then(|key| self.calls.get(key)) {
                entry.content.extend(kept.clone());
            }
        }
        stored::riders(&mut entries);
        entries
    }

    /// Works the list out anew and says what changed, if anything did.
    pub fn change(&mut self) -> Option<Change> {
        let after = self.n;
        let mut entries = Vec::new();
        let mut growth = Vec::new();
        let mut simple = HashSet::new();
        let mut named = HashSet::new();
        let mut new = HashSet::new();
        let mut newly_visible = Vec::new();
        let only_words = self.only_words;
        let live = std::mem::take(&mut self.live_names);
        for mut entry in self.drawn(&mut named) {
            named.insert(entry.id.clone());
            self.stand_below(&mut entry, &new);
            self.keep_place(&mut entry);
            let Some(told) = self.told.get(&entry.id) else {
                self.n += 1;
                entry.rev = self.n;
                if entry.simple {
                    simple.insert(entry.id.clone());
                }
                entries.push(entry.clone());
                new.insert(entry.id.clone());
                self.told.insert(entry.id.clone(), entry);
                continue;
            };
            entry.rev = told.rev;
            if entry == *told {
                continue;
            }
            if empty_thinking(told) && !empty_thinking(&entry) {
                newly_visible.push(entry.id.clone());
            }
            if entry.simple || told.simple {
                simple.insert(entry.id.clone());
            }
            self.n += 1;
            entry.rev = self.n;
            match grown(told, &entry) {
                Some(text) => growth.push(Growth::new(&entry.id, entry.rev, told.rev, text)),
                None => entries.push(entry.clone()),
            }
            self.told.insert(entry.id.clone(), entry);
        }
        let mut gone: Vec<String> = match only_words {
            true => live.difference(&named).cloned().collect(),
            false => {
                let told = self.told.keys();
                told.filter(|id| !named.contains(*id)).cloned().collect()
            }
        };
        gone.sort();
        self.only_words = true;
        new.extend(newly_visible);
        self.watch_steadiness(&new, &gone, &live);
        let oldest = self.oldest().filter(|_| !self.from_start).map(first_place);
        for id in gone {
            let Some(told) = self.told.remove(&id) else {
                continue;
            };
            self.places.remove(&id);
            // One that was let go to save memory is still in the chat.
            if oldest.as_ref().is_some_and(|oldest| told.place < *oldest) {
                continue;
            }
            self.n += 1;
            if told.simple {
                simple.insert(id.clone());
            }
            let mut entry = Entry::new(&id, told.kind);
            entry.rev = self.n;
            entry.state = State::Withdrawn;
            entry.simple = told.simple;
            entries.push(entry);
            self.withdrawn.push_back((self.n, id, told.simple));
        }
        while self.withdrawn.len() > WITHDRAWN {
            if let Some((n, ..)) = self.withdrawn.pop_front() {
                self.since = n;
            }
        }
        (self.n > after).then_some(Change {
            as_of: self.n,
            entries,
            growth,
            simple,
        })
    }

    /// What didn't stay as it should have, once.
    pub fn unsteady(&mut self) -> Vec<Unsteady> {
        std::mem::take(&mut self.unsteady)
    }

    /// Notes the entries in `new` that came in above one that was there, and
    /// those in `gone` that were `live` and seem to go on under another name.
    fn watch_steadiness(&mut self, new: &HashSet<String>, gone: &[String], live: &HashSet<String>) {
        if new.is_empty() {
            return;
        }
        // Encrypted thinking can be announced without a single word. The
        // stored entry still has a place, but no app draws a row for it.
        let stands = |entry: &&Entry| !entry.place.starts_with('~') && !empty_thinking(entry);
        let (came, was): (Vec<&Entry>, Vec<&Entry>) = self
            .told
            .values()
            .filter(stands)
            .partition(|entry| new.contains(&entry.id));
        let stayed = was.iter().filter(|entry| !gone.contains(&entry.id));
        let lowest = stayed.map(|entry| entry.place.as_str()).max();
        let above = came
            .iter()
            .filter(|entry| lowest.is_some_and(|lowest| entry.place.as_str() < lowest))
            .map(|entry| ("came in above another", *entry));
        let is_written = |entry: &Entry| {
            matches!(
                entry.kind,
                Kind::Passage | Kind::Thinking | Kind::Call | Kind::Say
            )
        };
        let renamed = was
            .iter()
            .filter(|entry| gone.contains(&entry.id) && live.contains(&entry.id))
            .filter(|entry| is_written(entry) && entry.state != State::Stopped)
            .filter(|entry| came.iter().any(|came| came.kind == entry.kind))
            .map(|entry| ("came back under another name", *entry));
        let found = above.chain(renamed).map(|(what, entry)| Unsteady {
            what,
            id: entry.id.clone(),
            kind: entry.kind,
        });
        let found: Vec<_> = found.collect();
        self.unsteady.extend(found);
    }

    /// Whether the list that was told last is the one that working out
    /// everything gives, whatever was left out for speed.
    #[cfg(test)]
    fn is_whole(&mut self) -> bool {
        self.only_words = false;
        self.settled.clear();
        self.change().is_none()
    }

    /// A notice that rode a call's result can become known late, when more of
    /// the step is on screen. Then it stands below that. `new` are the entries
    /// that come in together with it.
    fn stand_below(&self, entry: &mut Entry, new: &HashSet<String>) {
        if !entry.id.starts_with("rode/") || self.places.contains_key(&entry.id) {
            return;
        }
        let step = |place: &str| place.get(..10).map(str::to_owned);
        let shown = self.told.values().filter(|told| !new.contains(&told.id));
        let below = shown
            .map(|told| told.place.as_str())
            .filter(|place| step(place) == step(&entry.place) && *place > entry.place.as_str())
            .max();
        if let Some(below) = below {
            // By when their calls ended, as `stored::riders` puts them.
            let own = entry.place.get(17..).unwrap_or_default();
            entry.place = format!("{below}.{own}");
        }
    }

    /// An entry keeps the place it began at. Only a message that waited gets
    /// another one, when the agent reads it.
    fn keep_place(&mut self, entry: &mut Entry) {
        if entry.place.starts_with('~') {
            return;
        }
        match self.places.get(&entry.id) {
            Some(place) => {
                if *place != entry.place && !entry.id.starts_with("rode/") {
                    // Another device that opens the chat later sees it elsewhere.
                    let told = self.told.get(&entry.id);
                    if told.is_some_and(|told| told.ordinal != entry.ordinal) {
                        self.unsteady.push(Unsteady {
                            what: "was stored at another place",
                            id: entry.id.clone(),
                            kind: entry.kind,
                        });
                    }
                }
                entry.place.clone_from(place);
            }
            None => {
                self.places.insert(entry.id.clone(), entry.place.clone());
            }
        }
    }

    /// An answer with nothing in it.
    pub fn nothing(&self, view: View) -> Answer {
        self.answer(view)
    }

    fn answer(&self, view: View) -> Answer {
        let mut answer = Answer::default();
        answer.log.clone_from(&self.log);
        answer.as_of = self.n;
        answer.view = view;
        answer
    }

    /// The first answer of a watch: what came after the app's own number, or
    /// the newest entries.
    pub fn opened(&self, view: View, resume: Option<(&str, u64)>, count: usize) -> Answer {
        let going_on = resume
            .filter(|(log, n)| *log == self.log && *n >= self.since && *n <= self.n)
            .and_then(|(_, n)| {
                let mut answer = self.answer(view);
                answer.after = Some(n);
                // An app that starts from its copy on disk was told of a stopped
                // part before, but keeps none there.
                let always =
                    |entry: &Entry| entry.kind == Kind::Chat || entry.state == State::Stopped;
                answer.entries = self
                    .told
                    .values()
                    .filter(|entry| entry.rev > n || always(entry))
                    .cloned()
                    .collect();
                answer.entries.sort_by_key(|entry| entry.rev);
                for (rev, id, simple) in &self.withdrawn {
                    if *rev > n && !self.told.contains_key(id) {
                        let mut entry = Entry::new(id, Kind::Other);
                        entry.rev = *rev;
                        entry.state = State::Withdrawn;
                        entry.simple = *simple;
                        answer.entries.push(entry);
                    }
                }
                let bytes: usize = answer.entries.iter().map(size).sum();
                (answer.entries.len() <= MOST_ENTRIES && bytes <= MOST_BYTES).then_some(answer)
            });
        going_on.unwrap_or_else(|| self.page(view, None, count).0)
    }

    /// The `count` entries before `before`, or the newest ones, of those held
    /// here. The second value says that more stand above that aren't held
    /// here, and that the page isn't full without them.
    pub fn page(&self, view: View, before: Option<&str>, count: usize) -> (Answer, bool) {
        let mut entries: Vec<&Entry> = self
            .told
            .values()
            .filter(|entry| before.is_none_or(|before| entry.place.as_str() < before))
            .collect();
        entries.sort_by(|a, b| (&a.place, &a.id).cmp(&(&b.place, &b.id)));
        let boundary = self
            .sealed_through()
            .is_some_and(|last| last.checked_add(1) == self.oldest());
        let start = match self.from_start || boundary {
            true => None,
            false => Some(self.oldest().map(first_place).unwrap_or_default()),
        };
        cut(self.answer(view), entries, start, before, count)
    }

    /// How many messages `missing` more entries of this view probably lie in,
    /// going by how many of them the messages held here brought.
    pub fn reach(&self, view: View, missing: usize) -> u64 {
        let shown =
            |entry: &&Entry| (view == View::Full || entry.simple) && !entry.place.starts_with('~');
        let found = self.told.values().filter(shown).count().max(1);
        // A quarter more, since a second read costs far more than that.
        (self.messages.len() * missing * 5 / (found * 4)) as u64
    }

    /// The `count` entries from the place `after` on, or `None` when it stands
    /// above the messages held here.
    pub fn below(&self, view: View, after: &str, count: usize) -> Option<Answer> {
        let first = first_place(self.oldest()?);
        if !self.from_start && after < first.as_str() {
            return None;
        }
        let mut entries: Vec<&Entry> = self
            .told
            .values()
            .filter(|entry| entry.place.as_str() >= after)
            .collect();
        entries.sort_by(|a, b| (&a.place, &a.id).cmp(&(&b.place, &b.id)));
        Some(cut_below(self.answer(view), entries, after, None, count))
    }

    /// As [`Self::below`], of messages apart from those held here that end
    /// before the number `end`.
    pub fn island_below(
        &self,
        messages: &[Message],
        after: &str,
        end: u64,
        view: View,
        count: usize,
    ) -> Answer {
        let entries = self.apart(messages);
        let below = entries.iter().filter(|entry| entry.place.as_str() >= after);
        let end = Some(first_place(end));
        cut_below(self.answer(view), below.collect(), after, end, count)
    }

    /// The entries of messages apart from those held here, by place.
    fn apart(&self, messages: &[Message]) -> Vec<Entry> {
        let mut entries: Vec<Entry> = messages
            .iter()
            .flat_map(|message| self.message_entries(message))
            .collect();
        for entry in &mut entries {
            shorten(entry);
            entry.rev = self.n;
        }
        entries.sort_by(|a, b| (&a.place, &a.id).cmp(&(&b.place, &b.id)));
        entries
    }

    /// About `count` entries around the entry or message `name`, or `None` when
    /// it isn't held here.
    pub fn around(&self, view: View, name: &str, count: usize) -> Option<Answer> {
        let mut entries: Vec<&Entry> = self
            .told
            .values()
            .filter(|entry| view == View::Full || entry.simple || entry.id == name)
            .filter(|entry| !entry.place.starts_with('~'))
            .collect();
        entries.sort_by(|a, b| (&a.place, &a.id).cmp(&(&b.place, &b.id)));
        let at = entries
            .iter()
            .position(|entry| entry.id == name || entry.message.as_deref() == Some(name))?;
        let start = (!self.from_start).then(|| self.oldest().map(first_place).unwrap_or_default());
        let mut answer = cut_around(self.answer(view), &entries, at, start, None, count);
        if answer.stretches.iter().any(|one| one.before.is_none()) {
            // Up to the chat's end, so with what stands there.
            let end = self.told.values().filter(|entry| {
                entry.place.starts_with('~') && (view == View::Full || entry.simple)
            });
            answer.entries.extend(end.cloned());
        }
        Some(answer)
    }

    /// As [`Self::around`], of messages apart from those held here, numbered
    /// `from` to `to`. Where no entry has the name, it is the message `ordinal`.
    #[allow(clippy::too_many_arguments)]
    pub fn island(
        &self,
        messages: &[Message],
        (from, to): (u64, u64),
        start: bool,
        view: View,
        name: &str,
        ordinal: u64,
        count: usize,
    ) -> Answer {
        let entries = self.apart(messages);
        let is_named = |entry: &Entry| entry.id == name || entry.message.as_deref() == Some(name);
        let shown: Vec<&Entry> = entries
            .iter()
            .filter(|entry| view == View::Full || entry.simple || entry.id == name)
            .collect();
        let at = shown.iter().position(|entry| is_named(entry));
        let at = at.unwrap_or_else(|| {
            let below = |entry: &&Entry| entry.place >= first_place(ordinal);
            let below = shown.iter().position(below);
            below.unwrap_or(shown.len().saturating_sub(1))
        });
        let start = (!start).then(|| first_place(from));
        let end = Some(first_place(to + 1));
        cut_around(self.answer(view), &shown, at, start, end, count)
    }

    /// The `count` entries before the place `before`, of messages apart from
    /// those held here that begin at the number `from`. The second value says
    /// that the page isn't full and that more stand above.
    pub fn above(
        &self,
        messages: &[Message],
        from: u64,
        start: bool,
        view: View,
        before: &str,
        count: usize,
    ) -> (Answer, bool) {
        let entries = self.apart(messages);
        let above = entries.iter().filter(|entry| entry.place.as_str() < before);
        let start = (!start).then(|| first_place(from));
        cut(
            self.answer(view),
            above.collect(),
            start,
            Some(before),
            count,
        )
    }

    /// These entries of messages apart from those held here, by name.
    pub fn named_apart(&self, messages: &[Message], ids: &[String]) -> Vec<Entry> {
        let mut entries = self.apart(messages);
        entries.retain(|entry| ids.contains(&entry.id));
        entries
    }

    /// The entries an app asks for by name: those held here, and those that
    /// were withdrawn, as far as one answer holds them. The app looks for a
    /// name that the answer leaves out where it stands. Those that aren't known
    /// here are left to the caller.
    pub fn named(&self, ids: &[String]) -> (Answer, Vec<String>) {
        let mut answer = self.answer(View::Full);
        let mut rest = Vec::new();
        for id in ids {
            if let Some(entry) = self.told.get(id) {
                add_fitting(&mut answer, [entry.clone()]);
            } else if let Some((rev, id, simple)) =
                self.withdrawn.iter().rev().find(|(_, gone, _)| gone == id)
            {
                let mut entry = Entry::new(id, Kind::Other);
                entry.rev = *rev;
                entry.state = State::Withdrawn;
                entry.simple = *simple;
                answer.entries.push(entry);
            } else {
                rest.push(id.clone());
            }
        }
        (answer, rest)
    }
}

impl Change {
    /// Up to which number this says what changed.
    pub fn as_of(&self) -> u64 {
        self.as_of
    }

    /// The change as a notice of a watch that was told everything up to
    /// `after`.
    pub fn notice(&self, log: &str, view: View, after: u64) -> Answer {
        let shows = |id: &str| view == View::Full || self.simple.contains(id);
        let mut answer = Answer::default();
        answer.log = log.to_owned();
        answer.after = Some(after);
        answer.as_of = self.as_of;
        answer.view = view;
        answer.entries = self
            .entries
            .iter()
            .filter(|entry| shows(&entry.id))
            .cloned()
            .collect();
        answer.growth = self
            .growth
            .iter()
            .filter(|growth| shows(&growth.id))
            .cloned()
            .collect();
        answer
    }
}

fn last_call<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    turn: Option<&str>,
) -> Option<&'a Entry> {
    let turn = turn?;
    entries
        // A streamed argument block may name a tool that never runs.
        .filter(|entry| {
            entry.kind == Kind::Call
                && entry.turn.as_deref() == Some(turn)
                && !matches!(entry.state, State::Writing | State::Running)
                && entry
                    .content
                    .get("callKey")
                    .and_then(Value::as_str)
                    .is_some_and(|key| !key.is_empty())
        })
        .max_by(|a, b| a.place.cmp(&b.place))
}

fn call_summary(call: &Entry) -> Map<String, Value> {
    let mut summary = Map::from_iter([("id".into(), Value::String(call.id.clone()))]);
    for key in [
        "callKey",
        "tool",
        "schemaPin",
        "start",
        "record",
        "startedAtMs",
    ] {
        if let Some(value) = call.content.get(key) {
            summary.insert(key.into(), value.clone());
        }
    }
    summary
}

/// The lowest running call. The chat's own entry carries what it says, for the
/// line about what an agent is doing where the calls themselves aren't shown.
fn running<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Option<&'a Entry> {
    entries
        .into_iter()
        .filter(|entry| entry.kind == Kind::Call && entry.state == State::Running)
        .max_by(|a, b| a.place.cmp(&b.place))
}

/// Adds entries as long as they fit into one answer, and always a first one.
pub fn add_fitting(answer: &mut Answer, entries: impl IntoIterator<Item = Entry>) {
    let mut bytes: usize = answer.entries.iter().map(size).sum();
    for entry in entries {
        let more = size(&entry);
        if answer.entries.is_empty() || bytes + more <= MOST_BYTES {
            bytes += more;
            answer.entries.push(entry);
        }
    }
}

/// How many bytes of `text` come at once: all of it, or at most `most`, up to
/// a letter's end.
fn fits(text: &str, most: usize) -> usize {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// Cuts the words of waiting messages that are too long together, each to the
/// same length, and says how long they are.
pub fn fit_waiting(waiting: &mut [Entry]) {
    // The words stand in an entry twice, and some letters are longer as JSON.
    let mut words = MOST_WAITING / (2 * waiting.len().max(1));
    while waiting.iter().map(size).sum::<usize>() > MOST_WAITING && words > 0 {
        waiting.iter_mut().for_each(|entry| cut_words(entry, words));
        words /= 2;
    }
}

/// Cuts very long words and says how long they are.
fn shorten(entry: &mut Entry) {
    let most = match entry.kind {
        Kind::Instructions => MOST_INSTRUCTIONS,
        _ => MOST_WORDS,
    };
    cut_words(entry, most);
}

fn cut_words(entry: &mut Entry, most: usize) {
    let Some(text) = entry.text().filter(|text| text.len() > most) else {
        return;
    };
    let (length, short) = (text.len(), text[..fits(text, most)].to_owned());
    entry.content.insert("text".into(), short.into());
    // The same words stand in a message's parts.
    if let Some(parts) = entry.content.get_mut("parts").and_then(Value::as_array_mut) {
        let mut left = most;
        for part in parts {
            if let Some(text) = part["text"].as_str() {
                let fits = fits(text, left);
                left -= fits;
                if fits < text.len() {
                    part["text"] = text[..fits].into();
                }
            }
        }
    }
    // While it is still being written, its length isn't told: it would change
    // with each word. One that was cut before has it.
    if entry.state != State::Writing && !entry.content.contains_key("length") {
        entry.content.insert("length".into(), length.into());
    }
}

/// The words of the entry `id` among `entries`, as [`ChatList::words`] says them.
pub fn words_of(entries: Vec<Entry>, id: &str, from: usize) -> Option<(String, usize)> {
    let whole = entries.into_iter().find(|entry| entry.id == id)?;
    let text = whole.text()?;
    let rest = text.get(from.min(text.len())..)?;
    Some((rest[..fits(rest, MOST_WORDS)].to_owned(), text.len()))
}

/// The words `new` has more than `old`, when that is all that differs.
fn grown(old: &Entry, new: &Entry) -> Option<String> {
    let added = new.text()?.strip_prefix(old.text()?)?;
    if added.is_empty() {
        return None;
    }
    let mut same = new.clone();
    same.rev = old.rev;
    let text = old.content.get("text")?.clone();
    same.content.insert("text".into(), text);
    (same == *old).then(|| added.to_owned())
}

fn size(entry: &Entry) -> usize {
    serde_json::to_vec(entry).map_or(0, |bytes| bytes.len())
}

/// Cuts sorted entries from the place `after` on to `count` and to the bytes
/// of one answer. They go up to `end`, or to the chat's end.
fn cut_below(
    mut answer: Answer,
    entries: Vec<&Entry>,
    after: &str,
    end: Option<String>,
    count: usize,
) -> Answer {
    let count = count.clamp(1, MOST_ENTRIES);
    let view = answer.view;
    let shown = entries
        .into_iter()
        .filter(|entry| view == View::Full || entry.simple);
    let mut bytes = 0;
    let mut before = end;
    for (at, entry) in shown.enumerate() {
        bytes += size(entry);
        let placed = !entry.place.starts_with('~');
        if placed && at > 0 && (at >= count || bytes > MOST_BYTES) {
            before = Some(entry.place.clone());
            break;
        }
        answer.entries.push(entry.clone());
    }
    answer.stretches = vec![Stretch::new(Some(after.to_owned()), before)];
    answer
}

/// Cuts sorted entries, held from `start` on, to a page that ends at `before`.
fn cut(
    mut answer: Answer,
    entries: Vec<&Entry>,
    start: Option<String>,
    before: Option<&str>,
    count: usize,
) -> (Answer, bool) {
    let count = count.clamp(1, MOST_ENTRIES);
    let shown: Vec<&Entry> = entries
        .into_iter()
        .filter(|entry| answer.view == View::Full || entry.simple)
        .collect();
    let mut bytes = 0;
    let mut from = shown.len();
    let mut counted = 0;
    while from > 0 {
        let entry = shown[from - 1];
        bytes += size(entry);
        // The chat's state and the waiting messages always come.
        let placed = !entry.place.starts_with('~');
        if placed && counted > 0 && (counted >= count || bytes > MOST_BYTES) {
            break;
        }
        counted += usize::from(placed);
        from -= 1;
    }
    let whole = from == 0;
    let begin = match whole {
        true => start.clone(),
        false => Some(shown[from].place.clone()),
    };
    let mut stretch = Stretch::new(begin, before.map(str::to_owned));
    stretch.above = turn_above(&shown, from, start.is_some());
    answer.stretches = vec![stretch];
    answer.entries = shown[from..].iter().map(|entry| (*entry).clone()).collect();
    (answer, whole && start.is_some() && counted < count)
}

/// How much of the turn that `shown[from]` belongs to stands above it. `more`
/// says that entries stand above `shown` that aren't in it.
fn turn_above(shown: &[&Entry], from: usize, more: bool) -> Option<Above> {
    let turn = shown.get(from)?.turn.clone()?;
    let above = shown[..from]
        .iter()
        .filter(|entry| entry.turn.as_ref() == Some(&turn))
        .count();
    let goes_on = above == from && more;
    (above > 0 || goes_on).then(|| {
        let mut part = Above::default();
        part.turn = turn;
        part.entries = (!goes_on).then_some(above as u32);
        part
    })
}

/// Cuts sorted entries, held from `start` to `end`, to a page with `shown[at]`
/// in its middle, as far as they and the bytes of one answer go.
fn cut_around(
    mut answer: Answer,
    shown: &[&Entry],
    at: usize,
    start: Option<String>,
    end: Option<String>,
    count: usize,
) -> Answer {
    let count = count.clamp(1, MOST_ENTRIES);
    let (mut from, mut to) = (at, (at + 1).min(shown.len()));
    let mut bytes = shown.get(at).map_or(0, |entry| size(entry));
    let (mut up, mut down) = (true, true);
    while (up || down) && to - from < count {
        up = up && from > 0;
        if up {
            let more = size(shown[from - 1]);
            up = bytes + more <= MOST_BYTES;
            from -= usize::from(up);
            bytes += more * usize::from(up);
        }
        down = down && to < shown.len();
        if down && to - from < count {
            let more = size(shown[to]);
            down = bytes + more <= MOST_BYTES;
            to += usize::from(down);
            bytes += more * usize::from(down);
        }
    }
    let more = start.is_some();
    let begin = match from {
        0 => start,
        from => Some(shown[from].place.clone()),
    };
    let end = shown.get(to).map(|entry| entry.place.clone()).or(end);
    let mut stretch = Stretch::new(begin, end);
    stretch.above = turn_above(shown, from, more);
    answer.stretches = vec![stretch];
    answer.entries = shown[from..to]
        .iter()
        .map(|entry| (*entry).clone())
        .collect();
    answer
}

fn empty_thinking(entry: &Entry) -> bool {
    entry.kind == Kind::Thinking && entry.text().is_none_or(|text| text.trim_start().is_empty())
}

#[cfg(test)]
mod tests;
