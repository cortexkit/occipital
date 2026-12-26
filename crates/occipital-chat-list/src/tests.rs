use std::collections::HashMap;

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
                // The agent reads the first one that waits.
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
    let mut screen = Screen::default();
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
                held = Held::from_kept(&held.keep(20, dice.roll(4) as usize * 600))
                    .unwrap_or_default();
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
        screen.draw(&held, view);
    }
    for (answer, openings) in on_the_way {
        held.read(&answer, openings);
    }
    if lost {
        held.opened(&computer.open(view, &held, 5));
    }
    settle(&mut held, &computer, view, true);
    screen.draw(&held, view);
}

/// A screen that only ever does what a cut says.
#[derive(Default)]
struct Screen {
    drawn: Drawn,
    rows: Vec<Entry>,
    /// The last arrangement and what stood where in it.
    stood: Option<(u64, View, Vec<Stood>)>,
    /// Its last look, and what each entry it could draw said then.
    looked: u64,
    stood_in: Option<View>,
    said: HashMap<String, Entry>,
}

/// A run's stretch, whether it's old, and its entries by name.
type Stood = (Stretch, bool, Vec<String>);

impl Screen {
    /// Draws, and answers how many rows it had to touch.
    fn draw(&mut self, held: &Held, view: View) -> usize {
        let runs = held.runs(view);
        for run in &runs {
            let sorted = |a: &&Entry, b: &&Entry| (&a.place, &a.id) < (&b.place, &b.id);
            assert!(run.entries.is_sorted_by(sorted));
            let mut entries = run.entries.iter();
            assert!(entries.all(|entry| run.stretch.covers(&entry.place)));
        }
        let names = |run: &Run<'_>| run.entries.iter().map(|entry| entry.id.clone()).collect();
        let stands = runs.iter();
        let stands = stands.map(|run| (run.stretch.clone(), run.old, names(run)));
        let stands = (held.arrangement(), view, stands.collect());
        if let Some(stood) = self.stood.replace(stands.clone()) {
            if (stood.0, stood.1) == (stands.0, stands.1) {
                assert_eq!(stood, stands, "the same number for another arrangement");
            }
        }
        let says = runs.iter().flat_map(|run| &run.entries);
        let says = says.map(|entry| {
            let entry = Entry {
                rev: 0,
                ..(*entry).clone()
            };
            (entry.id.clone(), entry)
        });
        let says: HashMap<String, Entry> = says.collect();
        // Another view shows other entries, though none of them changed.
        let same_view = self.stood_in.replace(view) == Some(view);
        if let Some(changed) = held.changed_since(self.looked).filter(|_| same_view) {
            for (id, entry) in &says {
                let is_named = changed.contains(&id.as_str());
                let before = self.said.get(id);
                assert!(
                    is_named || before.is_none_or(|before| before == entry),
                    "{id} looks different and isn't named"
                );
            }
        }
        (self.looked, self.said) = (held.changes(), says);
        let mut touched = 0;
        if let Some(cut) = self.drawn.next(held, &runs) {
            let rows: Vec<Entry> = cut
                .rows
                .iter()
                .map(|change| match change {
                    Change::Same(row) => self.rows[*row].clone(),
                    Change::Words { row, more } => {
                        touched += 1;
                        let mut entry = self.rows[*row].clone();
                        let text = format!("{}{more}", entry.text().unwrap_or_default());
                        entry.content.insert("text".into(), text.into());
                        entry
                    }
                    Change::Entry(entry) => {
                        touched += 1;
                        (*entry).clone()
                    }
                })
                .collect();
            self.rows.splice(cut.from..cut.from + cut.gone, rows);
        }
        let shown = runs.iter().flat_map(|run| &run.entries);
        assert!(shown.clone().count() == self.rows.len());
        for (entry, row) in shown.zip(&self.rows) {
            assert!(entry.same_as(&Entry {
                rev: entry.rev,
                ..row.clone()
            }));
        }
        touched
    }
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

/// A chat with three passages, the last one being written.
fn three(rev: u64) -> Answer {
    let entries = ["b", "c", "d"].map(|id| {
        let mut entry = Entry::new(id, Kind::Passage);
        entry.place = id.into();
        entry.rev = rev;
        entry.content.insert("text".into(), id.into());
        entry
    });
    let mut answer = Answer {
        log: "a".into(),
        as_of: rev,
        stretches: vec![Stretch::default()],
        entries: entries.into(),
        ..Answer::default()
    };
    answer.entries[2].state = State::Writing;
    answer
}

/// The Simple view reaches further up than the whole one, and shows as many
/// rows. A change of the view brings its rows, though nothing in the chat moved.
#[test]
fn a_change_of_the_view_brings_other_rows() {
    let entry = |id: &str, simple: bool| {
        let mut entry = Entry::new(id, Kind::Passage);
        (entry.place, entry.rev, entry.simple) = (id.into(), 1, simple);
        entry
    };
    let answer = |view, entries: [Entry; 2]| Answer {
        log: "a".into(),
        as_of: 1,
        view,
        stretches: vec![Stretch {
            from: Some(entries[0].place.clone()),
            ..Stretch::default()
        }],
        entries: entries.into(),
        ..Answer::default()
    };
    let (mut held, mut screen) = (Held::new(), Screen::default());
    held.opened(&answer(View::Simple, [entry("a", true), entry("c", true)]));
    held.opened(&answer(View::Full, [entry("b", false), entry("c", true)]));
    screen.draw(&held, View::Full);
    assert_eq!(screen.rows.len(), 2);
    screen.draw(&held, View::Simple);
    let shown: Vec<&str> = screen.rows.iter().map(|row| &*row.id).collect();
    assert_eq!(shown, ["a", "c"]);
}

#[test]
fn a_restart_of_the_computers_part_touches_no_row() {
    let (mut held, mut screen) = (Held::new(), Screen::default());
    held.opened(&three(1));
    assert_eq!(screen.draw(&held, View::Full), 3);
    held.opened(&three(1_000));
    assert_eq!(held.entry("b").unwrap().rev, 1_000);
    assert_eq!(screen.draw(&held, View::Full), 0);
}

#[test]
fn growing_words_come_alone() {
    let (mut held, mut screen) = (Held::new(), Screen::default());
    held.opened(&three(1));
    screen.draw(&held, View::Full);
    // Two notices before the screen draws again.
    for (n, words) in [(2, " and é"), (3, " more")] {
        held.noticed(&Answer {
            log: "a".into(),
            as_of: n,
            after: Some(n - 1),
            growth: vec![Growth::new("d", n, n - 1, words)],
            ..Answer::default()
        });
    }
    let runs = held.runs(View::Full);
    let cut = screen.drawn.clone().next(&held, &runs).unwrap();
    let more = " and é more";
    assert_eq!((cut.from, cut.gone), (2, 1));
    assert_eq!(cut.rows, [Change::Words { row: 2, more }]);
    assert_eq!(screen.draw(&held, View::Full), 1);
    // A screen that never drew the entry gets the whole of it.
    let cut = Drawn::new().next(&held, &runs).unwrap();
    assert_eq!(cut.rows[2], Change::Entry(held.entry("d").unwrap()));
}

/// Growth comes after another change of the same entry: the words alone
/// wouldn't be all that's different.
#[test]
fn words_come_with_their_entry_when_more_changed() {
    let (mut held, mut screen) = (Held::new(), Screen::default());
    held.opened(&three(1));
    screen.draw(&held, View::Full);
    let mut other = three(2).entries.remove(2);
    other.simple = true;
    held.noticed(&Answer {
        log: "a".into(),
        as_of: 3,
        after: Some(1),
        entries: vec![other],
        growth: vec![Growth::new("d", 3, 2, "!")],
        ..Answer::default()
    });
    let runs = held.runs(View::Full);
    let cut = screen.drawn.clone().next(&held, &runs).unwrap();
    assert_eq!(cut.rows, [Change::Entry(held.entry("d").unwrap())]);
    assert_eq!(held.entry("d").unwrap().text(), Some("d!"));
}

#[test]
fn rows_between_two_changes_stay_as_they_are() {
    let (mut held, mut screen) = (Held::new(), Screen::default());
    held.opened(&three(1));
    screen.draw(&held, View::Full);
    let mut gone = Entry::new("b", Kind::Passage);
    (gone.rev, gone.state) = (2, State::Withdrawn);
    held.noticed(&Answer {
        log: "a".into(),
        as_of: 2,
        after: Some(1),
        entries: vec![gone],
        growth: vec![Growth::new("d", 2, 1, "!")],
        ..Answer::default()
    });
    let runs = held.runs(View::Full);
    let cut = screen.drawn.next(&held, &runs).unwrap();
    assert_eq!((cut.from, cut.gone), (0, 3));
    let words = Change::Words { row: 2, more: "!" };
    assert_eq!(cut.rows, [Change::Same(1), words]);
}

#[test]
fn a_copy_holds_the_newest_entries_that_fit() {
    let mut held = Held::new();
    held.opened(&three(1));
    let whole = held.keep(3, usize::MAX);
    assert_eq!(Held::from_kept(&whole).unwrap().runs(View::Full).len(), 1);
    let one = serde_json::to_vec(held.entry("d").unwrap()).unwrap().len();
    for (entries, bytes) in [(3, 2 * one), (2, usize::MAX)] {
        let kept = Held::from_kept(&held.keep(entries, bytes)).unwrap();
        let runs = kept.runs(View::Full);
        assert_eq!(runs[0].stretch, Stretch::new(Some("c".into()), None));
        assert_eq!(runs[0].entries.len(), 2);
        assert_eq!(kept.resume(View::Full), Some(("a", 1)));
    }
    assert!(held.keep(3, one - 1).is_empty());
}

/// The unfinished part of a stopped answer is on the screen and not in the copy.
/// The copy still goes to the chat's end, so its watch goes on from there.
#[test]
fn a_copy_leaves_out_what_was_stopped() {
    let mut held = Held::new();
    let mut answer = three(1);
    answer.entries.last_mut().unwrap().state = State::Stopped;
    held.opened(&answer);
    assert!(held.entry("d").is_some());
    let kept = Held::from_kept(&held.keep(3, usize::MAX)).unwrap();
    let runs = kept.runs(View::Full);
    let names: Vec<&str> = runs[0]
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(names, ["b", "c"]);
    assert_eq!(kept.resume(View::Full), Some(("a", 1)));
}

/// The app asked for a name, the watch brought the entry, and only then comes
/// the answer that the chat never had it.
#[test]
fn a_late_never_seen_takes_nothing_newer_away() {
    let mut held = Held::new();
    held.opened(&three(1));
    let never_seen = Answer {
        log: "a".into(),
        as_of: 1,
        never_seen: vec!["e".into()],
        ..Answer::default()
    };
    let mut sent = Entry::new("e", Kind::Person);
    (sent.place, sent.rev) = ("e".into(), 2);
    let notice = Answer {
        log: "a".into(),
        as_of: 2,
        after: Some(1),
        entries: vec![sent],
        ..Answer::default()
    };
    assert_eq!(held.noticed(&notice), Taken::Done);
    assert_eq!(held.read(&never_seen, held.openings()), Taken::Done);
    assert!(held.entry("e").is_some());
    // The chat has been told since that it's gone.
    let newer = Answer {
        as_of: 2,
        ..never_seen
    };
    held.read(&newer, held.openings());
    assert!(held.entry("e").is_none());
}

/// An older answer doesn't know that an entry is there again, nor that this
/// app needs it.
#[test]
fn an_older_answer_leaves_a_newer_wish() {
    let mut held = Held::new();
    held.opened(&three(1));
    held.noticed(&Answer {
        log: "a".into(),
        as_of: 5,
        after: Some(1),
        growth: vec![Growth::new("d", 5, 4, "more")],
        ..Answer::default()
    });
    assert_eq!(held.wanted().collect::<Vec<_>>(), ["d"]);
    let mut older = three(3);
    older.entries.pop();
    held.read(&older, held.openings());
    assert_eq!(held.wanted().collect::<Vec<_>>(), ["d"]);
}

/// A stretch that ends above its beginning says nothing. What is held stays
/// as it is, once.
#[test]
fn a_stretch_that_ends_above_its_beginning() {
    let mut held = Held::new();
    held.opened(&three(1));
    let before: Vec<Entry> = held.runs(View::Full)[0]
        .entries
        .iter()
        .map(|entry| (*entry).clone())
        .collect();
    let wrong = Answer {
        log: "a".into(),
        as_of: 1,
        stretches: vec![
            Stretch::new(Some("d".into()), Some("b".into())),
            Stretch::new(Some("c".into()), Some("c".into())),
        ],
        ..Answer::default()
    };
    for _ in 0..3 {
        held.read(&wrong, held.openings());
        let runs = held.runs(View::Full);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].entries.iter().copied().eq(before.iter()));
    }
}

