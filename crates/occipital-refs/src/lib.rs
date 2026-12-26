//! Finds mentions of issues, pull requests, agents, asks, artifacts and work
//! items in text, so an app can draw them as links or chips: "PR #499" in an
//! agent's reply becomes a link to pull request 499 of the repository the agent
//! works in, `@CKDESK` names the agent CKDESK, and `ask_1234abcd4e7a3b05` names
//! that ask.
//!
//! The text itself is never changed. An app passes the text it is about to
//! draw and the project the text belongs to, and gets back byte ranges with
//! a URL for each. Drawing a link over a range changes the text's colour, not
//! its words, so copying, quoting and row heights stay as they were.
//!
//! The rules are in this crate's README. In short:
//!
//! - "Issue N", "issue #N", "PR N", "PR #N" and "pull request N" (any case)
//!   name issue or pull request N in the project's repository, kind
//!   [`ISSUE`]. Without a repository they name nothing.
//! - `owner/repo#N` names issue or pull request N in that repository, kind
//!   [`REPOSITORY_ISSUE`], whatever the project.
//! - A bare `#N` names nothing: in agents' text it is usually a room post.
//! - `@NAME` names an agent, kind [`MENTION`], with the name as typed for the
//!   app to look up; `@all` comes back as the name `all`.
//! - An ask, artifact or work item id as CortexKit gives them (`ask_`, `art_` or
//!   `wi_` and lowercase hex), kinds [`ASK`], [`ARTIFACT`] and [`WORK_ITEM`],
//!   with the id as the target. So does a code span holding only such an id.
//! - Nothing else inside code (code spans and fenced code blocks), Markdown links
//!   (inline, reference and their definitions), HTML tags, autolinks or bare
//!   URLs is a mention.
//!
//! The crate has no dependencies, so an app can depend on it without its
//! feature choices reaching the app's own crates.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

/// The version of the rules [`references`] applies. It goes up whenever the
/// same text and project could give different references, so apps can tell
/// which rules a set of test vectors pins.
pub const RULES_VERSION: u32 = 4;

/// The kind of "Issue N", "PR N" and the like: an issue or pull request in
/// the project's own repository.
pub const ISSUE: &str = "issue";

/// The kind of `owner/repo#N`: an issue or pull request in the repository it
/// names.
pub const REPOSITORY_ISSUE: &str = "repository_issue";

/// The kind of `@NAME`: a name, which an app draws as a chip when it names
/// an agent it knows, comparing without regard to case. Its target is the
/// name, without the `@`.
pub const MENTION: &str = "mention";

/// The kind of an ask's id, `ask_` and 16 lowercase hex digits: a question
/// filed for the person, which an app may open. Its target is the id.
pub const ASK: &str = "ask";

/// The kind of an artifact's id, `art_` and 16 lowercase hex digits: a
/// deliverable an agent made. Its target is the id.
pub const ARTIFACT: &str = "artifact";

/// The kind of a work item's id, `wi_` and 16 lowercase hex digits, or 8 for
/// items made before late September 2026: work an agent delegated. Its target
/// is the id.
pub const WORK_ITEM: &str = "work_item";

/// The ids CortexKit gives asks, artifacts and work items, as their prefix,
/// kind and the lengths their hex digits come in.
const IDS: [(&str, &str, &[usize]); 3] = [
    ("ask_", ASK, &[16]),
    ("art_", ARTIFACT, &[16]),
    ("wi_", WORK_ITEM, &[16, 8]),
];

/// The host whose URLs version 1 knows how to build.
const GITHUB: &str = "github.com";

/// What the text's project tells the rules. Apps fill it from the project
/// record they receive beside each agent; every member is optional.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Project<'a> {
    /// The repository the project pushes to.
    pub repository: Option<Repository<'a>>,
}

/// A code repository, as `{host, owner, name}`: `github.com`, `cortexkit`,
/// `occipital`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repository<'a> {
    pub host: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
}

