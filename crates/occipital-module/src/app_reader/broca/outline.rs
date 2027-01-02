//! Reads the few older messages that the Simple view shows, without reading
//! those between them.
//!
//! The view shows a handful of messages among hundreds of steps of work. A
//! runner declaring `session_outline` (runner contract §4.10) tells what each
//! message of a stretch is, without its content: who wrote it, whether it has
//! words, which tools it called. From that the messages are chosen here, and only
//! they are read, by their numbers. The choice may take a message too many, since
//! the chat list decides for each entry what the view shows. It must never leave
//! one out.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;

use cortexkit_role_llm_runner::outline::{
    self, Entry, Message, Notices, OutlinePage, OutlineRequest, Pattern, ReplyMethodMatch, Select,
};
use cortexkit_role_llm_runner::reply_method::ReplyMethod;
use occipital_app_reader::turns;

use super::windows::wanting;
use super::*;
use crate::app_reader::message_tool::SAY;
use crate::notices::NoticeStore;

/// How many messages one outline lists at most.
const LISTED: u64 = 400;
/// How many messages are looked through for one page, and how many for the
/// beginning of a turn.
const LOOK: u64 = 20_000;
/// How many messages after the page tell whether its last turn is over.
const AHEAD: u64 = 20;
/// The most messages one read by numbers takes.
const EXACT: usize = 200;
/// The tool that puts a question to the person.
const ASK: &str = "ask";

/// Which modules' messages the view shows.
pub(crate) struct Shown {
    /// Knows the sends that brought the person's answers to questions, or a voice
    /// call.
    wakes: Option<Arc<NoticeStore>>,
    /// The modules that front voice calls, whose messages hand on what was said.
    fronts: HashSet<String>,
    /// Whether the agent talks in plain text, without a message tool.
    no_say: bool,
}

impl Shown {
    pub(crate) fn new(
        wakes: Option<Arc<NoticeStore>>,
        fronts: HashSet<String>,
        no_say: bool,
    ) -> Self {
        Self {
            wakes,
            fronts,
            no_say,
        }
    }

    fn has(&self, send: &str) -> bool {
        self.wakes.as_ref().is_some_and(|wakes| wakes.shows(send))
    }

    fn holds(&self, sender: &str, send: Option<&String>) -> bool {
        self.fronts.contains(sender) || send.is_none_or(|send| self.has(send))
    }
}

/// What is listed. In history without runs every reply `with_words`, since there a
/// turn ends with a reply that calls no tool, whatever its method.
fn patterns(with_words: bool) -> Select {
    let mut person = Pattern::new();
    person.roles = Some(vec!["user".into()]);
    let mut calls = Pattern::new();
    calls.calls = Some(vec![SAY.into(), ASK.into()]);
    let mut words = Pattern::new();
    words.roles = Some(vec!["assistant".into()]);
    words.text = Some(true);
    if !with_words {
        words.reply_methods = Some(vec![ReplyMethodMatch::Text, ReplyMethodMatch::None]);
    }
    let mut riding = Pattern::new();
    riding.notices = Some(Notices::Any);
    Select::new(vec![person, calls, words, riding])
}

/// Whether a runner can't serve what was asked for by number. Reading the
/// stretch whole still shows what there is of it, and where it has a gap.
fn is_unlisted(error: &ReadError) -> bool {
    error.code == UNKNOWN_ORDINAL || error.sealed_through().is_some()
}

/// Whether `message` sends the person something. A call that failed sent nothing and
/// stays a tool card. An older runner doesn't say here that it failed.
fn says(message: &Message) -> bool {
    let mut calls = message.calls.iter();
    calls.any(|call| call.name == SAY && call.count > call.failed)
}

/// Whether `message` calls the tool `name`.
fn calls(message: &Message, name: &str) -> bool {
    message.calls.iter().any(|call| call.name == name)
}

