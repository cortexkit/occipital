//! A service, a bad network and an app with up to three screens, at random.
//!
//! The service holds a chat that somebody works in. Watches and reads fail, get
//! lost, come late and in any order; the service starts anew, the chat moves to
//! another log. The screens scroll, leave, come back, change their view and go
//! to places.
//!
//! On the way nothing vanishes from a screen that the service still has. When
//! the network is good again and nothing happens any more, each screen shows
//! exactly what the service has there, and nothing more is asked.
//!
//! `LIST_WORLD_CASES=50000` plays more of them, `LIST_WORLD_CASE=17` one again,
//! and `LIST_WORLD_LOUD=1` with it tells its story.

use super::service::{bytes, call_key, App, Dice, Service};
use super::*;
use std::collections::VecDeque;

struct Line {
    id: AskId,
    view: View,
    /// Up to which number the service has said everything. `None` before the
    /// opening.
    said: Option<u64>,
    queue: VecDeque<Value>,
    signed: Millis,
    /// Nothing comes over it any more, and nobody says so.
    dead: bool,
}

struct Pane {
    view: View,
    height: usize,
    /// The first entry in sight and its place. `None` at the chat's end, where
    /// the screen goes along with what comes.
    top: Option<(String, String)>,
    told: Sees,
}

struct World {
    dice: Dice,
    app: App,
    service: Service,
    line: Option<Line>,
    /// What the service has answered, on its way.
    answers: Vec<(AskId, Value)>,
    panes: BTreeMap<Screen, Pane>,
    connected: bool,
    allowed: bool,
    /// How many reads have failed since the last change of the log.
    failed: u32,
    /// The last event made another log's list the one that is drawn.
    has_moved: bool,
    /// What somebody wants to go to, and the service's number at that time.
    going: Option<(Target, u64)>,
    loud: bool,
}

fn refused(code: &str) -> Failure {
    Failure::Refused {
        code: code.into(),
        message: "no".into(),
        detail: None,
    }
}

/// Places grow by one letter with each move of the chat.
fn is_same_log(a: &Entry, b: &Entry) -> bool {
    a.place.starts_with('~') || b.place.starts_with('~') || a.place.len() == b.place.len()
}

impl World {
    fn new(case: u64) -> Self {
        let mut dice = Dice::new(case);
        let limits = Limits {
            read: 2 + dice.below(20) as u32,
            ahead: 1 + dice.below(12),
            held: 30 + dice.below(120),
        };
        let entries = match dice.once_in(50) {
            true => 1_000 + dice.below(3_000),
            false => dice.below(150),
        };
        let mut world = Self {
            dice,
            app: App::new(None, limits),
            service: Service::with(entries as u64),
            line: None,
            answers: Vec::new(),
            panes: BTreeMap::new(),
            connected: true,
            allowed: true,
            failed: 0,
            has_moved: false,
            going: None,
            loud: std::env::var_os("LIST_WORLD_LOUD").is_some(),
        };
        world.give(Event::Watch(true));
        world.comes(Screen(0));
        world
    }

    fn rows(&self, view: View) -> Vec<Entry> {
        let runs = self.app.follow.held().runs(view);
        runs.into_iter()
            .flat_map(|run| run.entries)
            .cloned()
            .collect()
    }

    /// What `screen` has told the follower that it shows.
    fn in_sight(&self, pane: &Pane) -> Vec<Entry> {
        let rows = self.rows(pane.view);
        let at = |id: &String| rows.iter().position(|row| row.id == *id);
        let range = match &pane.told.between {
            // It has shown nothing yet, and stands at the end.
            None => {
                let runs = self.app.follow.held().runs(pane.view);
                let last = runs.last().map_or(0, |run| run.entries.len());
                rows.len() - last.min(pane.height)..rows.len()
            }
            Some((first, last)) => match (at(first), at(last)) {
                (Some(first), Some(last)) if first <= last => first..last + 1,
                _ => 0..0,
            },
        };
        rows[range].to_vec()
    }