/// One mention found in the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The UTF-8 byte offset where the mention starts, at the first byte of
    /// its keyword, of `owner`, of the `@` or of the id.
    pub start: usize,
    /// The UTF-8 byte offset just past the mention's last character. For an id
    /// in a code span it is the id's own end, inside the closing backticks.
    pub end: usize,
    /// [`ISSUE`], [`REPOSITORY_ISSUE`], [`MENTION`], [`ASK`], [`ARTIFACT`] or
    /// [`WORK_ITEM`]. Later rule versions add kinds, so an app that doesn't
    /// know a kind should draw the text as it is.
    pub kind: &'static str,
    /// The URL an issue mention links to, the name a [`MENTION`] names, or the
    /// id an [`ASK`], [`ARTIFACT`] or [`WORK_ITEM`] is.
    pub target: String,
}

/// Every mention in `text`, in order, none overlapping another.
///
/// `text` is the Markdown source of what the app draws, before it is
/// rendered, so the rules can leave code and existing links alone.
pub fn references(text: &str, project: &Project<'_>) -> Vec<Reference> {
    references_naming(text, project, &[])
}

/// [`references`] where `names` may be meant, such as the names of the agents in
/// the room the text was posted to. A name may hold blanks, so `@X Y` names "X Y"
/// when that is one of `names`, and X otherwise. The longest of them that stands
/// there whole is taken, whatever its case; the target is still as typed.
pub fn references_naming(text: &str, project: &Project<'_>, names: &[&str]) -> Vec<Reference> {
    let home = project.repository.filter(Repository::is_supported);
    // Where `owner/repo#N` points: the project's own host when it has a
    // repository, else GitHub. A project on a host the rules don't know yet
    // gets no links of either kind.
    let host_known = project
        .repository
        .is_none_or(|repository| repository.host.eq_ignore_ascii_case(GITHUB));
    let mut found = Vec::new();
    let mut defined = HashSet::new();
    let stretches: Vec<_> = prose(text)
        .into_iter()
        .map(|(start, end)| {
            let mut stretch = Stretch::new(text, start, end, names);
            stretch.collect_definitions(start, &mut defined);
            (start, stretch)
        })
        .collect();
    for (start, mut stretch) in stretches {
        stretch.scan(start, home, host_known, &defined, &mut found);
    }
    found
}

impl Repository<'_> {
    /// Whether links into this repository can be built: a host the rules
    /// know, and an owner and name GitHub allows, so the URL needs no
    /// escaping.
    fn is_supported(&self) -> bool {
        self.host.eq_ignore_ascii_case(GITHUB) && is_owner(self.owner) && is_name(self.name)
    }
}

/// The byte ranges of `text` outside fenced code blocks.
///
/// A fence is a line whose first non-blank characters are three or more
/// backticks or tildes, at any indentation, so a fence inside a list item
/// counts too. A backtick fence's info string has no backtick. The block ends
/// at a line of the same character, at least as long, and nothing else but
/// blanks; an unclosed block runs to the end of the text.
fn prose(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut prose_start = 0;
    let mut open: Option<(u8, usize)> = None;
    let mut line_start = 0;
    while line_start < text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |at| line_start + at + 1);
        let line = text[line_start..line_end].trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start_matches([' ', '\t']);
        match open {
            None => {
                if let Some(fence) = fence(trimmed) {
                    ranges.push((prose_start, line_start));
                    open = Some(fence);
                }
            }
            Some((mark, length)) => {
                let run = trimmed.bytes().take_while(|&byte| byte == mark).count();
                if run >= length && trimmed[run..].trim_matches([' ', '\t']).is_empty() {
                    open = None;
                    prose_start = line_end;
                }
            }
        }
        line_start = line_end;
    }
    if open.is_none() {
        ranges.push((prose_start, text.len()));
    }
    ranges.retain(|(start, end)| start < end);
    ranges
}

