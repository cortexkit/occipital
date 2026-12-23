use super::*;

/// A small generator, so a failure repeats.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides.max(1)
    }
}

/// A chat as the computer has it, and what it says about it.
struct Computer {
    log: String,
    n: u64,
    /// By place.
    entries: Vec<Entry>,
    next: u64,
    /// Every change, for a watch that goes on: the number and the entry.
    changes: Vec<(u64, Entry)>,
    /// The number of each change known since the last start.
    since: u64,
}

fn place(at: u64) -> String {
    format!("{at:010}.00000")
}

impl Computer {
    fn new() -> Self {
        Self {
            log: "log-1".into(),
            n: 0,
            entries: vec![],
            next: 0,
            changes: vec![],
            since: 0,
        }
    }

    fn change(&mut self, mut entry: Entry) {
        self.n += 1;
        entry.rev = self.n;
        self.changes.push((self.n, entry.clone()));
        self.entries.retain(|held| held.id != entry.id);
        if !entry.is_withdrawn() {
            self.entries.push(entry);
            self.entries
                .sort_by(|a, b| (&a.place, &a.id).cmp(&(&b.place, &b.id)));
        }
    }

    fn add(&mut self, dice: &mut Dice) {
        self.next += 1;
        let mut entry = Entry::new(format!("e{}", self.next), Kind::Passage);
        entry.place = place(self.next * 10);
        entry.simple = dice.roll(3) == 0;
        entry.state = State::Writing;
        entry.content.insert("text".into(), "a".into());
        self.change(entry);
    }

    /// One thing that happens in a chat. Gives the growth, when it was one.
    fn live(&mut self, dice: &mut Dice) -> Option<Growth> {
        let pick = |dice: &mut Dice, len: usize| dice.roll(len as u64) as usize;
        if self.entries.is_empty() {
            self.add(dice);
            return None;
        }
        // Mostly the newest ones, now and then one far above.
        let len = self.entries.len();
        let at = match dice.roll(4) {
            0 => pick(dice, len),
            _ => len - 1 - pick(dice, len.min(4)),
        };
        let mut entry = self.entries[at].clone();
        match dice.roll(12) {
            0..=3 => self.add(dice),
            4..=6 if entry.state == State::Writing => {
                let onto = entry.rev;
                let text = format!("{}+", entry.text().unwrap());
                entry.content.insert("text".into(), text.into());
                let id = entry.id.clone();
                self.change(entry);
                return Some(Growth::new(id, self.n, onto, "+"));
            }
            7 => {
                entry.state = State::Settled;
                self.change(entry);
            }
            8 => {
                entry.simple = !entry.simple;
                self.change(entry);
            }
            9 => {
                let mut gone = Entry::new(entry.id, entry.kind);
                gone.state = State::Withdrawn;
                self.change(gone);
            }
            10 => {
                // A person's message, which waits below everything.
                self.next += 1;
                let mut entry = Entry::new(format!("p{}", self.next), Kind::Person);
                entry.place = format!("~{:010}", self.next);
                entry.state = State::Waiting;
                entry.simple = true;
                self.change(entry);
            }
            _ => {
                // The Fonso reads the first one that waits.
                let waiting = self
                    .entries
                    .iter()
                    .find(|entry| entry.state == State::Waiting)
                    .cloned();
                if let Some(mut entry) = waiting {
                    self.next += 1;
                    entry.place = place(self.next * 10);
                    entry.state = State::Settled;
                    self.change(entry);
                }
            }
        }
        None
    }

    fn answer(&self, view: View) -> Answer {
        Answer {
            log: self.log.clone(),
            as_of: self.n,
            view,
            ..Answer::default()
        }
    }

    fn seen(&self, view: View) -> Vec<Entry> {
        let shown = |entry: &&Entry| view == View::Full || entry.simple;
        self.entries.iter().filter(shown).cloned().collect()
    }

    /// `count` entries before `before`, or the newest ones.
    fn page(&self, view: View, before: Option<String>, count: usize) -> Answer {
        let mut entries = self.seen(view);
        if let Some(before) = &before {
            entries.retain(|entry| entry.place < *before);
        }
        let from = entries.len().saturating_sub(count);
        let start = (from > 0).then(|| entries[from].place.clone());
        Answer {
            stretches: vec![Stretch::new(start, before)],
            entries: entries.split_off(from),
            ..self.answer(view)
        }
    }

    fn open(&self, view: View, held: &Held, count: usize) -> Answer {
        match held.resume(view) {
            Some((log, n)) if n >= self.since && log == self.log => {
                let mut newest: Vec<Entry> = Vec::new();
                for (at, entry) in &self.changes {
                    if *at > n {
                        newest.retain(|held| held.id != entry.id);
                        newest.push(entry.clone());
                    }
                }
                Answer {
                    after: Some(n),
                    entries: newest,
                    ..self.answer(view)
                }
            }
            _ => self.page(view, None, count),
        }
    }
}

