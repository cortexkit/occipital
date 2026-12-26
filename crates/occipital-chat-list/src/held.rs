//! What an app holds of a chat, and the rule by which an answer changes it.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::wire::{Answer, Entry, Kind, State, Stretch, View};

mod entries;

use entries::Entries;

/// What an app holds of one chat.
///
/// An app opens the watch and gives its first answer to [`Held::opened`], each
/// notice to [`Held::noticed`], and the answer of each read to [`Held::read`].
/// It draws what [`Drawn::next`](crate::Drawn::next) names after each of them.
#[derive(Clone, Debug, Default)]
pub struct Held {
    log: Option<String>,
    as_of: Option<u64>,
    openings: u32,
    /// By name, withdrawn ones included as long as the watch is open.
    entries: Entries,
    full: Spans,
    simple: Spans,
    /// Another number whenever the stretches changed.
    spanned: u64,
    /// Entries this app has only an older version of, with the version it
    /// needs.
    wanted: BTreeMap<String, u64>,
    /// The version of entries that grew and aren't held at all, in case an
    /// older answer still brings them.
    grown: HashMap<String, u64>,
    /// The withdrawn ones, in the order they went.
    withdrawn: VecDeque<String>,
}

/// How many withdrawn entries are remembered while a watch is open. An answer
/// that still brings one is never on its way for so long.
const WITHDRAWN: usize = 1_024;

/// An entry with what a screen needs to see whether it changed.
#[derive(Clone, Debug)]
struct Own {
    entry: Entry,
    /// Another number whenever the entry looks different. A higher `rev`
    /// alone doesn't change it.
    look: u64,
    /// Since this look the entry only got more words.
    whole: u64,
}

impl Own {
    fn new(entry: Entry) -> Self {
        let look = next_look();
        let whole = look;
        Self { entry, look, whole }
    }
}

/// A number no other look has, so that a screen can change over from one
/// [`Held`] to another.
fn next_look() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl std::ops::Deref for Own {
    type Target = Entry;

    fn deref(&self) -> &Entry {
        &self.entry
    }
}

/// How an entry looks, for a screen that remembers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) now: u64,
    pub(crate) whole: u64,
}

/// What an app keeps of a chat on its disk. An app writes and reads it as
/// bytes: [`Held::keep`] and [`Held::from_kept`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    version: String,
    log: String,
    as_of: u64,
    full: Vec<Stretch>,
    simple: Vec<Stretch>,
    entries: Vec<Entry>,
    wanted: BTreeMap<String, u64>,
}

/// The version that wrote the copy. One of another version reads as nothing:
/// it may hold entries that version couldn't read.
const KEPT: &str = env!("CARGO_PKG_VERSION");

/// What an answer did.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Taken {
    /// It is taken in. Draw again.
    Done,
    /// It was asked for before the watch was last opened. Nothing changed; ask
    /// again if it's still wanted.
    Late,
    /// It says more than the watch has told so far. Nothing changed: give it
    /// again after the next notice.
    Early,
    /// A notice is missing before this one. Nothing changed: open the watch
    /// again.
    Missed,
    /// Someone else counts now, so its versions and places can't be compared
    /// with the held ones. Nothing changed: fill a new [`Held`] with answers
    /// around what the person sees, and change over to it in one step.
    OtherLog,
}

/// Entries next to each other, with nothing missing between them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Run<'a> {
    /// Where it begins and ends; between two runs something is missing.
    pub stretch: Stretch,
    /// It may have changed since: read it again once the person sees it.
    pub old: bool,
    /// What to draw, by place.
    pub entries: Vec<&'a Entry>,
}

impl Held {
    pub fn new() -> Self {
        Self::default()
    }

    /// Who counts and up to which number this app has everything, to name when
    /// the watch is opened again in `view`. `None` when the app doesn't hold the
    /// chat's end there: then it opens the watch without a number and gets the
    /// newest entries.
    pub fn resume(&self, view: View) -> Option<(&str, u64)> {
        let spans = self.spans(view);
        let end = spans.0.last()?;
        match end.old || end.stretch.before.is_some() {
            true => None,
            false => Some((self.log.as_deref()?, self.as_of?)),
        }
    }

