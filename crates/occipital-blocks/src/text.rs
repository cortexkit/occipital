//! The words of a block, their styles, and where each word came from.

use std::ops::Range;

/// Stands in the words for something that has none: an inline component without
/// text of its own, an image without a description, or a reference to a tool's
/// output. The style over it says what it is.
pub const OBJECT: char = '\u{fffc}';

/// The longest address that becomes a link, in bytes.
const ADDRESS_BYTES: usize = 2048;

/// Words as a person reads them, without Markdown's marks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    text: String,
    styles: Vec<Styled>,
    runs: Vec<Run>,
}

/// A style over a range of the words.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Styled {
    pub range: Range<usize>,
    pub style: Style,
}

/// How a range of words is drawn. Later versions may add styles.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Style {
    Strong,
    Emphasis,
    Strikethrough,
    Code,
    #[non_exhaustive]
    Link {
        /// The address as written, checked by nobody. `None` while the reply is
        /// still being written, when it could still change.
        to: Option<String>,
        /// The address stands in the text by itself, without Markdown's marks.
        bare: bool,
    },
    /// An image, over the words that describe it.
    #[non_exhaustive]
    Image {
        /// As for a link.
        to: Option<String>,
    },
    /// An inline rich-reply tag. The rich-reply library draws it from its
    /// `source`.
    #[non_exhaustive]
    Component {
        name: String,
        source: Range<usize>,
    },
    /// A reference to a tool's output, over one [`OBJECT`]. Its number is `None`
    /// while the reply is still being written.
    #[non_exhaustive]
    Reference {
        number: Option<String>,
    },
}

/// Words that came from one piece of the source.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Run {
    /// Where the run starts in the words.
    shown: usize,
    source: Range<usize>,
    /// The words are the source's own bytes. If not, the run counts as one
    /// piece: an entity such as `&amp;`, or a line break drawn as a space.
    same: bool,
}

/// What [`Text::cut`] took off, to find out what has changed once new words
/// stand in its place.
pub(crate) struct Tail {
    at: usize,
    text: String,
    /// The number of styles left in place, and those that stood after them.
    kept: usize,
    styles: Vec<Styled>,
}

impl Tail {
    /// Where the cut was, in the words.
    pub(crate) fn at(&self) -> usize {
        self.at
    }
}

impl Text {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The styles, by where they start. Styles can lie over each other; an outer
    /// one comes first.
    pub fn styles(&self) -> &[Styled] {
        &self.styles
    }

    /// Where the words in `shown` stand in the source, with the marks between
    /// them but not those around them. `None` when `shown` is empty, reaches
    /// past the words, or doesn't start and end on a character's border.
    pub fn source(&self, shown: Range<usize>) -> Option<Range<usize>> {
        if shown.is_empty() || self.text.get(shown.clone()).is_none() {
            return None;
        }
        let first = &self.runs[self.run_before(shown.start + 1)?];
        let last = &self.runs[self.run_before(shown.end)?];
        let start = match first.same {
            true => first.source.start + (shown.start - first.shown),
            false => first.source.start,
        };
        let end = match last.same {
            true => last.source.start + (shown.end - last.shown),
            false => last.source.end,
        };
        Some(start..end.max(start))
    }