/// The computer can't say anything about an entry this app has an old version
/// of. The place is read again instead of asking for the name for ever.
#[test]
fn a_name_without_an_answer_makes_its_place_old() {
    let mut held = Held::new();
    held.opened(&three(1));
    held.noticed(&Answer {
        log: "a".into(),
        as_of: 5,
        after: Some(1),
        growth: vec![Growth::new("d", 5, 4, "more")],
        ..Answer::default()
    });
    assert!(!held.runs(View::Full)[0].old);
    held.is_unanswered("b");
    assert!(!held.runs(View::Full)[0].old);
    held.is_unanswered("d");
    assert_eq!(held.wanted().count(), 0);
    assert!(held.runs(View::Full)[0].old);
    let mut again = three(5);
    again.after = None;
    held.read(&again, held.openings());
    assert!(!held.runs(View::Full)[0].old);
    assert_eq!(held.entry("d").unwrap().rev, 5);
}

/// A watch that is open for weeks sees many entries go. Only the last of them
/// are remembered.
#[test]
fn withdrawn_entries_are_forgotten_in_time() {
    let mut held = Held::new();
    held.opened(&three(1));
    for at in 2..5_000 {
        let mut gone = Entry::new(format!("x{at}"), Kind::Person);
        (gone.rev, gone.state) = (at, State::Withdrawn);
        held.noticed(&Answer {
            log: "a".into(),
            as_of: at,
            after: Some(at - 1),
            entries: vec![gone],
            ..Answer::default()
        });
    }
    assert!(held.is_withdrawn("x4999"));
    assert!(!held.is_withdrawn("x2"));
    assert!(held.count() < 1_100, "{}", held.count());
    // An answer that names one as never seen doesn't bring it back.
    held.read(
        &Answer {
            log: "a".into(),
            as_of: 4_999,
            never_seen: vec!["x4999".into()],
            ..Answer::default()
        },
        held.openings(),
    );
    assert!(held.is_withdrawn("x4999"));
}

