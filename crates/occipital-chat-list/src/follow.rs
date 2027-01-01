//! What to ask Chat Views for one chat, and when, so that the list is whole
//! wherever somebody looks at it.
//!
//! [`Follow`] waits for nothing. The app hands it what happened as an
//! [`Event`], with the time it happened at, and does what the [`Output`] says.
//! It doesn't know which chat it is, and it reports a failure as a code and
//! never as a sentence to show: an app has both.
//!
//! # The rules
//!
//! 1. **The watch.** It stands while the app allows one ([`Event::Watch`]) and
//!    the connection is there, whether or not somebody looks. It goes on from
//!    what is held ([`Held::resume`]).
//! 2. **The view.** The watch speaks of the whole chat as soon as one screen
//!    shows more than the Simple view, and stays that way: a whole list serves
//!    both views. A change from Simple to whole opens the watch anew, and the
//!    screen keeps what it shows until the answer is there.
//! 3. **A missing notice** ([`Taken::Missed`]) or a silent watch
//!    ([`Line::is_silent`]) opens the watch again at once, without a word to the
//!    person.
//! 4. **An early answer** ([`Taken::Early`]) is kept and given again after each
//!    notice. A late one ([`Taken::Late`]) is dropped, and asked for again if
//!    it's still needed.
//! 5. **What is read.** After every event the follower looks at what is held and
//!    at what each screen shows, and asks for what is missing there, most
//!    needed first ([`Need`]): entries whose words don't fit together
//!    ([`Held::wanted`]), what is old on the screen ([`Run::old`]), and what
//!    comes next above or below it. It never asks a question twice at the same
//!    time, and nothing for a chat that no screen shows. When what a screen
//!    shows after an answer still leaves something to ask in that direction,
//!    the next read there asks for twice as many entries, up to 200. It begins
//!    at [`Limits::read`] again as soon as a [`Sees`] that says something else
//!    than the last one leaves nothing to ask there. An app can draw hundreds of
//!    tool calls as one line, and would otherwise ask once for every thirty of
//!    them. For the same reason a screen at the chat's end names what it has in
//!    sight, like any other: that many entries are held there doesn't mean that
//!    they fill it. Only below such a screen nothing is asked for.
//! 6. **Going somewhere** ([`Event::Find`]) reads around that place. The hole
//!    between it and the rest stays until the reader comes near, and closes
//!    from the side they come from.
//! 7. **Another log** ([`Taken::OtherLog`]). The held list stays on screen. A new
//!    one is filled beside it, around the entry at the top of each screen by its
//!    stored message's name, or at the end for a screen that stands there. Then
//!    it takes the old one's place in one step.
//! 8. **Letting go.** Above [`Limits::held`] entries the stretch farthest from
//!    every screen goes, never the newest ones and never what is within
//!    [`Limits::ahead`] of a screen.
//! 9. **A refusal** that says no app may read the chat, or that it went on under
//!    another name, ends everything ([`Follow::refused`]) for as long as the same
//!    screens show it. An archived chat can come back, so it's asked again when a
//!    screen begins to show it.
//!    Any other failure is asked again after a pause that doubles, from one
//!    second to a minute, or as soon as a screen begins to show the chat. A
//!    watch that stood for ten seconds or sent anything after its first answer
//!    starts the pauses over.
//! 10. **Without a connection** nothing is asked and nothing is a failure. When it
//!     is back, all goes on at once.
//!
//! [`Line::is_silent`]: crate::Line::is_silent

mod another_log;
mod letting_go;
mod pause;
mod shape;
mod window;

use crate::calls;
#[cfg(doc)]
use crate::Run;
use crate::{Answer, Entry, Held, Kind, Taken, View};
use another_log::Next;
use letting_go::farthest;
use pause::{Failing, Quiet};
use serde_json::Value;
use shape::{runs, Shape};
use std::collections::{btree_map, BTreeMap};
use std::sync::atomic::{AtomicU64, Ordering};
use window::{Question, Window, MOST};

/// A moment on the app's clock, in milliseconds from any start. It never goes
/// back, and it goes on while the device sleeps.
pub type Millis = u64;

/// Names a read or a watch the follower asked for. Never used twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AskId(u64);

impl AskId {
    /// The number, for an app in another language.
    pub fn number(self) -> u64 {
        self.0
    }

    /// The question that [`Self::number`] named.
    pub fn from_number(number: u64) -> Self {
        Self(number)
    }
}

/// Why a read or a watch failed. The app has the words.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The service's own answer.
    Refused {
        code: String,
        message: String,
        detail: Option<Value>,
    },
    /// The way to the service went away.
    RouteDead,
    /// Anything else, for the log.
    Other(String),
}

/// Names one place that shows chats: a pane, a dialog. The app gives the
/// numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Screen(pub u64);

/// What an app chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// How many entries one answer has at most.
    pub read: u32,
    /// What comes next is asked for once it is this many entries from a
    /// screen's edge.
    pub ahead: usize,
    /// How many entries of one chat stay in memory.
    pub held: usize,
}

