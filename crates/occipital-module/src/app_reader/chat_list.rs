//! A chat as one list, served to the apps (`occipital-chat-list`).
//!
//! Each chat an app has open has one reader here, however many apps watch it.
//! It subscribes to the runner's live events first and then reads the newest
//! page, so that whatever ended before the first event is in the page. From
//! then on it is the only place where the live and the stored side meet. The
//! list itself is `occipital_app_reader::chat_list`.
//!
//! - `session.chat_watch {session, harness?, view?, count?, log?, after?}`: the
//!   newest entries, or what came after `after` under the same `log`, then a
//!   notice for each change.
//! - `session.chat_read {session, harness?, view?, count?}` with one of
//!   `before` or `after` (a place, `after` included), `around` (an entry's or a
//!   message's name) or `ids`; with none of them the newest entries. A name the
//!   chat doesn't have is answered in `neverSeen`. An entry whose `content.length` is
//!   more than its text has came shortened: `text` (its name) with `from` (a
//!   byte) answers the rest.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use occipital_app_reader::chat_list::{live::Next, stored::Facts, Change, ChatList, Message};
use occipital_app_reader::source::{Anchor, Head, ReadError, Row, TranscriptSource};
use occipital_app_reader::watches::WatchSlot;
use occipital_chat_list::{Answer, Entry, Kind, State, View};
use serde_json::{json, Map, Value};
use subc_client_rs::HandlerOutcome;
use tokio::sync::{broadcast, watch};
use tokio::time::Instant;

use super::broca::BrocaSource;
use super::route::{error_outcome, Exchange};
use super::{AppReader, Guard as _};

pub const WATCH: &str = "session.chat_watch";
pub const READ: &str = "session.chat_read";
pub const METHODS: [&str; 2] = [WATCH, READ];

/// How many messages the first read of a chat takes, and a read further back.
const PAGE: u32 = 100;
/// How many messages a read further back looks through at most for the entries
/// it was asked for. The Simple view shows few of a busy chat's.
const LOOK_BACK: u64 = 1_000;
/// How a call that isn't held here is looked for by its key: so many messages
/// at once, and so many times at most. A runner can't look for a key itself.
const SEARCH_PAGE: u32 = 500;
const SEARCH_PAGES: usize = 10;
/// Words are told at most this often.
const WORDS: Duration = Duration::from_millis(100);
/// What arrives within this time is told as one change.
const GATHER: Duration = Duration::from_millis(20);
/// How long a chat no app watches is followed on.
const LINGER: Duration = Duration::from_secs(60);
/// How often the head is read when nothing says that it changed.
const RECHECK: Duration = Duration::from_secs(30);
/// A watch says at least this often up to where it has told everything.
const ALIVE: Duration = Duration::from_secs(20);
/// How long the words of a running step may take to come again after the
/// subscription was opened anew, before the list is told without them.
const RESUME: Duration = Duration::from_millis(500);
/// How many chats without a watcher are remembered.
const REMEMBERED: usize = 32;
/// How many notices a slow watch can be behind.
const BEHIND: usize = 1_024;
/// The largest notice. A watch with more to say ends, and the app opens it
/// again and gets the newest entries.
const MOST_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
enum Told {
    Change(Arc<Change>),
    /// Say up to where everything was told, even if there is nothing to show.
    Now,
    /// The chat can't be followed any more.
    Refused(Arc<ReadError>),
}

#[derive(Clone)]
enum Standing {
    Opening,
    Open,
    Refused(Arc<ReadError>),
}

type Key = (String, String);

/// One chat and its reader.
struct Chat {
    key: Key,
    session: String,
    harness: Option<String>,
    list: Mutex<Option<ChatList>>,
    told: broadcast::Sender<Told>,
    users: watch::Sender<usize>,
    standing: watch::Sender<Standing>,
    /// Whether its reader runs, and when an app last had it open.
    runs: Mutex<(bool, Option<Instant>)>,
}

#[derive(Default)]
pub struct Chats(Mutex<HashMap<Key, Arc<Chat>>>);

/// An app that has the chat open.
struct User(Arc<Chat>);

impl Drop for User {
    fn drop(&mut self) {
        self.0.runs.guard().1 = Some(Instant::now());
        self.0.users.send_modify(|users| *users -= 1);
    }
}