    /// How often the watch was opened. An app remembers it with each read it
    /// asks for and gives it back to [`Held::read`].
    pub fn openings(&self) -> u32 {
        self.openings
    }

    /// Takes the first answer of a watch. Reads that were asked for before it
    /// are late from now on.
    pub fn opened(&mut self, answer: &Answer) -> Taken {
        if self.is_other(answer) {
            return Taken::OtherLog;
        }
        self.openings += 1;
        self.entries.retain(|entry| !entry.is_withdrawn());
        self.withdrawn.clear();
        self.grown.clear();
        if answer.after.is_none() || answer.after != self.as_of {
            // What changed meanwhile isn't known outside this answer.
            self.full.all_old();
            self.simple.all_old();
            self.spanned = next_look();
        }
        self.log = Some(answer.log.clone());
        self.as_of = Some(answer.as_of);
        self.take(answer);
        Taken::Done
    }

    /// Takes a watch's notice.
    pub fn noticed(&mut self, answer: &Answer) -> Taken {
        if self.is_other(answer) {
            return Taken::OtherLog;
        }
        if self.as_of.is_none() || answer.after != self.as_of {
            return Taken::Missed;
        }
        self.as_of = Some(answer.as_of);
        self.take(answer);
        Taken::Done
    }

    /// Takes the answer of a read that was asked for after `openings`
    /// openings.
    pub fn read(&mut self, answer: &Answer, openings: u32) -> Taken {
        if self.is_other(answer) {
            return Taken::OtherLog;
        }
        if openings != self.openings || self.log.is_none() {
            return Taken::Late;
        }
        if self.as_of.is_none_or(|as_of| answer.as_of > as_of) {
            return Taken::Early;
        }
        self.take(answer);
        Taken::Done
    }

    /// The entries to ask for by name: they grew onto a version this app
    /// doesn't hold.
    pub fn wanted(&self) -> impl Iterator<Item = &str> {
        self.wanted.keys().map(String::as_str)
    }

    /// The entry was asked for by name and the answer didn't say anything about
    /// it. So the place where it stands is read again, which says what is there.
    pub(crate) fn is_unanswered(&mut self, id: &str) {
        if self.wanted.remove(id).is_none() {
            return;
        }
        if let Some(own) = self.entries.get(id) {
            self.full.make_old(&own.entry.place);
            self.simple.make_old(&own.entry.place);
            self.spanned = next_look();
        }
    }