/// What a screen shows of the chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sees {
    pub view: View,
    /// It stands at the chat's end and goes along when more comes. What it names
    /// in [`Self::between`] is only read if it is missing: it doesn't hold the
    /// screen there.
    pub at_end: bool,
    /// The names of the first and the last entry in sight. `None` before the
    /// screen has shown any. It then counts as one at the chat's end, whatever
    /// [`Self::at_end`] says.
    ///
    /// When the first line in sight is a fold, the first is the oldest entry
    /// under it, and when the last line is one, the last is the newest entry
    /// under it. With the newest one named for the first line, everything under
    /// the fold would count as being above the screen, nothing more would be
    /// asked for, and the reader would be stuck at the top.
    pub between: Option<(String, String)>,
}

/// A place in the chat to go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An entry, by its name.
    Entry(String),
    /// What a stored message became, by the message's name.
    Message(String),
    /// A call, or a message sent with one, by the call's key.
    Call(String),
}

impl Target {
    /// Whether `entry` is it, or a part of it.
    fn is(&self, entry: &Entry) -> bool {
        match self {
            Self::Entry(id) => entry.id == *id,
            Self::Message(name) => entry.message.as_ref() == Some(name),
            Self::Call(key) => entry.content.get("callKey").and_then(Value::as_str) == Some(key),
        }
    }
}

#[derive(Debug)]
pub enum Event {
    /// What a screen shows from now on. An app may hand it in with every step
    /// of a scroll: one that leaves nothing to do costs next to nothing.
    Shows(Screen, Sees),
    Leaves(Screen),
    /// Nobody has looked at the chat for a while: of what is held, about so
    /// many entries stay, namely the newest ones and those around the place
    /// that was shown last. It does nothing while a screen shows the chat, and
    /// what comes afterwards adds to it, so an app may say it again.
    Rests(usize),
    /// Whether the chat may have a watch. Without one it keeps what is held.
    Watch(bool),
    /// The app's connection went away or came back.
    Connection(bool),
    Find(Target),
    /// A watch sent something. The first is its opening.
    Notice(AskId, Vec<u8>),
    /// A watch ended or was refused, also when it never opened.
    Ended(AskId, Result<(), Failure>),
    Answer(AskId, Result<Vec<u8>, Failure>),
    /// The moment that [`Output::wake_at`] named has come.
    Tick,
}

/// What the app does after an event.
#[derive(Debug, Default)]
pub struct Output {
    /// Watches to close, and reads that nobody needs any more. A read that is
    /// already out may be left alone: its answer does no harm.
    pub drop: Vec<AskId>,
    /// What to ask for, most needed first. The app keeps the order between
    /// chats as well and decides how many go out at once.
    pub asks: Vec<Ask>,
    /// What is held changed, or [`Follow::trouble`] or [`Follow::refused`]
    /// did: draw again.
    pub draw: bool,
    /// What became of the last [`Event::Find`].
    pub found: Option<Found>,
    /// Hand in [`Event::Tick`] at this moment. It replaces the last one.
    pub wake_at: Option<Millis>,
    /// Lines for the app's log.
    pub log: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: AskId,
    pub need: Need,
    pub what: What,
}

/// How much somebody waits for an answer, the most first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    /// Something on a screen is missing or old.
    OnScreen,
    /// It is near a screen's edge.
    Near,
    /// Nobody looks at the chat.
    Later,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Watch {
        view: View,
        entries: u32,
        /// What is held already: who counts, and up to which number.
        after: Option<(String, u64)>,
    },
    Read {
        view: View,
        entries: u32,
        of: Of,
    },
}

/// Which part of a chat a read is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Of {
    /// The entries right above this place.
    Before(String),
    /// This place and the entries below it.
    From(String),
    /// What stands around it, about as many on both sides.
    Around(Target),
    /// These entries, by name, at most a hundred.
    Entries(Vec<String>),
}

/// What became of a place to go to.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// It is held now. This is the first entry of it, by name.
    Here(String),
    /// The chat doesn't have it any more, or never had it.
    Gone,
    /// It couldn't be read.
    Failed(Failure),
}

/// One chat: what is held of it and what is asked for it.
#[derive(Debug)]
pub struct Follow {
    limits: Limits,
    held: Held,
    refused: Option<Failure>,
    /// What [`Self::trouble`] said after the last event.
    trouble: Option<Failure>,
    /// The list under another log, until it covers what the screens show.
    next: Option<Next>,
    screens: BTreeMap<Screen, Window>,
    /// A place that no screen shows, or not yet: what a screen showed last
    /// before it left, or what [`Event::Find`] led to. It is not let go, so
    /// that it's there for whoever comes.
    stays: Option<Window>,
    find: Option<Target>,
    /// Something held is more than the Simple view.
    whole: bool,
    allowed: bool,
    connected: bool,
    watch: Watch,
    failing: Failing,
    /// The watch was opened again without a pause, and hasn't shown since that
    /// this helped.
    hurried: bool,
    reads: Vec<Read>,
    /// The shape of [`Self::feed`]. `None` when that has changed since.
    shape: Option<Shape>,
    /// The arrangement of what is held that the shape was made of.
    shaped: u64,
}

