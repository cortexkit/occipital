//! A computer, a bad network and a phone, at random.
//!
//! The computer has a chat and speaks of it in JSON, as Chat Views does. The phone holds what the rule makes of that, and
//! draws after each answer. The network loses a connection with everything that was on it, answers reads late and in any
//! order. Android stops the app for hours without telling it. The person scrolls, jumps to a hit, looks at another view, and
//! leaves the chat for a week. Chat Views starts anew and forgets what was withdrawn, a turn is undone, the chat moves to
//! another computer.
//!
//! **Each drawing on the way has to be true,** not only the last one. What that means stands at [`Phone::is_true`].
//!
//! `WORLD_CASES=20000 cargo test --release --test world` plays more of them, `WORLD_CASE=17` one again.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use occipital_chat_list::{
    Answer, Change, Drawn, Entry, Held, Kind, Line, State, Stretch, Taken, View,
};
use serde_json::{json, Value};

/// `WORLD_LOUD=1 WORLD_CASE=17` tells the story of one chat.
fn loud(what: impl FnOnce() -> String) {
    if std::env::var_os("WORLD_LOUD").is_some() {
        eprintln!("{}", what());
    }
}

struct Dice(u64);

impl Dice {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn below(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }

    fn once_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }
}

/* ------------------------------------------------------------ the computer */

/// An entry as the computer has it.
#[derive(Clone, Debug, PartialEq)]
struct Thing {
    id: String,
    kind: &'static str,
    /// A message that waits stands behind a tilde, below everything that has a place.
    place: String,
    state: &'static str,
    simple: bool,
    text: String,
}

impl Thing {
    fn wire(&self, rev: u64) -> Value {
        let mut entry = json!({
            "id": self.id, "rev": rev, "kind": self.kind, "place": self.place, "content": { "text": self.text },
        });
        if self.state != "settled" {
            entry["state"] = self.state.into();
        }
        if self.simple {
            entry["simple"] = true.into();
        }
        entry
    }

    fn is_in(&self, view: View) -> bool {
        view == View::Full || self.simple
    }

    fn waits(&self) -> bool {
        self.place.starts_with('~')
    }
}

/// Everything that a thing ever was: from this number on, and `None` when it was gone.
type History = Vec<(u64, Option<Thing>)>;

/// The chat under one name of its log. An old one stays, because a phone may still hold it.
#[derive(Clone, Default)]
struct Log {
    n: u64,
    things: BTreeMap<String, History>,
}

impl Log {
    fn now(&self) -> Vec<(u64, &Thing)> {
        let last = self.things.values().filter_map(|history| history.last());
        let mut now: Vec<_> = last
            .filter_map(|(rev, thing)| Some((*rev, thing.as_ref()?)))
            .collect();
        now.sort_by(|a, b| a.1.place.cmp(&b.1.place));
        now
    }

    /// What the thing was in the version with this number, and until when.
    fn version(&self, id: &str, rev: u64) -> Option<(&Thing, u64)> {
        let history = self.things.get(id)?;
        let at = history.iter().position(|(from, _)| *from == rev)?;
        let until = history.get(at + 1).map_or(u64::MAX, |(from, _)| *from);
        Some((history[at].1.as_ref()?, until))
    }
}

/// What one moment has changed.
#[derive(Default)]
struct Moment {
    changed: BTreeSet<String>,
    /// Words that were only added: the version that they were added to, and the words.
    grown: HashMap<String, (u64, String)>,
}

struct Computer {
    name: String,
    logs: HashMap<String, Log>,
    names: u32,
    next: u64,
    /// Since which number it knows what was withdrawn.
    remembers: u64,
}

fn place(at: u64) -> String {
    format!("{at:08}.0")
}

impl Computer {
    fn new(dice: &mut Dice) -> Self {
        let mut computer = Self {
            name: "log 1".into(),
            logs: HashMap::from([("log 1".into(), Log::default())]),
            names: 1,
            next: 0,
            remembers: 0,
        };
        computer.set(Thing {
            id: "chat".into(),
            kind: "chat",
            place: "~~".into(),
            state: "settled",
            simple: true,
            text: "quiet".into(),
        });
        for _ in 0..dice.below(50) {
            computer.lives(dice);
        }
        computer
    }

    fn log(&self) -> &Log {
        &self.logs[&self.name]
    }

    fn change(&mut self, id: &str, thing: Option<Thing>) {
        let log = self.logs.get_mut(&self.name).expect("it's there");
        log.n += 1;
        let history = log.things.entry(id.to_owned()).or_default();
        history.push((log.n, thing));
    }

