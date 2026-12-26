//! What every app must decide alike when a chat reads at a level of detail.
//!
//! - [`who`] decides whose words a row holds: the person's, a voice call's
//!   hand-off, the agent's message to the person, an ask it filed, or the
//!   person's answer to an ask, and whether an agent's plain text is its words
//!   to the person. Chat Views' chat list is made by it.
//! - [`call_words`] picks a call's words from its view's `summary`.
//! - [`levels`] is the table of kinds and levels the apps pin.
//! - [`moving_line`] says what the agent is doing now.
//! - [`hidden_quotes`] says which `say` messages show no quote: one that
//!   answers the person's latest message, which is right above it.
//!
//! Which entries stand in the chat and which join a stretch of work is decided
//! by the apps, from the chat list's entries.

mod levels;
mod moving;
mod quotes;
pub mod who;
mod words;

pub use levels::{levels, Kind, KindSettings, Level, Settings, Stretches, Table, LEVELS_JSON};
pub use moving::{moving_line, MovingLine};
pub use quotes::{hidden_quotes, Quoting};
pub use who::speaks_by_method;
pub use words::{call_words, Words, WorkKind};

#[cfg(test)]
mod tests;