    fn give(&mut self, event: Event) -> Output {
        if self.loud {
            let text = match &event {
                Event::Notice(id, bytes) => {
                    format!("Notice {id:?} {}", String::from_utf8_lossy(bytes))
                }
                Event::Answer(id, Ok(bytes)) => {
                    format!("Answer {id:?} {}", String::from_utf8_lossy(bytes))
                }
                event => format!("{event:?}"),
            };
            eprintln!("{} {text}", self.app.now);
        }
        // The person takes a screen that scrolls away from what it showed.
        let stands = |screen: &Screen| !matches!(&event, Event::Shows(it, _) if it == screen);
        let before: Vec<(View, bool, Vec<Entry>)> = self
            .panes
            .iter()
            .filter(|(screen, _)| stands(screen))
            .map(|(_, pane)| (pane.view, pane.told.at_end, self.in_sight(pane)))
            .collect();
        let told = match &event {
            Event::Shows(screen, sees) => self.panes.get_mut(screen).zip(Some(sees)),
            _ => None,
        };
        if let Some((pane, sees)) = told {
            pane.told = sees.clone();
        }

        let is_tick = matches!(event, Event::Tick);
        let out = self.app.give(event);
        if is_tick {
            // Reads that never got an answer.
            self.failed += out.drop.len() as u32;
        }
        if self.loud {
            eprintln!("    {out:?}");
        }
        for (view, is_at_the_end, seen) in before {
            self.nothing_vanished(view, is_at_the_end, &seen);
        }
        if std::mem::take(&mut self.has_moved) {
            self.failed = 0;
        }

        let watch = self.app.watch.as_ref();
        if watch.map(|ask| ask.id) != self.line.as_ref().map(|line| line.id) {
            self.line = watch.map(|ask| Line {
                id: ask.id,
                view: match &ask.what {
                    What::Watch { view, .. } | What::Read { view, .. } => *view,
                },
                said: None,
                queue: VecDeque::new(),
                signed: self.app.now,
                dead: false,
            });
        }
        let reads = &self.app.reads;
        self.answers
            .retain(|(id, _)| reads.iter().any(|ask| ask.id == *id));
        if let Some(found) = &out.found {
            self.arrives(found);
        }
        if out.draw && !self.dice.once_in(4) {
            self.draws();
        }
        out
    }

    fn nothing_vanished(&mut self, view: View, is_at_the_end: bool, seen: &[Entry]) {
        let rows = self.rows(view);
        for entry in seen {
            let is_as_it_was = (self.service.get(&entry.id)).is_some_and(|thing| thing.is(entry));
            // At the end, new entries push older ones out of sight.
            let below = rows.iter().filter(|row| row.place > entry.place).count();
            let is_pushed_out = is_at_the_end && below >= self.app.follow.limits().page();
            assert!(
                !is_as_it_was || is_pushed_out || rows.iter().any(|row| row.id == entry.id),
                "{} has vanished from a screen of {view:?} that showed {:?}",
                entry.id,
                seen.iter().map(|entry| &entry.id).collect::<Vec<_>>()
            );
        }
        let (Some(top), Some(row)) = (seen.first(), rows.first()) else {
            return;
        };
        if is_same_log(top, row) {
            return;
        }
        // What is drawn now is the list of another log. A screen at the end
        // stands at that one's end. In the middle, the message at the top is still
        // there, unless the reads for it failed again and again.
        let message = top.message.as_ref();
        let is_there = message.is_some_and(|name| self.service.find(name).is_some());
        if !is_at_the_end && view == View::Full && is_there && self.failed < PATIENCE {
            assert!(
                rows.iter().any(|row| row.message.as_ref() == message),
                "the message {message:?} at the top has vanished with the old log"
            );
        }
        self.has_moved = true;
    }

    fn arrives(&mut self, found: &Found) {
        let Some((target, n)) = self.going.take() else {
            panic!("nobody went anywhere: {found:?}");
        };
        match found {
            Found::Here(id) => {
                let view = self.app.follow.view();
                let rows = self.rows(view);
                let row = rows.iter().find(|row| row.id == *id);
                let row = row.expect("what was found can be drawn");
                assert!(match &target {
                    Target::Entry(name) | Target::Message(name) =>
                        row.id == *name || row.message.as_ref() == Some(name),
                    Target::Call(key) => call_key(&row.id) == *key,
                });
                let top = (row.id.clone(), row.place.clone());
                let mut panes = self.panes.iter_mut().filter(|(_, pane)| pane.view == view);
                if let Some((_, pane)) = panes.next() {
                    pane.top = Some(top);
                }
                self.draws();
            }
            Found::Gone => {
                let thing = self.service.finds(&target);
                let was_there = thing
                    .is_some_and(|thing| thing.rev <= n && thing.is_in(self.app.follow.view()));
                assert!(!was_there, "{target:?} is there");
            }
            Found::Failed(_) => {}
        }
    }