/// Now, in units no list of an earlier start can have counted up to: a chat
/// changes far less than once each microsecond.
fn first_number() -> u64 {
    since_epoch()
        .as_micros()
        .try_into()
        .unwrap_or(u64::MAX >> 11)
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

impl Chats {
    fn chat(&self, key: Key, session: &str, harness: Option<&str>) -> Arc<Chat> {
        let mut chats = self.0.guard();
        if !chats.contains_key(&key) {
            let mut idle: Vec<(Option<Instant>, Key)> = chats
                .values()
                .filter(|chat| *chat.users.borrow() == 0)
                .map(|chat| (chat.runs.guard().1, chat.key.clone()))
                .collect();
            idle.sort();
            let many = (idle.len() + 1).saturating_sub(REMEMBERED);
            for (_, key) in idle.into_iter().take(many) {
                chats.remove(&key);
            }
        }
        chats
            .entry(key.clone())
            .or_insert_with(|| {
                Arc::new(Chat {
                    key,
                    session: session.to_owned(),
                    harness: harness.map(str::to_owned),
                    list: Mutex::new(None),
                    told: broadcast::channel(BEHIND).0,
                    users: watch::channel(0).0,
                    standing: watch::channel(Standing::Opening).0,
                    runs: Mutex::new((false, None)),
                })
            })
            .clone()
    }
}

/// What an app asks for, on a watch and on a read alike.
struct Asked {
    session: String,
    harness: Option<String>,
    view: View,
    count: usize,
}

impl Asked {
    fn parse(params: &Value) -> Result<Self, ReadError> {
        let session = params["session"]
            .as_str()
            .filter(|session| !session.trim().is_empty())
            .ok_or_else(|| malformed("session"))?;
        let harness = occipital_app_reader::page::optional_transcript_harness(params)
            .map_err(|error| ReadError::new(error.code, error.message))?;
        let view = match params.get("view").and_then(Value::as_str) {
            None | Some("full") => View::Full,
            Some("simple") => View::Simple,
            Some(_) => return Err(malformed("view")),
        };
        let count = match params.get("count") {
            None | Some(Value::Null) => occipital_app_reader::chat_list::ENTRIES,
            Some(count) => count.as_u64().ok_or_else(|| malformed("count"))? as usize,
        };
        Ok(Self {
            session: session.to_owned(),
            harness: harness.map(str::to_owned),
            view,
            count,
        })
    }
}

fn malformed(field: &'static str) -> ReadError {
    ReadError::new("invalid_params", format!("{field} is missing or malformed"))
        .with_detail(json!({ "field": field }))
}

/// Opens the chat for one app and waits until its list can be read. A chat
/// that was open before is there at once, as it was last known.
async fn open(app: &Arc<AppReader>, asked: &Asked) -> Result<User, ReadError> {
    let reference = super::observe::step(
        "resolution",
        app.resolver
            .reference(&asked.session, asked.harness.as_deref()),
    )
    .await?;
    let key = (reference.runner, reference.session);
    let chat = app
        .chats
        .chat(key, &asked.session, asked.harness.as_deref());
    chat.users.send_modify(|users| *users += 1);
    let user = User(chat.clone());
    let mut standing = chat.standing.subscribe();
    {
        let mut runs = chat.runs.guard();
        if !runs.0 {
            runs.0 = true;
            if chat.list.guard().is_none() {
                chat.standing.send_replace(Standing::Opening);
            }
            tokio::spawn(follow(app.clone(), chat.clone()));
        }
    }
    super::observe::step("chat_open", async {
        loop {
            let now = standing.borrow_and_update().clone();
            match now {
                Standing::Open => return Ok(user),
                Standing::Refused(error) => return Err(copy(&error)),
                Standing::Opening => {}
            }
            if standing.changed().await.is_err() {
                return Err(ReadError::new(
                    "provider_unavailable",
                    "the chat's reader stopped",
                ));
            }
        }
    })
    .await
}

fn copy(error: &ReadError) -> ReadError {
    ReadError {
        code: error.code,
        message: error.message.clone(),
        detail: error.detail.clone(),
    }
}

/// Whether a chat refused with this code can't come back by itself.
fn is_final(error: &ReadError) -> bool {
    matches!(
        error.code,
        "chat_not_readable"
            | "session_unknown"
            | "session_binding_changed"
            | "session_held_elsewhere"
            | "session_address_ambiguous"
    )
}

/// Follows the chat for as long as an app has it open, and a little longer.
async fn follow(app: Arc<AppReader>, chat: Arc<Chat>) {
    let mut failed = 0_u32;
    let mut queue = Some(app.sends.queue_changes());
    loop {
        let from = Instant::now();
        let ended = Reader::run(&app, &chat, &mut queue).await;
        match ended {
            Ok(End::Idle) => break,
            Ok(End::Again) => {}
            Err(error) if is_final(&error) || chat.list.guard().is_none() => {
                tracing::warn!(target: "app_reader", session = %chat.session, code = %error.code,
                    reason = %error.message, "chat list refused");
                let error = Arc::new(error);
                chat.standing.send_replace(Standing::Refused(error.clone()));
                let _ = chat.told.send(Told::Refused(error));
                *chat.list.guard() = None;
                break;
            }
            // The app keeps what it has; the chat says that it isn't followed.
            Err(error) => {
                tracing::warn!(target: "app_reader", session = %chat.session, code = %error.code,
                    reason = %error.message, "chat list interrupted");
                chat.publish(|list| list.trouble(error.code));
            }
        }
        if from.elapsed() > Duration::from_secs(60) {
            failed = 0;
        }
        let wait = Duration::from_millis(250 << failed.min(7));
        failed += 1;
        let again = Instant::now() + wait;
        // A message the person sends meanwhile still shows that it waits.
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(again) => break,
                changed = heard(&mut queue) => {
                    if changed.is_none_or(|session| session == chat.session) {
                        let waiting = waiting(&app, &chat.session).await;
                        chat.publish(|list| list.waiting(waiting));
                    }
                }
            }
        }
        if *chat.users.borrow() == 0 {
            break;
        }
    }
    let mut runs = chat.runs.guard();
    // An app that came while this ended needs a reader after all.
    let refused = matches!(*chat.standing.borrow(), Standing::Refused(_));
    if *chat.users.borrow() > 0 && !refused {
        tokio::spawn(boxed_follow(app.clone(), chat.clone()));
        return;
    }
    runs.0 = false;
    drop(runs);
    if !refused {
        // Nobody follows the chat now, so whether its agent is working is
        // unknown.
        chat.publish(|list| list.chat(Map::new()));
    }
}

