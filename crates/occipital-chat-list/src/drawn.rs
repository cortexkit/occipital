//! What a screen shows of a chat, and which of its rows became different.

use std::collections::HashMap;

use crate::held::{Held, Run};
use crate::wire::Entry;

/// The rows one screen shows of a chat. Two screens of one [`Held`], or its
/// two views side by side, have one each.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    rows: Vec<Row>,
    /// [`Held::arrangement`] and [`Held::changes`] of the last call.
    arrangement: u64,
    changes: u64,
}

/// A row as the screen shows it. It names the entry and doesn't hold it.
#[derive(Clone, Debug)]
struct Row {
    id: String,
    look: u64,
    /// How many bytes of words it shows.
    words: usize,
}

/// `gone` of the screen's rows, from the row `from` on, become `rows`. All
/// others stay as they are.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Cut<'a> {
    pub from: usize,
    pub gone: usize,
    pub rows: Vec<Change<'a>>,
}

/// What becomes of a row in a [`Cut`]. Indexes count the screen's rows as they
/// were before it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Change<'a> {
    /// That row, as it is.
    Same(usize),
    /// That row, with these words more.
    Words { row: usize, more: &'a str },
    /// An entry that is new on the screen or looks different.
    Entry(&'a Entry),
}

impl Drawn {
    pub fn new() -> Self {
        Self::default()
    }

    /// What turns the rows of the last call into those of `runs`, which
    /// [`Held::runs`] of `held` gave, one run below the other. `None` when
    /// nothing looks different. A change of the view is a cut like any other.
    pub fn next<'a>(&mut self, held: &Held, runs: &[Run<'a>]) -> Option<Cut<'a>> {
        let entries: Vec<&'a Entry> = runs.iter().flat_map(|run| &run.entries).copied().collect();
        let since = (self.changes, self.arrangement);
        (self.changes, self.arrangement) = (held.changes(), held.arrangement());
        // Each view has its own stretches, so a change of the view can bring other
        // rows although nothing moved, even as many as before.
        let shown = |(entry, row): (&&Entry, &Row)| entry.id == row.id;
        if since.1 == self.arrangement
            && entries.len() == self.rows.len()
            && entries.iter().zip(&self.rows).all(shown)
        {
            if let Some(changed) = held.changed_since(since.0) {
                return self.reworded(held, &entries, &changed);
            }
        }
        let rows: Vec<Row> = entries.iter().map(|entry| Row::of(held, entry)).collect();
        let before = std::mem::replace(&mut self.rows, rows);
        let is_same = |(a, b): &(&Row, &Row)| a.look == b.look && a.id == b.id;
        let from = before.iter().zip(&self.rows).take_while(is_same).count();
        if from == before.len() && from == self.rows.len() {
            return None;
        }
        let end = before[from..]
            .iter()
            .rev()
            .zip(self.rows[from..].iter().rev())
            .take_while(is_same)
            .count();
        let (old, new) = (from..before.len() - end, from..self.rows.len() - end);
        let was: HashMap<&str, usize> = old.clone().map(|at| (&*before[at].id, at)).collect();
        let rows = new.map(|at| {
            let (row, entry) = (&self.rows[at], entries[at]);
            let Some(&at) = was.get(&*row.id) else {
                return Change::Entry(entry);
            };
            before[at].becomes(at, row, held, entry)
        });
        Some(Cut {
            from,
            gone: old.len(),
            rows: rows.collect(),
        })
    }

    /// As [`Self::next`], where the rows are the same ones and only those named
    /// in `changed` can look different. A word that comes in changes one row,
    /// and the others of a long chat needn't be gone through for it.
    fn reworded<'a>(
        &mut self,
        held: &Held,
        entries: &[&'a Entry],
        changed: &[&str],
    ) -> Option<Cut<'a>> {
        let different = |at: &usize| {
            let row = &self.rows[*at];
            changed.contains(&row.id.as_str()) && held.look(&row.id).now != row.look
        };
        let from = (0..self.rows.len()).find(different)?;
        let last = (from..self.rows.len()).rfind(different)?;
        let rows = (from..=last).map(|at| {
            let row = Row::of(held, entries[at]);
            let before = std::mem::replace(&mut self.rows[at], row);
            before.becomes(at, &self.rows[at], held, entries[at])
        });
        let rows = rows.collect();
        Some(Cut {
            from,
            gone: last + 1 - from,
            rows,
        })
    }
}

impl Row {
    fn of(held: &Held, entry: &Entry) -> Self {
        Self {
            id: entry.id.clone(),
            look: held.look(&entry.id).now,
            words: entry.text().map_or(0, str::len),
        }
    }

    /// What this row, the screen's `at`th, becomes as `row` of `entry`.
    fn becomes<'a>(&self, at: usize, row: &Self, held: &Held, entry: &'a Entry) -> Change<'a> {
        if self.look == row.look {
            return Change::Same(at);
        }
        let more = entry.text().and_then(|text| text.get(self.words..));
        match more.filter(|_| self.look >= held.look(&row.id).whole) {
            Some(more) => Change::Words { row: at, more },
            None => Change::Entry(entry),
        }
    }
}