#[derive(Debug)]
enum Watch {
    /// There is none, and it is opened as soon as it may be.
    Closed,
    /// It failed and is opened again then.
    Paused(Millis),
    Open(Open),
}

#[derive(Debug)]
struct Open {
    id: AskId,
    view: View,
    quiet: Quiet,
    /// When its opening came.
    opened: Option<Millis>,
    /// An opening with only locally queued messages precedes a refusal. It cannot
    /// confirm anything about messages already stored by the runner.
    has_chat: bool,
}

/// A question that was asked. It stays until its answer is taken in, so that it
/// isn't asked a second time.
#[derive(Debug)]
struct Read {
    id: AskId,
    view: View,
    of: Of,
    /// [`Held::openings`] when it was asked.
    openings: u32,
    state: ReadState,
    failing: Failing,
}

#[derive(Debug)]
enum ReadState {
    Asked(Quiet),
    /// Its answer is newer than what the watch has told so far.
    Early(Quiet, Answer),
    /// Its answer was taken in. If the same is still missing, the answer
    /// didn't help, and asking again at once wouldn't either.
    Answered,
    /// It failed and is asked again then.
    Paused(Millis),
}

/// A watch that stood for so long starts the pauses over.
const STOOD: Millis = 10_000;

/// A question that failed so often doesn't keep a screen on the old log.
const PATIENCE: u32 = 3;

/// The most names one read can have.
const MOST_NAMES: usize = 100;

impl Limits {
    fn read(&self) -> u32 {
        self.read.clamp(1, MOST)
    }

    fn ahead(&self) -> usize {
        self.ahead.max(1)
    }

    /// What is held at the chat's end for a screen that stands there and hasn't
    /// said yet how much it shows. That is taken to be up to an answer's worth.
    fn page(&self) -> usize {
        self.ahead().max(self.read() as usize)
    }
}

