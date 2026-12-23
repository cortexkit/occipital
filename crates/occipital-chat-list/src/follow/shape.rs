//! How much is held of a chat, and where.
//!
//! [`Held::runs`] sorts everything that is held, so the follower calls it only
//! when something new was taken in. What it needs of the runs between two
//! answers is their [`Shape`], which stays small however long the chat is: a
//! screen that scrolls is compared with it.

use super::Limits;
use crate::{Entry, Held, Run, Stretch, View};

/// [`Held::runs`], and in tests how often it was asked for.
pub(super) fn runs(held: &Held, view: View) -> Vec<Run<'_>> {
    #[cfg(test)]
    work::RUNS.set(work::RUNS.get() + 1);
    held.runs(view)
}

/// An entry's place, and in tests how often one was looked at.
pub(super) fn place(entry: &Entry) -> &str {
    #[cfg(test)]
    work::ENTRIES.set(work::ENTRIES.get() + 1);
    &entry.place
}

/// Counted so that a test can say that a long chat costs no more than a short
/// one.
#[cfg(test)]
pub(super) mod work {
    use std::cell::Cell;

    thread_local! {
        pub static RUNS: Cell<usize> = const { Cell::new(0) };
        pub static ENTRIES: Cell<usize> = const { Cell::new(0) };
    }
}

/// How many of `entries`, which are sorted by place, stand above `at`.
pub(super) fn above(entries: &[&Entry], at: &str) -> usize {
    entries.partition_point(|entry| place(entry) < at)
}

/// How many of `entries` stand at `at` or above it.
pub(super) fn up_to(entries: &[&Entry], at: &str) -> usize {
    entries.partition_point(|entry| place(entry) <= at)
}

#[derive(Debug)]
pub(super) struct Shape {
    full: Vec<Piece>,
    simple: Vec<Piece>,
    /// How many entries are held in the two views together.
    pub(super) entries: usize,
}

/// A [`Run`] without its entries.
#[derive(Debug)]
pub(super) struct Piece {
    pub(super) stretch: Stretch,
    pub(super) old: bool,
    pub(super) entries: usize,
    /// A screen that begins at this place or above it has fewer than
    /// [`Limits::ahead`] entries above it in this run. `None` when the run has
    /// no more than that altogether.
    short_above: Option<String>,
    /// The same for one that ends at this place or below it.
    short_below: Option<String>,
}

impl Shape {
    /// `whole` says whether anything but the Simple view is held.
    pub(super) fn of(held: &Held, whole: bool, limits: Limits) -> Self {
        let full = match whole {
            true => runs(held, View::Full),
            false => Vec::new(),
        };
        let simple = runs(held, View::Simple);
        let count = |runs: &[Run<'_>]| -> usize { runs.iter().map(|run| run.entries.len()).sum() };
        // What lies in a whole run and is simple is in both.
        let mut twice = 0;
        for run in &full {
            for simple in &simple {
                let end = match &run.stretch.before {
                    Some(before) => above(&simple.entries, before),
                    None => simple.entries.len(),
                };
                let from = run.stretch.from.as_deref();
                let start = from.map_or(0, |from| above(&simple.entries, from));
                twice += end.saturating_sub(start);
            }
        }
        Self {
            entries: (count(&full) + count(&simple)).saturating_sub(twice),
            full: full.iter().map(|run| Piece::of(run, limits)).collect(),
            simple: simple.iter().map(|run| Piece::of(run, limits)).collect(),
        }
    }

    pub(super) fn pieces(&self, view: View) -> &[Piece] {
        match view {
            View::Full => &self.full,
            View::Simple => &self.simple,
        }
    }
}

impl Piece {
    fn of(run: &Run<'_>, limits: Limits) -> Self {
        let (entries, ahead) = (&run.entries, limits.ahead());
        let at = |at: Option<usize>| Some(place(entries.get(at?)?).to_owned());
        Self {
            stretch: run.stretch.clone(),
            old: run.old,
            entries: entries.len(),
            short_above: at(ahead.checked_sub(1)),
            short_below: at(entries.len().checked_sub(ahead)),
        }
    }

    pub(super) fn is_short_above(&self, top: &str) -> bool {
        self.short_above.as_deref().is_none_or(|short| top <= short)
    }

    pub(super) fn is_short_below(&self, bottom: &str) -> bool {
        let short = self.short_below.as_deref();
        short.is_none_or(|short| bottom >= short)
    }
}