/// Whether an entry is a reply of which neither the method nor the run is known.
fn is_imported(entry: &Entry) -> bool {
    matches!(entry, Entry::Message(message) if message.role == "assistant"
        && message.run_mark.is_none() && message.reply_method.is_none())
}

/// Whether a message is a module's, not the person's.
fn module(message: &Message) -> Option<&String> {
    let sender = message.sender.as_ref();
    sender.filter(|_| message.client_mark.is_none())
}

fn has_words(message: &Message) -> bool {
    message.text_bytes > 0 || message.files > 0
}

/// A listed message, or the stretch between two, as the turns are found from it.
/// `said` means only that it called the tool.
fn in_turn(entry: &Entry) -> Option<(u64, turns::Message)> {
    let (ordinal, mid) = match entry {
        Entry::Message(message) => (message.ordinal, message.mid.clone()),
        Entry::Stretch(stretch) => (stretch.from.ordinal, stretch.from.mid.clone()),
        _ => return None,
    };
    let mut own = turns::Message {
        mid,
        run: None,
        ends_run: false,
        person: false,
        reply: false,
        said: false,
        calls: false,
        sent: false,
    };
    match entry {
        Entry::Message(message) => {
            own.run.clone_from(&message.run_mark);
            own.ends_run = message.is_final;
            own.reply = message.role == "assistant";
            own.calls = !message.calls.is_empty();
            own.said = says(message);
            own.sent = message.notice || module(message).is_some();
            own.person = message.role == "user" && !own.sent && has_words(message);
        }
        Entry::Stretch(stretch) => {
            own.calls = !stretch.calls.is_empty() || stretch.other_calls > 0;
            own.reply = own.calls;
        }
        _ => {}
    }
    Some((ordinal, own))
}

/// The turns that the chosen messages belong to, from every message that was
/// looked at.
#[derive(Default)]
pub(super) struct Turns {
    /// Oldest first, by number.
    messages: VecDeque<(u64, turns::Message)>,
    /// The first is the history's first.
    at_start: bool,
    /// The last is the history's last, and nothing can join its turn.
    settled_end: bool,
}

impl Turns {
    /// Takes an outline page that stands before all others.
    fn take(&mut self, page: &[Entry]) {
        for entry in page.iter().rev() {
            let Some((ordinal, mut own)) = in_turn(entry) else {
                continue;
            };
            // What nothing is said of belongs to the turn it stands in.
            if matches!(entry, Entry::Stretch(_)) {
                own.run = self.messages.front().and_then(|(_, next)| next.run.clone());
            }
            self.messages.push_front((ordinal, own));
        }
    }

    /// Whether the turn of one of `replies`, by their numbers, can have begun
    /// further up.
    fn is_open(&self, replies: &BTreeMap<u64, Option<String>>) -> bool {
        if self.at_start {
            return false;
        }
        let begins = |own: &turns::Message| own.run.is_some() || own.person || own.sent;
        let top = self.messages.iter().find(|(_, own)| begins(own));
        let top = top.map_or(u64::MAX, |(ordinal, _)| *ordinal);
        let first = self.messages.iter().find_map(|(_, own)| own.run.as_ref());
        replies.iter().any(|(ordinal, run)| match run {
            Some(run) => first == Some(run),
            None => *ordinal < top,
        })
    }

    /// The calls of the tool in the turns of `replies`, apart from those in
    /// `page`.
    fn says_beside(&self, page: Range<u64>, replies: &BTreeMap<u64, Option<String>>) -> Vec<u64> {
        let of_run = |run: &String| replies.values().flatten().any(|of| of == run);
        let own_runs = self
            .messages
            .iter()
            .filter(|(at, own)| !page.contains(at) && own.run.as_ref().is_some_and(of_run));
        // A turn without a run reaches to the next message that begins one.
        let goes_on = |(_, own): &&(u64, turns::Message)| own.run.is_none() && !own.person;
        let above = self
            .messages
            .iter()
            .rev()
            .filter(|(at, _)| *at < page.start);
        let below = self.messages.iter().filter(|(at, _)| *at >= page.end);
        let says = own_runs
            .chain(above.take_while(goes_on))
            .chain(below.take_while(goes_on))
            .filter(|(_, own)| own.said);
        says.map(|(at, _)| *at).collect()
    }

