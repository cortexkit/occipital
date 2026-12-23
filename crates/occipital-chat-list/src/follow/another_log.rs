//! Changing over to a chat that someone else counts now.
//!
//! Versions and places mean nothing under another log, so the new list is
//! filled beside the old one. Only names lead from one to the other: an
//! entry's own, and that of the stored message it belongs to.

use super::shape::{above, runs, up_to, Shape};
use super::window::{short_end, Question, Window};
use super::{Limits, Need, Of, Target};
use crate::{Entry, Held, View};

/// The new list, while the old one is still drawn.
#[derive(Debug)]
pub(super) struct Next {
    pub(super) held: Held,
    /// What was at the top of a screen and isn't in the new log, in that view.
    gone: Vec<(View, Target)>,
}

/// What a screen will show in the new list, by the names of its first and its
/// last entry, or `None` at the chat's end. And what is still missing for that.
pub(super) type Move = (Option<(String, String)>, Option<Question>);

impl Next {
    pub(super) fn new(held: Held) -> Self {
        Self {
            held,
            gone: Vec::new(),
        }
    }

    /// Whether `target` is held in `view`.
    pub(super) fn has(&self, view: View, target: &Target) -> bool {
        let runs = runs(&self.held, view);
        let mut entries = runs.iter().flat_map(|run| &run.entries);
        entries.any(|entry| match target {
            Target::Entry(id) => entry.id == *id,
            Target::Message(name) => entry.message.as_ref() == Some(name),
        })
    }

    pub(super) fn is_gone(&mut self, view: View, target: &Target) {
        self.gone.push((view, target.clone()));
    }

    /// Where `window`, which shows a part of `old`, goes in the new list.
    /// `shape` is that of the new list.
    pub(super) fn takes(&self, window: &Window, old: &Held, shape: &Shape, limits: Limits) -> Move {
        let view = window.view;
        let ask = |of: Of| Question {
            need: Need::OnScreen,
            view,
            entries: limits.read(),
            of,
        };
        let at_the_end = || {
            let of = short_end(shape, view, limits);
            (None, of.map(ask))
        };
        let Some((first, _)) = &window.between else {
            return at_the_end();
        };

        // The entry at the top of the screen, and how many the screen shows.
        let mut shown: Vec<&Entry> = Vec::new();
        if let Some((top, bottom)) = window.places() {
            for run in runs(old, view) {
                let (from, to) = (above(&run.entries, top), up_to(&run.entries, bottom));
                shown.extend(run.entries.get(from..to).unwrap_or_default());
            }
        }
        let id = shown.first().map_or(&first.id, |entry| &entry.id);
        let message = shown.first().and_then(|entry| entry.message.as_ref());
        let target = match message {
            Some(name) => Target::Message(name.clone()),
            None => Target::Entry(id.clone()),
        };

        let new = runs(&self.held, view);
        let is_it = |entry: &&Entry| entry.id == *id;
        let is_its_message =
            |entry: &&Entry| message.is_some() && entry.message.as_ref() == message;
        let find = |is: &dyn Fn(&&Entry) -> bool| {
            new.iter()
                .find_map(|run| Some((run, run.entries.iter().position(is)?)))
        };
        let Some((run, at)) = find(&is_it).or_else(|| find(&is_its_message)) else {
            return match self.gone.contains(&(view, target.clone())) {
                true => at_the_end(),
                false => (None, Some(ask(Of::Around(target)))),
            };
        };
        let end = at.saturating_add(shown.len().max(1));
        let there = run.entries.get(at..end.min(run.entries.len()));
        let there = there.unwrap_or_default();
        let (Some(top), Some(bottom)) = (there.first(), there.last()) else {
            return at_the_end();
        };
        let missing = match (run.old, &run.stretch.before) {
            (true, _) => Some(top.place.clone()),
            (false, Some(before)) if end > run.entries.len() => Some(before.clone()),
            _ => None,
        };
        let ids = (top.id.clone(), bottom.id.clone());
        let of = missing.map(Of::From);
        (Some(ids), of.map(ask))
    }
}
