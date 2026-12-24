//! For tests: a stand-in for Chat Views that holds one chat and speaks of it in
//! JSON, and an app that does what a [`Follow`] says and checks each of its
//! questions.

use super::{Ask, AskId, Event, Follow, Limits, Millis, Need, Of, Output, Screen, Target, What};
use crate::{Entry, Held, View};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(crate) struct Dice(u64);

impl Dice {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub(crate) fn below(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }

    pub(crate) fn once_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }
}

/// An entry as the service has it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Thing {
    pub(crate) id: String,
    pub(crate) kind: &'static str,
    /// A message that waits stands behind a tilde, below all others.
    pub(crate) place: String,
    pub(crate) state: &'static str,
    pub(crate) simple: bool,
    pub(crate) message: Option<String>,
    pub(crate) text: String,
    pub(crate) rev: u64,
}

/// Every entry has one here, so that a random world can look for any by it.
pub(crate) fn call_key(id: &str) -> String {
    format!("call-{id}")
}

impl Thing {
    fn wire(&self) -> Value {
        let mut entry = json!({
            "id": self.id, "rev": self.rev, "kind": self.kind, "place": self.place,
            "simple": self.simple, "state": self.state, "content": { "text": self.text, "callKey": call_key(&self.id) },
        });
        if let Some(message) = &self.message {
            entry["message"] = message.as_str().into();
        }
        entry
    }

    pub(crate) fn is_in(&self, view: View) -> bool {
        view == View::Full || self.simple
    }

    fn waits(&self) -> bool {
        self.place.starts_with('~')
    }

    /// Whether `entry` says the same, whatever its version.
    pub(crate) fn is(&self, entry: &Entry) -> bool {
        self.id == entry.id
            && self.place == entry.place
            && self.simple == entry.simple
            && self.text == entry.text().unwrap_or_default()
    }
}

fn gone(id: &str, rev: u64) -> Value {
    json!({ "id": id, "rev": rev, "kind": "other", "state": "withdrawn" })
}

/// What one moment has changed.
#[derive(Default)]
pub(crate) struct Moment {
    /// By name, and whether the Simple view has to hear of it.
    changed: BTreeMap<String, bool>,
    /// The version the words were added to, and the words.
    grown: BTreeMap<String, (u64, String)>,
}

pub(crate) struct Service {
    pub(crate) log: String,
    logs: u32,
    pub(crate) n: u64,
    /// By place.
    things: BTreeMap<String, Thing>,
    places: HashMap<String, String>,
    gone: HashMap<String, u64>,
    /// Which name changed at which number.
    changes: BTreeMap<u64, String>,
    /// Since which number it knows what has changed.
    remembers: u64,
    next: u64,
    pub(crate) chat: String,
    chat_rev: u64,
}

impl Service {
    /// A chat of so many passages. Three of them make a stored message, and the
    /// last of the three is in the Simple view. They are called `e1`, `e2` and
    /// so on, the messages `m0`, `m1`.
    pub(crate) fn with(entries: u64) -> Self {
        let mut service = Self {
            log: "log 1".into(),
            logs: 1,
            n: 0,
            things: BTreeMap::new(),
            places: HashMap::new(),
            gone: HashMap::new(),
            changes: BTreeMap::new(),
            remembers: 0,
            next: 0,
            chat: "quiet".into(),
            chat_rev: 0,
        };
        for _ in 0..entries {
            service.adds("passage", "settled");
        }
        service.chat_rev = service.n;
        service
    }

    pub(crate) fn adds(&mut self, kind: &'static str, state: &'static str) -> Moment {
        self.next += 1;
        let id = format!("e{}", self.next);
        self.set(Thing {
            id: id.clone(),
            kind,
            place: self.next_place(),
            state,
            simple: self.next.is_multiple_of(3),
            message: Some(format!("m{}", (self.next - 1) / 3)),
            text: "a".into(),
            rev: 0,
        });
        Moment {
            changed: BTreeMap::from([(id, self.next.is_multiple_of(3))]),
            ..Moment::default()
        }
    }

    /// Places have one letter more under each new log.
    fn next_place(&self) -> String {
        let more = "1".repeat(self.logs as usize - 1);
        format!("{:08}{more}", self.next * 10)
    }