    /// Marks the rows as [`BrocaSource::mark_turns`] does for messages that stand
    /// one after the other.
    pub(super) fn mark(&self, rows: &mut [Row], entries: &[Value]) {
        let read = super::turns::messages(entries, rows);
        let said: HashMap<&str, bool> = read
            .iter()
            .map(|message| (message.mid.as_str(), message.said))
            .collect();
        let messages = self.messages.iter().map(|(_, own)| {
            let mut own = own.clone();
            own.said = own.said && said.get(own.mid.as_str()).copied().unwrap_or(true);
            own
        });
        let messages: Vec<turns::Message> = messages.collect();
        let scan = turns::scan(&messages, self.at_start, self.settled_end);
        let said: HashSet<&str> = scan.said.iter().map(String::as_str).collect();
        let ends: HashMap<&str, Option<bool>> = scan
            .ends
            .iter()
            .map(|end| (end.mid.as_str(), end.said))
            .collect();
        for row in rows {
            if said.contains(row.mid.as_str()) {
                turns::mark_said(&mut row.display);
            }
            if let Some(said) = ends.get(row.mid.as_str()) {
                turns::mark(&mut row.display, *said);
            }
        }
    }
}

/// What is found in a stretch, newest first.
#[derive(Default)]
struct Found {
    /// The numbers to read, and those of them that are only read with them.
    ordinals: BTreeSet<u64>,
    beside: BTreeSet<u64>,
    /// Those of `ordinals` whose notice is drawn with the message before them.
    riding: BTreeSet<u64>,
    /// The chosen replies whose method isn't known, with their runs.
    unstamped: BTreeMap<u64, Option<String>>,
    /// A reply without a run stands below in the same turn.
    goes_on: bool,
}

impl Found {
    /// Takes the messages of one outline page. With `no_say` the agent has no
    /// such tool, and then all words of a reply without a method are for the
    /// person.
    fn take(&mut self, page: &[Entry], end: u64, shown: &Shown) {
        for entry in page.iter().rev() {
            match entry {
                Entry::Message(message) => {
                    if message.ordinal < end {
                        self.choose(message, shown);
                    } else if message.ordinal == end {
                        self.choose_rode(message, shown);
                    }
                    // Claude Code keeps the results of calls in the person's
                    // role, and a turn goes on through them.
                    let has_results_only = message.role == "user"
                        && !has_words(message)
                        && !message.notice
                        && message.sender.is_none();
                    if has_results_only {
                        continue;
                    }
                    if message.run_mark.is_some() || message.role == "user" {
                        self.goes_on = false;
                    } else if message.role == "assistant" {
                        self.goes_on = true;
                    }
                }
                Entry::Stretch(stretch) => {
                    let has_calls = !stretch.calls.is_empty() || stretch.other_calls > 0;
                    self.goes_on = self.goes_on || has_calls;
                }
                _ => {}
            }
        }
    }

    fn choose(&mut self, message: &Message, shown: &Shown) {
        let at = message.ordinal;
        self.choose_rode(message, shown);
        let is_shown = match message.role.as_str() {
            "user" => {
                let send = message.send_mark.as_ref();
                let module = module(message);
                // One that holds several names only the sender of the first.
                let is_persons = message.joined.is_some() || module.is_none();
                has_words(message)
                    && (is_persons || module.is_some_and(|module| shown.holds(module, send)))
            }
            "assistant" => {
                let talks = says(message) || calls(message, ASK);
                if talks {
                    // An older runner names the end of a call only in its result.
                    self.beside.insert(at + 1);
                }
                talks || self.speaks(message, shown.no_say)
            }
            _ => false,
        };
        if is_shown {
            self.ordinals.insert(at);
        }
    }

