//! What the page of an agent's tool call shows, described once for every app.
//!
//! A [`Call`] is one tool call and what an app knows of it. [`choose`] answers
//! what to show: a [`View`] of parts in reading order, the page that the
//! tool's own module wrote, or that something is still being read. No part
//! says how it is drawn, so each app draws it in its own way.
//!
//! An app in Rust borrows its own values into a `Call`. An app that calls
//! through C hands a call as JSON to [`choose_json`] and reads the answer in
//! the form that the readme gives.
//!
//! Nothing here reads, keeps or starts anything. A tool, a state or an answer
//! that no builder knows ends at the call's plain fields and never at an
//! error.
#![forbid(unsafe_code)]
// The library runs inside apps, where a panic ends the app, and everything a
// page is made of comes from outside it.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::string_slice
    )
)]

mod board;
mod call;
mod choose;
pub mod clock;
mod code;
mod commands;
mod delegated;
mod diff;
mod fields;
mod files;
mod given;
mod held;
mod hiring;
mod letters;
mod memory;
mod object;
mod other;
mod outcome;
pub mod paths;
mod pictures;
mod pieces;
mod questions;
mod request;
pub mod resumed;
mod search;
pub mod sizes;
mod status;
#[cfg(test)]
mod tests;
mod text;
pub mod tool_name;
mod view;
pub mod words;
pub mod work_phase;
mod written;

pub use call::{Call, CommandRow, Ending, LiveShell, Media, ModulePage, RawValue, ShellRow};
pub use choose::{BUILDER_FIRST, Shown, choose, tools};
pub use clock::Zone;
pub use commands::{
    Notice, background_task, is_background_completion, missing_raw_result, reported,
    row_tells_the_end, shell_task_id,
};
pub use diff::{DiffLine, Hunk, PartHunk, PartPlainLine};
pub use given::{GivenCall, choose_json};
pub use outcome::{Ended, Outcome, Tone, outcome, unanswered_words};
pub use pieces::{Piece, kept};
pub use text::Text;
pub use view::{
    Action, Change, CompletionMark, Fact, FileMatches, Fold, Format, Head, HintStyle, Icon,
    MatchLine, MatchText, Opens, PICTURE_READ_LIMIT, Part, Party, PictureBudget, Refusal, Row,
    SourceMatches, StateKind, StoredFile, TableRow, View, WordsFold, picture_budget, source_runs,
};

/// The example in the readme, compiled as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct Readme;
