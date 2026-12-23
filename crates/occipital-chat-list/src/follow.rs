//! What to ask Chat Views for one chat, and when, so that the list is whole
//! wherever somebody looks at it.
//!
//! [`Follow`] waits for nothing. The app hands it what happened as an
//! [`Event`], with the time it happened at, and does what the [`Output`] says.
//! It doesn't know which chat it is, nor any words for the person: an app has
//! both.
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
//!    at [`Limits::read`] again as soon as a [`Sees`] leaves nothing to ask
//!    there. Hundreds of calls can stand folded behind one line, and would
//!    otherwise take a question for every thirty.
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
//! 9. **A refusal** that says no app may read the chat ends everything
//!    ([`Follow::refused`]). Any other failure is asked again after a pause that
//!    doubles, from one second to a minute. A watch that stood for ten seconds
//!    or sent more than its opening starts the pauses over.
//! 10. **Without a connection** nothing is asked and nothing is a failure. When it
//!     is back, all goes on at once.
//!
//! [`Line::is_silent`]: crate::Line::is_silent

use crate::{Held, View};
#[cfg(doc)]
use crate::{Run, Taken};
use serde_json::Value;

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
    /// The names of the first and the last entry in sight. `None` when the
    /// screen stands at the chat's end, which it also does before it has shown
    /// anything.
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
}

#[derive(Debug)]
pub enum Event {
    /// What a screen shows from now on. An app may hand it in with every step
    /// of a scroll: one that leaves nothing to do costs next to nothing.
    Shows(Screen, Sees),
    Leaves(Screen),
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
    trouble: Option<Failure>,
}

impl Follow {
    /// A chat nothing shows yet. `kept` is what the app has of it on its disk
    /// ([`Self::keep`]).
    pub fn new(kept: Option<&[u8]>, limits: Limits) -> Self {
        Self {
            limits,
            held: kept.and_then(Held::from_kept).unwrap_or_default(),
            refused: None,
            trouble: None,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// What there is to draw.
    pub fn held(&self) -> &Held {
        &self.held
    }

    /// No app may read this chat. What is held can still be drawn.
    pub fn refused(&self) -> Option<&Failure> {
        self.refused.as_ref()
    }

    /// Why nothing new comes at the moment. `None` also while the first pause
    /// after a failure lasts: most are over by then.
    pub fn trouble(&self) -> Option<&Failure> {
        self.trouble.as_ref()
    }

    /// What to write to the app's disk, the newest entries first, at most so
    /// many and at most about so many bytes. Empty when there is nothing.
    pub fn keep(&self, entries: usize, bytes: usize) -> Vec<u8> {
        self.held.keep(entries, bytes)
    }

    pub fn handle(&mut self, _event: Event, _now: Millis) -> Output {
        todo!("the rules above")
    }
}