    /// Chooses a result and its call when it brought something the view shows.
    fn choose_rode(&mut self, message: &Message, shown: &Shown) {
        let at = message.ordinal;
        let rides = |notice: &outline::NoticeMark| shown.has(&notice.send_mark);
        if message.notices.iter().any(rides) {
            // It is drawn with its call, which stands right before the result, or
            // in the same message.
            self.ordinals
                .extend([at, at.saturating_sub(1).max(FIRST_ORDINAL)]);
            self.riding.insert(at);
        }
    }

    /// Whether the plain words of a reply can be for the person.
    fn speaks(&mut self, message: &Message, no_say: bool) -> bool {
        if message.text_bytes == 0 || message.closing_only {
            return false;
        }
        if let Some(method) = message.reply_method {
            return method == ReplyMethod::Text;
        }
        let ends = match &message.run_mark {
            Some(_) => message.is_final,
            // Imported turns name no run. They end with their last reply.
            None => !self.goes_on,
        };
        if no_say || ends {
            let run = message.run_mark.clone();
            self.unstamped.insert(message.ordinal, run);
        }
        no_say || ends
    }

    /// Drops all but the newest `many`, and returns the number of the last one
    /// that stays.
    fn cut(&mut self, many: usize) -> Option<u64> {
        let mut numbers = self.ordinals.iter().rev();
        let mut last = *numbers.nth(many.checked_sub(1)?)?;
        if self.riding.contains(&last) {
            last = last.saturating_sub(1).max(FIRST_ORDINAL);
        }
        self.ordinals = self.ordinals.split_off(&last);
        self.beside = self.beside.split_off(&last);
        self.unstamped = self.unstamped.split_off(&last);
        Some(last)
    }
}

/// The entries of an outline up to the number `before`, and the number they begin
/// at.
fn read_outline(
    head: &Head,
    before: u64,
    answer: Option<Value>,
) -> Result<Option<(Vec<Entry>, u64)>, ReadError> {
    let Some(value) = answer else {
        return Ok(None);
    };
    let page: OutlinePage =
        serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
    let is_same = Some(page.history_version) == head.history_version
        && Some(&page.incarnation) == head.incarnation.as_ref();
    if !is_same {
        return Err(unstable());
    }
    let covered = page.covered.filter(|covered| covered.from < before);
    let from = match covered {
        Some(covered) if page.older => covered.from,
        _ => FIRST_ORDINAL,
    };
    Ok(Some((page.entries, from)))
}

impl BrocaSource {
    /// Whether the runner can say what a stretch holds, and serves messages by
    /// their numbers.
    pub(crate) async fn has_outline(&self) -> bool {
        self.declares(capabilities::SESSION_OUTLINE).await
    }