/// A link label as CommonMark matches it: blanks collapsed to one space,
/// trimmed, and ASCII letters in lower case.
fn normalize(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Whether only blanks come before `at` on its line.
fn line_starts_at(text: &str, at: usize) -> bool {
    text[..at]
        .bytes()
        .rev()
        .take_while(|&byte| byte != b'\n')
        .all(|byte| byte == b' ' || byte == b'\t')
}

/// The fence a line opens, as its character and length, if it opens one.
fn fence(trimmed: &str) -> Option<(u8, usize)> {
    let mark = *trimmed.as_bytes().first()?;
    if mark != b'`' && mark != b'~' {
        return None;
    }
    let run = trimmed.bytes().take_while(|&byte| byte == mark).count();
    if run < 3 || (mark == b'`' && trimmed[run..].contains('`')) {
        return None;
    }
    Some((mark, run))
}

/// One stretch of text outside fenced code, with what its scan looks up
/// worked out once, so text full of unclosed markup takes time in proportion
/// to its length.
struct Stretch<'t> {
    text: &'t str,
    end: usize,
    /// The names an `@` may be meant for besides one word.
    names: &'t [&'t str],
    /// Where each backtick opener ends (past the closer, or the run alone).
    ticks: HashMap<usize, usize>,
    /// Where each `[` and `(` that a `]` or `)` closes in the same paragraph
    /// is closed, counting nested pairs and skipping escaped brackets.
    closers: HashMap<usize, usize>,
    /// The next `>` and the next line end found so far. Positions are asked
    /// about in order, so each is searched for once.
    next_angle: Option<usize>,
    next_line: Option<usize>,
}