    /// An entry by its name, unless it's withdrawn.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        let own = self.entries.get(id)?;
        (!own.is_withdrawn()).then_some(&own.entry)
    }

    /// Whether the entry was here and is withdrawn, such as a message its
    /// author took back. `false` for a name this never held, too, and once the
    /// watch was opened anew.
    pub fn is_withdrawn(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|own| own.is_withdrawn())
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn look(&self, id: &str) -> Look {
        let own = self.entries.get(id);
        own.map_or(Look { now: 0, whole: 0 }, |own| Look {
            now: own.look,
            whole: own.whole,
        })
    }

    /// The chat's own state.
    pub fn chat(&self) -> Option<&Entry> {
        self.entry("chat")
    }

    /// As long as this number stays the same, [`Held::runs`] names the same
    /// entries in the same order and the same stretches. Only what some of the
    /// entries say can be different, as when a word comes in. No two different
    /// arrangements have the same number, of one [`Held`] or of two.
    pub fn arrangement(&self) -> u64 {
        self.entries.arranged.max(self.spanned)
    }

    /// A number that rises with every entry that comes, goes or looks
    /// different. A screen remembers it when it draws, for its next
    /// [`Held::changed_since`].
    pub fn changes(&self) -> u64 {
        self.entries.changes()
    }

    /// The names of the entries that came, went or look different since
    /// `changes`, a number that [`Held::changes`] gave. `None` when that was too
    /// long ago to say, or given for another list: then anything can be
    /// different. So it is for 0, for a screen that never looked.
    pub fn changed_since(&self, changes: u64) -> Option<Vec<&str>> {
        self.entries.changed_since(changes)
    }

    /// This takes the place of another list, whose numbers say nothing here.
    pub(crate) fn takes_over(&mut self) {
        self.entries.forget_changes();
    }

    /// What can be drawn in `view`, from the chat's beginning to its end. An
    /// entry that lies in none of them has something missing around it.
    pub fn runs(&self, view: View) -> Vec<Run<'_>> {
        let spans = self.spans(view);
        let entries: Vec<&Entry> = self
            .entries
            .standing()
            .map(|own| &own.entry)
            .filter(|entry| entry.kind != Kind::Chat)
            .filter(|entry| view == View::Full || entry.simple)
            .collect();
        let above = |place: Option<&str>| {
            place.map(|place| entries.partition_point(|entry| entry.place.as_str() < place))
        };
        spans
            .joined()
            .into_iter()
            .map(|span| {
                let from = above(span.stretch.from.as_deref()).unwrap_or(0);
                let end = above(span.stretch.before.as_deref()).unwrap_or(entries.len());
                Run {
                    entries: entries[from.min(end)..end].to_vec(),
                    old: span.old,
                    stretch: span.stretch,
                }
            })
            .collect()
    }

    /// Lets a stretch go, to save memory.
    pub fn let_go(&mut self, stretch: &Stretch) {
        // An answer that is on its way may be older than what goes here, and
        // would bring it back as it was.
        self.openings += 1;
        self.full.cut(stretch);
        self.simple.cut(stretch);
        self.spanned = next_look();
        self.entries
            .retain(|entry| entry.is_withdrawn() || !stretch.covers(&entry.place));
    }

    /// What to keep on disk: the newest entries, at most so many and at most
    /// about so many bytes. Empty when there is nothing to keep. Read again, a
    /// chat stands at once, and its watch goes on from the same number. The
    /// chat's own state isn't kept: a "working" from last week would be wrong.
    /// Neither is the unfinished part of an answer the person stopped, which is
    /// stored nowhere and goes when the chat goes on.
    pub fn keep(&self, most_entries: usize, most_bytes: usize) -> Vec<u8> {
        let (Some(log), Some(as_of)) = (self.log.clone(), self.as_of) else {
            return Vec::new();
        };
        let (mut full, mut simple) = (self.full.clone(), self.simple.clone());
        // An old stretch is left out: it would have to be read again anyway.
        full.0.retain(|span| !span.old);
        simple.0.retain(|span| !span.old);
        let mut entries: Vec<&Entry> = self
            .entries
            .standing()
            .map(|own| &own.entry)
            .filter(|entry| entry.kind != Kind::Chat && entry.state != State::Stopped)
            .filter(|entry| full.cover(entry) || (entry.simple && simple.cover(entry)))
            .collect();
        let mut left = most_bytes;
        let newest = entries.iter().rev().take(most_entries);
        let fits = newest.take_while(|entry| {
            let size = serde_json::to_vec(entry).map_or(usize::MAX, |bytes| bytes.len());
            let rest = left.checked_sub(size);
            left = rest.unwrap_or_default();
            rest.is_some()
        });
        let first = entries.len() - fits.count();
        if first > 0 {
            // The copy begins behind the last entry that didn't fit.
            let gone = &entries[first - 1].place;
            let Some(from) = entries[first..].iter().find(|entry| entry.place > *gone) else {
                return Vec::new();
            };
            let cut = Stretch::new(None, Some(from.place.clone()));
            full.cut(&cut);
            simple.cut(&cut);
            entries.retain(|entry| !cut.covers(&entry.place));
        }
        let stretches = |spans: Spans| spans.joined().into_iter().map(|span| span.stretch);
        let kept = Kept {
            version: KEPT.to_owned(),
            log,
            as_of,
            full: stretches(full).collect(),
            simple: stretches(simple).collect(),
            entries: entries.into_iter().cloned().collect(),
            wanted: self.wanted.clone(),
        };
        serde_json::to_vec(&kept).unwrap_or_default()
    }

    /// What was kept, as an app holds it before the watch is open. `None` when
    /// the bytes aren't in this version's form.
    pub fn from_kept(bytes: &[u8]) -> Option<Self> {
        let kept: Kept = serde_json::from_slice(bytes).ok()?;
        if kept.version != KEPT {
            return None;
        }
        let spans = |stretches: Vec<Stretch>| {
            let mut spans = Spans::default();
            stretches.into_iter().for_each(|one| spans.put(one));
            spans
        };
        let mut entries = Entries::default();
        let kept_entries = kept.entries.into_iter();
        kept_entries.for_each(|entry| entries.insert(Own::new(entry)));
        Some(Self {
            log: Some(kept.log),
            as_of: Some(kept.as_of),
            entries,
            spanned: next_look(),
            full: spans(kept.full),
            simple: spans(kept.simple),
            wanted: kept.wanted,
            ..Self::default()
        })
    }

    /// What is held in `view`. A whole stretch serves both views, a Simple one
    /// only Simple.
    fn spans(&self, view: View) -> Spans {
        if view == View::Full {
            return self.full.clone();
        }
        let mut spans = Spans::default();
        for old in [false, true] {
            for held in [&self.full, &self.simple] {
                held.0
                    .iter()
                    .filter(|span| span.old == old)
                    .for_each(|span| spans.fill(span));
                spans.sort();
            }
        }
        spans
    }

    fn is_other(&self, answer: &Answer) -> bool {
        self.log.as_ref().is_some_and(|log| *log != answer.log)
    }

    /// The rule itself.
    fn take(&mut self, answer: &Answer) {
        let mut named: HashSet<&str> = HashSet::new();
        for entry in &answer.entries {
            named.insert(&entry.id);
            if let Some(rev) = self.grown.remove(&entry.id) {
                if rev > entry.rev {
                    self.wanted.insert(entry.id.clone(), rev);
                }
            }
            if self
                .wanted
                .get(&entry.id)
                .is_some_and(|rev| *rev <= entry.rev)
            {
                self.wanted.remove(&entry.id);
            }
            match self.entries.get_mut(&entry.id) {
                Some(held) if held.rev >= entry.rev => {}
                Some(held) if held.same_as(entry) => held.entry.rev = entry.rev,
                _ => {
                    if entry.is_withdrawn() {
                        self.withdrawn.push_back(entry.id.clone());
                    }
                    self.entries.insert(Own::new(entry.clone()));
                }
            }
        }
        for growth in &answer.growth {
            named.insert(&growth.id);
            let Some(held) = self.entries.get_mut(&growth.id) else {
                self.grown.insert(growth.id.clone(), growth.rev);
                continue;
            };
            if held.rev >= growth.rev {
                continue;
            }
            if held.rev != growth.onto {
                self.wanted.insert(growth.id.clone(), growth.rev);
                continue;
            }
            held.entry.rev = growth.rev;
            if growth.text.is_empty() {
                continue;
            }
            match held.entry.content.get_mut("text") {
                Some(Value::String(text)) => text.push_str(&growth.text),
                _ => {
                    let text = growth.text.as_str().into();
                    held.entry.content.insert("text".into(), text);
                }
            }
            self.entries.grew(&growth.id);
        }
        // One that ends above its beginning covers nothing.
        let is_real = |stretch: &&Stretch| {
            let before = stretch.before.as_deref();
            before.is_none_or(|before| starts(stretch) < before)
        };
        for stretch in answer.stretches.iter().filter(is_real) {
            let stays = |entry: &Own| {
                entry.is_withdrawn()
                    || entry.rev > answer.as_of
                    || named.contains(entry.id.as_str())
                    || !stretch.covers(&entry.place)
                    || (answer.view == View::Simple && !entry.simple)
            };
            let entries = &self.entries;
            self.wanted
                .retain(|id, rev| *rev > answer.as_of || entries.get(id).is_none_or(stays));
            self.entries.retain(stays);
            self.spanned = next_look();
            match answer.view {
                View::Full => self.full.put(stretch.clone()),
                View::Simple => self.simple.put(stretch.clone()),
            }
        }
        for id in &answer.never_seen {
            // The watch may have brought it since: the answer only knows what
            // was there when it was given.
            if self.wanted.get(id).is_some_and(|rev| *rev <= answer.as_of) {
                self.wanted.remove(id);
            }
            if self
                .entries
                .get(id)
                .is_some_and(|own| own.rev <= answer.as_of && !own.is_withdrawn())
            {
                self.entries.remove(id);
            }
        }
        while self.withdrawn.len() > WITHDRAWN {
            let first = self.withdrawn.pop_front();
            if let Some(id) = first.filter(|id| self.is_withdrawn(id)) {
                self.entries.remove(&id);
            }
        }
    }
}