    /// Of the messages before number `end` the newest that the Simple view may
    /// show, about `many`, or fewer once it took longer than `patience`: the app goes
    /// on above them. `None` when they have to be read whole: the history changed
    /// below them, a sealed part can't be read, or the runner gives no outline.
    /// `newest` is the chat's last message as far as it is known, and `known` the head
    /// of an earlier look for the same page.
    pub(crate) async fn shown_before(
        &self,
        newest: u64,
        end: u64,
        many: usize,
        shown: &Shown,
        patience: Duration,
        known: &mut Option<Head>,
    ) -> Result<Option<HistoryPage>, ReadError> {
        let started = tokio::time::Instant::now();
        let mut found = Found::default();
        let mut turns = Turns::default();
        // Those after it tell whether the last turn is over, and the first of
        // them may hold the result of a call before it.
        let mut from = newest.min(end.saturating_add(AHEAD)).saturating_add(1);
        let mut no_runs = self.has_imported.load(Ordering::Relaxed);
        // The head only vouches for the outlines, so they needn't wait for it.
        let first = self.ask_outline(newest, from, no_runs);
        let (head, first) = match known.take() {
            // Each answer names the version it is of, so an old one is noticed.
            Some(head) => (head, first.await),
            None => {
                let (head, first) = tokio::join!(self.window_head(), first);
                (head?, first)
            }
        };
        *known = Some(head.clone());
        let mut first = Some(first);
        let last = head.last_ordinal.unwrap_or(0);
        turns.settled_end = from > last && super::turns::is_settled(&head);
        // A call whose result came into an earlier page is chosen, but not yet
        // looked at.
        let is_split = |found: &Found, from: u64| found.riding.contains(&from);
        let is_enough = |found: &Found, from: u64| {
            let looked = end.saturating_sub(from) >= LOOK || started.elapsed() > patience;
            from < end && (looked || found.ordinals.len() >= many)
        };
        while from > FIRST_ORDINAL && (is_split(&found, from) || !is_enough(&found, from)) {
            let page = match first.take() {
                Some(first) => read_outline(&head, from, first?)?,
                None => self.outline(&head, from, no_runs).await?,
            };
            let Some((entries, next)) = page else {
                return Ok(None);
            };
            if !no_runs && entries.iter().any(is_imported) {
                no_runs = true;
                self.has_imported.store(true, Ordering::Relaxed);
                continue;
            }
            found.take(&entries, end, shown);
            turns.take(&entries);
            from = next;
        }
        // A turn that began further up is looked at up to its beginning, for
        // nothing but what it said.
        let looked = from;
        let mut next = from;
        if let Some(last) = found.cut(many) {
            from = last;
        }
        turns.at_start = next <= FIRST_ORDINAL;
        while looked - next < turns::READ_BACK && turns.is_open(&found.unstamped) {
            let Some((entries, above)) = self.outline(&head, next, no_runs).await? else {
                break;
            };
            turns.take(&entries);
            turns.at_start = above <= FIRST_ORDINAL;
            next = above;
        }
        // Whether a message reached the person only its call tells.
        for at in turns.says_beside(from..end, &found.unstamped) {
            found.beside.extend([at, at + 1]);
        }
        let page = self.exactly(head, &found, end, &turns).await?;
        Ok(page.map(|mut page| {
            // Everything from here on was looked at.
            page.begins = Some(from);
            page.older = from > FIRST_ORDINAL;
            page
        }))
    }

    /// What some of the messages right before number `before` are, and the number of
    /// the first of them. `None` when the runner can't say: it has no such number,
    /// as after an undo, or it refuses.
    async fn outline(
        &self,
        head: &Head,
        before: u64,
        with_words: bool,
    ) -> Result<Option<(Vec<Entry>, u64)>, ReadError> {
        let last = head.last_ordinal.unwrap_or(0);
        let answer = self.ask_outline(last, before, with_words).await?;
        read_outline(head, before, answer)
    }