fn boxed_follow(
    app: Arc<AppReader>,
    chat: Arc<Chat>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(follow(app, chat))
}

enum End {
    /// No app has the chat open.
    Idle,
    /// The live events broke off; follow anew.
    Again,
}

impl Chat {
    /// Changes the list and tells the watches what became different. Both
    /// under one lock, so an answer never names a number they weren't told.
    fn publish<T>(&self, change: impl FnOnce(&mut ChatList) -> T) -> Option<T> {
        let mut list = self.list.guard();
        let list = list.as_mut()?;
        let done = change(list);
        if let Some(change) = list.change() {
            let _ = self.told.send(Told::Change(Arc::new(change)));
        }
        Some(done)
    }

    fn change_silently<T>(&self, change: impl FnOnce(&mut ChatList) -> T) -> Option<T> {
        self.list.guard().as_mut().map(change)
    }
}

/// One subscription's reader.
struct Reader<'a> {
    app: &'a Arc<AppReader>,
    chat: &'a Arc<Chat>,
    source: Arc<BrocaSource>,
    /// What this chat's list isn't told yet, until the running step's words
    /// have come again.
    holds: Option<Instant>,
    words: Option<Instant>,
    reads: Option<Instant>,
    heads: Instant,
    calls: BTreeSet<String>,
    calls_at: Option<Instant>,
}