    fn set(&mut self, thing: Thing) {
        self.change(&thing.id.clone(), Some(thing));
    }

    fn begins(&mut self, kind: &'static str, state: &'static str, simple: bool) -> Thing {
        self.next += 1;
        Thing {
            id: format!("{kind} {}", self.next),
            kind,
            place: place(self.next * 10),
            state,
            simple,
            text: "a".into(),
        }
    }

    /// One moment in the life of a chat. What happens in it comes in one notice.
    fn lives(&mut self, dice: &mut Dice) -> Moment {
        let mut moment = Moment::default();
        for _ in 0..1 + dice.below(3) {
            self.does_one_thing(dice, &mut moment);
        }
        if dice.once_in(4) {
            let (_, chat) = self.find("chat").expect("it's always there");
            let text = format!("state {}", self.log().n);
            self.set(Thing { text, ..chat });
            moment.changed.insert("chat".into());
        }
        moment
    }

    fn find(&self, id: &str) -> Option<(u64, Thing)> {
        let (rev, thing) = self.log().things.get(id)?.last()?;
        Some((*rev, thing.clone()?))
    }

    fn does_one_thing(&mut self, dice: &mut Dice, moment: &mut Moment) {
        let all: Vec<Thing> = (self.log().now().iter())
            .map(|(_, thing)| (*thing).clone())
            .filter(|thing| thing.kind != "chat")
            .collect();
        let placed: Vec<&Thing> = all.iter().filter(|thing| !thing.waits()).collect();
        let waiting: Vec<&Thing> = all.iter().filter(|thing| thing.waits()).collect();
        // Mostly something at the end, now and then something from hours ago: a command that ends late.
        let one = (!placed.is_empty()).then(|| {
            let reach = if dice.once_in(4) {
                placed.len()
            } else {
                placed.len().min(4)
            };
            let back = dice.below(reach);
            placed[placed.len() - 1 - back].clone()
        });
        match (dice.below(16), one) {
            (0..=3, _) | (_, None) => {
                let (kind, state) = [
                    ("passage", "writing"),
                    ("thinking", "writing"),
                    ("call", "running"),
                ][dice.below(3)];
                let simple = kind == "passage" && dice.once_in(2);
                let thing = self.begins(kind, state, simple);
                moment.changed.insert(thing.id.clone());
                self.set(thing);
            }
            (4..=7, Some(mut one)) if one.state == "writing" => {
                let (rev, _) = self.find(&one.id).expect("it's there");
                let more = ["b", " ü", "c\n"][dice.below(3)];
                one.text.push_str(more);
                // Whoever hears of it for the first time in this moment needs all of it.
                if !moment.changed.contains(&one.id) {
                    let (_, words) =
                        (moment.grown.entry(one.id.clone())).or_insert((rev, String::new()));
                    words.push_str(more);
                }
                self.set(one);
            }
            (4..=8, Some(mut one)) if matches!(one.state, "writing" | "running") => {
                one.state = if one.kind == "call" && dice.once_in(3) {
                    "failed"
                } else {
                    "settled"
                };
                self.now_whole(one, moment);
            }
            (9, Some(mut one)) => {
                one.simple = !one.simple;
                self.now_whole(one, moment);
            }
            (10, Some(one)) => {
                self.change(&one.id, None);
                moment.grown.remove(&one.id);
                moment.changed.insert(one.id);
            }
            // Another attempt at a reply: the same names, and other things under them.
            (11, Some(mut one)) if one.kind != "person" => {
                one.kind = if one.kind == "call" {
                    "passage"
                } else {
                    "call"
                };
                one.text = "another attempt".into();
                one.state = "running";
                self.now_whole(one, moment);
            }
            (12 | 13, _) => {
                self.next += 1;
                let thing = Thing {
                    id: format!("person {}", self.next),
                    kind: "person",
                    place: format!("~{:08}", self.next),
                    state: "waiting",
                    simple: true,
                    text: "please".into(),
                };
                moment.changed.insert(thing.id.clone());
                self.set(thing);
            }
            _ if !waiting.is_empty() => {
                let mut first = waiting[0].clone();
                match dice.below(6) {
                    // Somebody has taken it back.
                    0 => self.change(&first.id, None),
                    1 => {
                        first.state = "refused";
                        self.set(first.clone());
                    }
                    _ => {
                        self.next += 1;
                        first.place = place(self.next * 10);
                        first.state = "settled";
                        self.set(first.clone());
                    }
                }
                moment.changed.insert(first.id);
            }
            _ => {}
        }
    }