    /// How much of the words stands before `source`, always up to a character's
    /// border.
    pub fn shown(&self, source: usize) -> usize {
        let after = self.runs.partition_point(|run| run.source.start < source);
        let Some(index) = after.checked_sub(1) else {
            return 0;
        };
        let run = &self.runs[index];
        let end = self.run_end(index);
        if source >= run.source.end {
            return end;
        }
        if !run.same {
            return run.shown;
        }
        let mut at = (run.shown + source.saturating_sub(run.source.start)).min(end);
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// The last run that starts before `shown`.
    fn run_before(&self, shown: usize) -> Option<usize> {
        self.runs
            .partition_point(|run| run.shown < shown)
            .checked_sub(1)
    }

    fn run_end(&self, index: usize) -> usize {
        self.runs
            .get(index + 1)
            .map_or(self.text.len(), |next| next.shown)
    }

    /// Starts a style at the end of the words. [`Text::close`] ends it.
    pub(crate) fn open(&mut self, style: Style) -> usize {
        let at = self.text.len();
        self.styles.push(Styled {
            range: at..at,
            style,
        });
        self.styles.len() - 1
    }

    /// Ends the style `open` started. One over no words is dropped, as are the
    /// styles inside it, which lie over none either.
    pub(crate) fn close(&mut self, index: usize) {
        self.styles[index].range.end = self.text.len();
        if self.styles[index].range.is_empty() {
            self.styles.truncate(index);
        }
    }

    /// Adds `text`, which `span` of `source` stands for.
    pub(crate) fn push(&mut self, text: &str, span: Range<usize>, source: &str) {
        match source.get(span.clone()) {
            Some(own) if own == text => self.push_same(text, span.start),
            Some(own) if text.contains('\n') => self.push_lines(text, own, span),
            Some(own) => self.push_escaped(text, own, span),
            None => self.push_other(text, span),
        }
    }

    /// Adds words that lack the source's backslashes before some characters, or
    /// have its control characters replaced. If anything else differs, the rest
    /// counts as one piece.
    fn push_escaped(&mut self, text: &str, own: &str, span: Range<usize>) {
        let (mut words, mut left) = (text, own);
        while !words.is_empty() {
            let same = words
                .char_indices()
                .zip(left.chars())
                .find(|((_, a), b)| a != b)
                .map_or(words.len().min(left.len()), |((at, _), _)| at);
            let start = span.end - left.len();
            self.push_same(&words[..same], start);
            (words, left) = (&words[same..], &left[same..]);
            let at = start + same;
            if let (Some(after), Some(c)) = (words.strip_prefix('\u{fffd}'), left.chars().next()) {
                if c.is_control() {
                    self.run("\u{fffd}", at..at + c.len_utf8(), false);
                    (words, left) = (after, &left[c.len_utf8()..]);
                    continue;
                }
            }
            match left.strip_prefix('\\') {
                Some(after) if words.chars().next() == after.chars().next() => left = after,
                _ => {
                    self.push_other(words, at..span.end);
                    return;
                }
            }
        }
    }

    /// Adds words that are the source's own bytes from `start` on. Control
    /// characters are replaced, so no text can steer what draws it.
    fn push_same(&mut self, text: &str, start: usize) {
        let mut done = 0;
        for (at, c) in text.char_indices() {
            if !c.is_control() || matches!(c, '\n' | '\t') {
                continue;
            }
            self.run(&text[done..at], start + done..start + at, true);
            done = at + c.len_utf8();
            let next = text[done..].starts_with('\n');
            let drawn = match c {
                '\r' if next => "",
                '\r' => "\n",
                _ => "\u{fffd}",
            };
            self.run(drawn, start + at..start + done, false);
        }
        self.run(&text[done..], start + done..start + text.len(), true);
    }

    /// Adds words whose lines each lost what stands before them in the source:
    /// code in a quote or a list item. A line that can't be found counts as one
    /// piece, and so does everything after it.
    fn push_lines(&mut self, text: &str, own: &str, span: Range<usize>) {
        let mut rest = own;
        let mut at = span.start;
        let mut lines = text.split_inclusive('\n');
        while let Some(line) = lines.next() {
            let words = line.trim_end_matches('\n');
            let before = at;
            let found = rest.split_inclusive('\n').find_map(|candidate| {
                let start = at;
                at += candidate.len();
                rest = &rest[candidate.len()..];
                let bare = candidate.trim_end_matches(['\n', '\r']);
                bare.ends_with(words)
                    .then(|| (start + bare.len() - words.len(), start + candidate.len()))
            });
            let Some((start, end)) = found else {
                let left: String = std::iter::once(line).chain(lines).collect();
                self.push_other(&left, before..span.end);
                return;
            };
            self.push_same(words, start);
            if line.ends_with('\n') {
                self.run("\n", start + words.len()..end, false);
            }
        }
    }

    /// Adds words that stand for `span` as one piece.
    pub(crate) fn push_other(&mut self, text: &str, span: Range<usize>) {
        let clean: String = text
            .chars()
            .map(|c| match c {
                '\n' | '\t' => c,
                c if c.is_control() => '\u{fffd}',
                c => c,
            })
            .collect();
        self.run(&clean, span, false);
    }

    fn run(&mut self, text: &str, source: Range<usize>, same: bool) {
        if text.is_empty() {
            return;
        }
        let shown = self.text.len();
        self.text.push_str(text);
        if let Some(last) = self.runs.last_mut() {
            if same && last.same && last.source.end == source.start {
                last.source.end = source.end;
                return;
            }
        }
        self.runs.push(Run {
            shown,
            source,
            same,
        });
    }

    /// Takes the first `len` bytes off.
    pub(crate) fn drop_first(&mut self, len: usize) {
        self.text.drain(..len);
        self.runs.retain_mut(|run| {
            let gone = len.saturating_sub(run.shown);
            run.shown = run.shown.saturating_sub(len);
            if gone == 0 {
                return true;
            }
            if run.same {
                run.source.start = (run.source.start + gone).min(run.source.end);
            }
            run.same && !run.source.is_empty()
        });
        self.styles.retain_mut(|styled| {
            styled.range.start = styled.range.start.saturating_sub(len);
            styled.range.end = styled.range.end.saturating_sub(len);
            !styled.range.is_empty()
        });
    }

    /// Takes off the words that came from `source` on, for new ones in their
    /// place. No style may reach over the cut but a bare address, which
    /// [`Text::link_addresses`] finds again.
    pub(crate) fn cut(&mut self, source: usize) -> Tail {
        let at = self.shown(source);
        let runs = self.runs.partition_point(|run| run.shown < at);
        self.runs.truncate(runs);
        if let Some(last) = self.runs.last_mut() {
            if last.same {
                last.source.end = last.source.start + (at - last.shown);
            }
        }
        let grows = |styled: &Styled| {
            // Punctuation after an address belongs to it once letters follow.
            matches!(styled.style, Style::Link { bare: true, .. })
                && self
                    .text
                    .get(styled.range.end..at)
                    .is_none_or(|after| !after.contains(char::is_whitespace))
        };
        let kept = self
            .styles
            .iter()
            .position(|styled| styled.range.start >= at || grows(styled))
            .unwrap_or(self.styles.len());
        let styles = self.styles.split_off(kept);
        let ended = styles
            .iter()
            .filter(|styled| styled.range.start < at && !grows(styled));
        self.styles.extend(ended.cloned());
        Tail {
            at,
            text: self.text.split_off(at),
            kept,
            styles,
        }
    }

    /// The first place where the words or a style differ from what stood here
    /// before `tail` was cut off, or `None` when nothing has changed.
    pub(crate) fn changed_since(&self, tail: &Tail) -> Option<usize> {
        let new = &self.text[tail.at..];
        let same = new
            .bytes()
            .zip(tail.text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let words = (same < new.len().max(tail.text.len())).then(|| {
            let mut at = tail.at + same;
            while !self.text.is_char_boundary(at) {
                at -= 1;
            }
            at
        });
        let styles = first_difference(&tail.styles, &self.styles[tail.kept..]);
        match (words, styles) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Marks the web addresses that stand in the words by themselves, from the
    /// word around `from` on. They end as GitHub's Markdown ends them: at a
    /// space or `<`, without closing punctuation, and without a closing bracket
    /// that no bracket in the address opened.
    pub(crate) fn link_addresses(&mut self, from: usize, known: bool) {
        let mut first = from.saturating_sub(ADDRESS_BYTES);
        while !self.text.is_char_boundary(first) {
            first += 1;
        }
        let mut at = self.text[first..from]
            .rfind(char::is_whitespace)
            .map_or(first, |space| first + space + 1);
        // The styles are in the order of their starts, and so are the addresses.
        let mut styles = self.styles.iter().peekable();
        // How far the styles that keep an address from being a link of its own
        // reach, of those that start before the address ends.
        let mut taken = 0;
        let mut links = Vec::new();
        while let Some(found) = self.text[at..].find("http") {
            let start = at + found;
            at = start + 4;
            let rest = &self.text[start..];
            let Some(scheme) = ["https://", "http://"]
                .into_iter()
                .find(|scheme| rest.starts_with(scheme))
            else {
                continue;
            };
            let glued = self.text[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
            let len = address_len(rest);
            if glued || !(scheme.len() + 1..=ADDRESS_BYTES).contains(&len) {
                continue;
            }
            let range = start..start + len;
            at = range.end;
            while let Some(styled) = styles.next_if(|styled| styled.range.start < range.end) {
                let plain = matches!(
                    styled.style,
                    Style::Strong | Style::Emphasis | Style::Strikethrough
                );
                if !plain {
                    taken = taken.max(styled.range.end);
                }
            }
            if taken > range.start {
                continue;
            }
            let style = Style::Link {
                to: known.then(|| self.text[range.clone()].to_owned()),
                bare: true,
            };
            links.push(Styled { range, style });
        }
        if !links.is_empty() {
            self.styles.append(&mut links);
            self.styles
                .sort_by_key(|styled| (styled.range.start, std::cmp::Reverse(styled.range.end)));
        }
    }

    /// Like [`Text::changed_since`], against a whole other text.
    pub(crate) fn changed_from(&self, old: &Text) -> Option<usize> {
        self.changed_since(&Tail {
            at: 0,
            text: old.text.clone(),
            kept: 0,
            styles: old.styles.clone(),
        })
    }
}

/// Where two lists of styles first differ. A style that only got longer differs
/// from its old end on.
fn first_difference(old: &[Styled], new: &[Styled]) -> Option<usize> {
    let mut first: Option<usize> = None;
    let mut found = |at: usize| first = Some(first.map_or(at, |first| first.min(at)));
    for index in 0..old.len().max(new.len()) {
        match (old.get(index), new.get(index)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) if a.style == b.style && a.range.start == b.range.start => {
                found(a.range.end.min(b.range.end))
            }
            (a, b) => {
                let starts = [a, b]
                    .into_iter()
                    .flatten()
                    .map(|styled| styled.range.start);
                found(starts.min().unwrap_or_default());
                break;
            }
        }
    }
    first
}

/// How much of `text`, which starts with an address, belongs to it. More than
/// [`ADDRESS_BYTES`] when that is too much for a link.
fn address_len(text: &str) -> usize {
    let ends = |c: char| c.is_whitespace() || c == '<' || c == OBJECT;
    let mut letters = text.char_indices();
    let end = letters.find(|(at, c)| *at > ADDRESS_BYTES || ends(*c));
    let end = end.map_or(text.len(), |(at, _)| at);
    if end > ADDRESS_BYTES {
        return end;
    }
    let mut address = &text[..end];
    loop {
        let shorter =
            address.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '~', '\'', '"']);
        let count = |c| shorter.matches(c).count();
        address = match shorter.strip_suffix(')') {
            Some(inner) if count(')') > count('(') => inner,
            _ if shorter.len() == address.len() => return address.len(),
            _ => shorter,
        };
    }
}