/// An app with a bad line: notices get lost, reads arrive late and twice.
fn play(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut computer = Computer::new();
    for _ in 0..dice.roll(60) {
        computer.live(&mut dice);
    }
    let mut held = Held::new();
    let mut view = View::Full;
    let mut told = 0;
    let mut watching = false;
    let mut lost = false;
    let mut on_the_way: Vec<(Answer, u32)> = Vec::new();
    for _ in 0..200 {
        match dice.roll(12) {
            0..=4 => {
                let growth = computer.live(&mut dice);
                if watching && computer.n > told {
                    let mut notice = Answer {
                        after: Some(told),
                        ..computer.answer(view)
                    };
                    match growth {
                        Some(growth) => notice.growth.push(growth),
                        None => notice
                            .entries
                            .push(computer.changes.last().unwrap().1.clone()),
                    }
                    told = computer.n;
                    if dice.roll(12) == 0 {
                        lost = true;
                        continue;
                    }
                    if held.noticed(&notice) == Taken::Missed {
                        watching = false;
                    }
                }
            }
            5 => {
                // The computer's part restarts: the count goes on higher.
                computer.n += 1_000;
                computer.since = computer.n;
                for entry in &mut computer.entries {
                    entry.rev = computer.n;
                }
                watching = false;
            }
            6 => {
                held = Held::from_kept(&held.keep()).unwrap_or_default();
                on_the_way.clear();
                watching = false;
            }
            7 => {
                view = if view == View::Full {
                    View::Simple
                } else {
                    View::Full
                };
                watching = false;
            }
            8 | 9 if watching => {
                // The person scrolls up.
                let count = 1 + dice.roll(8) as usize;
                if let Some(from) = held
                    .runs(view)
                    .last()
                    .and_then(|run| run.stretch.from.clone())
                {
                    on_the_way.push((computer.page(view, Some(from), count), held.openings()));
                }
            }
            10 if !on_the_way.is_empty() => {
                let at = dice.roll(on_the_way.len() as u64) as usize;
                let (answer, openings) = on_the_way[at].clone();
                held.read(&answer, openings);
                if dice.roll(3) > 0 {
                    on_the_way.remove(at);
                }
            }
            _ => {}
        }
        if !watching {
            let answer = computer.open(view, &held, 5);
            assert_eq!(held.opened(&answer), Taken::Done);
            told = computer.n;
            watching = true;
            lost = false;
        }
        // An app can't know of a lost notice before the next one.
        if !lost {
            settle(&mut held, &computer, view, false);
        }
    }
    for (answer, openings) in on_the_way {
        held.read(&answer, openings);
    }
    if lost {
        held.opened(&computer.open(view, &held, 5));
    }
    settle(&mut held, &computer, view, true);
}

/// Reads what the app knows to be wanted or old, and then every run says what
/// the computer has.
fn settle(held: &mut Held, computer: &Computer, view: View, all: bool) {
    let wanted: Vec<String> = held.wanted().map(str::to_owned).collect();
    if !wanted.is_empty() {
        let mut answer = computer.answer(View::Full);
        for id in wanted {
            let entry = computer
                .changes
                .iter()
                .rev()
                .find(|(_, entry)| entry.id == id);
            let mut entry = entry.unwrap().1.clone();
            entry.rev = entry.rev.max(computer.since);
            answer.entries.push(entry);
        }
        held.read(&answer, held.openings());
    }
    while let Some(old) = held
        .runs(view)
        .into_iter()
        .find(|run| all && run.old)
        .map(|run| run.stretch)
    {
        let mut answer = computer.answer(view);
        answer.entries = computer
            .seen(view)
            .into_iter()
            .filter(|entry| old.covers(&entry.place))
            .collect();
        answer.stretches.push(Stretch::new(old.from, old.before));
        held.read(&answer, held.openings());
    }
    let runs = held.runs(view);
    assert!(runs.last().unwrap().stretch.before.is_none());
    for run in runs.iter().filter(|run| !run.old) {
        let truth: Vec<Entry> = computer
            .seen(view)
            .into_iter()
            .filter(|entry| run.stretch.covers(&entry.place))
            .collect();
        let drawn: Vec<Entry> = run
            .entries
            .iter()
            .map(|entry| Entry {
                rev: truth
                    .iter()
                    .find(|other| other.id == entry.id)
                    .map_or(0, |other| other.rev),
                ..(*entry).clone()
            })
            .collect();
        assert_eq!(drawn, truth);
    }
}

#[test]
fn whatever_happens_the_screen_says_what_the_computer_has() {
    let seeds = std::env::var("SEEDS").map_or(3_000, |seeds| seeds.parse().unwrap());
    for seed in 1..=seeds {
        if std::panic::catch_unwind(|| play(seed)).is_err() {
            panic!("seed {seed}");
        }
    }
}