    fn now_whole(&mut self, thing: Thing, moment: &mut Moment) {
        moment.grown.remove(&thing.id);
        moment.changed.insert(thing.id.clone());
        self.set(thing);
    }

    /// Chat Views starts anew. Its numbers go on far above, and what was withdrawn before is forgotten.
    fn starts_anew(&mut self) {
        let log = self.logs.get_mut(&self.name).expect("it's there");
        log.n += 1_000;
        self.remembers = log.n;
    }

    /// The chat has moved, or its runner begins a new history: the same names, other numbers and places.
    fn counts_anew(&mut self, dice: &mut Dice) {
        let mut things: Vec<Thing> = (self.log().now().iter())
            .map(|(_, thing)| (*thing).clone())
            .collect();
        if dice.once_in(2) {
            // The last turn was undone.
            let stay = things.len() - dice.below(things.len().min(6));
            things = things
                .into_iter()
                .enumerate()
                .filter(|(at, thing)| *at < stay || thing.kind == "chat")
                .map(|(_, it)| it)
                .collect();
        }
        self.names += 1;
        self.name = format!("log {}", self.names);
        self.logs.insert(self.name.clone(), Log::default());
        self.remembers = 0;
        let shift = dice.below(3) as u64;
        for mut thing in things {
            if !thing.waits() && thing.kind != "chat" {
                let at: u64 = thing.place[..8].parse().expect("it's a number");
                thing.place = place(at + shift);
            }
            self.set(thing);
        }
    }

    /* ---------------------------------------------------------- what it says */

    fn answer(&self, view: View) -> Value {
        json!({ "log": self.name, "asOf": self.log().n, "atMs": 1_800_000_000_000_i64, "view": view })
    }

    fn page_of(
        &self,
        view: View,
        chosen: &[(u64, &Thing)],
        from: Option<&str>,
        before: Option<&str>,
    ) -> Value {
        let mut answer = self.answer(view);
        let mut stretch = json!({});
        if let Some(from) = from {
            stretch["from"] = from.into();
        }
        if let Some(before) = before {
            stretch["before"] = before.into();
        }
        answer["stretches"] = json!([stretch]);
        answer["entries"] = chosen.iter().map(|(rev, thing)| thing.wire(*rev)).collect();
        answer
    }

    /// The last ones before this place, or the newest ones of all.
    fn page(&self, view: View, before: Option<&str>, count: usize) -> Value {
        let mut all = self.log().now();
        all.retain(|(_, thing)| {
            thing.is_in(view) && before.is_none_or(|before| thing.place.as_str() < before)
        });
        let first = all.len().saturating_sub(count);
        let from = (first > 0).then(|| all[first].1.place.clone());
        self.page_of(view, &all[first..], from.as_deref(), before)
    }

    /// The ones on both sides of this name. Nothing when it isn't there any more.
    fn around(&self, view: View, id: &str, count: usize) -> Option<Value> {
        let mut all = self.log().now();
        all.retain(|(_, thing)| thing.is_in(view));
        let at = all.iter().position(|(_, thing)| thing.id == id)?;
        let (first, last) = (at.saturating_sub(count), at + count);
        let from = (first > 0).then(|| all[first].1.place.clone());
        let before = all.get(last).map(|(_, thing)| thing.place.clone());
        Some(self.page_of(
            view,
            &all[first..last.min(all.len())],
            from.as_deref(),
            before.as_deref(),
        ))
    }

    fn by_names(&self, view: View, names: &[String]) -> Value {
        let mut answer = self.answer(view);
        let (mut entries, mut never) = (Vec::new(), Vec::new());
        for id in names {
            match self.log().things.get(id).and_then(|history| history.last()) {
                Some((rev, Some(thing))) => entries.push(thing.wire(*rev)),
                Some((rev, None)) if *rev >= self.remembers => entries.push(withdrawn(id, *rev)),
                _ => never.push(id.clone()),
            }
        }
        answer["entries"] = entries.into();
        answer["neverSeen"] = never.into();
        answer
    }

    fn opened(&self, view: View, resumes: Option<(String, u64)>, count: usize) -> Value {
        let goes_on = resumes
            .filter(|(log, n)| *log == self.name && *n >= self.remembers && *n <= self.log().n);
        if let Some((_, n)) = goes_on {
            let last = self
                .log()
                .things
                .iter()
                .filter_map(|(id, history)| Some((id, history.last()?)));
            // The chat's own state always comes: a kept copy doesn't have it.
            let new = last.filter(|(id, (rev, _))| *rev > n || *id == "chat");
            let entries = new.map(|(id, (rev, thing))| match thing {
                Some(thing) => thing.wire(*rev),
                None => withdrawn(id, *rev),
            });
            let entries: Vec<Value> = entries.collect();
            if entries.len() <= 60 {
                let mut answer = self.answer(view);
                answer["after"] = n.into();
                answer["entries"] = entries.into();
                return answer;
            }
        }
        self.page(view, None, count)
    }