    fn set(&mut self, mut thing: Thing) {
        self.n += 1;
        thing.rev = self.n;
        self.changes.insert(self.n, thing.id.clone());
        if let Some(place) = self.places.insert(thing.id.clone(), thing.place.clone()) {
            self.things.remove(&place);
        }
        self.things.insert(thing.place.clone(), thing);
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Thing> {
        self.things.get(self.places.get(id)?)
    }

    /// The first entry with this name, or of the message with this name.
    pub(crate) fn find(&self, name: &str) -> Option<&Thing> {
        let is_its = |thing: &&Thing| thing.message.as_deref() == Some(name);
        self.get(name).or_else(|| self.things.values().find(is_its))
    }

    pub(crate) fn finds(&self, target: &Target) -> Option<&Thing> {
        match target {
            Target::Entry(name) | Target::Message(name) => self.find(name),
            Target::Call(key) => self
                .things
                .values()
                .find(|thing| call_key(&thing.id) == *key),
        }
    }

    pub(crate) fn seen(&self, view: View) -> Vec<&Thing> {
        let things = self.things.values();
        things.filter(|thing| thing.is_in(view)).collect()
    }

    pub(crate) fn withdraws(&mut self, id: &str) -> Moment {
        let mut moment = Moment::default();
        let thing = self.places.remove(id);
        if let Some(thing) = thing.and_then(|place| self.things.remove(&place)) {
            self.n += 1;
            self.changes.insert(self.n, id.to_owned());
            self.gone.insert(id.to_owned(), self.n);
            moment.changed.insert(id.to_owned(), thing.simple);
        }
        moment
    }

    /// More words for the entry with this name.
    pub(crate) fn writes(&mut self, id: &str, words: &str) -> Moment {
        let mut moment = Moment::default();
        if let Some(mut thing) = self.get(id).cloned() {
            thing.text.push_str(words);
            moment
                .grown
                .insert(id.to_owned(), (thing.rev, words.to_owned()));
            self.set(thing);
        }
        moment
    }

    /// Something happens in the chat.
    pub(crate) fn lives(&mut self, dice: &mut Dice) -> Moment {
        // Mostly at the end, now and then far above.
        let one = self.any(dice, 4);
        match (dice.below(16), one) {
            (0..=3, _) | (_, None) => {
                let (kind, state) = [("passage", "writing"), ("call", "running")][dice.below(2)];
                self.adds(kind, state)
            }
            (4..=8, Some(one)) if one.state == "writing" => self.writes(&one.id, "b"),
            (4..=8, Some(mut one)) if !one.waits() => {
                one.state = "settled";
                one.text.push('.');
                self.is_now(one)
            }
            (9, Some(mut one)) => {
                one.simple = !one.simple;
                one.text.push('s');
                let mut moment = self.is_now(one);
                moment
                    .changed
                    .values_mut()
                    .for_each(|simple| *simple = true);
                moment
            }
            (10, Some(one)) => self.withdraws(&one.id),
            (11, Some(mut one)) if one.kind != "person" => {
                one.kind = "call";
                one.text = "another attempt".into();
                self.is_now(one)
            }
            (12 | 13, _) => {
                self.next += 1;
                self.is_now(Thing {
                    id: format!("p{}", self.next),
                    kind: "person",
                    place: format!("~{:08}", self.next),
                    state: "waiting",
                    simple: true,
                    message: None,
                    text: "please".into(),
                    rev: 0,
                })
            }
            _ => {
                let mut waiting = self.things.range("~".to_owned()..);
                let Some(mut first) = waiting.next().map(|(_, thing)| thing.clone()) else {
                    self.chat.push('.');
                    self.n += 1;
                    self.chat_rev = self.n;
                    return Moment::default();
                };
                self.next += 1;
                first.place = self.next_place();
                first.state = "settled";
                first.message = Some(first.id.clone());
                self.is_now(first)
            }
        }
    }

    fn is_now(&mut self, thing: Thing) -> Moment {
        let changed = BTreeMap::from([(thing.id.clone(), thing.simple)]);
        self.set(thing);
        Moment {
            changed,
            ..Moment::default()
        }
    }

    /// One of the entries, mostly one of the `last` ones.
    pub(crate) fn any(&self, dice: &mut Dice, last: usize) -> Option<Thing> {
        let reach = match dice.once_in(4) {
            true => self.things.len().min(300),
            false => self.things.len().min(last),
        };
        let mut things = self.things.values().rev();
        things.nth(dice.below(reach)).cloned()
    }

    /// Chat Views starts anew: its numbers go on far above, and what happened
    /// before is forgotten.
    pub(crate) fn starts_anew(&mut self) {
        self.n += 1_000;
        self.remembers = self.n;
        self.chat_rev = self.n;
        self.gone.clear();
        self.changes.clear();
        for thing in self.things.values_mut() {
            thing.rev = self.n;
        }
    }

    /// The chat has moved. The numbers begin anew, all places are others, and
    /// some entries have another name. `drops` of the newest ones are gone.
    pub(crate) fn moves(&mut self, drops: usize, renames: bool) {
        self.logs += 1;
        self.log = format!("log {}", self.logs);
        self.n = 0;
        self.remembers = 0;
        self.gone.clear();
        self.changes.clear();
        self.places.clear();
        let mut things: Vec<Thing> = std::mem::take(&mut self.things).into_values().collect();
        things.truncate(things.len().saturating_sub(drops));
        for (at, mut thing) in things.into_iter().enumerate() {
            if !thing.waits() {
                thing.place.push('1');
                if renames && at % 2 == 0 {
                    thing.id.push('\'');
                }
            }
            self.set(thing);
        }
        self.chat_rev = self.n;
    }

    /* --------------------------------------------------------- what it says */

    fn answer(&self, view: View) -> Value {
        json!({ "log": self.log, "asOf": self.n, "atMs": 0, "view": view, "entries": [] })
    }

    fn chat(&self) -> Value {
        json!({
            "id": "chat", "rev": self.chat_rev, "kind": "chat", "place": "~~", "simple": true,
            "content": { "text": self.chat },
        })
    }

    /// `up` entries before `place`, and `down` from there on. No place is the
    /// chat's end.
    fn part(&self, view: View, place: Option<&str>, up: usize, down: usize) -> Value {
        let end = place.unwrap_or("~~");
        let above = self.things.range(..end.to_owned()).rev();
        let mut above = above.map(|(_, it)| it).filter(|it| it.is_in(view));
        let mut entries: Vec<&Thing> = above.by_ref().take(up).collect();
        entries.reverse();
        let is_start = above.next().is_none();
        let below = self.things.range(end.to_owned()..);
        let mut below = below.map(|(_, it)| it).filter(|it| it.is_in(view));
        entries.extend(below.by_ref().take(down));
        let mut stretch = json!({});
        if !is_start {
            // One that was asked for from a place on begins there, whether or not
            // an entry still does.
            let first = entries.first().filter(|_| up > 0);
            stretch["from"] = first.map_or(end, |thing| &thing.place).into();
        }
        let next = below.next();
        let mut answer = self.answer(view);
        let mut entries: Vec<Value> = entries.into_iter().map(Thing::wire).collect();
        match (place, next) {
            (Some(place), _) if down == 0 => stretch["before"] = place.into(),
            (_, Some(next)) => stretch["before"] = next.place.as_str().into(),
            (_, None) => entries.push(self.chat()),
        }
        answer["stretches"] = json!([stretch]);
        answer["entries"] = entries.into();
        answer
    }

    /// The answer to a question.
    pub(crate) fn says(&self, what: &What) -> Value {
        match what {
            What::Watch {
                view,
                entries,
                after,
            } => self.opens(*view, *entries as usize, after.as_ref()),
            What::Read { view, entries, of } => {
                let count = *entries as usize;
                match of {
                    Of::Before(place) => self.part(*view, Some(place), count, 0),
                    Of::From(place) => self.part(*view, Some(place), 0, count),
                    Of::Around(target) => {
                        let Some(thing) = self.finds(target) else {
                            let (Target::Entry(name) | Target::Message(name) | Target::Call(name)) =
                                target;
                            let mut answer = self.answer(*view);
                            match self.gone.get(name) {
                                Some(rev) => answer["entries"] = json!([gone(name, *rev)]),
                                None => answer["neverSeen"] = json!([name]),
                            }
                            return answer;
                        };
                        let up = count / 2;
                        self.part(*view, Some(&thing.place), up, (count - up).max(1))
                    }
                    Of::Entries(ids) => {
                        let (mut entries, mut never) = (Vec::new(), Vec::new());
                        for id in ids {
                            match (self.get(id), self.gone.get(id)) {
                                (Some(thing), _) => entries.push(thing.wire()),
                                (_, Some(rev)) => entries.push(gone(id, *rev)),
                                _ => never.push(id.as_str()),
                            }
                        }
                        let mut answer = self.answer(*view);
                        answer["entries"] = entries.into();
                        answer["neverSeen"] = never.into();
                        answer
                    }
                }
            }
        }
    }

    fn opens(&self, view: View, count: usize, after: Option<&(String, u64)>) -> Value {
        let known = after.filter(|(log, n)| *log == self.log && *n >= self.remembers);
        let Some((_, n)) = known.filter(|(_, n)| *n <= self.n) else {
            return self.part(view, None, count, 0);
        };
        let changed = self.changes.range(n + 1..).map(|(_, id)| id.as_str());
        let changed: BTreeSet<&str> = changed.collect();
        if changed.len() > 60 {
            return self.part(view, None, count, 0);
        }
        let mut answer = self.answer(view);
        answer["after"] = (*n).into();
        let entries = changed.into_iter().filter_map(|id| match self.get(id) {
            Some(thing) => Some(thing.wire()),
            None => Some(gone(id, *self.gone.get(id)?)),
        });
        answer["entries"] = entries.chain([self.chat()]).collect();
        answer
    }

    /// What a watch says after `moment`. One of the Simple view leaves out what
    /// that view doesn't show.
    pub(crate) fn tells(&self, view: View, after: u64, moment: &Moment) -> Value {
        let mut answer = self.answer(view);
        answer["after"] = after.into();
        let changed = moment.changed.iter();
        let changed = changed.filter(|(_, simple)| view == View::Full || **simple);
        let entries = changed.map(|(id, _)| match self.get(id) {
            Some(thing) => thing.wire(),
            None => gone(id, self.gone.get(id).copied().unwrap_or(self.n)),
        });
        let chat = (self.chat_rev > after).then(|| self.chat());
        answer["entries"] = entries.chain(chat).collect();
        let grown = moment.grown.iter().filter_map(|(id, (onto, words))| {
            let thing = self.get(id).filter(|thing| thing.is_in(view))?;
            Some(json!({ "id": id, "rev": thing.rev, "onto": onto, "text": words }))
        });
        answer["growth"] = grown.collect();
        answer
    }
}

pub(crate) fn bytes(answer: &Value) -> Vec<u8> {
    answer.to_string().into_bytes()
}

/// An app that does what a [`Follow`] says, and holds each of its questions
/// against the rules.
pub(crate) struct App {
    pub(crate) follow: Follow,
    pub(crate) now: Millis,
    pub(crate) wake_at: Option<Millis>,
    pub(crate) watch: Option<Ask>,
    /// The watch has sent its opening.
    pub(crate) stands: bool,
    /// What was asked for and isn't answered.
    pub(crate) reads: Vec<Ask>,
    /// Everything that was ever asked for.
    pub(crate) asked: Vec<Ask>,
    names: HashSet<AskId>,
    screens: BTreeSet<Screen>,
    may_ask: [bool; 2],
}

impl App {
    pub(crate) fn new(kept: Option<&[u8]>, limits: Limits) -> Self {
        Self {
            follow: Follow::new(kept.and_then(Held::from_kept), limits),
            now: 0,
            wake_at: None,
            watch: None,
            stands: false,
            reads: Vec::new(),
            asked: Vec::new(),
            names: HashSet::new(),
            screens: BTreeSet::new(),
            may_ask: [false, true],
        }
    }