impl<'t> Stretch<'t> {
    fn new(text: &'t str, start: usize, end: usize, names: &'t [&'t str]) -> Self {
        let bytes = text.as_bytes();
        let mut breaks = Vec::new();
        let mut line_start = start;
        while line_start < end {
            let line_end = text[line_start..end]
                .find('\n')
                .map_or(end, |offset| line_start + offset + 1);
            if line_start > start && text[line_start..line_end].trim().is_empty() {
                breaks.push(line_start);
            }
            line_start = line_end;
        }
        let mut closers = HashMap::new();
        let mut ticks = HashMap::new();
        let mut paragraph = start;
        for limit in breaks.iter().copied().chain([end]) {
            index_ticks(bytes, paragraph, limit, &mut ticks);
            index_pairs(bytes, paragraph, limit, &ticks, &mut closers);
            paragraph = limit;
        }
        Self {
            text,
            end,
            names,
            ticks,
            closers,
            next_angle: None,
            next_line: None,
        }
    }

    /// A definition may follow its uses. Walk the same markup as the mention
    /// scan so an example inside code, a link, a tag or a URL cannot define it.
    fn collect_definitions(&mut self, mut at: usize, defined: &mut HashSet<String>) {
        let bytes = self.text.as_bytes();
        while at < self.end {
            if bytes[at] == b'[' {
                if let Some(&close) = self.closers.get(&at) {
                    if bytes.get(close + 1) == Some(&b':') && line_starts_at(self.text, at) {
                        let label = &self.text[at + 1..close];
                        if label_fits(label) && !label.contains(['[', '\n']) {
                            defined.insert(normalize(label));
                        }
                    }
                }
            }
            at = self
                .skip_markup(at, defined)
                .unwrap_or_else(|| at + utf8_len(bytes[at]));
        }
        // The mention pass starts at the beginning again.
        self.next_angle = None;
        self.next_line = None;
    }

    fn skip_markup(&mut self, at: usize, defined: &HashSet<String>) -> Option<usize> {
        let bytes = self.text.as_bytes();
        match bytes[at] {
            b'\\' => (at + 1 < self.end && bytes[at + 1].is_ascii_punctuation()).then_some(at + 2),
            b'`' => self.ticks.get(&at).copied(),
            b'[' => self.link(at, defined),
            b'<' => self.tag(at),
            b'h' | b'H' => url(self.text, at, self.end),
            _ => None,
        }
    }

    /// Finds the mentions in the stretch starting at `start`.
    fn scan(
        &mut self,
        start: usize,
        home: Option<Repository<'_>>,
        host_known: bool,
        defined: &HashSet<String>,
        found: &mut Vec<Reference>,
    ) {
        let (text, end) = (self.text, self.end);
        let bytes = text.as_bytes();
        let mut at = start;
        while at < end {
            let byte = bytes[at];
            if byte == b'`' {
                if let Some(&past) = self.ticks.get(&at) {
                    if let Some((id_start, id_end, kind)) = code_span_id(text, at, past) {
                        found.push(Reference {
                            start: id_start,
                            end: id_end,
                            kind,
                            target: text[id_start..id_end].to_owned(),
                        });
                    }
                }
            }
            if let Some(next) = self.skip_markup(at, defined) {
                at = next;
                continue;
            }
            if byte == b'@' && starts_word(text, at) {
                let word = agent_name(text, at + 1, end);
                if let Some(name_end) = word.max(known_name(text, at + 1, end, self.names)) {
                    found.push(Reference {
                        start: at,
                        end: name_end,
                        kind: MENTION,
                        target: text[at + 1..name_end].to_owned(),
                    });
                    at = name_end;
                    continue;
                }
            }
            if starts_word(text, at) {
                if let Some((id_end, kind)) = minted_id(text, at, end) {
                    found.push(Reference {
                        start: at,
                        end: id_end,
                        kind,
                        target: text[at..id_end].to_owned(),
                    });
                    at = id_end;
                    continue;
                }
                if let Some((mention_end, number)) = keyword_mention(text, at, end) {
                    if let Some(repository) = home {
                        found.push(Reference {
                            start: at,
                            end: mention_end,
                            kind: ISSUE,
                            target: issue_url(repository.owner, repository.name, number),
                        });
                    }
                    at = mention_end;
                    continue;
                }
                if let Some((mention_end, owner, name, number)) = repository_mention(text, at, end)
                {
                    if host_known {
                        found.push(Reference {
                            start: at,
                            end: mention_end,
                            kind: REPOSITORY_ISSUE,
                            target: issue_url(owner, name, number),
                        });
                    }
                    at = mention_end;
                    continue;
                }
            }
            at += utf8_len(byte);
        }
    }

    /// Past a Markdown link or image starting at its `[`, or past a link
    /// reference definition's line: a mention the agent already linked keeps
    /// the agent's link. The forms are an inline link `[label](destination)`,
    /// a full or collapsed reference `[label][ref]` or `[label][]`, a
    /// shortcut reference `[label]` whose label the text defines, and a
    /// definition `[label]: destination` at the start of a line.
    fn link(&self, at: usize, defined: &HashSet<String>) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let close = *self.closers.get(&at)?;
        if !label_fits(&self.text[at + 1..close]) {
            return None;
        }
        match bytes.get(close + 1).filter(|_| close + 1 < self.end) {
            Some(b'(') => self.closers.get(&(close + 1)).map(|after| after + 1),
            Some(b'[') => {
                let after = *self.closers.get(&(close + 1))?;
                label_fits(&self.text[close + 2..after]).then_some(after + 1)
            }
            Some(b':') if line_starts_at(self.text, at) => Some(
                self.text[close..self.end]
                    .find('\n')
                    .map_or(self.end, |offset| close + offset + 1),
            ),
            _ => defined
                .contains(&normalize(&self.text[at + 1..close]))
                .then_some(close + 1),
        }
    }