    fn notice(&self, view: View, after: u64, moment: &Moment) -> Value {
        let mut answer = self.answer(view);
        answer["after"] = after.into();
        let entries = moment.changed.iter().map(|id| {
            let (rev, thing) = self.log().things[id].last().expect("it has changed");
            thing
                .as_ref()
                .map_or_else(|| withdrawn(id, *rev), |thing| thing.wire(*rev))
        });
        answer["entries"] = entries.collect();
        let growth = moment
            .grown
            .iter()
            .filter(|(id, _)| !moment.changed.contains(*id));
        let growth = growth.map(|(id, (onto, words))| {
            let (rev, _) = self.find(id).expect("it was only added to");
            json!({ "id": id, "rev": rev, "onto": onto, "text": words })
        });
        answer["growth"] = growth.collect();
        answer
    }
}

fn withdrawn(id: &str, rev: u64) -> Value {
    json!({ "id": id, "rev": rev, "kind": "other", "state": "withdrawn" })
}

/* --------------------------------------------------------------- the phone */

/// What the phone has asked for, and the answer on its way.
struct Read {
    openings: u32,
    answer: Value,
}

/// "From here to there this is everything."
struct Said {
    log: String,
    as_of: u64,
    view: View,
    stretch: Stretch,
    brought: BTreeSet<String>,
}

struct Phone {
    held: Held,
    view: View,
    line: Line,
    /// Up to which number the watch has told everything, by the computer's own account.
    told: u64,
    /// The newest number that any answer had that was taken in, for each name.
    heard: HashMap<String, u64>,
    /// At which number this one was withdrawn, as far as the phone has heard.
    withdrawn: HashMap<(String, String), u64>,
    /// What answers have said to be everything.
    said: Vec<Said>,
    log: Option<String>,
    drawn: Drawn,
    /// The rows on the screen, which only the cuts have made.
    rows: Vec<Entry>,
}

impl Phone {
    fn new(view: View) -> Self {
        Self {
            held: Held::new(),
            view,
            line: Line::default(),
            told: 0,
            heard: HashMap::new(),
            withdrawn: HashMap::new(),
            said: Vec::new(),
            log: None,
            drawn: Drawn::new(),
            rows: Vec::new(),
        }
    }

    /// Remembers what an answer that was taken in has said, to judge the drawings by it.
    fn notes(&mut self, answer: &Value) {
        let log = answer["log"].as_str().expect("it has one").to_owned();
        let as_of = answer["asOf"].as_u64().expect("it has one");
        let heard = self.heard.entry(log.clone()).or_default();
        *heard = (*heard).max(as_of);
        let entries = answer["entries"].as_array().into_iter().flatten();
        let mut brought = BTreeSet::new();
        for entry in entries {
            let id = entry["id"].as_str().expect("it has one").to_owned();
            if entry["state"] == "withdrawn" {
                let rev = entry["rev"].as_u64().expect("it has one");
                let gone = self.withdrawn.entry((log.clone(), id.clone())).or_default();
                *gone = (*gone).max(rev);
            }
            brought.insert(id);
        }
        let view: View = serde_json::from_value(answer["view"].clone()).expect("it's a view");
        for stretch in answer["stretches"].as_array().into_iter().flatten() {
            let stretch = serde_json::from_value(stretch.clone()).expect("it's a stretch");
            let brought = brought.clone();
            self.said.push(Said {
                log: log.clone(),
                as_of,
                view,
                stretch,
                brought,
            });
        }
        self.log = Some(log);
    }

    /// The number at which an answer has shown that this entry isn't there any more, as it's drawn now.
    fn gone_at(&self, log: &str, entry: &Entry) -> Option<u64> {
        let shows = |said: &&Said| {
            said.log == log
                && said.as_of >= entry.rev
                && (said.view == View::Full || entry.simple)
                && said.stretch.covers(&entry.place)
                && !said.brought.contains(&entry.id)
        };
        let withdrawn = self.withdrawn.get(&(log.to_owned(), entry.id.clone()));
        let withdrawn = withdrawn.copied().filter(|gone| *gone >= entry.rev);
        self.said
            .iter()
            .filter(shows)
            .map(|said| said.as_of)
            .max()
            .max(withdrawn)
    }

