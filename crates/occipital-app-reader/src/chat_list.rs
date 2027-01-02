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

pub mod apart;
mod held;
pub mod live;
mod pack;
pub mod stored;

use held::{
    display_print, entry_print, key_print, prints, turn_print, Beside, Drawn, Held, Place, Settled,
};
use live::{Live, Next};
use pack::{print, Packer};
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

/// The most bytes that a chat's stored messages take here, which is enough for
/// thousands of them, and to how many they are cut back.
const HELD: usize = 16 * 1024 * 1024;
const CUT_TO: usize = HELD / 4 * 3;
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
    messages: BTreeMap<u64, Held>,
    /// How many bytes they take.
    bytes: usize,
    /// The messages that hold each call, by the print of its key.
    keys: HashMap<u64, u64>,
    /// What the messages are held against in few bytes.
    packer: Packer,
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
    /// The names of entries whose message was let go, replaced or drawn anew
    /// since the last change. They are gone unless another one has them now.
    lost: HashSet<u64>,
    /// The keys of calls whose record or notices changed since the last change
    /// of the list.
    fresh: HashSet<u64>,
    /// The stored messages with a call whose end isn't stored.
    open: BTreeSet<u64>,
    /// The live entries as they were last told, by name.
    live_names: HashSet<u64>,
    /// The last call that runs in a stored message.
    stored_running: Option<Entry>,
    // Keep only the summary fields. A word update must not scan the chat
    // or copy a finished tool's arguments into a Simple view.
    stored_last: Option<(String, Map<String, Value>)>,
    /// What is kept beside the chat for each call, by its key: its record, its
    /// notices.
    calls: HashMap<u64, Beside>,
    waiting: Vec<Entry>,
    /// Messages that no longer wait and whose stored row wasn't read yet.
    delivered: Vec<Entry>,
    chat: Map<String, Value>,
    /// The list as it was last told, by name: the entries of stored messages,
    /// which are made again from those, and all others whole.
    told: HashMap<u64, Drawn>,
    whole: HashMap<u64, Entry>,
    /// The places of entries that have to be told anew, and where they stand.
    places: HashMap<u64, Place>,
    withdrawn: VecDeque<(u64, String, bool)>,
    /// What didn't stay as it should have, since somebody last asked.
    unsteady: Vec<Unsteady>,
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
            bytes: 0,
            keys: HashMap::new(),
            packer: Packer::default(),
            first: 0,
            last: 0,
            from_start: false,
            older_unavailable: None,
            let_go: false,
            live: Live::default(),
            only_words: false,
            lost: HashSet::new(),
            fresh: HashSet::new(),
            open: BTreeSet::new(),
            live_names: HashSet::new(),
            stored_running: None,
            stored_last: None,
            calls: HashMap::new(),
            waiting: Vec::new(),
            delivered: Vec::new(),
            chat: Map::new(),
            told: HashMap::new(),
            whole: HashMap::new(),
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

    fn hold(&mut self, ordinal: u64, message: &Message) {
        let entries = stored::entries(&message.row, &message.facts);
        match entries.iter().any(|entry| entry.state == State::Running) {
            true => self.open.insert(ordinal),
            false => self.open.remove(&ordinal),
        };
        let held = Held::new(message, &mut self.packer);
        self.bytes += held.size();
        if let Some(before) = self.messages.remove(&ordinal) {
            self.lose(before);
        }
        self.keys
            .extend(held.keys.iter().map(|key| (*key, ordinal)));
        self.messages.insert(ordinal, held);
    }

    fn lose(&mut self, held: Held) {
        self.bytes -= held.size();
        for key in &held.keys {
            self.keys.remove(key);
        }
        let settled = held.settled.into_iter();
        self.lost.extend(settled.flat_map(|settled| settled.ids));
    }

    /// Lets go of the messages that `goes` picks by number.
    fn drop_messages(&mut self, goes: impl Fn(u64) -> bool) {
        let gone = self.messages.keys().copied().filter(|at| goes(*at));
        for ordinal in gone.collect::<Vec<_>>() {
            if let Some(held) = self.messages.remove(&ordinal) {
                self.lose(held);
            }
        }
    }

    /// Lets go what is known of messages that aren't held any more.
    fn forget_unheld(&mut self) {
        let held = &self.messages;
        self.open.retain(|ordinal| held.contains_key(ordinal));
    }

    /// Whether these messages have other numbers than the ones held here, so
    /// that the places given so far say nothing any more.
    pub fn renumbered(&self, messages: &[Message]) -> bool {
        let new: HashMap<&str, Option<u64>> = messages
            .iter()
            .map(|message| (message.row.mid.as_str(), message.row.ordinal))
            .collect();
        self.messages.iter().any(|(at, held)| {
            new.get(&*held.mid)
                .is_some_and(|ordinal| *ordinal != Some(*at))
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
        self.drop_messages(|ordinal| ordinal >= from || gap);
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
            self.hold(ordinal, &message);
        }
        self.last = last;
        self.live.caught_up(last);
        if self.bytes > HELD {
            let mut stays = 0;
            let newest = self.messages.values().rev();
            let newest = newest.take_while(|held| {
                stays += held.size();
                stays <= CUT_TO
            });
            self.cut_to(newest.count().max(1));
        }
        self.forget_unheld();
        fn mids(messages: &BTreeMap<u64, Held>) -> impl Iterator<Item = &str> {
            messages.values().rev().map(|message| &*message.mid)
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
        let beyond = self.messages.len() - most;
        if let Some(first) = self.messages.keys().nth(beyond).copied() {
            self.drop_messages(|ordinal| ordinal < first);
        }
        self.first = self.messages.keys().next().copied().unwrap_or(self.first);
        self.from_start = false;
        self.prune_calls();
    }

    /// Lets go what is kept for calls that aren't held any more.
    fn prune_calls(&mut self) {
        let keys = self.messages.values().flat_map(|held| &held.keys);
        let mut keys: HashSet<u64> = keys.copied().collect();
        keys.extend(self.live.entries().iter().map(key_print));
        self.calls.retain(|key, _| keys.contains(key));
    }

    /// Whether so many messages are held that a read further back shouldn't
    /// add more. [`Self::above`] serves those.
    pub fn is_full(&self) -> bool {
        self.bytes >= CUT_TO
    }

    /// Which of these rows, read from `from` up to `end`, differ from what is
    /// held there. `None` when a message has another number now.
    pub fn differing(&self, from: u64, end: u64, rows: Vec<Row>) -> Option<Vec<Row>> {
        let held = self
            .messages
            .iter()
            .map(|(at, held)| (&*held.mid, (*at, held.print)));
        let held: HashMap<&str, (u64, u64)> = held.collect();
        let of = |row: &Row| held.get(row.mid.as_str());
        if (rows.iter()).any(|row| of(row).is_some_and(|(at, _)| Some(*at) != row.ordinal)) {
            return None;
        }
        let differs =
            |row: &Row| of(row).is_none_or(|(_, print)| *print != display_print(&row.display));
        let in_range = |row: &Row| row.ordinal.is_some_and(|at| (from..end).contains(&at));
        let rows = rows.into_iter().filter(|row| in_range(row));
        Some(rows.filter(differs).collect())
    }

    /// Takes messages that were rewritten, among those numbered `from` up to
    /// `end`. `there` are the numbers that still have a message.
    pub fn rewrite(&mut self, from: u64, end: u64, there: &HashSet<u64>, messages: Vec<Message>) {
        self.only_words = false;
        self.drop_messages(|ordinal| (from..end).contains(&ordinal) && !there.contains(&ordinal));
        for message in messages {
            if let Some(ordinal) = message.row.ordinal {
                self.hold(ordinal, &message);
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
            let mid = message.row.mid.as_str().into();
            for mut entry in self.message_entries(&message) {
                shorten(&mut entry);
                self.keep_place(&mut entry);
                entry.rev = self.n;
                let id = print(&entry.id);
                if !self.told.contains_key(&id) && !self.whole.contains_key(&id) {
                    let drawn = Drawn::new(&entry, entry_print(&entry), Some(&mid));
                    self.told.insert(id, drawn);
                }
            }
            if !self.messages.contains_key(&ordinal) {
                self.hold(ordinal, &message);
            }
        }
    }

    /// Takes what is kept beside the chat for the call `key`.
    pub fn call(&mut self, key: String, facts: Map<String, Value>) {
        let beside = Beside::new(&key, &facts, &mut self.packer);
        let key = print(&key);
        if (self.calls.get(&key)).is_some_and(|before| before.print == beside.print) {
            return;
        }
        self.only_words = false;
        self.fresh.insert(key);
        self.calls.insert(key, beside);
    }

    /// Works something out with these facts of calls that may not be held here.
    pub fn beside<T>(
        &mut self,
        calls: &[(String, Map<String, Value>)],
        work: impl FnOnce(&Self) -> T,
    ) -> T {
        let mut before = Vec::new();
        for (key, facts) in calls {
            let beside = Beside::new(key, facts, &mut self.packer);
            let key = print(key);
            before.push((key, self.calls.insert(key, beside)));
        }
        let done = work(self);
        for (key, facts) in before.into_iter().rev() {
            match facts {
                Some(facts) => self.calls.insert(key, facts),
                None => self.calls.remove(&key),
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
        let stored = self.messages.values().filter(|held| !held.keys.is_empty());
        let stored = stored.filter_map(|held| held.message(&self.packer));
        let stored = stored.flat_map(|message| self.message_entries(&message));
        let whole = self.whole.values().cloned();
        stored
            .chain(whole)
            .filter(|entry| asks(&entry.content))
            .filter_map(|entry| entry.content.get("callKey")?.as_str().map(str::to_owned))
            .collect()
    }

    /// Whether the call `key` is in the list.
    pub fn has_call(&self, key: &str) -> bool {
        let key = print(key);
        self.keys.contains_key(&key) || self.whole.values().any(|entry| key_print(entry) == key)
    }

    /// The keys of the calls held here with a notice that rode one's result and
    /// that `asks` picks.
    pub fn calls_ridden(&self, asks: impl Fn(&Value) -> bool) -> Vec<String> {
        let ridden = self.calls.values().filter_map(|call| {
            let key = call.ridden.as_ref()?;
            let facts = call.facts(&self.packer)?;
            let notices = facts.get("notices").and_then(Value::as_array);
            let is_it = notices.into_iter().flatten().any(&asks);
            is_it.then(|| key.to_string())
        });
        ridden.collect()
    }

    /// Whether a notice here still waits for its record.
    pub fn awaits_records(&self) -> bool {
        self.messages.values().any(|message| message.awaits)
            || !self
                .calls_ridden(|notice| notice[stored::AWAITS_RECORD] == true)
                .is_empty()
    }

    /// The number of the stored message that the agent said with the call `key`.
    /// What is kept about such a call is part of its row.
    pub fn said_with(&self, key: &str) -> Option<u64> {
        let key = print(key);
        let ordinal = *self.keys.get(&key)?;
        let settled = self.messages.get(&ordinal)?.settled.as_ref()?;
        let drawn = settled.ids.iter().filter_map(|id| self.told.get(id));
        let mut said = drawn.filter(|drawn| {
            drawn.call == key && drawn.kind == Kind::Say && drawn.state == State::Settled
        });
        said.next().map(|_| ordinal)
    }

    /// How many bytes its messages take.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Counts on from above `n`, which an app was given before this list was
    /// made: the clock it began from was set back.
    pub fn raise(&mut self, n: u64) {
        if n <= self.n {
            return;
        }
        self.only_words = false;
        self.restart_from(n);
        let told = self.told.drain().map(|(id, drawn)| (id, drawn.place));
        let whole = self.whole.drain();
        let whole = whole.map(|(id, entry)| (id, entry.place.as_str().into()));
        self.places.extend(told.chain(whole));
        self.lost.clear();
        for held in self.messages.values_mut() {
            held.settled = None;
        }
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
        let key = print(key);
        let is_call = |kind: Kind| matches!(kind, Kind::Call | Kind::Say);
        let mut told = self.told.values();
        let mut whole = self.whole.values();
        told.find(|drawn| is_call(drawn.kind) && drawn.call == key)
            .map(Drawn::id)
            .or_else(|| {
                let whole = whole.find(|entry| is_call(entry.kind) && key_print(entry) == key);
                whole.map(|entry| entry.id.clone())
            })
    }

    /// Whether the message is held here.
    pub fn holds(&self, mid: &str) -> bool {
        self.messages.values().any(|message| &*message.mid == mid)
    }

    /// How many messages are held.
    pub fn count(&self) -> usize {
        self.messages.len()
    }

    /// The messages held here that modules sent, or that hold one.
    pub fn of_modules(&self) -> impl Iterator<Item = Message> + '_ {
        let messages = self.messages.values().filter(|held| held.is_modules);
        messages.filter_map(|held| held.message(&self.packer))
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
            for name in &message.apps {
                if waits.remove(&**name) {
                    stored.insert(name.to_string());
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

    /// The entries that can have changed, as they are now, without versions:
    /// those of stored messages, and the others.
    fn drawn(&mut self) -> (Vec<Entry>, Vec<Entry>) {
        let mut entries = Vec::new();
        let mut waiting = Vec::new();
        if !self.only_words {
            entries = self.drawn_stored();
            let now = prints(&entries);
            self.still_named(&now);
            let still = self.told.iter();
            let still = still.filter(|(id, _)| !now.contains(id) && !self.lost.contains(id));
            let still: Vec<&Drawn> = still.map(|(_, drawn)| drawn).collect();
            self.stored_running = {
                let runs =
                    |drawn: &&&Drawn| drawn.kind == Kind::Call && drawn.state == State::Running;
                let before = still
                    .iter()
                    .filter(runs)
                    .max_by(|a, b| a.place.cmp(&b.place));
                let before = before.and_then(|drawn| self.entry(drawn));
                running(before.iter().chain(&entries)).cloned()
            };
            self.stored_last = {
                let turn = self.live.turn();
                let before = turn.and_then(|turn| {
                    let turn = turn_print(Some(turn));
                    let ended = |drawn: &&&Drawn| {
                        let is_open = matches!(drawn.state, State::Writing | State::Running);
                        drawn.kind == Kind::Call
                            && drawn.turn == turn
                            && drawn.call != 0
                            && !is_open
                    };
                    let calls = still.iter().filter(ended);
                    self.entry(calls.max_by(|a, b| a.place.cmp(&b.place))?)
                });
                last_call(before.iter().chain(&entries), turn)
                    .and_then(|call| Some((call.turn.clone()?, call_summary(call))))
            };
            let is_stored = |id: u64| {
                now.contains(&id) || self.told.contains_key(&id) && !self.lost.contains(&id)
            };
            let waits = self.waiting.iter().chain(&self.delivered);
            waiting.extend(waits.filter(|entry| !is_stored(print(&entry.id))).cloned());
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
        self.live_names = prints(&live);
        let mut whole = live;
        whole.extend(waiting);
        whole.push(chat);
        entries.iter_mut().chain(&mut whole).for_each(shorten);
        (entries, whole)
    }

    /// Takes the names out of [`Self::lost`] that a stored message has: one of
    /// those drawn just now, whose names are `now`, or one that stayed.
    fn still_named(&mut self, now: &HashSet<u64>) {
        self.lost.retain(|id| !now.contains(id));
        if self.lost.is_empty() {
            return;
        }
        let settled = self
            .messages
            .values()
            .filter_map(|held| held.settled.as_ref());
        for id in settled.flat_map(|settled| &settled.ids) {
            self.lost.remove(id);
        }
    }

    /// The entries of the stored messages that aren't settled, which settles
    /// them.
    fn drawn_stored(&mut self) -> Vec<Entry> {
        let changed = self.live.changed();
        let fresh = std::mem::take(&mut self.fresh);
        let mut entries = Vec::new();
        let mut settled = Vec::new();
        for (ordinal, held) in &self.messages {
            let first = self.first_name(held);
            if let Some(before) = &held.settled {
                let is_same = before.name == print(first)
                    && !changed.contains(first)
                    && (fresh.is_empty() || !held.keys.iter().any(|key| fresh.contains(key)));
                if is_same {
                    continue;
                }
            }
            let Some(message) = held.message(&self.packer) else {
                continue;
            };
            let own = self.message_entries(&message);
            let now = Settled {
                name: print(first),
                ids: own.iter().map(|entry| print(&entry.id)).collect(),
            };
            settled.push((*ordinal, now));
            entries.extend(own);
        }
        for (ordinal, now) in settled {
            let held = self.messages.get_mut(&ordinal);
            let before = held.and_then(|held| held.settled.replace(now));
            let before = before.into_iter();
            self.lost.extend(before.flat_map(|settled| settled.ids));
        }
        entries
    }

    /// What a stored message was called while it was written.
    fn first_name<'a>(&'a self, held: &'a Held) -> &'a str {
        let name = held.live_id.as_deref();
        name.unwrap_or_else(|| self.live.first_name(&held.mid))
    }

    /// An entry of a stored message as it was told.
    fn entry(&self, drawn: &Drawn) -> Option<Entry> {
        let message = self.messages.get(&drawn.ordinal)?.message(&self.packer)?;
        Self::as_told(drawn, &self.message_entries(&message))
    }

    fn as_told(drawn: &Drawn, entries: &[Entry]) -> Option<Entry> {
        let id = drawn.id();
        let mut entry = entries.iter().find(|entry| entry.id == id)?.clone();
        shorten(&mut entry);
        entry.place = drawn.place.to_string();
        entry.rev = drawn.rev;
        Some(entry)
    }

    /// The words of the entry `id` from byte `from` on, at most
    /// [`MOST_WORDS`], and how many bytes it has.
    pub fn words(&self, id: &str, from: usize) -> Option<(String, usize)> {
        let name = print(id);
        let whole = match (self.told.get(&name), self.whole.get(&name)) {
            (Some(told), _) => {
                let message = self.messages.get(&told.ordinal)?.message(&self.packer)?;
                self.message_entries(&message)
            }
            (None, Some(told)) if told.place.starts_with('~') => self.waiting.clone(),
            (None, Some(_)) => self.live.entries(),
            (None, None) => return None,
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
        let name = message.row.display[LIVE_ID].as_str();
        let name = name.unwrap_or_else(|| self.live.first_name(mid));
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
            let kept = self.calls.get(&key_print(entry));
            if let Some(kept) = kept.and_then(|kept| kept.facts(&self.packer)) {
                entry.content.extend(kept);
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
        let (stored, whole) = self.drawn();
        let stored = stored.into_iter().map(|entry| (entry, true));
        for (mut entry, is_stored) in stored.chain(whole.into_iter().map(|entry| (entry, false))) {
            let id = print(&entry.id);
            named.insert(id);
            self.stand_below(&mut entry, &new);
            self.keep_place(&mut entry);
            let now = entry_print(&entry);
            let (rev, was_simple, was_empty, is_same, more) = {
                if let Some(told) = self.whole.get(&id) {
                    entry.rev = told.rev;
                    let more = grown(told, &entry);
                    let is_same = entry == *told;
                    (told.rev, told.simple, empty_thinking(told), is_same, more)
                } else if let Some(told) = self.told.get(&id) {
                    (
                        told.rev,
                        told.simple,
                        told.is_empty,
                        told.print == now,
                        None,
                    )
                } else {
                    self.n += 1;
                    entry.rev = self.n;
                    if entry.simple {
                        simple.insert(entry.id.clone());
                    }
                    entries.push(entry.clone());
                    new.insert(id);
                    self.tell(id, entry, now, is_stored);
                    continue;
                }
            };
            entry.rev = rev;
            if is_same {
                self.tell(id, entry, now, is_stored);
                continue;
            }
            if was_empty && !empty_thinking(&entry) {
                newly_visible.push(id);
            }
            if entry.simple || was_simple {
                simple.insert(entry.id.clone());
            }
            self.n += 1;
            entry.rev = self.n;
            match more {
                Some(text) => growth.push(Growth::new(&entry.id, entry.rev, rev, text)),
                None => entries.push(entry.clone()),
            }
            self.tell(id, entry, now, is_stored);
        }
        let mut gone: Vec<(String, u64)> = match only_words {
            true => {
                let gone = live.difference(&named).copied();
                gone.filter_map(|id| Some((self.name(id)?, id))).collect()
            }
            false => {
                let whole = self.whole.iter().filter(|(id, _)| !named.contains(id));
                let whole = whole.map(|(id, entry)| (entry.id.clone(), *id));
                let lost = std::mem::take(&mut self.lost).into_iter();
                let lost = lost.filter(|id| !named.contains(id));
                let lost = lost.filter_map(|id| Some((self.told.get(&id)?.id(), id)));
                whole.chain(lost).collect()
            }
        };
        gone.sort();
        self.only_words = true;
        new.extend(newly_visible);
        let gone_ids = gone.iter().map(|(_, id)| *id).collect();
        self.watch_steadiness(&new, &gone_ids, &live);
        let oldest = self.oldest().filter(|_| !self.from_start).map(first_place);
        let oldest = oldest.map(|oldest| Place::from(oldest.as_str()));
        for (name, id) in gone {
            let told = self.told.remove(&id);
            let told = told.map(|drawn| (drawn.place, drawn.kind, drawn.simple));
            let whole = self.whole.remove(&id);
            let whole = whole.map(|it| (it.place.as_str().into(), it.kind, it.simple));
            let Some((place, kind, was_simple)) = told.or(whole) else {
                continue;
            };
            self.places.remove(&id);
            // One that was let go to save memory is still in the chat.
            if oldest.as_ref().is_some_and(|oldest| place < *oldest) {
                continue;
            }
            self.n += 1;
            if was_simple {
                simple.insert(name.clone());
            }
            let mut entry = Entry::new(&name, kind);
            entry.rev = self.n;
            entry.state = State::Withdrawn;
            entry.simple = was_simple;
            entries.push(entry);
            self.withdrawn.push_back((self.n, name, was_simple));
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

    /// Keeps the entry as it was told now.
    fn tell(&mut self, id: u64, entry: Entry, print: u64, is_stored: bool) {
        self.places.remove(&id);
        if !is_stored {
            self.told.remove(&id);
            self.whole.insert(id, entry);
            return;
        }
        self.whole.remove(&id);
        let held = entry.ordinal.and_then(|at| self.messages.get(&at));
        let drawn = Drawn::new(&entry, print, held.map(|held| &held.mid));
        self.told.insert(id, drawn);
    }

    /// The name of an entry that was told.
    fn name(&self, id: u64) -> Option<String> {
        let whole = self.whole.get(&id).map(|entry| entry.id.clone());
        whole.or_else(|| self.told.get(&id).map(Drawn::id))
    }

    /// Where an entry that was told stands.
    fn place(&self, id: u64) -> Option<Place> {
        let told = self.told.get(&id).map(|drawn| drawn.place.clone());
        told.or_else(|| Some(self.whole.get(&id)?.place.as_str().into()))
            .or_else(|| self.places.get(&id).cloned())
    }

    /// What didn't stay as it should have, once.
    pub fn unsteady(&mut self) -> Vec<Unsteady> {
        std::mem::take(&mut self.unsteady)
    }

    /// Notes the entries in `new` that came in above one that was there, and
    /// those in `gone` that were `live` and seem to go on under another name.
    fn watch_steadiness(&mut self, new: &HashSet<u64>, gone: &HashSet<u64>, live: &HashSet<u64>) {
        if new.is_empty() {
            return;
        }
        struct Stands {
            id: u64,
            place: Place,
            kind: Kind,
            state: State,
        }
        // Encrypted thinking can be announced without a single word. The
        // stored entry still has a place, but no app draws a row for it.
        let told = self.told.iter().filter(|(_, drawn)| !drawn.is_empty);
        let told = told.map(|(id, drawn)| Stands {
            id: *id,
            place: drawn.place.clone(),
            kind: drawn.kind,
            state: drawn.state,
        });
        let whole = self
            .whole
            .iter()
            .filter(|(_, entry)| !empty_thinking(entry));
        let whole = whole.map(|(id, entry)| Stands {
            id: *id,
            place: entry.place.as_str().into(),
            kind: entry.kind,
            state: entry.state,
        });
        let (came, was): (Vec<Stands>, Vec<Stands>) = told
            .chain(whole)
            .filter(|entry| !entry.place.is_below())
            .partition(|entry| new.contains(&entry.id));
        let stayed = was.iter().filter(|entry| !gone.contains(&entry.id));
        let lowest = stayed.map(|entry| &entry.place).max();
        let above = came
            .iter()
            .filter(|entry| lowest.is_some_and(|lowest| entry.place < *lowest))
            .map(|entry| ("came in above another", entry));
        let is_written = |kind: Kind| {
            matches!(
                kind,
                Kind::Passage | Kind::Thinking | Kind::Call | Kind::Say
            )
        };
        let renamed = was
            .iter()
            .filter(|entry| gone.contains(&entry.id) && live.contains(&entry.id))
            .filter(|entry| is_written(entry.kind) && entry.state != State::Stopped)
            .filter(|entry| came.iter().any(|came| came.kind == entry.kind))
            .map(|entry| ("came back under another name", entry));
        let found = above.chain(renamed).filter_map(|(what, entry)| {
            Some(Unsteady {
                what,
                id: self.name(entry.id)?,
                kind: entry.kind,
            })
        });
        let found: Vec<_> = found.collect();
        self.unsteady.extend(found);
    }

    /// Whether the list that was told last is the one that working out
    /// everything gives, whatever was left out for speed.
    #[cfg(test)]
    fn is_whole(&mut self) -> bool {
        self.only_words = false;
        for held in self.messages.values_mut() {
            if let Some(settled) = held.settled.take() {
                self.lost.extend(settled.ids);
            }
        }
        self.change().is_none()
    }

    /// A notice that rode a call's result can become known late, when more of
    /// the step is on screen. Then it stands below that. `new` are the entries
    /// that come in together with it.
    fn stand_below(&self, entry: &mut Entry, new: &HashSet<u64>) {
        if !entry.id.starts_with("rode/") || self.place(print(&entry.id)).is_some() {
            return;
        }
        let own = Place::from(entry.place.as_str());
        let step = own.message();
        let told = self.told.iter().filter(|(id, _)| !new.contains(id));
        let told = told.map(|(_, drawn)| &drawn.place);
        let told = told.filter(|place| place.message() == step).cloned();
        let whole = self.whole.iter().filter(|(id, _)| !new.contains(id));
        let whole = whole.map(|(_, entry)| Place::from(entry.place.as_str()));
        let below = told.chain(whole.filter(|place| place.message() == step));
        let below = below.filter(|place| *place > own).max();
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
        let id = print(&entry.id);
        let Some(place) = self.place(id).map(|place| place.to_string()) else {
            return;
        };
        if place.starts_with('~') {
            return;
        }
        if place != entry.place && !entry.id.starts_with("rode/") {
            // Another device that opens the chat later sees it elsewhere.
            let told = self.told.get(&id).map(|drawn| Some(drawn.ordinal));
            let told = told.or_else(|| self.whole.get(&id).map(|told| told.ordinal));
            if told.is_some_and(|told| told != entry.ordinal) {
                self.unsteady.push(Unsteady {
                    what: "was stored at another place",
                    id: entry.id.clone(),
                    kind: entry.kind,
                });
            }
        }
        entry.place = place;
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
                let told = self.told.values().filter(|drawn| drawn.rev > n);
                if told.clone().count() > MOST_ENTRIES {
                    return None;
                }
                answer.entries = told.filter_map(|drawn| self.entry(drawn)).collect();
                let whole = self.whole.values();
                let whole = whole.filter(|entry| entry.rev > n || always(entry));
                answer.entries.extend(whole.cloned());
                answer.entries.sort_by_key(|entry| entry.rev);
                for (rev, id, simple) in &self.withdrawn {
                    if *rev > n && self.name(print(id)).is_none() {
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
        let before_place = before.map(Place::from);
        let is_above = |row: &Shown| {
            before_place
                .as_ref()
                .is_none_or(|before| row.place < *before)
        };
        let rows = self.rows(view, is_above);
        let boundary = self
            .sealed_through()
            .is_some_and(|last| last.checked_add(1) == self.oldest());
        let start = match self.from_start || boundary {
            true => None,
            false => Some(self.oldest().map(first_place).unwrap_or_default()),
        };
        cut(self, view, &rows, start, before, count)
    }

    /// Everything that was told and that this view shows, in order.
    fn rows(&self, view: View, picks: impl Fn(&Shown) -> bool) -> Vec<Shown<'_>> {
        let told = self.told.values().map(Shown::stored);
        let whole = self.whole.values().map(Shown::whole);
        let shown = told.chain(whole);
        let shown = shown.filter(|row| view == View::Full || row.simple);
        sorted(shown.filter(picks).collect())
    }

    /// How many messages `missing` more entries of this view probably lie in,
    /// going by how many of them the messages held here brought.
    pub fn reach(&self, view: View, missing: usize) -> u64 {
        let shown = |drawn: &&Drawn| view == View::Full || drawn.simple;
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
        let after_place = Place::from(after);
        let rows = self.rows(view, |row| row.place >= after_place);
        Some(cut_below(self, view, &rows, after, None, count))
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
        cut_below(self, view, &shown(view, below), after, end, count)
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
        let id = print(name);
        let mut rows = self.rows(view, |row| !row.place.is_below());
        let named = self
            .told
            .get(&id)
            .filter(|drawn| view != View::Full && !drawn.simple);
        if let Some(drawn) = named {
            // It is looked for, so it is shown in this view, too.
            rows.push(Shown::stored(drawn));
            rows = sorted(rows);
        }
        let mid = |drawn: &Drawn| Some(&*self.messages.get(&drawn.ordinal)?.mid);
        let at = rows.iter().position(|row| match row.entry {
            Of::Stored(drawn) => drawn.is_named(id) || mid(drawn) == Some(name),
            Of::Whole(entry) => entry.id == name || entry.message.as_deref() == Some(name),
        })?;
        let start = (!self.from_start).then(|| self.oldest().map(first_place).unwrap_or_default());
        let mut answer = cut_around(self, view, &rows, at, start, None, count);
        if answer.stretches.iter().any(|one| one.before.is_none()) {
            // Up to the chat's end, so with what stands there.
            let end = self.whole.values().filter(|entry| {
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
        let rows: Vec<Shown> = shown.into_iter().map(Shown::whole).collect();
        cut_around(self, view, &rows, at, start, end, count)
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
        cut(self, view, &shown(view, above), start, Some(before), count)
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
            let name = print(id);
            let told = self.told.get(&name).and_then(|drawn| self.entry(drawn));
            if let Some(entry) = told.or_else(|| self.whole.get(&name).cloned()) {
                add_fitting(&mut answer, [entry]);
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

/// Something that was told, as a page looks at it before it is made.
struct Shown<'a> {
    place: Place,
    simple: bool,
    /// The print of its turn.
    turn: u64,
    entry: Of<'a>,
}

enum Of<'a> {
    Stored(&'a Drawn),
    Whole(&'a Entry),
}

impl<'a> Shown<'a> {
    fn stored(drawn: &'a Drawn) -> Self {
        Self {
            place: drawn.place.clone(),
            simple: drawn.simple,
            turn: drawn.turn,
            entry: Of::Stored(drawn),
        }
    }

    fn whole(entry: &'a Entry) -> Self {
        Self {
            place: entry.place.as_str().into(),
            simple: entry.simple,
            turn: turn_print(entry.turn.as_deref()),
            entry: Of::Whole(entry),
        }
    }

    fn id(&self) -> String {
        match self.entry {
            Of::Stored(drawn) => drawn.id(),
            Of::Whole(entry) => entry.id.clone(),
        }
    }
}

fn sorted(mut rows: Vec<Shown>) -> Vec<Shown> {
    rows.sort_by(|a, b| (a.place.cmp(&b.place)).then_with(|| a.id().cmp(&b.id())));
    rows
}

/// Those of sorted entries that this view shows.
fn shown<'a>(view: View, entries: impl Iterator<Item = &'a Entry>) -> Vec<Shown<'a>> {
    let shown = entries.filter(|entry| view == View::Full || entry.simple);
    shown.map(Shown::whole).collect()
}

/// Makes the entries of a page. Those of one message stand together, so it is
/// unpacked once.
struct Making<'a> {
    list: &'a ChatList,
    message: Option<(u64, Vec<Entry>)>,
}

impl<'a> Making<'a> {
    fn new(list: &'a ChatList) -> Self {
        Self {
            list,
            message: None,
        }
    }

    /// The entry with its size, or `None` when its message is gone.
    fn make(&mut self, row: &Shown) -> Option<(Entry, usize)> {
        let entry = match row.entry {
            Of::Whole(entry) => entry.clone(),
            Of::Stored(drawn) => {
                if self
                    .message
                    .as_ref()
                    .is_none_or(|(at, _)| *at != drawn.ordinal)
                {
                    let held = self.list.messages.get(&drawn.ordinal)?;
                    let message = held.message(&self.list.packer)?;
                    let entries = self.list.message_entries(&message);
                    self.message = Some((drawn.ordinal, entries));
                }
                let (_, entries) = self.message.as_ref()?;
                ChatList::as_told(drawn, entries)?
            }
        };
        let size = size(&entry);
        Some((entry, size))
    }
}

/// Cuts sorted entries from the place `after` on to `count` and to the bytes
/// of one answer. They go up to `end`, or to the chat's end.
fn cut_below(
    list: &ChatList,
    view: View,
    rows: &[Shown],
    after: &str,
    end: Option<String>,
    count: usize,
) -> Answer {
    let count = count.clamp(1, MOST_ENTRIES);
    let mut answer = list.answer(view);
    let mut making = Making::new(list);
    let mut bytes = 0;
    let mut before = end;
    for (at, row) in rows.iter().enumerate() {
        let placed = !row.place.is_below();
        let is_full = placed && at > 0 && at >= count;
        let made = match is_full {
            true => None,
            false => making.make(row),
        };
        bytes += made.as_ref().map_or(0, |(_, size)| *size);
        if is_full || placed && at > 0 && bytes > MOST_BYTES {
            before = Some(row.place.to_string());
            break;
        }
        answer.entries.extend(made.map(|(entry, _)| entry));
    }
    answer.stretches = vec![Stretch::new(Some(after.to_owned()), before)];
    answer
}

/// Cuts sorted entries, held from `start` on, to a page that ends at `before`.
fn cut(
    list: &ChatList,
    view: View,
    rows: &[Shown],
    start: Option<String>,
    before: Option<&str>,
    count: usize,
) -> (Answer, bool) {
    let count = count.clamp(1, MOST_ENTRIES);
    let mut answer = list.answer(view);
    let mut making = Making::new(list);
    let mut bytes = 0;
    let mut from = rows.len();
    let mut counted = 0;
    while from > 0 {
        let row = &rows[from - 1];
        // The chat's state and the waiting messages always come.
        let placed = !row.place.is_below();
        if placed && counted >= count {
            break;
        }
        let made = making.make(row);
        bytes += made.as_ref().map_or(0, |(_, size)| *size);
        if placed && counted > 0 && bytes > MOST_BYTES {
            break;
        }
        counted += usize::from(placed);
        from -= 1;
        answer.entries.extend(made.map(|(entry, _)| entry));
    }
    answer.entries.reverse();
    let whole = from == 0;
    let begin = match whole {
        true => start.clone(),
        false => Some(rows[from].place.to_string()),
    };
    let mut stretch = Stretch::new(begin, before.map(str::to_owned));
    stretch.above = turn_above(rows, &answer.entries, from, start.is_some());
    answer.stretches = vec![stretch];
    (answer, whole && start.is_some() && counted < count)
}

/// How much of the turn that `rows[from]` belongs to, the first of `entries`,
/// stands above it. `more` says that entries stand above `rows` that aren't in
/// it.
fn turn_above(rows: &[Shown], entries: &[Entry], from: usize, more: bool) -> Option<Above> {
    let turn = entries.first()?.turn.clone()?;
    let of = rows.get(from)?.turn;
    let above = rows[..from].iter().filter(|row| row.turn == of).count();
    let goes_on = above == from && more;
    (above > 0 || goes_on).then(|| {
        let mut part = Above::default();
        part.turn = turn;
        part.entries = (!goes_on).then_some(above as u32);
        part
    })
}

/// Cuts sorted entries, held from `start` to `end`, to a page with `rows[at]`
/// in its middle, as far as they and the bytes of one answer go.
fn cut_around(
    list: &ChatList,
    view: View,
    rows: &[Shown],
    at: usize,
    start: Option<String>,
    end: Option<String>,
    count: usize,
) -> Answer {
    let count = count.clamp(1, MOST_ENTRIES);
    let (mut above, mut below) = (Making::new(list), Making::new(list));
    let (mut from, mut to) = (at, (at + 1).min(rows.len()));
    let mut bytes = 0;
    let mut entries = VecDeque::new();
    if let Some((entry, size)) = rows.get(at).and_then(|row| above.make(row)) {
        entries.push_back(entry);
        bytes = size;
    }
    let (mut up, mut down) = (true, true);
    while (up || down) && to - from < count {
        up = up && from > 0;
        if up {
            let made = above.make(&rows[from - 1]);
            let more = made.as_ref().map_or(0, |(_, size)| *size);
            up = bytes + more <= MOST_BYTES;
            if up {
                from -= 1;
                bytes += more;
                if let Some((entry, _)) = made {
                    entries.push_front(entry);
                }
            }
        }
        down = down && to < rows.len();
        if down && to - from < count {
            let made = below.make(&rows[to]);
            let more = made.as_ref().map_or(0, |(_, size)| *size);
            down = bytes + more <= MOST_BYTES;
            if down {
                to += 1;
                bytes += more;
                entries.extend(made.map(|(entry, _)| entry));
            }
        }
    }
    let more = start.is_some();
    let begin = match from {
        0 => start,
        from => Some(rows[from].place.to_string()),
    };
    let end = rows.get(to).map(|row| row.place.to_string()).or(end);
    let mut answer = list.answer(view);
    answer.entries = entries.into();
    let mut stretch = Stretch::new(begin, end);
    stretch.above = turn_above(rows, &answer.entries, from, more);
    answer.stretches = vec![stretch];
    answer
}

fn empty_thinking(entry: &Entry) -> bool {
    entry.kind == Kind::Thinking && entry.text().is_none_or(|text| text.trim_start().is_empty())
}

#[cfg(test)]
mod tests;
