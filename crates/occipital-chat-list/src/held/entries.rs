//! The entries an app holds, always in the order of their places.
//!
//! A word that comes in changes one entry and moves none. So the order is kept
//! rather than worked out for each drawing, which in a long chat cost far more
//! than everything else a word needs.

use std::collections::{HashMap, VecDeque};

use super::{next_look, Own};

/// How many changes are remembered. A screen draws after each answer, and one
/// answer seldom has more.
const CHANGES: usize = 256;

#[derive(Clone, Debug, Default)]
pub(super) struct Entries {
    slots: Vec<Option<Own>>,
    by_name: HashMap<String, usize>,
    /// The slots of all but the withdrawn ones, by place and name.
    order: Vec<usize>,
    free: Vec<usize>,
    /// Another number whenever an entry comes, goes, stands elsewhere or
    /// changes the views it is in.
    pub(super) arranged: u64,
    /// The last entries that came, went or look different, with a number that
    /// rises.
    changed: VecDeque<(u64, String)>,
    /// The changes after this number are all in `changed`.
    known_from: u64,
}

impl Entries {
    pub(super) fn get(&self, id: &str) -> Option<&Own> {
        self.slots.get(*self.by_name.get(id)?)?.as_ref()
    }

    /// An entry to change what it says. One that gets another place or state is
    /// put in anew with [`Self::insert`].
    pub(super) fn get_mut(&mut self, id: &str) -> Option<&mut Own> {
        self.slots.get_mut(*self.by_name.get(id)?)?.as_mut()
    }

    /// The entry `id` got more words.
    pub(super) fn grew(&mut self, id: &str) {
        if let Some(own) = self.get_mut(id) {
            let look = next_look();
            own.look = look;
            self.note(look, id);
        }
    }

    fn note(&mut self, number: u64, id: &str) {
        match self.changed.back_mut() {
            Some(last) if last.1 == id => last.0 = number,
            _ => self.changed.push_back((number, id.to_owned())),
        }
        if self.changed.len() > CHANGES {
            if let Some((number, _)) = self.changed.pop_front() {
                self.known_from = number;
            }
        }
    }

    /// The number of the last change.
    pub(super) fn changes(&self) -> u64 {
        let last = self.changed.back();
        last.map_or(self.known_from, |last| last.0)
    }

    pub(super) fn changed_since(&self, number: u64) -> Option<Vec<&str>> {
        if number == 0 || number < self.known_from {
            return None;
        }
        let newest = self.changed.iter().rev();
        let mut names: Vec<&str> = newest
            .take_while(|(at, _)| *at > number)
            .map(|(_, id)| id.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        Some(names)
    }

    /// From here on nobody can ask for what changed before.
    pub(super) fn forget_changes(&mut self) {
        self.changed.clear();
        self.known_from = next_look();
    }

    pub(super) fn insert(&mut self, own: Own) {
        self.note(own.look, &own.id);
        if let Some(held) = self.get_mut(&own.id) {
            if held.place == own.place
                && held.simple == own.simple
                && !held.is_withdrawn()
                && !own.is_withdrawn()
            {
                *held = own;
                return;
            }
        }
        self.take(&own.id);
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots.push(None);
            self.slots.len() - 1
        });
        if !own.is_withdrawn() {
            let at = self.stands(&own);
            self.order.insert(at, slot);
        }
        self.by_name.insert(own.id.clone(), slot);
        self.slots[slot] = Some(own);
        self.arranged = next_look();
    }

    pub(super) fn remove(&mut self, id: &str) {
        if self.by_name.contains_key(id) {
            self.note(next_look(), id);
            self.take(id);
        }
    }

    fn take(&mut self, id: &str) {
        let Some(slot) = self.by_name.remove(id) else {
            return;
        };
        let Some(own) = self.slots[slot].take() else {
            return;
        };
        if !own.is_withdrawn() {
            let at = self.stands(&own);
            // Its slot is empty by now, which `stands` takes for lower.
            let at = (at..self.order.len()).find(|at| self.order[*at] == slot);
            at.map(|at| self.order.remove(at));
        }
        self.free.push(slot);
        self.arranged = next_look();
    }

    pub(super) fn retain(&mut self, stays: impl Fn(&Own) -> bool) {
        let own = self.slots.iter().flatten();
        let gone: Vec<String> = own
            .filter(|own| !stays(own))
            .map(|own| own.id.clone())
            .collect();
        for id in gone {
            self.remove(&id);
        }
    }

    /// All but the withdrawn ones, by place.
    pub(super) fn standing(&self) -> impl Iterator<Item = &Own> {
        self.order
            .iter()
            .filter_map(|slot| self.slots[*slot].as_ref())
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.by_name.len()
    }

    /// Where `own` stands, or would stand, in the order.
    fn stands(&self, own: &Own) -> usize {
        self.order.partition_point(|slot| {
            let held = self.slots[*slot].as_ref();
            held.is_some_and(|held| (&held.place, &held.id) < (&own.place, &own.id))
        })
    }
}