    /// Changes the rows only where the cut says so. They have to be what is held then.
    fn draws(&mut self) {
        let runs = self.held.runs(self.view);
        if let Some(cut) = self.drawn.next(&self.held, &runs) {
            let rows: Vec<Entry> = cut
                .rows
                .iter()
                .map(|change| match change {
                    Change::Same(row) => self.rows[*row].clone(),
                    Change::Words { row, more } => {
                        let mut entry = self.rows[*row].clone();
                        let text = entry.text().unwrap_or_default().to_owned() + more;
                        entry.content.insert("text".into(), text.into());
                        entry
                    }
                    Change::Entry(entry) => (*entry).clone(),
                    other => panic!("this test doesn't know {other:?}"),
                })
                .collect();
            self.rows.splice(cut.from..cut.from + cut.gone, rows);
        }
        let held: Vec<&Entry> = runs.iter().flat_map(|run| &run.entries).copied().collect();
        assert_eq!(held.len(), self.rows.len());
        for (row, entry) in self.rows.iter_mut().zip(held) {
            // A version can rise without a change that anybody sees.
            row.rev = entry.rev;
            assert_eq!(row, entry);
        }
    }

    /// Whether what is drawn now is true:
    ///
    /// 1. Nothing stands there twice, and everything stands in its order.
    /// 2. Each entry is, in every word, a version that the computer had.
    /// 3. Between the last number of the watch and the newest answer, it was that at some moment. So nothing is drawn that the
    ///    phone could know to be old, and nothing comes back that an answer has shown to be gone.
    /// 4. Everything stands there that was there in that whole time. So nothing is missing without a word.
    ///
    /// A run that is marked old only has to be true in 1 and 2.
    fn is_true(&mut self, computer: &Computer) {
        self.draws();
        let Some(name) = &self.log else { return };
        let log = &computer.logs[name];
        let newest = self.heard.get(name).copied().unwrap_or_default();
        let mut seen = BTreeSet::new();
        let mut last = String::new();
        for run in self.held.runs(self.view) {
            for entry in &run.entries {
                assert!(
                    seen.insert(entry.id.clone()),
                    "{} stands there twice",
                    entry.id
                );
                assert!(last <= entry.place, "{} is out of order", entry.id);
                last.clone_from(&entry.place);
                let Some((thing, until)) = log.version(&entry.id, entry.rev) else {
                    panic!("{} never was in version {}", entry.id, entry.rev);
                };
                assert!(is_same(entry, thing), "{entry:?} was {thing:?}");
                // Of one that is wanted, the phone knows that it has grown, and asks for it.
                let is_wanted = self.held.wanted().any(|wanted| wanted == entry.id);
                if !run.old {
                    assert!(
                        until > self.told || is_wanted,
                        "{} is of {}, and was another from {until} on. The watch is at {}",
                        entry.id,
                        entry.rev,
                        self.told
                    );
                    let gone = self.gone_at(name, entry);
                    assert!(
                        gone.is_none(),
                        "{} of {} is back, and was gone at {gone:?}",
                        entry.id,
                        entry.rev
                    );
                }
            }
            if run.old {
                continue;
            }
            for (id, history) in &log.things {
                let since = history.iter().rposition(|(from, _)| *from <= self.told);
                let Some(since) = since else { continue };
                let stands = history[since..]
                    .iter()
                    .take_while(|(from, _)| *from <= newest);
                let mut stands = stands.map(|(_, thing)| thing.as_ref());
                let is_there = stands.all(|thing| {
                    thing.is_some_and(|thing| {
                        thing.is_in(self.view)
                            && thing.kind != "chat"
                            && run.stretch.covers(&thing.place)
                    })
                });
                assert!(
                    !is_there || seen.contains(id),
                    "{id} is missing in {:?}",
                    run.stretch
                );
            }
        }
    }
}

fn is_same(entry: &Entry, thing: &Thing) -> bool {
    let kind = serde_json::to_value(entry.kind).expect("it's a word");
    let state = serde_json::to_value(entry.state).expect("it's a word");
    kind == thing.kind
        && state == thing.state
        && entry.simple == thing.simple
        && entry.place == thing.place
        && entry.text() == Some(&thing.text)
}

/* --------------------------------------------------------------- the world */

