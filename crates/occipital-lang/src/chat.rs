//! A chat as the person reads it at a level of detail: what stands in the
//! chat, what is hidden, and each stretch of work shut to one line.
//!
//! The phone and the desktop call these functions on the rows Chat Views
//! serves, so the same chat reads the same on both at every level.
//!
//! - [`who`] decides whose words a row holds: the person's, a voice call's
//!   hand-off, the agent's message to the person, an ask it filed, or the
//!   person's answer to an ask. Chat Views' Simple view uses the same rule.
//! - [`items`] turns one row into its items, each with an id that stays the
//!   same when a live block becomes its stored part and when older pages are
//!   added.
//! - [`call_words`] picks a call's words from its view's `summary`.
//! - [`levels`] is the table of kinds and levels both apps pin.
//! - [`Fold`] keeps a chat's items and answers what changed when items,
//!   words or settings change.
//! - [`moving_line`] says what the agent is doing now.
//! - [`hidden_quotes`] says which `say` messages show no quote: one that
//!   answers the person's latest message, which is right above it.
//!
//! Drawing, the person's open or shut choices, how many phrases fit on a
//! line, and a stretch's time and cost stay the apps' own.

mod fold;
mod items;
mod levels;
mod moving;
mod quotes;
pub mod who;
mod words;

pub use fold::{Change, Entry, Fold, How, MessageItems, Rekey, Renamed, Stretch, Update};
pub use items::{items, speaks_by_method, CallItem, Item, ItemKind, RowFacts};
pub use levels::{levels, Kind, KindSettings, Level, Settings, Stretches, Table, LEVELS_JSON};
pub use moving::{moving_line, MovingLine};
pub use quotes::{hidden_quotes, Quoting};
pub use words::{call_words, Words, WorkKind};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vectors;