async fn due(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn heard<T: Clone>(from: &mut Option<broadcast::Receiver<T>>) -> Option<T> {
    use broadcast::error::RecvError;
    match from {
        None => std::future::pending().await,
        Some(receiver) => match receiver.recv().await {
            Ok(heard) => Some(heard),
            Err(RecvError::Lagged(_)) => None,
            Err(RecvError::Closed) => {
                *from = None;
                std::future::pending().await
            }
        },
    }
}

impl<'a> Reader<'a> {
    async fn run(
        app: &'a Arc<AppReader>,
        chat: &'a Arc<Chat>,
        queue: &mut Option<broadcast::Receiver<String>>,
    ) -> Result<End, ReadError> {
        let source = app
            .resolver
            .list_source(&chat.session, chat.harness.as_deref())
            .await?;
        let mut hints = app.tool_display.get().map(|tool| tool.hints().subscribe());
        let mut arrivals = app.notices.get().map(|notices| notices.arrivals());
        let mut users = chat.users.subscribe();
        let mut stream = source.follow().await?;
        // The runner sends the running step again from its beginning.
        chat.change_silently(|list| list.live_mut().forget());
        let now = Instant::now();
        let mut reader = Self {
            app,
            chat,
            source,
            holds: Some(now + RESUME),
            words: None,
            reads: None,
            heads: now + RECHECK,
            calls: BTreeSet::new(),
            calls_at: None,
        };
        reader.read(PAGE).await?;
        // A step that ended while the subscription was being opened can be
        // missing from both; the head says so.
        reader.heads = Instant::now() + Duration::from_secs(1);
        let mut idle_since = None;
        loop {
            match *users.borrow_and_update() {
                0 => idle_since = idle_since.or_else(|| Some(Instant::now() + LINGER)),
                _ => idle_since = None,
            }
            tokio::select! {
                biased;
                changed = users.changed() => if changed.is_err() { return Ok(End::Idle) },
                _ = due(idle_since) => return Ok(End::Idle),
                event = stream.next() => match event? {
                    Some(event) => if let Some(end) = reader.take(&event) { return Ok(end) },
                    None => return Ok(End::Again),
                },
                _ = due(reader.holds) => { reader.holds = None; reader.tell(); }
                _ = due(reader.words) => { reader.words = None; reader.tell(); }
                _ = due(reader.reads) => { reader.reads = None; reader.read_changed().await?; }
                _ = due(reader.calls_at) => { reader.calls_at = None; reader.read_calls().await; }
                _ = tokio::time::sleep_until(reader.heads) => reader.read_head().await?,
                changed = heard(queue) => {
                    if changed.is_none_or(|session| session == chat.session) {
                        reader.read_waiting().await;
                    }
                }
                hint = heard(&mut hints) => reader.hinted(hint),
                arrived = heard(&mut arrivals) => match arrived {
                    Some(arrived) if arrived.session == chat.key.1 => reader.want([arrived.call_key]),
                    Some(_) => {}
                    None => reader.want_all(),
                },
            }
        }
    }

    /// Tells the watches what changed, unless the running step's words are
    /// still to come.
    fn tell(&mut self) {
        if self.holds.is_none() {
            self.chat.publish(|_| ());
        }
    }

    fn take(&mut self, event: &Value) -> Option<End> {
        let (next, calls) = self.chat.change_silently(|list| {
            let next = list.take(event);
            (next, event["event"]["call_key"].as_str().map(str::to_owned))
        })?;
        match next {
            Next::Nothing => {}
            Next::Words => {
                self.words.get_or_insert(Instant::now() + WORDS);
            }
            Next::Draw => self.tell(),
            Next::Read => {
                self.reads.get_or_insert(Instant::now() + GATHER);
            }
            Next::Head => self.heads = Instant::now() + GATHER,
            Next::Follow => return Some(End::Again),
        }
        // A record can have been written before the call was in the list.
        self.want(calls);
        None
    }

    fn want(&mut self, calls: impl IntoIterator<Item = String>) {
        self.calls.extend(calls);
        if !self.calls.is_empty() {
            self.calls_at.get_or_insert(Instant::now() + GATHER);
        }
    }

    fn want_all(&mut self) {
        let calls = self.chat.change_silently(|list| list.calls(|_| true));
        self.want(calls.unwrap_or_default());
    }

    fn hinted(&mut self, hint: Option<crate::display::app::Hint>) {
        use crate::display::app::Hint;
        let calls = match hint {
            None => return self.want_all(),
            Some(Hint::Live { .. }) => return,
            Some(Hint::Write { call_key, .. }) => self
                .chat
                .change_silently(|list| list.calls(|call| call["callKey"] == call_key)),
            Some(Hint::Pin(pin)) => self.chat.change_silently(|list| {
                list.calls(|call| call.get("schemaPin").is_some_and(|held| *held == pin))
            }),
        };
        self.want(calls.unwrap_or_default());
    }

    /// Reads what can have changed: from the oldest message with a call whose
    /// end isn't stored, to the newest.
    async fn read_changed(&mut self) -> Result<(), ReadError> {
        let open = self
            .chat
            .change_silently(|list| list.newest().saturating_sub(list.open_from().unwrap_or(0)))
            .unwrap_or_default();
        // The newest held message and those that came since are read again.
        let count = u32::try_from(open).unwrap_or(PAGE).saturating_add(8);
        self.read(count.min(PAGE)).await
    }

    /// Reads the newest `count` messages and everything kept beside them.
    async fn read(&mut self, count: u32) -> Result<(), ReadError> {
        let head = self.source.head().await?;
        let page = self.source.newest_from(&head, count).await?;
        let last = head.last_ordinal.unwrap_or(0);
        let from = (last + 1).saturating_sub(u64::from(count)).max(1);
        let start = page.older.is_none() && page.empty_before.is_none();
        let (messages, calls) = messages(self.app, &self.source, &self.chat.key, page.rows).await;
        let state = self.state(&head).await;
        let manner = self.source.manner().await;
        let run = self.source.run_now();
        let waiting = waiting(self.app, &self.chat.session).await;
        let log = head.incarnation.clone().unwrap_or_default();
        {
            let mut held = self.chat.list.guard();
            let other = held.as_ref().is_some_and(|list| {
                list.log() != log && !list.log().starts_with(&format!("{log}:"))
                    || list.renumbered(&messages)
            });
            if other || held.is_none() {
                let name = match (other, head.history_version) {
                    (true, Some(version))
                        if held.as_ref().is_some_and(|list| list.log() == log) =>
                    {
                        format!("{log}:{version}")
                    }
                    _ => log,
                };
                let mut list = ChatList::new(name, first_number());
                if let Some(old) = held.take() {
                    *list.live_mut() = old.into_live();
                }
                *held = Some(list);
            }
            let Some(list) = held.as_mut() else {
                return Ok(());
            };
            if self.holds.is_some() && !matches!(*self.chat.standing.borrow(), Standing::Open) {
                list.live_mut()
                    .join(run.turn, run.rich_ui, run.reply_method);
            }
            list.live_mut().message_tool = manner.tool.map(str::to_owned);
            list.live_mut().closing_word = manner.closing_word.as_deref().map(str::to_owned);
            for (key, facts) in calls {
                list.call(key, facts);
            }
            list.read(from, last, messages, start);
            list.chat(state);
            list.waiting(waiting);
        }
        self.heads = Instant::now() + RECHECK;
        if matches!(*self.chat.standing.borrow(), Standing::Open) {
            self.tell();
        } else {
            // The first list is there before any watch: nobody to tell.
            self.chat.publish(|_| ());
            self.chat.standing.send_replace(Standing::Open);
        }
        Ok(())
    }

    /// Reads the head, and the messages when it names newer ones.
    async fn read_head(&mut self) -> Result<(), ReadError> {
        let head = self.source.head().await?;
        self.heads = Instant::now() + RECHECK;
        let state = self.state(&head).await;
        let last = head.last_ordinal.unwrap_or(0);
        let more = self.chat.change_silently(|list| {
            list.chat(state);
            list.newest() != last
        });
        if more == Some(true) {
            self.reads.get_or_insert(Instant::now() + GATHER);
        }
        self.tell();
        Ok(())
    }

    /// The chat's own state, as `session.details` serves it.
    async fn state(&self, head: &Head) -> Map<String, Value> {
        let mut state = occipital_app_reader::details::described(head);
        occipital_app_reader::source::accepts(&mut state, head);
        if let Some((activity, at)) = self.source.activity() {
            state["activity"] = json!({ "state": activity, "atMs": at });
        }
        let limits = super::attachment_limits(self.app.model_names.get(), head).await;
        state["attachments"] = limits.to_json();
        if let Some(tool) = self.source.manner().await.tool {
            state["messageTool"] = json!(tool);
        }
        state["harness"] = json!(self.source.harness());
        match state {
            Value::Object(state) => state,
            _ => Map::new(),
        }
    }

    async fn read_waiting(&mut self) {
        let waiting = waiting(self.app, &self.chat.session).await;
        self.chat.change_silently(|list| list.waiting(waiting));
        self.tell();
    }

    async fn read_calls(&mut self) {
        let calls: Vec<String> = std::mem::take(&mut self.calls).into_iter().collect();
        let kept = call_facts(self.app, &self.chat.key, &calls).await;
        self.chat.change_silently(|list| {
            for (key, facts) in kept {
                list.call(key, facts);
            }
        });
        self.tell();
    }
}

/// The messages the person sent that aren't stored yet, in the order they were
/// sent.
async fn waiting(app: &AppReader, session: &str) -> Vec<Entry> {
    let list = app.sends.queued(session).await.map(|(list, _)| list);
    let Some(Value::Array(list)) = list else {
        return Vec::new();
    };
    if list.is_empty() {
        return Vec::new();
    }
    let mut words = app.sends.words(session).await;
    list.into_iter()
        .filter_map(|sent| {
            let id = sent["clientMessageId"].as_str()?;
            let at = sent["acceptedAtMs"].as_i64();
            let mut entry = Entry::new(id, Kind::Person);
            entry.place = format!("~{:015}", at.unwrap_or_default().max(0));
            entry.simple = true;
            entry.at_ms = at;
            entry.state = match sent["state"].as_str() {
                Some("unsent") => State::Refused,
                Some("unknown") => State::Unknown,
                _ => State::Waiting,
            };
            entry.content = sent.as_object().cloned().unwrap_or_default();
            entry.content.remove("clientMessageId");
            if let Some(Value::Object(words)) = words.remove(id) {
                entry.content.extend(words);
            }
            Some(entry)
        })
        .collect()
}

type Kept = Vec<(String, Map<String, Value>)>;

/// Rows with the facts beside them, and what is kept for their calls.
async fn messages(
    app: &AppReader,
    source: &BrocaSource,
    (runner, session): &Key,
    rows: Vec<Row>,
) -> (Vec<Message>, Kept) {
    let mut records: HashMap<String, Map<String, Value>> = HashMap::new();
    if let Some(notices) = app.notices.get() {
        let sent: Vec<&str> = rows
            .iter()
            .filter(|row| {
                row.display["role"] == "user" && !row.display["clientMessageId"].is_string()
            })
            .map(|row| row.mid.as_str())
            .collect();
        for some in sent.chunks(crate::notices::wakes::MAX_MESSAGES) {
            let params = json!({ "messageIds": some, "acceptNoticeRecords": true });
            let Ok(reply) = notices
                .wake_records(runner, session, &params, app.notice_views())
                .await
            else {
                continue;
            };
            for (member, name) in [("messages", "wake"), ("notices", "noticeRecord")] {
                for (mid, record) in reply[member].as_object().into_iter().flatten() {
                    let record = record.clone();
                    let of = records.entry(mid.clone()).or_default();
                    of.insert(name.into(), record);
                }
            }
        }
    }
    let mut calls = Vec::new();
    for part in rows
        .iter()
        .filter_map(|row| row.display["parts"].as_array())
    {
        let keys = part.iter().filter_map(|part| part["callKey"].as_str());
        calls.extend(keys.map(str::to_owned));
    }
    if !calls.is_empty() {
        source.calls_kept().await;
    }
    let kept = call_facts(app, &(runner.clone(), session.clone()), &calls).await;
    let messages = rows
        .into_iter()
        .map(|row| {
            let record = records.remove(&row.mid).unwrap_or_default();
            let items = record.get("wake").and_then(|wake| wake["items"].as_array());
            Message {
                facts: Facts {
                    turn: source.run_of(&row.mid),
                    answers_ask: items
                        .is_some_and(|items| items.iter().any(|item| item["kind"] == "ask_answer")),
                    record,
                },
                row,
            }
        })
        .collect();
    (messages, kept)
}

/// What is kept for each call: its record or start record, its completion,
/// whether it has a detail, and the notices that rode its result.
async fn call_facts(app: &AppReader, (runner, session): &Key, calls: &[String]) -> Kept {
    let mut kept: HashMap<String, Map<String, Value>> = HashMap::new();
    for some in calls.chunks(crate::display::app::MAX_CALLS) {
        let mut params = json!({ "callKeys": some });
        if let Some(tool) = app.tool_display.get() {
            if let Ok(reply) = tool.records(runner, session, &params).await {
                for (key, facts) in reply["calls"].as_object().into_iter().flatten() {
                    let facts = facts.as_object().cloned().unwrap_or_default();
                    kept.entry(key.clone()).or_default().extend(facts);
                }
            }
        }
        if let Some(notices) = app.notices.get() {
            params["acceptNoticeRecords"] = json!(true);
            let views = app.notice_views();
            if let Ok(reply) = notices
                .of_calls(runner, session, &params, views, true)
                .await
            {
                for (key, facts) in reply["calls"].as_object().into_iter().flatten() {
                    let of = kept.entry(key.clone()).or_default();
                    of.insert("notices".into(), facts.clone());
                }
            }
        }
    }
    kept.into_iter().collect()
}

fn stamped(mut answer: Answer) -> Answer {
    answer.at_ms = since_epoch().as_millis().try_into().unwrap_or(i64::MAX);
    answer
}

/// Answers `session.chat_read`.
pub(super) async fn read(app: &Arc<AppReader>, params: &Value) -> Result<Value, ReadError> {
    let asked = Asked::parse(params)?;
    let user = open(app, &asked).await?;
    let chat = &user.0;
    if let Some(id) = params["text"].as_str() {
        let from = params["from"].as_u64().unwrap_or(0) as usize;
        let words = chat.change_silently(|list| list.words(id, from));
        let (text, length) = words.ok_or_else(stopped)?.ok_or_else(|| {
            ReadError::new("message_unknown", "no such words are open in this chat")
        })?;
        return Ok(json!({ "id": id, "from": from, "text": text, "length": length }));
    }
    let answer = if let Some(ids) = params.get("ids").filter(|ids| !ids.is_null()) {
        let ids = crate::display::app::ids(&json!({ "ids": ids }), "ids", 100)?;
        named(app, chat, &ids).await
    } else if let Some(around) = params["around"].as_str() {
        around_name(app, chat, &asked, around).await?
    } else if let Some(key) = params["aroundCall"].as_str() {
        around_call(app, chat, &asked, key).await?
    } else if let Some(after) = params["after"].as_str() {
        below(app, chat, &asked, after).await?
    } else {
        page(app, chat, &asked, params["before"].as_str()).await?
    };
    // A page never says more than the watches were told, so none has to wait.
    let _ = chat.told.send(Told::Now);
    serde_json::to_value(stamped(answer))
        .map_err(|error| ReadError::new("internal", format!("cannot encode the answer: {error}")))
}

fn stopped() -> ReadError {
    ReadError::new("provider_unavailable", "the chat isn't open any more")
        .with_detail(json!({ "retryable": true }))
}

async fn page(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    before: Option<&str>,
) -> Result<Answer, ReadError> {
    let mut looked = 0;
    loop {
        let (answer, more, oldest) = chat
            .change_silently(|list| {
                let (answer, more) = list.page(asked.view, before, asked.count);
                (answer, more, list.oldest())
            })
            .ok_or_else(stopped)?;
        let Some(oldest) = oldest.filter(|oldest| more && *oldest > 1 && looked < LOOK_BACK) else {
            return Ok(answer);
        };
        let source = app
            .resolver
            .list_source(&chat.session, chat.harness.as_deref())
            .await?;
        let page = source.older(&Anchor::Ordinal(oldest), PAGE).await?;
        let from = oldest.saturating_sub(u64::from(PAGE)).max(1);
        looked += oldest - from;
        let start = page.older.is_none() && page.empty_before.is_none();
        let (messages, calls) = messages(app, &source, &chat.key, page.rows).await;
        chat.change_silently(|list| {
            for (key, facts) in calls {
                list.call(key, facts);
            }
            // Another read may have gone further back meanwhile.
            if list.oldest() == Some(oldest) {
                list.extend(from, messages, start);
            }
        });
    }
}

/// The entries from a place on, downwards. Above what this chat holds they are
/// read from the runner, as a stretch of its own.
async fn below(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    after: &str,
) -> Result<Answer, ReadError> {
    let from = occipital_app_reader::chat_list::stored::ordinal(after)
        .ok_or_else(|| malformed("after"))?;
    let held = chat
        .change_silently(|list| list.below(asked.view, after, asked.count))
        .ok_or_else(stopped)?;
    if let Some(answer) = held {
        return Ok(answer);
    }
    let source = app
        .resolver
        .list_source(&chat.session, chat.harness.as_deref())
        .await?;
    let found = source.after(from.saturating_sub(1), PAGE).await?;
    let end = from + u64::from(PAGE);
    let (messages, calls) = messages(app, &source, &chat.key, found.page.rows).await;
    chat.change_silently(|list| {
        for (key, facts) in calls {
            list.call(key, facts);
        }
        // The read may have reached what is held here.
        let end = list.oldest().map_or(end, |oldest| end.min(oldest));
        list.island_below(&messages, after, end, asked.view, asked.count)
    })
    .ok_or_else(stopped)
}

/// The entries around an entry or a message, by its name. One that this chat
/// doesn't hold is read from the runner, as a stretch of its own.
async fn around_name(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    name: &str,
) -> Result<Answer, ReadError> {
    let held = chat
        .change_silently(|list| list.around(asked.view, name, asked.count))
        .ok_or_else(stopped)?;
    if let Some(answer) = held {
        return Ok(answer);
    }
    let source = app
        .resolver
        .list_source(&chat.session, chat.harness.as_deref())
        .await?;
    let mid = name.split_once('#').map_or(name, |(mid, _)| mid);
    let half = u32::try_from(asked.count / 2).unwrap_or(PAGE).clamp(1, 50);
    let unknown = || never_seen(chat, asked.view, name);
    let Some(found) = source.around(mid, half).await? else {
        return unknown();
    };
    if found.page.rows.iter().all(|row| row.ordinal.is_none()) {
        return unknown();
    }
    let start = found.page.older.is_none() && found.page.empty_before.is_none();
    island(app, chat, &source, asked.view, found.page.rows, start).await
}

/// These rows as a stretch of their own. `start` says that nothing stands
/// before them.
async fn island(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    source: &Arc<BrocaSource>,
    view: View,
    rows: Vec<Row>,
    start: bool,
) -> Result<Answer, ReadError> {
    let mut ordinals = rows.iter().filter_map(|row| row.ordinal);
    let from = ordinals.next().unwrap_or_default();
    let to = ordinals.next_back().unwrap_or(from);
    let (messages, calls) = messages(app, source, &chat.key, rows).await;
    chat.change_silently(|list| {
        for (key, facts) in calls {
            list.call(key, facts);
        }
        list.island(&messages, from, to, start, view)
    })
    .ok_or_else(stopped)
}

fn never_seen(chat: &Chat, view: View, name: &str) -> Result<Answer, ReadError> {
    chat.change_silently(|list| {
        let mut answer = list.nothing(view);
        answer.never_seen.push(name.to_owned());
        answer
    })
    .ok_or_else(stopped)
}

/// The entries around the call `key`, which is all that an alert knows of the
/// place it came from. Such a call is mostly among the newest messages.
async fn around_call(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    key: &str,
) -> Result<Answer, ReadError> {
    let (held, mut oldest) = chat
        .change_silently(|list| (list.call_entry(key), list.oldest()))
        .ok_or_else(stopped)?;
    if let Some(name) = held {
        return around_name(app, chat, asked, &name).await;
    }
    let source = app
        .resolver
        .list_source(&chat.session, chat.harness.as_deref())
        .await?;
    for _ in 0..SEARCH_PAGES {
        let Some(before) = oldest.filter(|oldest| *oldest > 1) else {
            return never_seen(chat, asked.view, key);
        };
        let page = source.older(&Anchor::Ordinal(before), SEARCH_PAGE).await?;
        let found = page.rows.iter().rposition(|row| {
            let mut parts = row.display["parts"].as_array().into_iter().flatten();
            parts.any(|part| part["callKey"] == key)
        });
        if let Some(at) = found {
            let half = (asked.count / 2).clamp(1, 50);
            let from = at.saturating_sub(half);
            let start = from == 0 && page.older.is_none() && page.empty_before.is_none();
            let rows = page.rows.into_iter().skip(from).take(2 * half + 1);
            return island(app, chat, &source, asked.view, rows.collect(), start).await;
        }
        oldest = Some(before.saturating_sub(u64::from(SEARCH_PAGE)).max(1));
    }
    Err(ReadError::new(
        "message_unknown",
        "no such call is among the chat's newer messages",
    ))
}

/// The entries of these names. One that isn't held is looked up by the message
/// its name begins with; one that no message has, and that this computer never
/// accepted, was never seen.
async fn named(app: &Arc<AppReader>, chat: &Arc<Chat>, ids: &[String]) -> Answer {
    let (mut answer, rest) = chat
        .change_silently(|list| list.named(ids))
        .unwrap_or_default();
    for id in rest {
        if !app.sends.accepted(&chat.session, &id).await {
            answer.never_seen.push(id);
        }
    }
    answer
}

/// Serves `session.chat_watch` until the app or the route ends it.
pub(super) async fn serve_watch(
    app: Arc<AppReader>,
    caller: String,
    params: Value,
    exchange: Box<dyn Exchange>,
    correlation: String,
    slot: WatchSlot,
) -> HandlerOutcome {
    let session = params["session"].as_str().unwrap_or_default().to_owned();
    let started = std::time::Instant::now();
    let cancelled = exchange.cancellation();
    let mut ended = slot.ended();
    let mut notices = 0_u32;
    let work = async {
        let opened = super::observe::request(WATCH, &session, correlation, async {
            let opened = match Asked::parse(&params) {
                Ok(asked) => open(&app, &asked).await.map(|user| (asked, user)),
                Err(error) => Err(error),
            };
            if let Err(error) = &opened {
                super::observe::refused(error.code, &error.message);
            }
            opened
        });
        let (asked, user) = opened.await?;
        watch_chat(&asked, &user.0, &params, exchange.as_ref(), &mut notices).await
    };
    let (end, result) = tokio::select! {
        biased;
        _ = ended.wait_for(|ended| *ended) => ("route_ended", Ok(())),
        _ = cancelled.cancelled() => ("cancelled", Ok(())),
        result = work => (if result.is_ok() { "stream_ended" } else { "refused" }, result),
    };
    drop(slot);
    tracing::info!(method = WATCH, session = %session, caller = %caller,
        duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        notices, view = params["view"].as_str().unwrap_or("full"), end, "app watch ended");
    match result {
        Ok(()) => HandlerOutcome::Streamed,
        Err(error) => error_outcome(&error),
    }
}

async fn watch_chat(
    asked: &Asked,
    chat: &Arc<Chat>,
    params: &Value,
    exchange: &dyn Exchange,
    notices: &mut u32,
) -> Result<(), ReadError> {
    let resume = params["log"].as_str().zip(params["after"].as_u64());
    let (first, log, mut told) = {
        let mut list = chat.list.guard();
        let list = list.as_mut().ok_or_else(stopped)?;
        if let Some((_, n)) = resume.filter(|(log, _)| *log == list.log()) {
            if n > list.n() {
                list.raise(n);
                if let Some(change) = list.change() {
                    let _ = chat.told.send(Told::Change(Arc::new(change)));
                }
            }
        }
        // Under the list's lock: what changes after this answer is a notice.
        let told = chat.told.subscribe();
        let first = list.opened(asked.view, resume, asked.count);
        (first, list.log().to_owned(), told)
    };
    let mut after = first.as_of;
    let mut as_of = after;
    if !emit(exchange, stamped(first), notices).await {
        return Ok(());
    }
    let mut alive = Instant::now() + ALIVE;
    loop {
        let heard = tokio::select! {
            heard = told.recv() => heard,
            _ = tokio::time::sleep_until(alive) => Ok(Told::Now),
        };
        let notice = match heard {
            Ok(Told::Change(change)) => {
                as_of = change.as_of();
                let notice = change.notice(&log, asked.view, after);
                // What only the full view shows is told with the next notice.
                if notice.entries.is_empty() && notice.growth.is_empty() {
                    continue;
                }
                notice
            }
            Ok(Told::Now) => Answer::told(&log, asked.view, after, as_of),
            Ok(Told::Refused(error)) => return Err(copy(&error)),
            // Too far behind, or the chat is gone: the app opens it again.
            Err(_) => return Ok(()),
        };
        after = as_of;
        alive = Instant::now() + ALIVE;
        if !emit(exchange, stamped(notice), notices).await {
            return Ok(());
        }
    }
}

/// Sends one answer of a watch. `false` when the watch can't go on.
async fn emit(exchange: &dyn Exchange, answer: Answer, notices: &mut u32) -> bool {
    let Ok(body) = serde_json::to_vec(&answer) else {
        return false;
    };
    if body.len() > MOST_BYTES || exchange.emit(body).await.is_err() {
        return false;
    }
    *notices += 1;
    true
}