struct World {
    dice: Dice,
    computer: Computer,
    phone: Option<Phone>,
    kept: Vec<u8>,
    /// Notices keep their order. All are lost when the connection is.
    notices: Vec<Value>,
    /// Up to which number the computer has said something on the watch that is open there.
    said: Option<u64>,
    reads: Vec<Read>,
    now: u64,
    asks: u32,
}

const VIEWS: [View; 3] = [View::Full, View::Full, View::Simple];

impl World {
    fn new(case: u64) -> Self {
        let mut dice = Dice::new(case);
        let computer = Computer::new(&mut dice);
        let mut world = Self {
            dice,
            computer,
            phone: None,
            kept: Vec::new(),
            notices: Vec::new(),
            said: None,
            reads: Vec::new(),
            now: 0,
            asks: 0,
        };
        world.enters();
        world
    }

    fn given<T: for<'a> serde::Deserialize<'a>>(value: &Value) -> T {
        serde_json::from_str(&value.to_string()).expect("it can be read")
    }

    /// The person opens the chat. What was kept stands there at once.
    fn enters(&mut self) {
        let view = VIEWS[self.dice.below(3)];
        let mut phone = Phone::new(view);
        if let Some(held) = Held::from_kept(&self.kept) {
            phone.log = held
                .resume(View::Full)
                .or(held.resume(View::Simple))
                .map(|(log, _)| log.to_owned());
            // What is kept is from long ago, and only the opening says what is true.
            phone.told = 0;
            if let Some((log, n)) = held.resume(view) {
                phone.heard.insert(log.to_owned(), n);
                phone.told = n;
            }
            phone.held = held;
        }
        self.phone = Some(phone);
        self.opens();
    }

    fn leaves(&mut self) {
        loud(|| "LEAVES".to_owned());
        let phone = self.phone.take().expect("the chat is open");
        // Half of the copies have no room for the whole chat.
        let most = if self.dice.once_in(2) {
            900
        } else {
            usize::MAX
        };
        self.kept = phone.held.keep(usize::MAX, most);
        self.loses_the_connection();
    }

    fn loses_the_connection(&mut self) {
        self.notices.clear();
        self.reads.clear();
        self.said = None;
    }

    /// Opens the watch, and takes its first answer. It's the only one that nothing can overtake.
    fn opens(&mut self) {
        self.notices.clear();
        let count = 1 + self.dice.below(12);
        let Some(phone) = &mut self.phone else { return };
        let resumes = phone
            .held
            .resume(phone.view)
            .map(|(log, n)| (log.to_owned(), n));
        let answer = self.computer.opened(phone.view, resumes, count);
        self.said = answer["asOf"].as_u64();
        phone.line.heard(self.now);
        loud(|| format!("OPENS {:?} {}", phone.view, short(&answer)));
        let taken = phone.held.opened(&Self::given::<Answer>(&answer));
        match taken {
            Taken::Done => {
                phone.told = answer["asOf"].as_u64().expect("it has one");
                phone.notes(&answer);
                phone.is_true(&self.computer);
            }
            Taken::OtherLog => self.changes_over(),
            other => panic!("an opening is {other:?}"),
        }
        self.asks_for_the_wanted();
    }

    /// The chat counts under another name. What is held of it begins anew with what the person sees, and takes the place of the
    /// old one in one step.
    fn changes_over(&mut self) {
        self.notices.clear();
        self.reads.clear();
        let phone = self.phone.as_mut().expect("the chat is open");
        let top = phone
            .held
            .runs(phone.view)
            .into_iter()
            .flat_map(|run| run.entries)
            .next();
        let top = top.map(|entry| entry.id.clone());
        let mut next = Held::new();
        let opening = self.computer.page(phone.view, None, 8);
        assert_eq!(next.opened(&Self::given::<Answer>(&opening)), Taken::Done);
        self.said = opening["asOf"].as_u64();
        phone.told = opening["asOf"].as_u64().expect("it has one");
        phone.notes(&opening);
        if let Some(around) = top.and_then(|id| self.computer.around(phone.view, &id, 5)) {
            let taken = next.read(&Self::given::<Answer>(&around), next.openings());
            assert_eq!(taken, Taken::Done);
            phone.notes(&around);
        }
        phone.held = next;
        phone.line.heard(self.now);
        phone.is_true(&self.computer);
    }

    /// Something happens in the chat. The computer says so on the watch.
    fn lives(&mut self) {
        let name = self.computer.name.clone();
        let moment = self.computer.lives(&mut self.dice);
        let Some(phone) = &self.phone else { return };
        if let Some(said) = self.said.filter(|_| name == self.computer.name) {
            let notice = self.computer.notice(phone.view, said, &moment);
            self.said = notice["asOf"].as_u64();
            self.notices.push(notice);
        }
    }