/// The stretches held in one view: sorted, without overlap.
#[derive(Clone, Debug, Default)]
struct Spans(Vec<Span>);

#[derive(Clone, Debug)]
struct Span {
    stretch: Stretch,
    old: bool,
}

/// Compares where two stretches begin. Without a place it's the beginning.
fn starts(stretch: &Stretch) -> &str {
    stretch.from.as_deref().unwrap_or("")
}

impl Span {
    fn overlaps(&self, other: &Self) -> bool {
        let begins_before = |a: &Stretch, b: &Stretch| {
            let end = b.before.as_deref();
            end.is_none_or(|end| starts(a) < end)
        };
        begins_before(&self.stretch, &other.stretch) && begins_before(&other.stretch, &self.stretch)
    }
}

impl Spans {
    fn all_old(&mut self) {
        for span in &mut self.0 {
            span.old = true;
        }
    }

    fn make_old(&mut self, place: &str) {
        for span in &mut self.0 {
            span.old |= span.stretch.covers(place);
        }
    }

    fn cover(&self, entry: &Entry) -> bool {
        let mut spans = self.0.iter();
        spans.any(|span| span.stretch.covers(&entry.place))
    }

    /// Takes `stretch` out of what is held.
    fn cut(&mut self, stretch: &Stretch) {
        let mut left = Vec::new();
        for span in self.0.drain(..) {
            let held = &span.stretch;
            // What stands before the cut, and what stands behind it.
            if let Some(from) = &stretch.from {
                if starts(held) < from.as_str() {
                    let before = match &held.before {
                        Some(before) if before <= from => before.clone(),
                        _ => from.clone(),
                    };
                    left.push(Span {
                        stretch: Stretch {
                            before: Some(before),
                            ..held.clone()
                        },
                        old: span.old,
                    });
                }
            }
            if let Some(before) = &stretch.before {
                if held.before.as_ref().is_none_or(|end| end > before) {
                    let whole = starts(held) >= before.as_str();
                    left.push(Span {
                        stretch: Stretch {
                            from: match whole {
                                true => held.from.clone(),
                                false => Some(before.clone()),
                            },
                            before: held.before.clone(),
                            above: held.above.clone().filter(|_| whole),
                        },
                        old: span.old,
                    });
                }
            }
        }
        self.0 = left;
    }

    /// Puts a stretch in that is up to date.
    fn put(&mut self, stretch: Stretch) {
        self.cut(&stretch);
        self.0.push(Span {
            stretch,
            old: false,
        });
        self.sort();
    }

    /// Adds what `span` covers and nothing here does, in no order.
    fn fill(&mut self, span: &Span) {
        let mut rest = Spans(vec![span.clone()]);
        for held in self.0.iter().filter(|held| held.overlaps(span)) {
            rest.cut(&held.stretch);
        }
        self.0.append(&mut rest.0);
    }

    fn sort(&mut self) {
        self.0
            .sort_by(|a, b| starts(&a.stretch).cmp(starts(&b.stretch)));
    }

    /// With those that touch each other made one, unless one of them is old.
    fn joined(&self) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        for span in &self.0 {
            match out.last_mut() {
                Some(last)
                    if last.old == span.old
                        && last.stretch.before.is_some()
                        && last.stretch.before == span.stretch.from =>
                {
                    last.stretch.before = span.stretch.before.clone();
                }
                _ => out.push(span.clone()),
            }
        }
        out
    }
}
