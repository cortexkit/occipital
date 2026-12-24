//! What one screen shows, and what is missing around it.

use super::shape::Shape;
use super::{Limits, Need, Of, Sees, Target};
use crate::{Held, View};

/// The most entries that one answer can have.
pub(super) const MOST: u32 = 200;

/// Something to ask for. The same `view` and `of` are the same question.
#[derive(Clone, Debug)]
pub(super) struct Question {
    pub(super) need: Need,
    pub(super) view: View,
    pub(super) entries: u32,
    pub(super) of: Of,
}

impl Question {
    pub(super) fn is_for(&self, view: View, of: &Of) -> bool {
        self.view == view && self.of == *of
    }
}

/// What a screen shows, with the places of what it named.
#[derive(Debug)]
pub(super) struct Window {
    pub(super) view: View,
    /// It stands at the chat's end. So does one that names nothing.
    pub(super) at_end: bool,
    /// The first and the last entry in sight, once the screen has shown any.
    pub(super) between: Option<(Spot, Spot)>,
    up: Side,
    down: Side,
}

/// An entry that a screen named, and where it stood last. The place stays when
/// the entry goes: what is around it still has to be there.
#[derive(Debug)]
pub(super) struct Spot {
    pub(super) id: String,
    place: Option<String>,
}

impl Spot {
    fn new(id: String) -> Self {
        Self { id, place: None }
    }

    fn find(&mut self, held: &Held) {
        let Some(entry) = held.entry(&self.id) else {
            return;
        };
        if self.place.as_deref() != Some(&entry.place) {
            self.place = Some(entry.place.clone());
        }
    }
}

/// One direction of a screen.
#[derive(Debug, Default)]
struct Side {
    /// How often the number of entries to ask for was doubled.
    doubled: u32,
    /// What was asked for last.
    asked: Option<Of>,
    /// The answer to that is there.
    answered: bool,
}

impl Side {
    /// Hundreds of entries can stand folded in one line. If an answer went
    /// into such a line whole, the screen needs more at once, and gets more.
    fn needs(&mut self, limits: Limits, need: Need, view: View, of: Of) -> Question {
        if self.answered {
            self.answered = false;
            self.doubled += 1;
        }
        if self.asked.as_ref() != Some(&of) {
            self.asked = Some(of.clone());
        }
        let times = 1_u32.checked_shl(self.doubled).unwrap_or(u32::MAX);
        Question {
            need,
            view,
            entries: limits.read().saturating_mul(times).min(MOST),
            of,
        }
    }
}

impl Window {
    pub(super) fn new(sees: Sees) -> Self {
        let between = sees
            .between
            .map(|(first, last)| (Spot::new(first), Spot::new(last)));
        Self {
            view: sees.view,
            at_end: sees.at_end || between.is_none(),
            between,
            up: Side::default(),
            down: Side::default(),
        }
    }

    /// What the screen shows from now on. Says whether that is anything else than
    /// before.
    pub(super) fn shows(&mut self, sees: Sees) -> bool {
        let at_end = sees.at_end || sees.between.is_none();
        let is_same = match (&self.between, &sees.between) {
            (Some((top, bottom)), Some((first, last))) => top.id == *first && bottom.id == *last,
            (had, has) => had.is_none() && has.is_none(),
        };
        if is_same && (self.view, self.at_end) == (sees.view, at_end) {
            return false;
        }
        (self.view, self.at_end) = (sees.view, at_end);
        let Some((first, last)) = sees.between else {
            self.between = None;
            return true;
        };
        match &mut self.between {
            Some((top, bottom)) => {
                for (spot, id) in [(top, first), (bottom, last)] {
                    if spot.id != id {
                        *spot = Spot::new(id);
                    }
                }
            }
            None => self.between = Some((Spot::new(first), Spot::new(last))),
        }
        true
    }

    pub(super) fn goes_to_the_end(&mut self) {
        self.at_end = true;
        self.between = None;
    }

    /// The list of another log is drawn from now on, in which entries have other
    /// places. This is for a screen at the end, which goes to the end of that
    /// list. What it named still counts: the app may find the same entries there,
    /// and then has nothing new to say.
    pub(super) fn begins_anew(&mut self) {
        *self = Self::new(Sees {
            view: self.view,
            at_end: self.at_end,
            between: self.between.take().map(|(top, bottom)| (top.id, bottom.id)),
        });
    }