    /// Past an HTML tag or an autolink (`<https://…>`) on one line, starting
    /// at its `<`.
    fn tag(&mut self, at: usize) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let next = *bytes.get(at + 1).filter(|_| at + 1 < self.end)?;
        if !(next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?')) {
            return None;
        }
        let angle = next_of(&mut self.next_angle, bytes, at, self.end, b'>');
        let line = next_of(&mut self.next_line, bytes, at, self.end, b'\n');
        (angle < line).then_some(angle + 1)
    }
}

/// Pair destination parentheses as literal punctuation; code spans do not
/// open inside destinations. For labels, find the next unmatched `]` from
/// each opener independently. Working backwards lets a nested label or code
/// span reuse the answer just after its end. A tick in a preceding URL or tag
/// can therefore never hide this opener.
fn index_pairs(
    bytes: &[u8],
    start: usize,
    end: usize,
    ticks: &HashMap<usize, usize>,
    pairs: &mut HashMap<usize, usize>,
) {
    let mut parens = Vec::new();
    let mut at = start;
    while at < end {
        match bytes[at] {
            b'\\' if at + 1 < end && bytes[at + 1].is_ascii_punctuation() => at += 1,
            b'(' => parens.push(at),
            b')' => {
                if let Some(open) = parens.pop() {
                    pairs.insert(open, at);
                }
            }
            _ => {}
        }
        at += 1;
    }
    let mut after = HashMap::new();
    let (mut next, mut past_one) = (None, None);
    for at in (start..end).rev() {
        let old = next;
        match bytes[at] {
            b']' => {
                after.insert(at + 1, next);
                next = Some(at);
            }
            b'[' => {
                if let Some(close) = next {
                    pairs.insert(at, close);
                    next = after.get(&(close + 1)).copied().flatten();
                }
            }
            b'`' => {
                if at + 1 == end || bytes[at + 1] != b'`' {
                    after.insert(at + 1, next);
                }
                if let Some(past) = ticks.get(&at) {
                    next = after.get(past).copied().flatten();
                }
            }
            b'\\' if at + 1 < end && bytes[at + 1].is_ascii_punctuation() => next = past_one,
            _ => {}
        }
        past_one = old;
    }
}

/// Looking backwards makes the next run of each length available when an
/// opener is reached. Backslashes can escape an opening tick, but cannot
/// escape a closing run inside code.
fn index_ticks(bytes: &[u8], start: usize, mut end: usize, ticks: &mut HashMap<usize, usize>) {
    let mut next = HashMap::new();
    while end > start {
        #[cfg(test)]
        tests::TICK_BYTES.update(|n| n + 1);
        if bytes[end - 1] != b'`' {
            end -= 1;
            continue;
        }
        let mut open = end - 1;
        while open > start && bytes[open - 1] == b'`' {
            open -= 1;
        }
        let len = end - open;
        if len > 1 && open > start && bytes[open - 1] == b'\\' {
            ticks.insert(open + 1, next.get(&(len - 1)).copied().unwrap_or(end));
        }
        ticks.insert(open, next.insert(len, end).unwrap_or(end));
        end = open;
    }
}

/// A Markdown label has at most 999 Unicode scalar values. Avoid walking
/// long overlapping labels: none can occupy more than four bytes per scalar.
fn label_fits(label: &str) -> bool {
    const MAX: usize = 999;
    label.len() <= MAX || (label.len() <= MAX * 4 && label.chars().count() <= MAX)
}

/// The first `byte` at or after `from` before `end`, or `end`, reusing the
/// last answer while it still lies ahead of `from`.
fn next_of(cache: &mut Option<usize>, bytes: &[u8], from: usize, end: usize, byte: u8) -> usize {
    if let Some(found) = cache.filter(|&found| found >= from) {
        return found;
    }
    let found = bytes[from..end]
        .iter()
        .position(|&candidate| candidate == byte)
        .map_or(end, |offset| from + offset);
    *cache = Some(found);
    found
}