fn next_id() -> AskId {
    static LAST: AtomicU64 = AtomicU64::new(0);
    AskId(LAST.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Whether the service says that no app may read the chat, that its messages are
/// missing and in no backup, that the chat is archived, or that it went on with
/// another chat program under another name. None of it changes by asking again.
fn is_final(failure: &Failure) -> bool {
    let Failure::Refused { code, detail, .. } = failure else {
        return false;
    };
    let told = |name: &str| detail.as_ref()?.get(name)?.as_str();
    let archive = || told("archive");
    match code.as_str() {
        "session_unknown" => told("cause") == Some("session_left"),
        "chat_not_readable" | "session_not_backed_up" => true,
        "session_held_elsewhere" | "session_moved" => archive().is_some_and(|id| !id.is_empty()),
        _ => false,
    }
}

/// Whether the service can't look for a name in this chat at all. It never
/// will, so it isn't asked again.
fn is_unsupported(failure: &Failure) -> bool {
    matches!(failure, Failure::Refused { code, .. } if code == "unsupported")
}

/// Whether an answer says anything but "I'm still here".
fn says_something(answer: &Answer) -> bool {
    !(answer.entries.is_empty()
        && answer.growth.is_empty()
        && answer.stretches.is_empty()
        && answer.never_seen.is_empty())
}

impl Follow {
    /// A chat nothing shows yet. `kept` is what the app has of it on its disk
    /// ([`Self::keep`], read with [`Held::from_kept`]). Reading a long chat takes
    /// a slow phone tens of milliseconds, so an app does it where nobody waits.
    pub fn new(kept: Option<Held>, limits: Limits) -> Self {
        let held = kept.unwrap_or_default();
        Self {
            limits,
            // A watch of the Simple view wouldn't tell of changes in the rest.
            whole: !held.runs(View::Full).is_empty(),
            held,
            refused: None,
            trouble: None,
            next: None,
            screens: BTreeMap::new(),
            stays: None,
            find: None,
            allowed: false,
            connected: true,
            watch: Watch::Closed,
            failing: Failing::default(),
            hurried: false,
            reads: Vec::new(),
            shape: None,
            shaped: 0,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// What there is to draw.
    pub fn held(&self) -> &Held {
        &self.held
    }

    /// The end known to be current in the displayed log. Unlike `Held::resume`,
    /// this excludes a saved copy while the watch opens or changes logs.
    pub fn watched_end(&self, view: View) -> Option<(&str, u64)> {
        let Watch::Open(open) = &self.watch else {
            return None;
        };
        if !open.has_chat
            || self.next.is_some()
            || (open.view == View::Simple && view == View::Full)
        {
            return None;
        }
        self.held.resume(view)
    }

    /// No app may read this chat, as far as is known: it's asked again when a
    /// screen begins to show the chat. What is held can still be drawn.
    pub fn refused(&self) -> Option<&Failure> {
        self.refused.as_ref()
    }

    /// Why nothing new comes at the moment. `None` also while the first pause
    /// after a failure lasts: most failures are over by then.
    pub fn trouble(&self) -> Option<&Failure> {
        self.trouble.as_ref()
    }

    /// What to write to the app's disk, the newest entries first, at most so
    /// many and at most about so many bytes. Empty when there is nothing.
    pub fn keep(&self, entries: usize, bytes: usize) -> Vec<u8> {
        self.held.keep(entries, bytes)
    }

    pub fn handle(&mut self, event: Event, now: Millis) -> Output {
        let mut out = Output::default();
        // A screen that says something else than before. An app can say again
        // what a screen shows after each drawing.
        let mut moved = None;
        // Neither leaving nor coming back changes what is drawn: who does both
        // at once finds what stood there.
        let same = match &event {
            Event::Leaves(_) => true,
            Event::Shows(screen, _) => !self.screens.contains_key(screen),
            _ => false,
        };
        match event {
            Event::Shows(screen, sees) => {
                // Whoever opens the chat now wants to know how it is now.
                if !self.screens.contains_key(&screen) {
                    if self.refused.take().is_some() {
                        out.draw = true;
                    }
                    // Nor would they wait out a pause that began while nobody
                    // looked. The next one is as long as it would have been.
                    if matches!(self.watch, Watch::Paused(_)) {
                        self.watch = Watch::Closed;
                    }
                }
                self.whole |= sees.view == View::Full;
                let window = match self.screens.entry(screen) {
                    btree_map::Entry::Occupied(window) => {
                        let window = window.into_mut();
                        if window.shows(sees) {
                            moved = Some(screen);
                        }
                        window
                    }
                    btree_map::Entry::Vacant(new) => {
                        moved = Some(screen);
                        new.insert(Window::new(sees))
                    }
                };
                // The next answer may take away what the screen names.
                window.find(&self.held);
            }
            Event::Leaves(screen) => {
                let left = self.screens.remove(&screen).map(Window::left);
                self.stays = left.or(self.stays.take());
                if self.screens.is_empty() {
                    self.find = None;
                    self.drop_reads(&mut out);
                }
            }
            Event::Rests(most) => {
                if self.screens.is_empty() && self.find.is_none() {
                    self.cut_to(most, &mut out);
                }
            }
            Event::Watch(allowed) => {
                self.allowed = allowed;
                self.rests_unless_it_may_ask(&mut out);
            }
            Event::Connection(there) => {
                self.connected = there;
                self.rests_unless_it_may_ask(&mut out);
            }
            Event::Find(target) => match &self.refused {
                Some(failure) => out.found = Some(Found::Failed(failure.clone())),
                None => {
                    self.find = Some(target);
                    if self.next.is_none() {
                        self.look_for_it(false, &mut out);
                    }
                }
            },
            Event::Notice(id, bytes) => self.noticed(id, &bytes, now, &mut out),
            Event::Ended(id, result) => self.ended(id, result, now, &mut out),
            Event::Answer(id, result) => self.answered(id, result, now, &mut out),
            Event::Tick => {}
        }
        if self.refused.is_none() {
            self.settle(moved, same, now, &mut out);
        }
        let mut reads = self.reads.iter();
        let trouble =
            (self.failing.trouble()).or_else(|| reads.find_map(|it| it.failing.trouble()));
        if self.trouble.as_ref() != trouble {
            self.trouble = trouble.cloned();
            out.draw = true;
        }
        out
    }

    /// The list that answers go into: the new one while another log is filled.
    fn feed(&mut self) -> &mut Held {
        match &mut self.next {
            Some(next) => &mut next.held,
            None => &mut self.held,
        }
    }

    /// What the watch speaks of.
    fn view(&self) -> View {
        match self.whole {
            true => View::Full,
            false => View::Simple,
        }
    }

    /* ------------------------------------------------------ what happened */

    /// Without a connection, or while the app doesn't allow a watch, nothing is
    /// asked, and nothing that failed before counts.
    fn rests_unless_it_may_ask(&mut self, out: &mut Output) {
        if self.allowed && self.connected {
            return;
        }
        self.close(out);
        self.failing = Failing::default();
        self.hurried = false;
    }

    /// Closes the watch. Reads count only beside the watch they were asked
    /// under, so they go with it.
    fn close(&mut self, out: &mut Output) {
        if let Watch::Open(open) = std::mem::replace(&mut self.watch, Watch::Closed) {
            out.drop.push(open.id);
        }
        self.drop_reads(out);
    }

    fn drop_reads(&mut self, out: &mut Output) {
        let on_the_way = self.reads.drain(..).filter(Read::is_on_the_way);
        out.drop.extend(on_the_way.map(|read| read.id));
    }

    fn noticed(&mut self, id: AskId, bytes: &[u8], now: Millis, out: &mut Output) {
        let Watch::Open(open) = &mut self.watch else {
            return;
        };
        if open.id != id {
            return;
        }
        open.quiet = Quiet::since(now);
        let is_opening = open.opened.is_none();
        let answer = match calls::answer(bytes) {
            Ok(answer) => answer,
            Err(error) => {
                out.drop.push(id);
                return self.watch_failed(Some(Failure::Other(error)), now, out);
            }
        };
        if is_opening {
            open.opened = Some(now);
            // Every opening brings the entry `chat`, except the one answer that
            // comes right before a refusal, with only the messages that wait or
            // weren't delivered. That one ends no trouble, or the app's line about
            // it would go and come back with every attempt.
            open.has_chat = answer.entries.iter().any(|entry| entry.kind == Kind::Chat);
            if open.has_chat {
                self.failing.heard();
            }
            return self.opened(&answer, out);
        }
        match self.feed().noticed(&answer) {
            Taken::Done => {}
            // Another log also begins with an opening, which brings the newest
            // entries.
            _ => return self.open_again("a notice is missing", now, out),
        }
        self.failing = Failing::default();
        self.hurried = false;
        self.took(&answer, out);
        self.take_the_early_ones(now, out);
    }

    fn opened(&mut self, answer: &Answer, out: &mut Output) {
        if self.held.opened(answer) == Taken::Done {
            self.next = None;
        } else {
            let taken = self.next.as_mut().map(|next| next.held.opened(answer));
            if taken != Some(Taken::Done) {
                let mut held = Held::new();
                held.opened(answer);
                self.next = Some(Next::new(held));
            }
        }
        self.shape = None;
        self.took(answer, out);
    }

    /// An answer was taken in.
    fn took(&mut self, answer: &Answer, out: &mut Output) {
        // Words that come in change nothing about what is held, and where.
        if self.shaped != self.feed().arrangement() {
            self.shape = None;
        }
        out.draw |= says_something(answer) && self.next.is_none();
    }

    /// Opens the watch again without a pause and without a word to the person.
    /// But not twice in a row: a service that always leaves something out would
    /// be asked without end.
    fn open_again(&mut self, why: &str, now: Millis, out: &mut Output) {
        out.log
            .push(format!("chat list: {why}, opening the watch again"));
        self.starts_over_if_it_stood(now);
        self.close(out);
        if self.hurried {
            self.watch_failed(None, now, out);
        } else {
            self.hurried = true;
        }
    }

    /// The pauses begin anew after a watch that stood for a while.
    fn starts_over_if_it_stood(&mut self, now: Millis) {
        let Watch::Open(open) = &self.watch else {
            return;
        };
        if open
            .opened
            .is_some_and(|at| now.saturating_sub(at) >= STOOD)
        {
            self.failing = Failing::default();
            self.hurried = false;
        }
    }

    fn ended(&mut self, id: AskId, result: Result<(), Failure>, now: Millis, out: &mut Output) {
        if matches!(&self.watch, Watch::Open(open) if open.id == id) {
            self.watch_failed(result.err(), now, out);
        }
    }

    fn watch_failed(&mut self, failure: Option<Failure>, now: Millis, out: &mut Output) {
        let failure = match failure {
            Some(failure) if is_final(&failure) => return self.is_refused(failure, out),
            failure => failure,
        };
        self.starts_over_if_it_stood(now);
        out.log.push(match &failure {
            Some(failure) => format!("chat list: the watch failed: {failure:?}"),
            None => "chat list: the watch ended".to_owned(),
        });
        // It has ended, so there is nothing to close.
        self.watch = Watch::Paused(now.saturating_add(self.failing.fail(failure)));
        self.drop_reads(out);
    }

    /// Nobody may read this chat, so nothing more is asked for these screens.
    fn is_refused(&mut self, failure: Failure, out: &mut Output) {
        out.log.push(format!("chat list: refused: {failure:?}"));
        self.close(out);
        self.failing = Failing::default();
        self.hurried = false;
        self.next = None;
        if self.find.take().is_some() {
            out.found = Some(Found::Failed(failure.clone()));
        }
        self.refused = Some(failure);
        out.draw = true;
    }

    fn answered(
        &mut self,
        id: AskId,
        result: Result<Vec<u8>, Failure>,
        now: Millis,
        out: &mut Output,
    ) {
        let is_it = |read: &Read| read.id == id && matches!(read.state, ReadState::Asked(_));
        let Some(at) = self.reads.iter().position(is_it) else {
            return;
        };
        let mut read = self.reads.swap_remove(at);
        // If it's ahead of the watch, it now waits for that, no longer for the
        // app.
        read.state = ReadState::Asked(Quiet::since(now));
        let bytes = result.and_then(|bytes| calls::answer(&bytes).map_err(Failure::Other));
        match bytes {
            Ok(answer) => self.take(read, answer, now, out),
            Err(failure) if is_final(&failure) => {
                self.is_refused(failure, out);
            }
            Err(failure) => {
                out.log
                    .push(format!("chat list: a read failed: {failure:?}"));
                if self.is_found_by(&read) {
                    self.find = None;
                    out.found = Some(Found::Failed(failure));
                } else if let (Of::Around(target), true) = (&read.of, is_unsupported(&failure)) {
                    self.was_asked_for(read.view, target, false);
                } else {
                    self.reads.push(read.failed(Some(failure), now));
                }
            }
        }
    }

    /// Whether `read` was asked for the place somebody wants to go to.
    fn is_found_by(&self, read: &Read) -> bool {
        let of = match &read.of {
            Of::Around(target) => Some(target),
            _ => None,
        };
        // A screen may have asked the same of the Simple view, which doesn't show
        // everything.
        let is_whole = read.view == self.view();
        self.next.is_none() && is_whole && of.is_some() && of == self.find.as_ref()
    }

    /// The watch has told more, so answers that were ahead of it may count now.
    fn take_the_early_ones(&mut self, now: Millis, out: &mut Output) {
        let is_early = |read: &&Read| matches!(read.state, ReadState::Early(..));
        let early: Vec<AskId> = self.reads.iter().filter(is_early).map(|it| it.id).collect();
        for id in early {
            // An answer before it may have ended the watch, and all reads.
            let Some(at) = self.reads.iter().position(|read| read.id == id) else {
                return;
            };
            let mut read = self.reads.swap_remove(at);
            if let ReadState::Early(quiet, answer) = read.state {
                read.state = ReadState::Asked(quiet);
                self.take(read, answer, now, out);
            }
        }
    }

    fn take(&mut self, mut read: Read, answer: Answer, now: Millis, out: &mut Output) {
        match self.feed().read(&answer, read.openings) {
            Taken::Done => {}
            Taken::Early => {
                if let ReadState::Asked(quiet) = read.state {
                    read.state = ReadState::Early(quiet, answer);
                }
                return self.reads.push(read);
            }
            // What is missing is looked for anew.
            Taken::Late => return,
            _ => return self.open_again("a read answers for another log", now, out),
        }
        if let Of::Entries(ids) = &read.of {
            for id in ids {
                self.feed().is_unanswered(id);
            }
        }
        self.took(&answer, out);
        for window in self.screens.values_mut() {
            window.answered(read.view, &read.of);
        }
        if self.is_found_by(&read) {
            self.look_for_it(true, out);
        }
        if let Of::Around(target) = &read.of {
            self.was_asked_for(read.view, target, true);
        }
        read.state = ReadState::Answered;
        self.reads.push(read);
    }

    /// The chat was asked for what stands around `target`, and `read` says
    /// whether it could look for it. A screen that wants to show a place the
    /// chat doesn't have stands at the end.
    fn was_asked_for(&mut self, view: View, target: &Target, read: bool) {
        if let Some(next) = &mut self.next {
            if !read || !next.has(view, target) {
                next.is_gone(view, target);
            }
            return;
        }
        for window in self.screens.values_mut() {
            window.find(&self.held);
            let first = window.between.as_ref().map(|(first, _)| &first.id);
            let is_it = matches!(target, Target::Entry(id) if Some(id) == first);
            if is_it && window.places().is_none() {
                window.goes_to_the_end();
            }
        }
    }

    /// Looks for the place somebody wants to go to in what is held. `read` says
    /// that the chat was just read around it.
    fn look_for_it(&mut self, read: bool, out: &mut Output) {
        let Some(target) = &self.find else { return };
        let view = self.view();
        let runs = runs(&self.held, view);
        let mut first = None;
        for run in &runs {
            if let Some(at) = run.entries.iter().position(|entry| target.is(entry)) {
                // The run may begin in the middle of the message.
                let is_cut =
                    at == 0 && run.stretch.from.is_some() && matches!(target, Target::Message(_));
                if read || !is_cut {
                    first = run.entries.get(at).map(|entry| entry.id.clone());
                }
                break;
            }
        }
        let found = match first {
            Some(id) => {
                let sees = Sees {
                    view,
                    at_end: false,
                    between: Some((id.clone(), id.clone())),
                };
                let mut window = Window::new(sees);
                window.find(&self.held);
                self.stays = Some(window);
                Found::Here(id)
            }
            None if read => Found::Gone,
            None => return,
        };
        self.find = None;
        out.found = Some(found);
    }

    /* ------------------------------------------------------- what to do now */

    /// Everything that is asked for is asked for here, after every event, by
    /// what is held and what the screens show. `moved` is a screen that shows
    /// something else now, and `same` that what is drawn has to stay as it is.
    fn settle(&mut self, moved: Option<Screen>, same: bool, now: Millis, out: &mut Output) {
        if self.allowed && self.connected {
            self.keep_the_watch(now, out);
        }
        let mut is_ready = false;
        if matches!(&self.watch, Watch::Open(open) if open.opened.is_some()) {
            let waits = self.change_over(same, out);
            if !same {
                self.let_go(out);
            }
            is_ready = same && self.next.is_some() && waits.is_empty();
            let questions = self.missing(moved, waits);
            self.ask(questions, now, out);
        }
        // A new log that waits for nothing else is drawn right after this.
        out.wake_at = match is_ready {
            true => Some(now),
            false => self.wakes_at(),
        };
    }

    fn keep_the_watch(&mut self, now: Millis, out: &mut Output) {
        match &self.watch {
            Watch::Open(open) if open.quiet.is_silent(now) => {
                self.open_again("the watch is silent", now, out);
            }
            Watch::Open(open) if open.view != self.view() => self.close(out),
            Watch::Paused(until) if *until <= now => self.watch = Watch::Closed,
            _ => {}
        }
        if !matches!(self.watch, Watch::Closed) {
            return;
        }
        let (id, view) = (next_id(), self.view());
        let held = self.feed().resume(view);
        let after = held.map(|(log, after)| (log.to_owned(), after));
        out.asks.push(Ask {
            id,
            need: match self.screens.is_empty() {
                true => Need::Later,
                false => Need::OnScreen,
            },
            what: What::Watch {
                view,
                entries: self.limits.read(),
                after,
            },
        });
        self.watch = Watch::Open(Open {
            id,
            view,
            quiet: Quiet::since(now),
            opened: None,
            has_chat: false,
        });
    }

    /// Makes [`Self::shape`] if what it is of has changed.
    fn look(&mut self) {
        if self.shape.is_none() {
            let (whole, limits) = (self.whole, self.limits);
            self.shape = Some(Shape::of(self.feed(), whole, limits));
            self.shaped = self.feed().arrangement();
        }
    }

    /// Draws the list of the new log from now on, if it has what the screens
    /// show. Otherwise says what it still waits for.
    fn change_over(&mut self, same: bool, out: &mut Output) -> Vec<Question> {
        if self.next.is_none() {
            return Vec::new();
        }
        let (moves, waits) = self.moves();
        if same || waits.iter().any(|question| !self.is_hopeless(question)) {
            return waits;
        }
        if let Some(next) = self.next.take() {
            self.held = next.held;
            self.held.takes_over();
        }
        for (window, between) in self.screens.values_mut().zip(moves) {
            if window.at_end {
                window.begins_anew();
                continue;
            }
            let view = window.view;
            let at_end = between.is_none();
            *window = Window::new(Sees {
                view,
                at_end,
                between,
            });
        }
        // Its places are the old log's.
        self.stays = None;
        out.draw = true;
        Vec::new()
    }

    /// Where the screens go in the new log, and what is missing for that.
    fn moves(&mut self) -> (Vec<Option<(String, String)>>, Vec<Question>) {
        self.look();
        let (Some(next), Some(shape)) = (&self.next, &self.shape) else {
            return Default::default();
        };
        for window in self.screens.values_mut() {
            window.find(&self.held);
        }
        let windows = self.screens.values();
        let moves = windows.map(|window| next.takes(window, &self.held, shape, self.limits));
        let (moves, waits): (Vec<_>, Vec<_>) = moves.unzip();
        (moves, waits.into_iter().flatten().collect())
    }

    /// The question failed again and again. The rest of the new log is worth
    /// more than this place.
    fn is_hopeless(&self, question: &Question) -> bool {
        let mut reads = self.reads.iter();
        reads.any(|read| question.is_for(read.view, &read.of) && read.failing.times() >= PATIENCE)
    }

    fn let_go(&mut self, out: &mut Output) {
        // It would make the answers late that are on their way.
        if self.next.is_some() || self.reads.iter().any(Read::is_on_the_way) {
            return;
        }
        // Only what was just taken in can be too much.
        if self.shape.is_none() {
            self.cut_to(self.limits.held, out);
        }
    }

    /// Lets go what is farthest from every screen until about `most` entries
    /// are left, or only those that are needed.
    fn cut_to(&mut self, most: usize, out: &mut Output) {
        if self.next.is_some() {
            return;
        }
        let limits = Limits {
            held: most,
            ..self.limits
        };
        loop {
            self.look();
            if self
                .shape
                .as_ref()
                .is_none_or(|shape| shape.entries <= most)
            {
                return;
            }
            for window in self.screens.values_mut().chain(&mut self.stays) {
                window.find(&self.held);
            }
            let windows = self.screens.values().chain(&self.stays);
            let stretch = farthest(&self.held, self.view(), windows, limits);
            let Some(stretch) = stretch else { return };
            self.held.let_go(&stretch);
            self.shape = None;
            out.draw = true;
        }
    }

    /// Everything that is missing now. `waits` is what the list of a new log
    /// needs before it can be drawn; nothing else is asked for until then.
    fn missing(&mut self, moved: Option<Screen>, waits: Vec<Question>) -> Vec<Question> {
        let mut questions = Vec::new();
        if self.screens.is_empty() {
            return questions;
        }
        let view = self.view();
        let wanted: Vec<String> = {
            let reads = std::mem::take(&mut self.reads);
            let is_asked = |id: &str| {
                let mut reads = reads.iter();
                reads.any(
                    |read| matches!(&read.of, Of::Entries(ids) if ids.iter().any(|it| it == id)),
                )
            };
            let wanted = self.feed().wanted().filter(|id| !is_asked(id));
            let wanted = wanted.take(MOST_NAMES).map(str::to_owned).collect();
            self.reads = reads;
            wanted
        };
        if !wanted.is_empty() {
            questions.push(Question {
                need: Need::OnScreen,
                view,
                entries: wanted.len() as u32,
                of: Of::Entries(wanted),
            });
        }
        if self.next.is_some() {
            questions.extend(waits);
            return questions;
        }
        if let Some(target) = &self.find {
            questions.push(Question {
                need: Need::OnScreen,
                view,
                entries: self.limits.read(),
                of: Of::Around(target.clone()),
            });
        }
        self.look();
        let Some(shape) = &self.shape else {
            return questions;
        };
        for (screen, window) in &mut self.screens {
            window.find(&self.held);
            let moved = moved == Some(*screen);
            window.missing(shape, self.limits, moved, &mut questions);
        }
        questions
    }

    /// Asks each question that isn't asked yet, and forgets those that nobody
    /// has any more.
    fn ask(&mut self, questions: Vec<Question>, now: Millis, out: &mut Output) {
        let mut asks = Vec::new();
        for mut read in std::mem::take(&mut self.reads) {
            if read.is_silent(now) {
                out.drop.push(read.id);
                read = read.failed(None, now);
            }
            let question = questions
                .iter()
                .find(|question| question.is_for(read.view, &read.of));
            // Names are asked for together, and may be needed one by one.
            let is_wanted = matches!(&read.of, Of::Entries(ids)
                if self.feed().wanted().any(|id| ids.iter().any(|it| it == id)));
            let is_missing = question.is_some() || is_wanted;
            match read.state {
                ReadState::Asked(_) | ReadState::Early(..) => {}
                _ if !is_missing => continue,
                ReadState::Answered => read = read.failed(None, now),
                ReadState::Paused(until) if until <= now => {
                    read.id = next_id();
                    read.openings = self.feed().openings();
                    read.state = ReadState::Asked(Quiet::of_a_read(now));
                    let need = question.map_or(Need::OnScreen, |question| question.need);
                    asks.push(read.ask(need, question.map(|question| question.entries)));
                }
                ReadState::Paused(_) => {}
            }
            self.reads.push(read);
        }
        for question in questions {
            let is_it = |read: &Read| question.is_for(read.view, &read.of);
            if self.reads.iter().any(is_it) {
                continue;
            }
            let read = Read {
                id: next_id(),
                view: question.view,
                openings: self.feed().openings(),
                state: ReadState::Asked(Quiet::of_a_read(now)),
                failing: Failing::default(),
                of: question.of,
            };
            asks.push(read.ask(question.need, Some(question.entries)));
            self.reads.push(read);
        }
        asks.sort_by_key(|ask| ask.need);
        out.asks.append(&mut asks);
    }

    fn wakes_at(&self) -> Option<Millis> {
        let watch = match &self.watch {
            Watch::Closed => None,
            Watch::Paused(until) => Some(*until),
            Watch::Open(open) => Some(open.quiet.until),
        };
        let reads = self.reads.iter().filter_map(|read| match &read.state {
            ReadState::Asked(quiet) | ReadState::Early(quiet, _) => Some(quiet.until),
            ReadState::Answered => None,
            ReadState::Paused(until) => Some(*until),
        });
        reads.chain(watch).min()
    }
}

impl Read {
    fn is_on_the_way(&self) -> bool {
        matches!(self.state, ReadState::Asked(_) | ReadState::Early(..))
    }

    /// No answer comes any more, or the watch it has to wait for doesn't get
    /// that far.
    fn is_silent(&self, now: Millis) -> bool {
        match &self.state {
            ReadState::Asked(quiet) | ReadState::Early(quiet, _) => quiet.is_silent(now),
            _ => false,
        }
    }

    fn failed(mut self, failure: Option<Failure>, now: Millis) -> Self {
        let pause = self.failing.fail(failure);
        self.state = ReadState::Paused(now.saturating_add(pause));
        self
    }

    fn ask(&self, need: Need, entries: Option<u32>) -> Ask {
        let names = match &self.of {
            Of::Entries(ids) => ids.len() as u32,
            _ => 1,
        };
        Ask {
            id: self.id,
            need,
            what: What::Read {
                view: self.view,
                entries: entries.unwrap_or(names),
                of: self.of.clone(),
            },
        }
    }
}

#[cfg(test)]
pub(super) mod service;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod world;