    /// Each screen lays out what is held now, and says what it shows.
    fn draws(&mut self) {
        for screen in self.panes.keys().copied().collect::<Vec<_>>() {
            self.draws_one(screen, 0);
        }
    }

    /// `by` is how many rows the screen scrolls down, or up.
    fn draws_one(&mut self, screen: Screen, by: isize) {
        let Some(pane) = self.panes.get(&screen) else {
            return;
        };
        let rows = self.rows(pane.view);
        let last_top = rows.len().saturating_sub(pane.height);
        let top = pane.top.as_ref().and_then(|(id, place)| {
            rows.iter()
                .position(|row| row.id == *id)
                .or_else(|| rows.iter().position(|row| row.place >= *place))
        });
        let top = top.unwrap_or(last_top).saturating_add_signed(by);
        let height = pane.height;
        let pane = self.panes.get_mut(&screen).expect("it's there");
        pane.top = rows
            .get(top)
            .filter(|_| top < last_top)
            .map(|row| (row.id.clone(), row.place.clone()));
        let at_end = pane.top.is_none();
        let top = top.min(last_top);
        let last = (top + height).min(rows.len()).checked_sub(1);
        let ends = rows.get(top).zip(last.and_then(|last| rows.get(last)));
        let sees = Sees {
            view: pane.view,
            at_end,
            between: ends.map(|(first, last)| (first.id.clone(), last.id.clone())),
        };
        if sees != pane.told {
            self.give(Event::Shows(screen, sees));
        }
    }

    fn comes(&mut self, screen: Screen) {
        let view = match self.dice.once_in(3) {
            true => View::Full,
            false => View::Simple,
        };
        let told = Sees {
            view,
            at_end: true,
            between: None,
        };
        let pane = Pane {
            view,
            height: 1 + self.dice.below(10),
            top: None,
            told: told.clone(),
        };
        self.panes.insert(screen, pane);
        self.give(Event::Shows(screen, told));
    }

    fn leaves(&mut self, screen: Screen) {
        self.panes.remove(&screen);
        if self.panes.is_empty() {
            self.going = None;
        }
        self.give(Event::Leaves(screen));
        if self.dice.once_in(2) {
            let most = self.dice.below(40);
            self.give(Event::Rests(most));
        }
    }

    /// Who leaves and comes back finds everything as it was.
    fn leaves_and_comes_back(&mut self, screen: Screen) {
        let Some(pane) = self.panes.get(&screen) else {
            return;
        };
        let (view, told) = (pane.view, pane.told.clone());
        let before = self.rows(view);
        if self.panes.len() == 1 {
            self.going = None;
        }
        self.app.give(Event::Leaves(screen));
        self.give(Event::Shows(screen, told));
        assert_eq!(self.rows(view), before);
    }

    /* --------------------------------------------------------- the network */

    fn lives(&mut self) {
        let moment = self.service.lives(&mut self.dice);
        let Some(line) = &mut self.line else { return };
        if let Some(said) = line.said {
            let notice = self.service.tells(line.view, said, &moment);
            line.said = Some(self.service.n);
            line.signed = self.app.now;
            line.queue.push_back(notice);
        }
    }

    /// The service answers the watch, or its next notice arrives.
    fn hears(&mut self) {
        let Some(line) = self.line.as_mut().filter(|line| !line.dead) else {
            return;
        };
        if line.said.is_none() {
            if let Some(ask) = &self.app.watch {
                line.queue.push_back(self.service.says(&ask.what));
                line.said = Some(self.service.n);
            }
        } else if let Some(notice) = line.queue.pop_front() {
            let id = line.id;
            self.give(Event::Notice(id, bytes(&notice)));
        }
    }

    fn sign(&mut self) {
        let Some(line) = &mut self.line else { return };
        if let Some(said) = line.said {
            let sign = self.service.tells(line.view, said, &Default::default());
            line.queue.push_back(sign);
            line.said = Some(self.service.n);
            line.signed = self.app.now;
        }
    }

    fn answers_a_read(&mut self) {
        let answers = &self.answers;
        let open = |ask: &&Ask| answers.iter().all(|(id, _)| *id != ask.id);
        let open: Vec<&Ask> = self.app.reads.iter().filter(open).collect();
        if !open.is_empty() {
            let ask = open[self.dice.below(open.len())];
            self.answers.push((ask.id, self.service.says(&ask.what)));
        }
    }