/// What a screen asks for after a word: the one entry that grew. A list that
/// took another's place knows nothing of that one's numbers.
#[test]
fn a_screen_learns_what_changed_since_its_last_look() {
    let mut held = Held::new();
    assert_eq!(held.changed_since(held.changes()), None);
    held.opened(&three(1));
    let (looked, arranged) = (held.changes(), held.arrangement());
    assert_eq!(held.changed_since(looked), Some(vec![]));
    let mut after = 1;
    let mut tell = |held: &mut Held, id: &str, onto: u64| {
        let notice = Answer {
            log: "a".into(),
            as_of: after + 1,
            after: Some(after),
            growth: vec![Growth::new(id, after + 1, onto, " more")],
            ..Answer::default()
        };
        assert_eq!(held.noticed(&notice), Taken::Done);
        after += 1;
    };
    tell(&mut held, "d", 1);
    tell(&mut held, "d", 2);
    assert_eq!(held.changed_since(looked), Some(vec!["d"]));
    assert_eq!(held.arrangement(), arranged);
    let later = held.changes();
    tell(&mut held, "b", 1);
    assert_eq!(held.changed_since(later), Some(vec!["b"]));
    assert_eq!(held.changed_since(looked), Some(vec!["b", "d"]));
    held.takes_over();
    assert_eq!(held.changed_since(later), None);
    assert_eq!(held.changed_since(held.changes()), Some(vec![]));
}
