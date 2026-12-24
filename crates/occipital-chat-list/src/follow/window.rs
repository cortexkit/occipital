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
    /// The first and the last entry in sight. `None` at the chat's end.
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
            between,
            up: Side::default(),
            down: Side::default(),
        }
    }

    /// The screen shows something else now, or has moved.
    pub(super) fn shows(&mut self, sees: Sees) {
        self.view = sees.view;
        let Some((first, last)) = sees.between else {
            self.between = None;
            return;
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
    }

    /// Notes where the entries stand that the screen named.
    pub(super) fn find(&mut self, held: &Held) {
        if let Some((first, last)) = &mut self.between {
            first.find(held);
            last.find(held);
        }
    }

    /// From which place to which the screen shows the chat. `None` at the
    /// chat's end, and for entries that were never held.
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

    /// Adds what is missing for this screen. `moved` says that the app has just
    /// named what it shows.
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
                        if in_sight || piece.is_short_below(bottom) {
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
        } else if let Some((first, _)) = &self.between {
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
/// screen may show that stands there.
pub(super) fn short_end(shape: &Shape, view: View, limits: Limits) -> Option<Of> {
    let end = shape.pieces(view).last()?;
    let is_end = end.stretch.before.is_none() && !end.old;
    let from = end.stretch.from.clone()?;
    (is_end && end.entries < limits.page()).then_some(Of::Before(from))
}