    fn hears_an_answer(&mut self) {
        if !self.answers.is_empty() {
            let at = self.dice.below(self.answers.len());
            let (id, answer) = self.answers.swap_remove(at);
            self.give(Event::Answer(id, Ok(bytes(&answer))));
        }
    }

    fn loses_a_read(&mut self) {
        if !self.app.reads.is_empty() {
            let at = self.dice.below(self.app.reads.len());
            let id = self.app.reads[at].id;
            self.failed += 1;
            let failure = [Failure::RouteDead, refused("busy")][self.dice.below(2)].clone();
            self.give(Event::Answer(id, Err(failure)));
        }
    }

    fn loses_the_watch(&mut self) {
        let Some(line) = &mut self.line else { return };
        match self.dice.below(5) {
            0 => line.dead = true,
            at => {
                let result = [
                    Ok(()),
                    Err(Failure::RouteDead),
                    Err(refused("watch_capacity")),
                    Err(refused("chat_not_readable")),
                ];
                let id = line.id;
                self.give(Event::Ended(id, result[at - 1].clone()));
            }
        }
    }

    fn time_passes(&mut self, by: Millis) {
        self.app.now += by;
        if (self.line.as_ref()).is_some_and(|line| self.app.now >= line.signed + 20_000) {
            self.sign();
        }
        for _ in 0..20 {
            if self.app.wake_at.is_none_or(|at| at > self.app.now) {
                return;
            }
            self.give(Event::Tick);
        }
        panic!("it wants to be woken again and again");
    }

    fn screen(&mut self) -> Screen {
        Screen(self.dice.below(3) as u64)
    }

    fn goes_somewhere(&mut self) {
        if self.panes.is_empty() {
            return;
        }
        let any = self.service.any(&mut self.dice, 300);
        let target = match (any, self.dice.below(8)) {
            (None, _) | (_, 0) => Target::Entry("nothing".into()),
            (_, 1) => Target::Message("nothing".into()),
            (Some(thing), 2) => Target::Entry(thing.id),
            (Some(thing), 3) => Target::Call(call_key(&thing.id)),
            (Some(thing), _) => match thing.message {
                Some(message) => Target::Message(message),
                None => Target::Entry(thing.id),
            },
        };
        // The numbers of another log are no measure.
        self.going = Some((target.clone(), self.service.n));
        self.give(Event::Find(target));
    }

    fn does_something(&mut self) {
        let by = self.dice.below(2_000) as Millis;
        self.time_passes(by);
        let screen = self.screen();
        match self.dice.below(44) {
            0..=9 => self.lives(),
            10..=19 => self.hears(),
            20..=23 => self.answers_a_read(),
            24..=27 => self.hears_an_answer(),
            28..=33 => {
                let by = self.dice.below(24) as isize - 15;
                self.draws_one(screen, by);
            }
            34 => self.leaves_and_comes_back(screen),
            35 if self.panes.contains_key(&screen) => self.leaves(screen),
            35 => self.comes(screen),
            36 => self.goes_somewhere(),
            37 => self.loses_a_read(),
            38 => self.loses_the_watch(),
            39 => {
                self.connected = !self.connected;
                self.give(Event::Connection(self.connected));
            }
            40 if !self.connected || self.dice.once_in(2) => {
                self.connected = true;
                self.give(Event::Connection(true));
            }
            40 => {
                // One notice gets lost although the watch stands.
                if let Some(line) = self.line.as_mut().filter(|_| self.app.stands) {
                    line.queue.pop_front();
                }
            }
            41 => {
                match self.dice.below(6) {
                    0 => self.service.starts_anew(),
                    1 | 2 => {
                        let drops = self.dice.below(5);
                        let renames = self.dice.once_in(2);
                        self.service.moves(drops, renames);
                        if let Some((_, n)) = &mut self.going {
                            *n = 0;
                        }
                    }
                    _ => return,
                }
                // Some watches go on into the new numbers, the others end.
                if self.dice.once_in(2) {
                    self.loses_the_watch();
                }
            }
            42 => {
                self.allowed = !self.allowed || self.dice.once_in(2);
                self.give(Event::Watch(self.allowed));
            }
            _ => {
                if let Some(pane) = self.panes.get_mut(&screen) {
                    pane.view = match pane.view {
                        View::Full => View::Simple,
                        View::Simple => View::Full,
                    };
                    self.draws_one(screen, 0);
                }
            }
        }
    }