    /// The screen has left. Whoever comes back to the chat's end finds the end of
    /// that time there, not what was in sight before.
    pub(super) fn left(mut self) -> Self {
        if self.at_end {
            self.between = None;
        }
        self
    }

    /// Notes where the entries stand that the screen named.
    pub(super) fn find(&mut self, held: &Held) {
        if let Some((first, last)) = &mut self.between {
            first.find(held);
            last.find(held);
        }
    }

    /// From which place to which the screen shows the chat. `None` for one that
    /// names nothing, and for entries that were never held.
    pub(super) fn places(&self) -> Option<(&str, &str)> {
        let (first, last) = self.between.as_ref()?;
        let (first, last) = (first.place.as_deref(), last.place.as_deref());
        let (first, last) = (first.or(last)?, last.or(first)?);
        // A message that waited gets a place further up when the model reads it,
        // past others on the screen.
        Some((first.min(last), first.max(last)))
    }

    /// The answer to this question is there.
    pub(super) fn answered(&mut self, view: View, of: &Of) {
        for side in [&mut self.up, &mut self.down] {
            side.answered |= self.view == view && side.asked.as_ref() == Some(of);
        }
    }

    /// Adds what is missing for this screen. `moved` says that it shows something
    /// else since the last event.
    pub(super) fn missing(
        &mut self,
        shape: &Shape,
        limits: Limits,
        moved: bool,
        questions: &mut Vec<Question>,
    ) {
        let (view, pieces) = (self.view, shape.pieces(self.view));
        let (mut up, mut down) = (None, None);
        if let Some((top, bottom)) = self.places() {
            let mut sure = pieces.iter().filter(|piece| !piece.old);
            // Downward from the screen's top, to the first place where nothing
            // is held for sure.
            match sure.find(|piece| piece.stretch.covers(top)) {
                None => down = Some((Need::OnScreen, Of::From(top.to_owned()))),
                Some(piece) => {
                    if let Some(end) = &piece.stretch.before {
                        let in_sight = end.as_str() <= bottom;
                        // A screen at the end goes on to what is below by itself,
                        // and that is held.
                        if in_sight || (!self.at_end && piece.is_short_below(bottom)) {
                            let need = match in_sight {
                                true => Need::OnScreen,
                                false => Need::Near,
                            };
                            down = Some((need, Of::From(end.clone())));
                        }
                    }
                    let from = piece.stretch.from.as_ref();
                    if let Some(from) = from.filter(|_| piece.is_short_above(top)) {
                        up = Some((Need::Near, Of::Before(from.clone())));
                    }
                }
            }
            // The last thing in sight isn't the chat's last one if nothing is
            // held below the gap that follows it. In the Simple view that is so
            // when the newest entries are all work.
            let end = pieces.last().filter(|end| self.at_end && end.entries == 0);
            if let (Some(_), None) = (end, &down) {
                down = short_end(shape, view, limits).map(|of| (Need::OnScreen, of));
            }
        } else if let (Some((first, _)), false) = (&self.between, self.at_end) {
            questions.push(Question {
                need: Need::OnScreen,
                view,
                entries: limits.read(),
                of: Of::Around(Target::Entry(first.id.clone())),
            });
            return;
        } else {
            up = short_end(shape, view, limits).map(|of| (Need::OnScreen, of));
        }
        for (side, missing) in [(&mut self.up, up), (&mut self.down, down)] {
            match missing {
                Some((need, of)) => questions.push(side.needs(limits, need, view, of)),
                None if moved => *side = Side::default(),
                None => {}
            }
        }
    }
}

/// What to ask for when the chat's end is held with less above it than a
/// screen may show that stands there. Only for one that hasn't said yet what it
/// shows, or where nothing at all is held that it could name: how many entries
/// fill a screen depends on how the app draws them.
pub(super) fn short_end(shape: &Shape, view: View, limits: Limits) -> Option<Of> {
    let end = shape.pieces(view).last()?;
    let is_end = end.stretch.before.is_none() && !end.old;
    let from = end.stretch.from.clone()?;
    (is_end && end.entries < limits.page()).then_some(Of::Before(from))
}
