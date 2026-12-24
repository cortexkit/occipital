//! A chat as one list of entries, and the rule an app keeps it by.
//!
//! Chat Views serves a chat finished: every passage, thought, call and message
//! is an [`Entry`] with a name, a place and a version. Everything an app gets
//! about a chat (a page, the opening of a watch, each of its notices) is an
//! [`Answer`]. [`Held`] is what an app holds of the chat, and
//! [`Held::take`] the whole rule by which an answer changes it:
//!
//! 1. For each name the highest version counts, a withdrawn one included.
//! 2. What a stretch covers and doesn't bring is gone.
//! 3. Only what lies in a held stretch is drawn, sorted by place.
//!
//! [`Drawn`] is what one screen shows of it, and [`Drawn::next`] the rows that
//! became different.
//!
//! [`follow::Follow`] says what to ask for and when, and [`calls`] how that
//! looks on the wire.
//!
//! So it makes no difference in which order answers arrive or whether one
//! comes twice. The rule has no clock, compares no texts and matches nothing.
#![forbid(unsafe_code)]
// The library runs inside apps, where a panic ends the app.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod calls;
mod drawn;
pub mod follow;
mod held;
mod line;
#[cfg(test)]
mod tests;
mod wire;

pub use drawn::{Change, Cut, Drawn};
pub use held::{Held, Run, Taken};
pub use line::Line;
pub use wire::{Above, Answer, Entry, Growth, Kind, State, Stretch, View};