    /* ------------------------------------------------------------ the rest */

    /// The network is good again, and nothing happens any more.
    fn comes_to_rest(&mut self) {
        if self.loud {
            eprintln!("REST");
        }
        self.give(Event::Connection(true));
        self.give(Event::Watch(true));
        if self.app.follow.refused().is_some() {
            // Only who opens the chat anew has it asked again.
            self.leaves(Screen(0));
            self.comes(Screen(0));
        }
        if self.panes.is_empty() {
            self.comes(Screen(0));
        }
        let before = self.app.asked.len();
        let mut quiet = 0;
        for _ in 0..2_000 {
            if quiet == 3 {
                break;
            }
            self.draws();
            let is_dead = self.line.as_ref().is_none_or(|line| line.dead);
            if is_dead {
                let at = self.app.wake_at.expect("it opens the watch again");
                self.time_passes(at.saturating_sub(self.app.now));
            } else if self
                .line
                .as_ref()
                .is_some_and(|line| line.said.is_none() || !line.queue.is_empty())
            {
                self.hears();
            } else if !self.answers.is_empty() {
                self.hears_an_answer();
            } else if !self.app.reads.is_empty() {
                self.answers_a_read();
            } else {
                // A pause may last, and the signs of life go on meanwhile.
                let asked = self.app.asked.len();
                self.time_passes(20_000);
                self.hears();
                let waits = !self.app.follow.reads.is_empty();
                quiet = match asked == self.app.asked.len() && !waits {
                    true => quiet + 1,
                    false => 0,
                };
            }
        }
        assert_eq!(quiet, 3, "it never comes to rest");
        let asks = self.app.asked.len() - before;
        assert!(asks < 60, "it asked {asks} times");
        assert!(self.app.follow.trouble().is_none());
        assert!(self.app.follow.next.is_none());
        let limits = self.app.follow.limits();
        for pane in self.panes.values() {
            let its = self.service.seen(pane.view);
            let at = |id: &String| {
                let at = its.iter().position(|thing| thing.id == *id);
                at.unwrap_or_else(|| panic!("the service has no {id}"))
            };
            let range = match &pane.told.between {
                None => its.len().saturating_sub(limits.page())..its.len(),
                Some((first, last)) => {
                    let end = match pane.told.at_end {
                        true => its.len(),
                        false => at(last) + 1 + limits.ahead(),
                    };
                    at(first).saturating_sub(limits.ahead())..end.min(its.len())
                }
            };
            let its = &its[range];
            let Some(first) = its.first() else { continue };
            let runs = self.app.follow.held().runs(pane.view);
            let run = runs.iter().find(|run| run.stretch.covers(&first.place));
            let run = run.expect("what is on a screen is held");
            assert!(!run.old, "something on a screen is old");
            let start = run.entries.iter().position(|entry| entry.id == first.id);
            let start = start.expect("the first entry is there");
            let held = &run.entries[start..];
            assert!(held.len() >= its.len(), "something is missing on a screen");
            for (thing, entry) in its.iter().zip(held) {
                assert!(thing.is(entry), "{thing:?} is drawn as {entry:?}");
            }
        }
        let chat = self.app.follow.held().chat().expect("a chat has a state");
        assert_eq!(chat.text(), Some(self.service.chat.as_str()));
    }
}

fn plays(case: u64) {
    let mut world = World::new(case);
    for _ in 0..20 + world.dice.below(250) {
        world.does_something();
    }
    world.comes_to_rest();
}

#[test]
fn whatever_happens_each_screen_ends_with_what_the_service_has() {
    let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    if let Some(case) = number("LIST_WORLD_CASE") {
        return plays(case);
    }
    let cases = number("LIST_WORLD_CASES").unwrap_or(2_000);
    let threads = std::thread::available_parallelism().map_or(1, usize::from) as u64;
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for first in 0..threads {
            let failed = &failed;
            scope.spawn(move || {
                for case in (first..cases).step_by(threads as usize) {
                    if std::panic::catch_unwind(|| plays(case)).is_err() {
                        failed.lock().unwrap().push(case);
                    }
                }
            });
        }
    });
    let mut failed = failed.into_inner().unwrap();
    failed.sort_unstable();
    assert!(
        failed.is_empty(),
        "{} of {cases} chats fail, play one again with LIST_WORLD_CASE={:?}",
        failed.len(),
        &failed[..failed.len().min(8)]
    );
}
