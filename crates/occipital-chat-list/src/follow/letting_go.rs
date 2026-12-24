//! Which part of a long chat goes first when too much of it is held.

use super::shape::{above, place, runs, up_to};
use super::window::Window;
use super::Limits;
use crate::{Entry, Held, Stretch, View};

/// The stretch that is farthest from every screen, as large as it takes to
/// hold no more than [`Limits::held`] entries. `None` when no more are held,
/// or when all others are needed. `view` is what the watch speaks of.
pub(super) fn farthest<'a>(
    held: &Held,
    view: View,
    windows: impl Iterator<Item = &'a Window>,
    limits: Limits,
) -> Option<Stretch> {
    let [full, simple] = [View::Full, View::Simple].map(|view| runs(held, view));
    let seen = |view| -> Vec<&Entry> {
        let runs = match view {
            View::Full => &full,
            View::Simple => &simple,
        };
        runs.iter().flat_map(|run| &run.entries).copied().collect()
    };
    let is_in_full = |entry: &&Entry| full.iter().any(|run| run.stretch.covers(place(entry)));
    let mut all = seen(View::Full);
    all.extend(
        seen(View::Simple)
            .into_iter()
            .filter(|entry| !is_in_full(entry)),
    );
    all.sort_by(|a, b| (place(a), &a.id).cmp(&(place(b), &b.id)));
    let over = all
        .len()
        .checked_sub(limits.held)
        .filter(|over| *over > 0)?;

    let mut stays = vec![false; all.len()];
    let mut keep = |view: View, places: Option<(&str, &str)>| {
        let entries = seen(view);
        let (first, end) = match places {
            Some((top, bottom)) => (
                above(&entries, top).saturating_sub(limits.ahead()),
                up_to(&entries, bottom).saturating_add(limits.ahead()),
            ),
            None => (entries.len().saturating_sub(limits.page()), entries.len()),
        };
        let last = end.min(entries.len()).saturating_sub(1);
        if let (Some(first), Some(last)) = (entries.get(first), entries.get(last)) {
            let (first, end) = (above(&all, place(first)), up_to(&all, place(last)));
            if let Some(range) = stays.get_mut(first..end) {
                range.fill(true);
            }
        }
    };
    // The newest ones stay whether or not somebody looks: the watch goes on
    // from them.
    keep(view, None);
    for window in windows {
        // One at the end may not have said yet what it shows since the newest
        // entries came.
        if window.at_end {
            keep(window.view, None);
        }
        if let Some(places) = window.places() {
            keep(window.view, Some(places));
        }
    }

    // Between two screens the middle is farthest from both, above all of them
    // the chat's beginning.
    let mut best: Option<(usize, usize, usize)> = None;
    let mut start = 0;
    for part in stays.chunk_by(|a, b| a == b) {
        if part.first() == Some(&false) {
            let far = match start {
                0 => part.len(),
                _ => part.len().div_ceil(2),
            };
            if best.is_none_or(|(most, ..)| far > most) {
                best = Some((far, start, part.len()));
            }
        }
        start += part.len();
    }
    let (_, start, long) = best?;
    // An answer's worth more than it has to be. Otherwise each new entry would
    // take another one out.
    let goes = over.saturating_add(limits.read() as usize).min(long);
    let first = match start {
        0 => 0,
        start => start + (long - goes) / 2,
    };
    let from = place(all.get(first)?);
    let before = place(all.get(first + goes)?);
    let stretch = Stretch::new(
        (first > 0).then(|| from.to_owned()),
        Some(before.to_owned()),
    );
    (from < before).then_some(stretch)
}