/// Past a bare `http://` or `https://` URL, which runs to the next blank.
fn url(text: &str, at: usize, end: usize) -> Option<usize> {
    let rest = &text[at..end];
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|scheme| starts_with_ignore_case(rest, scheme))?;
    if !starts_word(text, at) {
        return None;
    }
    let length = rest[scheme.len()..]
        .find(char::is_whitespace)
        .map_or(rest.len(), |offset| scheme.len() + offset);
    Some(at + length)
}

/// An ask, artifact or work item id starting at `at`: where it ends, and its
/// kind.
///
/// It starts after a character that is none of `-`, `.`, `/`, `@` or `#`, so
/// a file path or handle holding one is no mention; the caller has already
/// checked it starts a word. Its hex digits are lowercase and exactly as many
/// as its kind has, so a longer run is no id rather than a cut one. It ends
/// where no letter, digit or `_` follows, and no `.`, `:`, `-` or `/` with a
/// letter or digit after it (so `wi_….md` is a file, while `ask_…:` and
/// `ask_….` end a sentence).
fn minted_id(text: &str, at: usize, end: usize) -> Option<(usize, &'static str)> {
    let bytes = text.as_bytes();
    if at > 0 && matches!(bytes[at - 1], b'-' | b'.' | b'/' | b'@' | b'#') {
        return None;
    }
    let rest = &text[at..end];
    let (prefix, kind, lengths) = IDS.iter().find(|(prefix, ..)| rest.starts_with(prefix))?;
    let digits_start = at + prefix.len();
    let digits = bytes[digits_start..end]
        .iter()
        .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        .count();
    if !lengths.contains(&digits) {
        return None;
    }
    let after = digits_start + digits;
    let mut following = text[after..end].chars();
    match following.next() {
        Some(next) if next.is_alphanumeric() || next == '_' => return None,
        Some('.' | ':' | '-' | '/') if following.next().is_some_and(char::is_alphanumeric) => {
            return None
        }
        _ => {}
    }
    Some((after, kind))
}

/// The id a code span holds when it holds nothing else: its start and end,
/// inside the backticks, and its kind. The span opens at `at` and ends just
/// before `past`, its closing run as long as its opening one; a run that
/// nothing closes holds nothing.
fn code_span_id(text: &str, at: usize, past: usize) -> Option<(usize, usize, &'static str)> {
    let run = text.as_bytes()[at..past]
        .iter()
        .take_while(|&&byte| byte == b'`')
        .count();
    let (start, end) = (at + run, past.checked_sub(run)?);
    if start >= end {
        return None;
    }
    let (id_end, kind) = minted_id(text, start, end)?;
    (id_end == end).then_some((start, end, kind))
}

/// "Issue N", "issue #N", "PR N", "PR #N" or "pull request N" at `at`: where
/// it ends, and N.
fn keyword_mention(text: &str, at: usize, end: usize) -> Option<(usize, u32)> {
    let rest = &text[at..end];
    let keyword = ["pull request", "issue", "pr"]
        .into_iter()
        .find(|keyword| starts_with_ignore_case(rest, keyword))?;
    let bytes = text.as_bytes();
    let mut look = at + keyword.len();
    let spaces = bytes[look..end]
        .iter()
        .take_while(|&&byte| byte == b' ')
        .count();
    if spaces == 0 {
        return None;
    }
    look += spaces;
    if bytes.get(look) == Some(&b'#') {
        look += 1;
    }
    number(text, look, end)
}