    pub(crate) fn give(&mut self, event: Event) -> Output {
        match &event {
            Event::Shows(screen, _) => {
                self.screens.insert(*screen);
            }
            Event::Leaves(screen) => {
                self.screens.remove(screen);
            }
            Event::Watch(may) => self.may_ask[0] = *may,
            Event::Connection(there) => self.may_ask[1] = *there,
            Event::Answer(id, _) => self.reads.retain(|ask| ask.id != *id),
            Event::Ended(id, _) if self.watches(*id) => self.watch = None,
            Event::Notice(id, _) if self.watches(*id) => self.stands = true,
            _ => {}
        }
        let out = self.follow.handle(event, self.now);
        for id in &out.drop {
            assert!(self.names.contains(id), "it drops what it never asked for");
            self.reads.retain(|ask| ask.id != *id);
            if self.watches(*id) {
                self.watch = None;
            }
        }
        assert!(self.follow.refused().is_none() || out.asks.is_empty());
        assert!(out.asks.is_sorted_by_key(|ask| ask.need));
        for ask in &out.asks {
            assert!(self.names.insert(ask.id), "a name was used twice");
            assert_eq!(self.may_ask, [true, true], "it asks although it may not");
            self.asked.push(ask.clone());
            let What::Read { view, entries, of } = &ask.what else {
                assert!(self.watch.is_none(), "there are two watches");
                let nobody = self.screens.is_empty();
                assert_eq!(ask.need == Need::Later, nobody);
                self.watch = Some(ask.clone());
                self.stands = false;
                continue;
            };
            assert!(!self.screens.is_empty(), "it reads for nobody: {ask:?}");
            assert!(
                self.watch.is_some() && self.stands,
                "it reads without a watch"
            );
            assert!((1..=200).contains(entries), "{ask:?}");
            for other in &self.reads {
                let What::Read {
                    view: its_view,
                    of: its,
                    ..
                } = &other.what
                else {
                    continue;
                };
                assert!((its_view, its) != (view, of), "{ask:?} is asked twice");
            }
            self.reads.push(ask.clone());
        }
        self.wake_at = out.wake_at;
        out
    }

    fn watches(&self, id: AskId) -> bool {
        self.watch.as_ref().is_some_and(|ask| ask.id == id)
    }

    /// The names of what can be drawn, with a dash where something is missing.
    pub(crate) fn drawn(&self, view: View) -> String {
        let mut drawn = Vec::new();
        for (at, run) in self.follow.held().runs(view).into_iter().enumerate() {
            if at > 0 {
                drawn.push("-".to_owned());
            }
            let ids = run.entries.iter().map(|entry| entry.id.clone());
            drawn.extend(ids);
        }
        drawn.join(" ")
    }
}