    fn hears_a_notice(&mut self) {
        if self.notices.is_empty() || self.phone.is_none() {
            return;
        }
        let notice = self.notices.remove(0);
        let phone = self.phone.as_mut().expect("the chat is open");
        phone.line.heard(self.now);
        loud(|| format!("HEARS {}", short(&notice)));
        match phone.held.noticed(&Self::given::<Answer>(&notice)) {
            Taken::Done => {
                phone.told = notice["asOf"].as_u64().expect("it has one");
                phone.notes(&notice);
                phone.is_true(&self.computer);
                self.asks_for_the_wanted();
            }
            Taken::Missed => self.opens(),
            Taken::OtherLog => self.changes_over(),
            other => panic!("a notice is {other:?}"),
        }
    }

    fn asks(&mut self, answer: Option<Value>) {
        let Some(answer) = answer else { return };
        let phone = self.phone.as_ref().expect("the chat is open");
        self.asks += 1;
        self.reads.push(Read {
            openings: phone.held.openings(),
            answer,
        });
    }

    fn asks_for_the_wanted(&mut self) {
        let phone = self.phone.as_ref().expect("the chat is open");
        let wanted: Vec<String> = phone.held.wanted().map(str::to_owned).collect();
        if !wanted.is_empty()
            && !self
                .reads
                .iter()
                .any(|read| read.answer.get("neverSeen").is_some())
        {
            let answer = self.computer.by_names(phone.view, &wanted);
            self.asks(Some(answer));
        }
    }

    /// The person scrolls up, or jumps to a hit of the search. The computer answers at once, and the answer is on its way.
    fn reads_on(&mut self) {
        let Some(phone) = &self.phone else { return };
        let count = 1 + self.dice.below(12);
        let first = phone.held.runs(phone.view).into_iter().next_back();
        let answer = if self.dice.once_in(3) {
            let all = self.computer.log().now();
            let one = all[self.dice.below(all.len())].1.id.clone();
            self.computer.around(phone.view, &one, count)
        } else {
            let before = first.and_then(|run| run.stretch.from.clone());
            before.map(|before| self.computer.page(phone.view, Some(&before), count))
        };
        self.asks(answer);
    }

    fn hears_an_answer(&mut self) {
        if self.reads.is_empty() || self.phone.is_none() {
            return;
        }
        let read = self.reads.remove(self.dice.below(self.reads.len()));
        let phone = self.phone.as_mut().expect("the chat is open");
        loud(|| format!("READS {}", short(&read.answer)));
        match phone
            .held
            .read(&Self::given::<Answer>(&read.answer), read.openings)
        {
            Taken::Done => {
                phone.notes(&read.answer);
                phone.is_true(&self.computer);
                self.asks_for_the_wanted();
            }
            Taken::Late => self.asks_for_the_wanted(),
            Taken::Early => self.reads.push(read),
            Taken::OtherLog => self.changes_over(),
            other => panic!("an answer is {other:?}"),
        }
    }

    fn does_something(&mut self) {
        self.now += 100 + self.dice.below(3_000) as u64;
        match self.dice.below(40) {
            0..=13 => self.lives(),
            14..=23 => self.hears_a_notice(),
            24..=26 => self.reads_on(),
            27..=30 => self.hears_an_answer(),
            31 => {
                // The other view. Its newest entries are read, whatever is held of it.
                if let Some(phone) = &mut self.phone {
                    phone.view = if phone.view == View::Full {
                        View::Simple
                    } else {
                        View::Full
                    };
                    phone.is_true(&self.computer);
                    self.opens();
                }
            }
            32 if self.phone.is_some() => self.leaves(),
            33 | 34 if self.phone.is_none() => self.enters(),
            35 => {
                // The connection breaks. The phone notices at once, or by the signs of life that don't come.
                self.loses_the_connection();
                if self.dice.once_in(2) {
                    self.now += 60_000;
                }
                let phone = self.phone.as_ref();
                if phone.is_some_and(|phone| phone.line.is_silent(self.now)) || self.dice.once_in(2)
                {
                    self.opens();
                }
            }
            36 if !self.notices.is_empty() => {
                // One gets lost although the connection stands.
                let at = self.dice.below(self.notices.len());
                self.notices.remove(at);
            }
            37 if self.dice.once_in(3) => {
                self.computer.starts_anew();
                self.loses_the_connection();
            }
            38 if self.dice.once_in(4) => {
                self.computer.counts_anew(&mut self.dice);
                self.loses_the_connection();
            }
            39 => {
                if let Some(phone) = &mut self.phone {
                    // To save memory, everything goes above the last run.
                    let runs = phone.held.runs(phone.view);
                    if let Some(from) = runs.last().and_then(|run| run.stretch.from.clone()) {
                        loud(|| format!("LETS GO before {from}"));
                        phone.held.let_go(&Stretch::new(None, Some(from)));
                        phone.is_true(&self.computer);
                    }
                }
            }
            _ => {}
        }
        if self.said.is_none()
            && self
                .phone
                .as_ref()
                .is_some_and(|phone| phone.line.is_silent(self.now))
        {
            self.opens();
        }
    }