/// `owner/repo#N` at `at`: where it ends, the owner, the repository's name,
/// and N.
fn repository_mention(text: &str, at: usize, end: usize) -> Option<(usize, &str, &str, u32)> {
    let bytes = text.as_bytes();
    if at > 0 && matches!(bytes[at - 1], b'-' | b'.' | b'/' | b'@' | b':' | b'#') {
        return None;
    }
    let owner_end = at
        + bytes[at..end]
            .iter()
            .take_while(|&&byte| byte.is_ascii_alphanumeric() || byte == b'-')
            .count();
    if bytes.get(owner_end) != Some(&b'/') {
        return None;
    }
    let name_start = owner_end + 1;
    let name_end = name_start
        + bytes[name_start..end]
            .iter()
            .take_while(|&&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            .count();
    if bytes.get(name_end) != Some(&b'#') {
        return None;
    }
    let (owner, name) = (&text[at..owner_end], &text[name_start..name_end]);
    if !is_owner(owner) || !is_name(name) {
        return None;
    }
    let (mention_end, issue) = number(text, name_end + 1, end)?;
    Some((mention_end, owner, name, issue))
}

/// An issue number at `at`: one to nine digits, the first not zero, ending
/// where no letter, digit or `_` follows and no `.` or `,` with a digit after
/// it (so "PR 3.5" and "Issue 1,000" are not mentions).
fn number(text: &str, at: usize, end: usize) -> Option<(usize, u32)> {
    let bytes = text.as_bytes();
    let digits = bytes[at..end]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || digits > 9 || bytes[at] == b'0' {
        return None;
    }
    let after = at + digits;
    let mut rest = text[after..end].chars();
    match rest.next() {
        Some(next) if next.is_alphanumeric() || next == '_' => return None,
        Some('.' | ',') if rest.next().is_some_and(|digit| digit.is_ascii_digit()) => return None,
        _ => {}
    }
    let value = bytes[at..after]
        .iter()
        .fold(0u32, |value, byte| value * 10 + u32::from(byte - b'0'));
    Some((after, value))
}

/// Where the name after an `@` at `at - 1` ends: the longest run of letters,
/// digits (any script), `_` and `-`. None when the run is empty. The name is
/// returned as typed: whether it names an agent is for the app to look up.
fn agent_name(text: &str, at: usize, end: usize) -> Option<usize> {
    let length: usize = text[at..end]
        .chars()
        .take_while(|&c| c.is_alphanumeric() || c == '_' || c == '-')
        .map(char::len_utf8)
        .sum();
    (length > 0).then_some(at + length)
}

/// Where the longest of `names` that `text` holds at `at` ends. A longer word
/// that only begins like a name isn't it.
fn known_name(text: &str, at: usize, end: usize, names: &[&str]) -> Option<usize> {
    let ends = names.iter().filter_map(|name| {
        let past = at + name_length(&text[at..end], name)?;
        let next = text[past..end].chars().next();
        let goes_on = next.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
        (past > at && !goes_on).then_some(past)
    });
    ends.max()
}

/// The length of `name` as `text` begins with it, comparing without regard to
/// case, in which its length can differ.
fn name_length(text: &str, name: &str) -> Option<usize> {
    let mut wanted = name.chars().flat_map(char::to_lowercase).peekable();
    for (at, c) in text.char_indices() {
        if wanted.peek().is_none() {
            return Some(at);
        }
        if !c.to_lowercase().all(|lower| wanted.next() == Some(lower)) {
            return None;
        }
    }
    wanted.peek().is_none().then_some(text.len())
}

/// Whether a mention may start at `at`: at the start of the text, or after a
/// character that is not a letter, digit or `_`.
fn starts_word(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_none_or(|before| !(before.is_alphanumeric() || before == '_'))
}

fn issue_url(owner: &str, name: &str, number: u32) -> String {
    // GitHub sends an issue URL on to the pull request when N is one, so one
    // form serves both.
    format!("https://github.com/{owner}/{name}/issues/{number}")
}

/// A GitHub owner: letters, digits and `-`, at most 39, not starting with `-`.
fn is_owner(owner: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 39
        && !owner.starts_with('-')
        && owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// A GitHub repository name: letters, digits, `-`, `_` and `.`, at most 100,
/// and not `.` or `..`.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// The length of the UTF-8 character starting with `byte`.
fn utf8_len(byte: u8) -> usize {
    match byte {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

// Runs the README's example as a doctest, so the documented use can't drift.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;

#[cfg(test)]
mod tests;