    async fn ask_outline(
        &self,
        last: u64,
        before: u64,
        with_words: bool,
    ) -> Result<Option<Value>, ReadError> {
        // A number that no message has had yet is refused.
        let request = match before <= last {
            true => OutlineRequest::before_ordinal(before),
            false => OutlineRequest::newest(),
        };
        let request = request
            .with_select(patterns(with_words))
            .with_stretches(true)
            .with_limit(LISTED);
        let answer = self.remote_read(ReadOp::Outline, json_of(&request)?).await;
        match answer {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.code == NO_OUTLINE => {
                self.no_outline(&error);
                Ok(None)
            }
            Err(error) if is_unlisted(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The chosen messages as rows. `None` when one of them isn't there any more.
    async fn exactly(
        &self,
        head: Head,
        found: &Found,
        end: u64,
        turns: &Turns,
    ) -> Result<Option<HistoryPage>, ReadError> {
        let last = head.last_ordinal.unwrap_or(0);
        let beside = found.beside.iter().filter(|at| **at <= last);
        let with_results: BTreeSet<u64> = found.ordinals.iter().chain(beside).copied().collect();
        // A number beside one that was listed may belong to a message that no
        // reader gets, which refuses the whole read.
        let entries = match self.read_exactly(&head, with_results).await? {
            Some(entries) => entries,
            None => match self.read_exactly(&head, found.ordinals.clone()).await? {
                Some(entries) => entries,
                None => return Ok(None),
            },
        };
        let served = entries.len();
        let mut page = self
            .project(head, served, entries, Vec::new(), true, Some(turns))
            .await?
            .page();
        page.rows.retain(|row| {
            let is_asked = |at: u64| at < end && found.ordinals.contains(&at);
            row.ordinal.is_some_and(is_asked)
        });
        Ok(Some(page))
    }

    async fn read_exactly(
        &self,
        head: &Head,
        ordinals: BTreeSet<u64>,
    ) -> Result<Option<Vec<Value>>, ReadError> {
        let describe = self.describe().await;
        let ordinals: Vec<u64> = ordinals.into_iter().collect();
        let mut rest = &ordinals[..];
        let mut entries = Vec::with_capacity(ordinals.len());
        while !rest.is_empty() {
            let some = &rest[..rest.len().min(EXACT)];
            let request = wanting(describe.as_deref(), ReadRequest::exactly(some.to_vec()));
            let value = match self.remote_read(ReadOp::Exactly, json_of(&request)?).await {
                Ok(value) => value,
                Err(error) if is_unlisted(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            let page = RawPage::read(value)?;
            if !page.agrees_with(head) {
                return Err(unstable());
            }
            let next = match page.next_ordinal {
                Some(next) => rest.partition_point(|at| *at < next),
                None => some.len(),
            };
            if next == 0 {
                return Err(invalid("session.read repeated its first message"));
            }
            let mut messages = page.messages;
            self.name_old_calls(&mut messages).await;
            entries.extend(messages);
            rest = &rest[next..];
        }
        Ok(Some(entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded(name: &str) -> Value {
        let file = format!("tests/data/thalamus-outline-v1/{name}.json");
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }

    /// Thalamus's recordings of one chat on three programs. Each turn is a person's
    /// message and replies with calls; the chat names no runs and no methods, so the
    /// last reply of a turn may be for the person. What is chosen doesn't depend on
    /// where a program keeps results, nor on which part is sealed.
    #[test]
    fn the_same_messages_are_chosen_on_every_program() {
        for harness in ["opencode2", "pi", "claude-code"] {
            let page = recorded(&format!("{harness}.outline-whole"))["reply"].clone();
            let page: OutlinePage = serde_json::from_value(page).unwrap();
            let roles = page.entries.iter().filter_map(|entry| match entry {
                Entry::Message(message) => Some(message),
                _ => None,
            });
            let mut expected = Vec::new();
            let mut last = None;
            for message in roles {
                match message.role.as_str() {
                    "user" if message.text_bytes > 0 => {
                        expected.extend(last.take());
                        expected.push(message.ordinal);
                    }
                    "assistant" => last = Some(message.ordinal),
                    _ => {}
                }
            }
            expected.extend(last);
            assert_eq!(expected.len(), 16, "eight turns");

            let shown = Shown::new(None, HashSet::new(), false);
            let mut found = Found::default();
            found.take(&page.entries, u64::MAX, &shown);
            let chosen: Vec<u64> = found.ordinals.into_iter().collect();
            assert_eq!(chosen, expected, "{harness}");

            // A page of named messages ends where the sealed part does, and says
            // which one comes next.
            let read = recorded(&format!("{harness}.read-prompts"));
            let asked: Vec<u64> =
                serde_json::from_value(read["request"]["ordinals"].clone()).unwrap();
            let page = RawPage::read(read["reply"].clone()).unwrap();
            let next = page.next_ordinal.unwrap();
            let served = page.messages.len();
            assert_eq!(asked.partition_point(|at| *at < next), served);
            assert_eq!(asked[served], next, "{harness}");
        }
    }
}