    /// The network is good again, and nothing happens any more. Then the phone shows exactly what the computer has.
    fn comes_to_rest(&mut self) {
        if self.phone.is_none() {
            self.enters();
        }
        self.opens();
        let before = self.asks;
        for _ in 0..200 {
            self.hears_a_notice();
            self.hears_an_answer();
        }
        assert!(self.asks - before < 20, "it asks again and again");
        assert!(self.notices.is_empty() && self.reads.is_empty());
        let phone = self.phone.as_ref().expect("the chat is open");
        let runs = phone.held.runs(phone.view);
        let last = runs.last().expect("the end of the chat is held");
        assert!(
            !last.old && last.stretch.before.is_none(),
            "the end isn't there: {:?}",
            last.stretch
        );
        for run in runs.iter().filter(|run| !run.old) {
            let its = self.computer.log().now();
            let its = its.iter().filter(|(_, thing)| {
                thing.kind != "chat" && thing.is_in(phone.view) && run.stretch.covers(&thing.place)
            });
            let its: Vec<(&str, u64)> = its.map(|(rev, thing)| (thing.id.as_str(), *rev)).collect();
            let drawn: Vec<(&str, u64)> = run
                .entries
                .iter()
                .map(|entry| (entry.id.as_str(), entry.rev))
                .collect();
            let names = |list: &[(&str, u64)]| {
                list.iter()
                    .map(|(id, _)| (*id).to_owned())
                    .collect::<Vec<_>>()
            };
            assert_eq!(names(&drawn), names(&its));
        }
        let (_, chat) = self.computer.find("chat").expect("it's always there");
        let shown = phone.held.chat().expect("the chat has a state");
        assert_eq!(shown.text(), Some(chat.text.as_str()));
        assert_eq!((shown.kind, shown.state), (Kind::Chat, State::Settled));
        assert_eq!(
            phone.held.wanted().count(),
            0,
            "something is wanted for ever"
        );
    }
}

fn plays(case: u64) {
    let mut world = World::new(case);
    let steps = 20 + world.dice.below(200);
    for _ in 0..steps {
        world.does_something();
    }
    world.comes_to_rest();
}

#[test]
fn whatever_happens_each_drawing_is_true() {
    let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    if let Some(case) = number("WORLD_CASE") {
        return plays(case);
    }
    let cases = number("WORLD_CASES").unwrap_or(2_000);
    let threads = std::thread::available_parallelism().map_or(1, usize::from) as u64;
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for first in 0..threads {
            let failed = &failed;
            scope.spawn(move || {
                for case in (first..cases).step_by(threads as usize) {
                    if std::panic::catch_unwind(|| plays(case)).is_err() {
                        failed.lock().expect("nobody panics with it").push(case);
                    }
                }
            });
        }
    });
    let mut failed = failed.into_inner().expect("nobody panics with it");
    failed.sort_unstable();
    assert!(
        failed.is_empty(),
        "{} of {cases} chats fail, repeat one with WORLD_CASE={:?}",
        failed.len(),
        &failed[..failed.len().min(8)]
    );
}

fn short(answer: &Value) -> String {
    let list = |key: &str| -> Vec<String> {
        answer[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                format!(
                    "{}@{}{}{}",
                    entry["id"].as_str().unwrap_or("?"),
                    entry["rev"],
                    entry["state"]
                        .as_str()
                        .map(|state| format!(" {state}"))
                        .unwrap_or_default(),
                    if entry["simple"] == true { " S" } else { "" }
                )
            })
            .collect()
    };
    format!(
        "{} asOf {} after {} {} {} entries {:?} growth {:?} never {}",
        answer["log"],
        answer["asOf"],
        answer["after"],
        answer["view"],
        answer["stretches"],
        list("entries"),
        list("growth"),
        answer["neverSeen"]
    )
}
