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

use std::collections::{BTreeSet, HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cortexkit_role_llm_runner::capabilities::SUBSCRIBE_LANES;
use futures_util::FutureExt as _;
use occipital_app_reader::broca_entries::JOINED;
use occipital_app_reader::chat_list::{
    apart::Apart,
    live::Next,
    stored::{joined_id, Facts, AWAITS_RECORD, NOTICE_RECORD, PASSED_ON, RECORD_WAIT_MS},
    Change, ChatList, Message,
};
use occipital_app_reader::source::{
    Head, HistoryPage, Positioned, ReadError, Row, TranscriptSource,
};
use occipital_app_reader::tool_times::CallIdentity;
use occipital_app_reader::watches::WatchSlot;
use occipital_chat_list::{Answer, Entry, Kind, State, View};
use serde_json::{json, Map, Value};
use subc_client_rs::HandlerOutcome;
use tokio::sync::{broadcast, watch, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use super::broca::outline::Shown;
use super::broca::{BrocaSource, REATTACH, UNSTABLE};
use super::route::{chat_error, Exchange};
use super::{AppReader, Guard as _};

pub const WATCH: &str = "session.chat_watch";
pub const READ: &str = "session.chat_read";
pub const METHODS: [&str; 2] = [WATCH, READ];

/// How many messages the first read of a chat takes, and a read further back.
const PAGE: u32 = 100;
/// The most messages one read of the newest ones takes, so that it reaches
/// those read before.
const CATCH_UP: u64 = 500;
/// How many messages a read further back looks through at most for the entries
/// it was asked for. The Simple view shows few of a busy chat's.
const LOOK_BACK: u64 = 1_000;
/// A read further back that took this long answers with the entries it found so
/// far. Its stretch says where it stopped, and the app goes on from there.
const PATIENCE: Duration = Duration::from_millis(700);
/// Late records are often of messages close to each other, which are read at
/// once when they are at most so far apart.
const NEARBY: u64 = 50;
/// How a call that isn't held here is looked for by its key: so many messages
/// at once, and so many times at most. A runner can't look for a key itself.
const SEARCH_PAGE: u32 = 500;
const SEARCH_PAGES: usize = 10;
/// Words are told at most this often.
const WORDS: Duration = Duration::from_millis(100);
/// What arrives within this time is told as one change.
const GATHER: Duration = Duration::from_millis(20);

/// A second longer than a record is waited for, so that the read then finds the
/// notices too old to wait.
const RECORD_WAIT: Duration = Duration::from_millis(RECORD_WAIT_MS + 1_000);
/// How soon after a rewritten history the older messages held here are compared
/// with it, and how long until the next time. Some hosts rewrite their newest
/// message several times in a turn.
const COMPARE: Duration = Duration::from_secs(2);
const COMPARE_AGAIN: Duration = Duration::from_secs(30);
/// How long a chat no app watches is followed on.
const LINGER: Duration = Duration::from_secs(60);
/// How often the head is read when nothing says that it changed.
const RECHECK: Duration = Duration::from_secs(30);
const RECHECK_RESTING: Duration = Duration::from_secs(600);
/// A watch says at least this often up to where it has told everything.
const ALIVE: Duration = Duration::from_secs(20);
/// How long the words of a running step may take to come again after the
/// subscription was opened anew, before the list is told without them.
const RESUME: Duration = Duration::from_millis(500);
/// How many chats of one runner are opened at once. After a restart the apps
/// open all of theirs in the same moment, and a runner turns away what it can't
/// take. One that takes long keeps the others waiting for so long at most.
const OPENINGS: usize = 4;
const OPENING: Duration = Duration::from_secs(5);
/// For how long a chat that isn't open yet is asked for again when its runner is
/// too busy, before its apps are refused.
const BUSY: Duration = Duration::from_secs(10);
/// How many chats without a watcher are remembered.
const REMEMBERED: usize = 32;
/// How many of its newest messages a chat that stays ready holds, if as many fit
/// and its runner names none that are sealed.
const ACTIVE: usize = 1_000;
/// How many notices a slow watch can be behind.
const BEHIND: usize = 1_024;
/// How many entries of one change are logged that didn't stay as they were.
const MOST_UNSTEADY: usize = 5;
/// The largest notice. A watch with more to say ends, and the app opens it
/// again and gets the newest entries.
const MOST_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone)]
enum Told {
    Change(Arc<Change>),
    /// Say up to where everything was told, even if there is nothing to show.
    Now,
    /// This list can't be gone on with: the app opens the watch again and gets
    /// the newest entries.
    Anew,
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
    /// Whether it stays ready while no app has it open ([`super::ready`]).
    kept: watch::Sender<bool>,
    standing: watch::Sender<Standing>,
    /// The history version the list was last known to agree with, once it is
    /// known.
    version: Mutex<Option<Option<u64>>>,
    /// Whether its reader runs, and when an app last had it open.
    runs: Mutex<(bool, Option<Instant>)>,
    /// The sessions this chat went on from, once that was asked.
    before: Mutex<Vec<String>>,
    /// Held by the task that asks for them.
    asks_before: tokio::sync::Mutex<()>,
    /// Held while messages further back are read, so that an app that asks for
    /// the same ones meanwhile gets what was found instead of reading again.
    reads_back: tokio::sync::Mutex<()>,
    /// What the Simple view shows of the messages above the list.
    apart: Mutex<Apart>,
    /// What came of the messages that were chosen for it.
    chosen: Mutex<Chosen>,
}

/// How many messages were chosen for the Simple view, and how many entries of it they
/// made. In some chats most of them turn out to hold nothing it shows.
#[derive(Default)]
struct Chosen {
    messages: usize,
    entries: usize,
}

impl Chosen {
    /// How many to choose for so many entries: a fourth more than the last ones say, so
    /// that one round is enough. Those too many are kept for the next page.
    fn many(&self, missing: usize) -> usize {
        let some = missing + missing / 4 + 5;
        let needed = some * self.messages.max(1) / self.entries.max(1);
        needed.clamp(some, some.max(MOST_CHOSEN))
    }

    fn took(&mut self, messages: usize, entries: usize) {
        // What was long ago counts less.
        if self.messages > 4 * MOST_CHOSEN {
            self.messages /= 2;
            self.entries /= 2;
        }
        self.messages += messages;
        self.entries += entries;
    }
}

/// The most messages to choose at once. A runner reads that many in one answer.
const MOST_CHOSEN: usize = 200;

/// By runner, session and harness: a runner hosts several harnesses.
#[derive(Default)]
pub struct Chats(Mutex<HashMap<(Key, String), Arc<Chat>>>, Openings);

/// The places for chats being opened, by runner.
#[derive(Default)]
struct Openings(Mutex<HashMap<String, Arc<Semaphore>>>);

impl Openings {
    async fn place(&self, runner: &str) -> Option<OwnedSemaphorePermit> {
        let places = {
            let mut runners = self.0.guard();
            let places = runners.entry(runner.to_owned());
            places
                .or_insert_with(|| Arc::new(Semaphore::new(OPENINGS)))
                .clone()
        };
        let place = tokio::time::timeout(OPENING, places.acquire_owned()).await;
        place.ok()?.ok()
    }
}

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
    /// As after a start of this module.
    #[cfg(test)]
    pub(super) fn forget(&self) {
        self.0.guard().clear();
    }

    /// How many messages each chat holds.
    #[cfg(test)]
    pub(super) fn held(&self) -> Vec<usize> {
        let chats = self.0.guard();
        let held = |chat: &Arc<Chat>| chat.change_silently(|list| list.count());
        chats.values().filter_map(held).collect()
    }

    /// The chat, counted as open before anyone can let it go.
    fn open(&self, key: Key, session: &str, harness: Option<&str>) -> User {
        let mut chats = self.0.guard();
        let chat = Self::chat(&mut chats, key, session, harness);
        chat.users.send_modify(|users| *users += 1);
        let_go(&mut chats);
        User(chat)
    }

    /// The chat, which stays ready from now on.
    fn keep(&self, key: Key, session: &str, harness: Option<&str>) -> Arc<Chat> {
        let chat = Self::chat(&mut self.0.guard(), key, session, harness);
        chat.kept.send_replace(true);
        chat
    }

    fn chat(
        chats: &mut HashMap<(Key, String), Arc<Chat>>,
        key: Key,
        session: &str,
        harness: Option<&str>,
    ) -> Arc<Chat> {
        let name = (key.clone(), harness.unwrap_or("broca").to_owned());
        chats
            .entry(name)
            .or_insert_with(|| {
                Arc::new(Chat {
                    key,
                    session: session.to_owned(),
                    harness: harness.map(str::to_owned),
                    list: Mutex::new(None),
                    told: broadcast::channel(BEHIND).0,
                    users: watch::channel(0).0,
                    kept: watch::channel(false).0,
                    standing: watch::channel(Standing::Opening).0,
                    version: Mutex::new(None),
                    runs: Mutex::new((false, None)),
                    before: Mutex::default(),
                    asks_before: Default::default(),
                    reads_back: Default::default(),
                    apart: Default::default(),
                    chosen: Default::default(),
                })
            })
            .clone()
    }
}

/// Lets go of the chats that nobody has open and nobody follows, but for those
/// used last.
fn let_go(chats: &mut HashMap<(Key, String), Arc<Chat>>) {
    let mut idle: Vec<(Option<Instant>, (Key, String))> = chats
        .iter()
        .filter(|(_, chat)| !chat.stays())
        .filter_map(|(name, chat)| {
            let runs = chat.runs.guard();
            (!runs.0).then(|| (runs.1, name.clone()))
        })
        .collect();
    idle.sort();
    let many = idle.len().saturating_sub(REMEMBERED);
    for (_, name) in idle.into_iter().take(many) {
        chats.remove(&name);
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
    let user = app
        .chats
        .open(key, &asked.session, asked.harness.as_deref());
    super::observe::step("chat_open", opened(app, &user.0)).await?;
    Ok(user)
}

/// Has the chat followed, and waits until its list can be read.
async fn opened(app: &Arc<AppReader>, chat: &Arc<Chat>) -> Result<(), ReadError> {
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
    loop {
        let now = standing.borrow_and_update().clone();
        match now {
            Standing::Open => return Ok(()),
            Standing::Refused(error) => return Err(ReadError::clone(&error)),
            Standing::Opening => {}
        }
        if standing.changed().await.is_err() {
            return Err(ReadError::new(
                "provider_unavailable",
                "the chat's reader stopped",
            ));
        }
    }
}

/// Has the chat of an agent ready from now on, so that it opens without asking
/// anybody. With `further` it holds its active conversation, as far as that
/// fits: everything after the last sealed message, since the sealed ones are read
/// fast. Otherwise it holds only its newest messages.
pub(super) async fn keep(
    app: &Arc<AppReader>,
    session: &str,
    harness: Option<&str>,
    further: bool,
) -> Result<(), ReadError> {
    let reference = app.resolver.reference(session, harness).await?;
    let key = (reference.runner, reference.session);
    let source = app.resolver.list_source(session, harness).await?;
    if !source.declares(SUBSCRIBE_LANES).await {
        // Every word of every reply would come here for nobody.
        return Ok(());
    }
    let chat = app.chats.keep(key, session, harness);
    opened(app, &chat).await?;
    if !further {
        return Ok(());
    }
    // With nothing sealed, as in a chat without a summary, every message it ever had
    // would count as active.
    let sealed = source.head().await?.sealed_through;
    let sealed = sealed.filter(|sealed| *sealed > 0);
    loop {
        let wants = chat.change_silently(|list| {
            let oldest = list.oldest().filter(|_| !list.from_start())?;
            let is_active = match sealed {
                Some(sealed) => oldest > sealed + 1,
                None => list.count() < ACTIVE,
            };
            let goes_on = is_active && !list.is_full() && list.sealed_through().is_none();
            let many = sealed.map_or(CATCH_UP, |sealed| (oldest - sealed - 1).min(CATCH_UP));
            goes_on.then(|| (list.log().to_owned(), oldest, many as u32))
        });
        let Some((log, oldest, many)) = wants.flatten() else {
            return Ok(());
        };
        read_back(app, &chat, &log, oldest, many).await?;
    }
}

/// Has only the chats of these sessions stay ready. The others rest, as chats do
/// that no app has open.
pub(super) fn keep_only(app: &AppReader, sessions: &HashSet<(String, String)>) {
    for chat in app.chats.0.guard().values() {
        let harness = chat.harness.as_deref().unwrap_or("broca");
        let stays = sessions.contains(&(harness.to_owned(), chat.session.clone()));
        chat.kept
            .send_if_modified(|kept| !stays && std::mem::take(kept));
    }
}

/// How many bytes the messages of all chats take.
pub(super) fn bytes(app: &AppReader) -> usize {
    let chats: Vec<Arc<Chat>> = app.chats.0.guard().values().cloned().collect();
    let sizes = chats.iter().map(|chat| {
        chat.change_silently(|list| list.bytes()).unwrap_or(0) + chat.apart.guard().bytes()
    });
    sizes.sum()
}

/// Whether a chat refused with this code can't come back by itself.
fn is_final(error: &ReadError) -> bool {
    matches!(
        error.code,
        "chat_not_readable"
            | "session_not_backed_up"
            | "session_unknown"
            | "session_binding_changed"
            | "session_held_elsewhere"
            | "session_address_ambiguous"
    )
}

/// The pauses grow up to this step, two seconds, while the subscription only
/// ends too soon and nothing is wrong.
const MOST_CLEAN: u32 = 3;
/// How many messages without a record are read again when it isn't known which
/// one a record or a view came for.
const MOST_AGAIN: usize = 20;

/// Follows the chat for as long as an app has it open, and a little longer.
async fn follow(app: Arc<AppReader>, chat: Arc<Chat>) {
    let began = Instant::now();
    let mut failed = 0_u32;
    let mut queue = Some(app.sends.queue_changes());
    loop {
        let from = Instant::now();
        // A fault in the reader ends this try and not the chat: without the
        // next one, its apps would wait for ever on a list that stands still.
        let run = AssertUnwindSafe(Reader::run(&app, &chat, &mut queue));
        let ended = run.catch_unwind().await.unwrap_or_else(|_| {
            tracing::error!(target: "app_reader", session = %chat.session,
                "the chat list's reader broke down");
            Err(ReadError::new("internal", "the chat's reader broke down"))
        });
        match ended {
            Ok(End::Idle) => break,
            Ok(End::Turn) => continue,
            // What was read is told, though the next try may end as soon.
            Ok(End::Again) => {
                chat.publish(|_| ());
                failed = failed.min(MOST_CLEAN);
            }
            Err(error)
                if error.is_busy && chat.list.guard().is_none() && began.elapsed() < BUSY =>
            {
                tracing::debug!(target: "app_reader", session = %chat.session,
                    reason = %error.message, "the runner is too busy to open a chat");
            }
            Err(error) if is_final(&error) || chat.list.guard().is_none() => {
                tracing::warn!(target: "app_reader", session = %chat.session, code = %error.code,
                    reason = %error.message, "chat list refused");
                let error = Arc::new(error);
                // Under the list's lock, so a watch that begins now either
                // hears of it or finds no list.
                let mut list = chat.list.guard();
                chat.standing.send_replace(Standing::Refused(error.clone()));
                let _ = chat.told.send(Told::Refused(error));
                *list = None;
                break;
            }
            // The app keeps what it has; the chat says that it isn't followed.
            Err(error) => {
                tracing::warn!(target: "app_reader", session = %chat.session, code = %error.code,
                    reason = %error.message, "chat list interrupted");
                chat.publish(|list| list.trouble(error.code, error.detail.as_ref()));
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
                        if let Some(waits) = waits(&app, &chat).await {
                            chat.publish(|list| waits.put(list));
                        }
                    }
                }
            }
        }
        if !chat.stays() {
            break;
        }
    }
    let mut runs = chat.runs.guard();
    // An app that came while this ended needs a reader after all.
    let refused = matches!(*chat.standing.borrow(), Standing::Refused(_));
    if chat.stays() && !refused {
        tokio::spawn(boxed_follow(app.clone(), chat.clone()));
        return;
    }
    runs.0 = false;
    drop(runs);
    if !refused {
        // Nobody follows the chat now, so whether its agent is working is unknown.
        // A stopped answer's unfinished part stays; the next reader sees whether the
        // chat went on.
        chat.publish(|list| list.chat(Map::new()));
        // Dozens of chats are remembered, and a long one takes tens of
        // megabytes.
        chat.publish(ChatList::rest);
    }
    let_go(&mut app.chats.0.guard());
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
    /// Follow with the words of a reply from now on, or without them.
    Turn,
}

impl Chat {
    /// Whether an app has it open, or it stays ready.
    fn stays(&self) -> bool {
        *self.users.borrow() > 0 || *self.kept.borrow()
    }

    /// Changes the list and tells the watches what became different. Both
    /// under one lock, so an answer never names a number they weren't told.
    fn publish<T>(&self, change: impl FnOnce(&mut ChatList) -> T) -> Option<T> {
        let mut list = self.list.guard();
        let list = list.as_mut()?;
        let done = change(list);
        if let Some(change) = list.change() {
            let _ = self.told.send(Told::Change(Arc::new(change)));
        }
        for entry in list.unsteady().iter().take(MOST_UNSTEADY) {
            tracing::warn!(target: "app_reader", session = %self.session, entry = %entry.id,
                kind = ?entry.kind, what = entry.what, "a chat list entry didn't stay as it was");
        }
        Some(done)
    }

    async fn bring(&self, app: &AppReader) {
        let before = self.before.guard().clone();
        app.sends
            .bring(before, &self.session, self.harness.as_deref())
            .await;
    }

    fn change_silently<T>(&self, change: impl FnOnce(&mut ChatList) -> T) -> Option<T> {
        self.list.guard().as_mut().map(change)
    }
}

/// Brings along what was never delivered in the chats this one went on from
/// when its agent changed its harness. They are asked for only while another
/// chat has such a message.
async fn bring_along(app: Arc<AppReader>, chat: Arc<Chat>) {
    // One from an earlier subscription still asks.
    let Ok(_only) = chat.asks_before.try_lock() else {
        return;
    };
    for pause in [2, 10].into_iter().chain(std::iter::repeat(60)) {
        if *chat.users.borrow() == 0 || !app.sends.others_wait(&chat.session).await {
            return;
        }
        let harness = chat.harness.as_deref();
        match app.resolver.chats_before(&chat.session, harness).await {
            Ok(before) => {
                *chat.before.guard() = before;
                return chat.bring(&app).await;
            }
            Err(error) => {
                tracing::debug!(target: "app_reader", session = %chat.session,
                    code = %error.code, "the chats before a harness switch aren't known");
            }
        }
        tokio::time::sleep(Duration::from_secs(pause)).await;
    }
}

/// Counts the earlier messages kept aside with the sessions this chat went on
/// from, which its own head doesn't count. Asked once each time an app opens
/// the chat; while nobody can say, the chat says nothing of them.
async fn count_kept(app: Arc<AppReader>, chat: Arc<Chat>, source: std::sync::Weak<BrocaSource>) {
    for pause in [0, 10, 60] {
        tokio::time::sleep(Duration::from_secs(pause)).await;
        let harness = chat.harness.as_deref();
        let counted = app.resolver.kept_before(&chat.session, harness).await;
        let Some(source) = source.upgrade() else {
            return;
        };
        match counted {
            Ok(0) => return,
            Ok(count) => return source.set_kept_before(count),
            Err(error) => tracing::debug!(target: "app_reader", session = %chat.session,
                code = %error.code, "earlier messages kept aside aren't counted yet"),
        }
    }
}

/// One subscription's reader.
struct Reader<'a> {
    /// Nobody has the chat open; it only stays ready.
    resting: bool,
    /// Old messages arrive in batches, oldest first. A turn can't begin
    /// until all are in, so only the first page and waiting sends matter.
    importing: bool,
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
    /// The numbers of messages to read again with `calls`, since something was
    /// kept about them that their rows show.
    said: BTreeSet<u64>,
    /// No page was read under this subscription yet.
    is_first: bool,
    /// The history version the older messages held here were last known to
    /// agree with, and when they are compared next.
    version: Option<u64>,
    compares: Option<Instant>,
    compared: Option<Instant>,
    /// When notices that got no record are read again, so that they don't wait
    /// for one for ever.
    unrecorded: Option<Instant>,
    /// The messages held here have other numbers now.
    is_renumbered: bool,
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
        let mut records = app.notices.get().map(|notices| notices.records());
        let mut users = chat.users.subscribe();
        let mut kept = chat.kept.subscribe();
        // Nobody reads the words of a chat that only stays ready.
        let words = *users.borrow() > 0 || !source.declares(SUBSCRIBE_LANES).await;
        let opening = app.chats.1.place(&chat.key.0).await;
        let mut stream = source.follow(words).await?;
        // The runner sends the running step again from its beginning.
        chat.change_silently(|list| list.live_mut().forget());
        let now = Instant::now();
        let mut reader = Self {
            importing: false,
            app,
            chat,
            source,
            resting: !words,
            holds: Some(now + RESUME),
            words: None,
            reads: None,
            heads: now + RECHECK,
            calls: BTreeSet::new(),
            calls_at: None,
            said: BTreeSet::new(),
            is_first: true,
            version: chat.version.guard().unwrap_or_default(),
            compares: None,
            compared: None,
            unrecorded: None,
            is_renumbered: false,
        };
        reader.read().await?;
        drop(opening);
        // A step that ended while the subscription was being opened can be
        // missing from both; the head says so.
        reader.heads = Instant::now() + Duration::from_secs(1);
        tokio::spawn(bring_along(app.clone(), chat.clone()));
        let source = reader.source.clone();
        if *users.borrow() > 0 {
            let here = Arc::downgrade(&source);
            tokio::spawn(count_kept(app.clone(), chat.clone(), here));
        }
        let mut idle_since = None;
        loop {
            let used = *users.borrow_and_update() > 0;
            if used && !words {
                return Ok(End::Turn);
            }
            idle_since = match used || (*kept.borrow_and_update() && !words) {
                true => None,
                false => idle_since.or_else(|| Some(Instant::now() + LINGER)),
            };
            tokio::select! {
                biased;
                changed = users.changed() => if changed.is_err() { return Ok(End::Idle) },
                changed = kept.changed() => if changed.is_err() { return Ok(End::Idle) },
                _ = due(idle_since) => {
                    let quiet = chat.stays() && reader.source.declares(SUBSCRIBE_LANES).await;
                    return Ok(if quiet { End::Turn } else { End::Idle });
                }
                event = stream.next() => match event {
                    Ok(Some(event)) => if let Some(end) = reader.take(&event) { return Ok(end) },
                    Ok(None) => return Ok(End::Again),
                    // The runner wants to be followed anew, and the chat goes on.
                    Err(error) if error.code == REATTACH => return Ok(End::Again),
                    Err(error) => return Err(error),
                },
                _ = due(reader.holds) => {
                    reader.holds = None;
                    reader.chat.change_silently(ChatList::replayed);
                    reader.tell();
                }
                _ = due(reader.words) => { reader.words = None; reader.tell(); }
                _ = due(reader.reads) => { reader.reads = None; reader.read().await?; }
                _ = due(reader.calls_at) => { reader.calls_at = None; reader.read_calls().await; }
                _ = due(reader.unrecorded) => {
                    reader.unrecorded = None;
                    reader.want_unrecorded(None);
                }
                _ = due(reader.compares) => {
                    reader.compares = None;
                    // Often the history just changed once more. What is shown
                    // stands, and the next time finds it.
                    if let Err(error) = reader.compare().await {
                        tracing::debug!(target: "app_reader", session = %chat.session,
                            code = %error.code, "older messages not compared");
                        reader.compares = Some(Instant::now() + COMPARE_AGAIN);
                    }
                }
                _ = source.kept_changed() => reader.heads = Instant::now(),
                _ = tokio::time::sleep_until(reader.heads) => reader.read_head().await?,
                changed = heard(queue) => {
                    let is_before = changed.as_ref().is_none_or(|session| {
                        chat.before.guard().contains(session)
                    });
                    if is_before {
                        chat.bring(app).await;
                    }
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
                kept = heard(&mut records) => match kept {
                    Some(kept) if kept.session == chat.key.1 => reader.recorded(kept).await,
                    Some(_) => {}
                    None => reader.want_unrecorded(None),
                },
            }
        }
    }

    /// Has the notices that still wait for a record read again later. Only a read
    /// brings such a notice, so nothing else has to look for one.
    fn watch_for_records(&mut self) {
        if self.unrecorded.is_none() {
            let waits = self.chat.change_silently(|list| list.awaits_records());
            self.unrecorded = (waits == Some(true)).then(|| Instant::now() + RECORD_WAIT);
        }
    }

    /// Tells the watches what changed, unless the running step's words are
    /// still to come.
    fn tell(&mut self) {
        if self.holds.is_none() {
            self.chat.publish(|_| ());
        }
    }

    fn soon(&mut self) {
        let at = Instant::now() + GATHER;
        self.words = Some(self.words.map_or(at, |words| words.min(at)));
    }

    fn take(&mut self, event: &Value) -> Option<End> {
        use cortexkit_role_llm_runner::live::event_types::NOTICE_DELIVERED;
        if self.importing
            && event["kind"] == "control"
            && (event["runner_event"] == "history_intake_ended"
                || event["event"]["type"] == "run_started")
        {
            self.reads = Some(Instant::now());
        }
        if self.importing && event["event"]["type"] == "message_finished" {
            return None;
        }
        if event["event"]["type"] == NOTICE_DELIVERED {
            self.source.keep_notice(&event["event"]);
        }
        let (next, calls) = self.chat.change_silently(|list| {
            let next = list.take(event);
            (next, event["event"]["call_key"].as_str().map(str::to_owned))
        })?;
        match next {
            Next::Nothing => {}
            Next::Words => {
                self.words.get_or_insert(Instant::now() + WORDS);
            }
            // Several calls that begin or end at once are one change.
            Next::Draw => self.soon(),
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

    /// Reads the message again that a record was kept for: the send it names, or
    /// the wake that points at it.
    async fn recorded(&mut self, kept: crate::notices::RecordKept) {
        let ridden = self.chat.change_silently(|list| {
            list.calls_ridden(|notice| {
                notice["sender"] == kept.sender && notice["sendId"] == kept.send_id
                    || points_at(&notice["wake"], &kept.sender, Some(&kept.send_id))
            })
        });
        self.want(ridden.unwrap_or_default());
        let kept = &kept;
        let held = self.chat.change_silently(|list| {
            let sent = list.of_modules().filter_map(|message| {
                let ordinal = message.row.ordinal?;
                let own = of_modules(&message).into_iter().map(|own| {
                    let wake = own.facts.and_then(|facts| facts.record.get("wake"));
                    let points =
                        wake.is_some_and(|wake| points_at(wake, &kept.sender, Some(&kept.send_id)));
                    (own.name, ordinal, points)
                });
                Some(own.collect::<Vec<_>>())
            });
            sent.flatten().collect::<Vec<_>>()
        });
        let (Some(held), Some(notices)) = (held, self.app.notices.get()) else {
            return;
        };
        let mids: Vec<&str> = held.iter().map(|(mid, _, _)| mid.as_str()).collect();
        let (runner, session) = &self.chat.key;
        let sends = vec![kept.send_id.clone()];
        let named = notices
            .messages_of(runner, session, &kept.sender, sends, &mids)
            .await;
        let again = held
            .iter()
            .filter(|(mid, _, points)| *points || named.contains(mid));
        self.want_messages(again.map(|(_, ordinal, _)| *ordinal));
    }

    /// Reads the newest messages again, and the calls whose results brought
    /// notices, that `module` sent, or any module, and that have no notice
    /// record yet. Also those that point at a record of the module's.
    fn want_unrecorded(&mut self, module: Option<&str>) {
        let of = |sender: Option<&str>, wake: &Value| {
            module.is_none_or(|module| sender == Some(module) || points_at(wake, module, None))
        };
        let ridden = self.chat.change_silently(|list| {
            list.calls_ridden(|notice| {
                notice.get(NOTICE_RECORD).is_none()
                    && of(notice["sender"].as_str(), &notice["wake"])
            })
        });
        self.want(ridden.unwrap_or_default());
        let bare = self.chat.change_silently(|list| {
            let is_bare = |own: ModulesOwn| {
                let row = own.display;
                let sender = row["sentBy"]["module"]
                    .as_str()
                    .or_else(|| row["notice"]["sender"].as_str());
                let kept = |name| own.facts.and_then(|facts| facts.record.get(name));
                kept(NOTICE_RECORD).is_none() && of(sender, kept("wake").unwrap_or(&Value::Null))
            };
            let bare = list
                .of_modules()
                .filter(|message| of_modules(message).into_iter().any(is_bare));
            let mut bare: Vec<u64> = bare.filter_map(|message| message.row.ordinal).collect();
            bare.sort_unstable();
            bare.split_off(bare.len().saturating_sub(MOST_AGAIN))
        });
        self.want_messages(bare.unwrap_or_default());
    }

    fn want_messages(&mut self, ordinals: impl IntoIterator<Item = u64>) {
        self.said.extend(ordinals);
        if !self.said.is_empty() {
            self.calls_at.get_or_insert(Instant::now() + GATHER);
        }
    }

    fn hinted(&mut self, hint: Option<crate::display::app::Hint>) {
        use crate::display::app::Hint;
        let calls = match hint {
            None => return self.want_all(),
            Some(Hint::Write { call_key, .. }) => {
                let said = self.chat.change_silently(|list| list.said_with(&call_key));
                if let Some(said) = said.flatten() {
                    // Its files and the message it answers became known late.
                    self.said.insert(said);
                    self.calls_at.get_or_insert(Instant::now() + GATHER);
                }
                self.chat.change_silently(|list| {
                    let is_held = list.has_call(&call_key);
                    Vec::from_iter(is_held.then_some(call_key))
                })
            }
            Some(Hint::Pin(pin)) if pin.starts_with("nv1:") => {
                // A record is served only once its writer's view is kept.
                return self.want_unrecorded(pin.split(':').nth(1));
            }
            Some(Hint::Pin(pin)) => self.chat.change_silently(|list| {
                list.calls(|call| call.get("schemaPin").is_some_and(|held| *held == pin))
            }),
        };
        self.want(calls.unwrap_or_default());
    }

    /// How many of the newest messages to read, up to `last`: a whole page
    /// first, and then what can have changed, from the oldest message with a
    /// call whose end isn't stored. Always enough to reach what is held.
    fn count(&self, last: u64) -> u32 {
        let held = self.chat.change_silently(|list| {
            let newest = list.newest();
            (newest, list.open_from().unwrap_or(newest))
        });
        let least = u64::from(PAGE);
        let Some((newest, open)) = held else {
            return PAGE;
        };
        let missed = (last + 1).saturating_sub(newest);
        let count = match self.is_first {
            true => missed.max(least),
            // A call that runs very long is told of by its events.
            false => (last + 8).saturating_sub(open).min(least).max(missed + 7),
        };
        count.min(CATCH_UP) as u32
    }

    fn same_import(&self, head: &Head) -> bool {
        self.importing
            && head.history_intake
            && self
                .chat
                .list
                .guard()
                .as_ref()
                .is_some_and(|list| is_of(list.log(), head.incarnation.as_deref()))
    }

    /// Reads the newest messages and everything kept beside them.
    async fn read(&mut self) -> Result<(), ReadError> {
        let delivered = self.chat.change_silently(|list| list.delivered());
        let head = self.source.head().await?;
        if self.same_import(&head) {
            return Ok(());
        }
        self.importing = head.history_intake;
        let last = head.last_ordinal.unwrap_or(0);
        let count = self.count(last);
        let page = self.source.newest_from(&head, count).await?;
        let from = (last + 1).saturating_sub(u64::from(count)).max(1);
        // Later, when the messages before can't be read at the moment.
        let from = page.begins.unwrap_or(from).max(from);
        let start = from == 1 && !page.older;
        let boundary = page.older_unavailable;
        let (messages, calls) = messages(self.app, &self.source, &self.chat.key, page.rows).await;
        let state = self.state(&head).await;
        let manner = self.source.manner().await;
        let shows_stopped = self.source.declares("stopped_reply").await;
        let run = self.source.run_now();
        let waits = waits(self.app, self.chat).await;
        let mut needs_read = false;
        {
            let mut held = self.chat.list.guard();
            let other = held.as_ref().is_some_and(|list| {
                self.is_renumbered
                    || list.sealed_through().is_some_and(|last| from <= last)
                    || boundary
                        .as_ref()
                        .is_some_and(|gap| gap["sealedThrough"].as_u64() != list.sealed_through())
                    || !is_of(list.log(), head.incarnation.as_deref())
                    || (list.has_let_go() && self.version != head.history_version)
                    || list.renumbered(&messages)
            });
            if other || held.is_none() {
                let mut name = name_of(&head);
                if boundary.is_some() {
                    name.push_str(&format!(":tail:{from}"));
                }
                let old = held.take();
                if old.as_ref().is_some_and(|old| old.log() == name) {
                    name.push('+');
                }
                let mut list = ChatList::new(name, first_number());
                if let Some(old) = old {
                    *list.live_mut() = old.into_live();
                }
                *held = Some(list);
                self.is_renumbered = false;
                self.version = head.history_version;
            }
            let Some(list) = held.as_mut() else {
                return Ok(());
            };
            if std::mem::take(&mut self.is_first) {
                // The run may have begun while nobody followed.
                list.live_mut()
                    .join(run.turn, run.rich_ui, run.reply_method);
            }
            list.live_mut().speaks_in_text = manner.tool.is_none();
            list.live_mut().message_tool = manner.tool.map(str::to_owned);
            list.live_mut().shows_stopped = shows_stopped;
            list.live_mut().closing_word = manner.closing_word.as_deref().map(str::to_owned);
            for (key, facts) in calls {
                list.call(key, facts);
            }
            let goes_on = list.read(from, last, messages, start);
            if let Some(detail) = boundary {
                list.mark_gap(detail);
            }
            list.chat(state);
            list.arrived(&delivered.unwrap_or_default());
            if let Some(waits) = waits {
                needs_read = waits.put(list);
            }
            if other || !goes_on {
                // A notice can't say that its list is another one, or that
                // something is missing in the middle. So the watches end, and
                // the apps open them again on a list that stands.
                let _ = list.change();
                let _ = list.unsteady();
                let _ = self.chat.told.send(Told::Anew);
            }
        }
        if needs_read {
            self.reads.get_or_insert(Instant::now() + GATHER);
        }
        self.settle_stored().await;
        if self.importing {
            self.compares = None;
        } else {
            self.rewritten(&head);
        }
        self.watch_for_records();
        self.heads = self.recheck();
        if matches!(*self.chat.standing.borrow(), Standing::Open) {
            self.tell();
        } else {
            // The first list is there before any watch: nobody to tell.
            self.chat.publish(|_| ());
            self.chat.standing.send_replace(Standing::Open);
        }
        Ok(())
    }

    /// When to look at the head next, if nothing happens before. A chat that
    /// nobody has open is told of everything that changes its messages.
    fn recheck(&self) -> Instant {
        Instant::now()
            + if self.resting {
                RECHECK_RESTING
            } else {
                RECHECK
            }
    }

    /// Has the older messages compared when the runner changed a stored one.
    fn rewritten(&mut self, head: &Head) {
        if self.version != head.history_version && self.compares.is_none() {
            let soon = Instant::now() + COMPARE;
            let next = self.compared.map(|at| at + COMPARE_AGAIN);
            self.compares = Some(next.map_or(soon, |next| next.max(soon)));
        }
        *self.chat.version.guard() = Some(self.version);
    }

    /// Reads every older message held here again, and takes those that differ.
    /// The newest ones are read whenever something happens.
    async fn compare(&mut self) -> Result<(), ReadError> {
        self.compared = Some(Instant::now());
        let head = self.source.head().await?;
        let held = self.chat.change_silently(|list| {
            let same = is_of(list.log(), head.incarnation.as_deref());
            (list.oldest(), list.newest(), same)
        });
        let Some((Some(oldest), newest, same)) = held else {
            return Ok(());
        };
        if !same {
            self.reads.get_or_insert(Instant::now());
            return Ok(());
        }
        let mut end = newest.min(head.last_ordinal.unwrap_or(0)) + 1;
        while end > oldest {
            let count = (end - oldest).min(CATCH_UP) as u32;
            let page = match end > head.last_ordinal.unwrap_or(0) {
                true => self.source.newest_from(&head, count).await?,
                false => self.source.older_from(&head, end, count).await?,
            };
            let from = page.begins.unwrap_or(end - u64::from(count));
            let there: HashSet<u64> = page.rows.iter().filter_map(|row| row.ordinal).collect();
            let differing = self
                .chat
                .change_silently(|list| list.differing(from, end, page.rows));
            let Some(differing) = differing.flatten() else {
                self.is_renumbered = true;
                self.reads.get_or_insert(Instant::now());
                return Ok(());
            };
            let (messages, calls) =
                messages(self.app, &self.source, &self.chat.key, differing).await;
            self.chat.change_silently(|list| {
                for (key, facts) in calls {
                    list.call(key, facts);
                }
                list.rewrite(from, end, &there, messages);
            });
            if from >= end || from > end - u64::from(count) {
                // The rest can't be read at the moment.
                break;
            }
            end = from;
        }
        self.version = head.history_version;
        *self.chat.version.guard() = Some(self.version);
        self.tell();
        Ok(())
    }

    /// Reads the head, and the messages when it names newer ones or another
    /// version of them.
    async fn read_head(&mut self) -> Result<(), ReadError> {
        let head = self.source.head().await?;
        self.heads = self.recheck();
        // A runner upgrade or a key becoming available need not change the
        // history counter. Probe just the missing edge, never on a word update.
        let boundary = self
            .chat
            .change_silently(|list| list.sealed_through())
            .flatten();
        if let Some(last) = boundary {
            if self
                .source
                .older_from(&head, last.saturating_add(1), 1)
                .await
                .is_ok()
            {
                self.is_renumbered = true;
                self.reads = Some(Instant::now());
                return Ok(());
            }
        }
        if self.importing {
            // Older runners send no event for the end of intake. Schedule a
            // page read so historyIntake disappears with the final page.
            if !self.same_import(&head) {
                self.reads = Some(Instant::now());
            }
            return Ok(());
        }
        let state = self.state(&head).await;
        let last = head.last_ordinal.unwrap_or(0);
        let more = self.chat.change_silently(|list| {
            // What another history's head says is for the list that is made for
            // it.
            let same = is_of(list.log(), head.incarnation.as_deref());
            if same {
                list.chat(state);
            }
            list.newest() != last || !same
        });
        if more == Some(true) || self.version != head.history_version && self.compares.is_none() {
            self.reads.get_or_insert(Instant::now() + GATHER);
        }
        self.tell();
        Ok(())
    }

    /// The chat's own state, as `session.details` serves it.
    async fn state(&self, head: &Head) -> Map<String, Value> {
        let mut state = occipital_app_reader::details::described(head);
        occipital_app_reader::source::accepts(&mut state, head);
        if let Some((activity, at)) = self.source.activity_now() {
            state["activity"] = json!({ "state": activity, "atMs": at });
        }
        // Left out for a runner that can't check a retry, as an older Chat Views
        // leaves it out: the apps then offer to send the words as a new message.
        // On `false` they offer nothing.
        if state["sender"].is_object()
            && self.source.declares(super::send::retry_unsent::GROUP).await
        {
            let allowed = super::send::retry_unsent::permits(&state["sender"]);
            state["sender"]["retryUnsent"] = json!(allowed);
        }
        if state["sender"].is_object() && self.source.takes_back().await {
            state["sender"]["takeBack"] = json!(true);
        }
        // "Stop everything" needs the sender's `interrupt` permission, as Stop
        // does. A no is said, too: without the member the app can't know.
        if let Some(interrupts) = state["sender"]["interrupt"].as_bool() {
            if let Some(serves) = self.source.stops_all().await {
                state["sender"]["stopAll"] = json!(interrupts && serves);
            }
        }
        let limits = super::attachment_limits(self.app.model_names.get(), head).await;
        state["attachments"] = limits.to_json();
        if let Some(tool) = self.source.message_tool().await {
            state["messageTool"] = json!(tool);
        }
        state["harness"] = json!(self.source.harness());
        match state {
            Value::Object(state) => state,
            _ => Map::new(),
        }
    }

    /// A message that can be read in the chat doesn't wait any more, also when
    /// the runner never says so.
    async fn settle_stored(&self) {
        let stored = self.chat.change_silently(|list| list.stored_waiting());
        let stored = stored.unwrap_or_default();
        self.app.sends.can_be_read(&self.chat.session, stored).await;
    }

    async fn read_waiting(&mut self) {
        let Some(waits) = waits(self.app, self.chat).await else {
            return;
        };
        let delivered = self.chat.change_silently(|list| waits.put(list));
        if delivered == Some(true) {
            self.reads.get_or_insert(Instant::now() + GATHER);
        }
        self.settle_stored().await;
        self.tell();
    }

    async fn read_calls(&mut self) {
        while let Some(first) = self.said.pop_first() {
            let mut last = first;
            while let Some(next) = self.said.first().filter(|next| **next < first + NEARBY) {
                last = *next;
                self.said.pop_first();
            }
            let many = (last + 1 - first) as u32;
            let page = match self.source.after(first.saturating_sub(1), many).await {
                Ok(found) => found.page,
                // What is shown stands without it.
                Err(error) => {
                    tracing::debug!(target: "app_reader", session = %self.chat.session,
                        code = %error.code, "a message wasn't read again");
                    continue;
                }
            };
            let there = page.rows.iter().filter_map(|row| row.ordinal).collect();
            let of = page.incarnation;
            let (messages, _) = messages(self.app, &self.source, &self.chat.key, page.rows).await;
            self.chat.change_silently(|list| {
                if is_of(list.log(), of.as_deref()) {
                    list.rewrite(first, last + 1, &there, messages);
                }
            });
        }
        let calls = std::mem::take(&mut self.calls).into_iter();
        let calls: Vec<_> = calls.map(CallIdentity::named).collect();
        let kept = call_facts(self.app, &self.chat.key, &calls).await;
        self.chat.change_silently(|list| {
            for (key, facts) in kept {
                list.call(key, facts);
            }
        });
        self.watch_for_records();
        self.tell();
    }
}

/// Whether a wake is to be drawn with the notice record `id`, or any, that
/// `writer` keeps.
fn points_at(wake: &Value, writer: &str, id: Option<&str>) -> bool {
    let pointer = &wake["notice_record"];
    pointer["writer"] == writer && id.is_none_or(|id| pointer["id"] == id)
}

/// What this module calls the runner's log. It changes whenever the runner
/// changed a stored message while nobody compared, since the numbers may then be
/// other ones, too: an app that kept a copy under the old name builds the new
/// list aside and changes over to it.
fn name_of(head: &Head) -> String {
    let log = head.incarnation.as_deref().unwrap_or_default();
    // Older app copies name a riding notice by sender and send alone. Never
    // splice those entries into a list that also distinguishes their calls.
    match head.history_version {
        Some(version) => format!("{log}:r2:{version}"),
        None => format!("{log}:r2"),
    }
}

/// Whether the list named `name` is of the runner's log `incarnation`.
fn is_of(name: &str, incarnation: Option<&str>) -> bool {
    let log = incarnation.unwrap_or_default();
    let rest = name.strip_prefix(log);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '+']))
}

/// What the store says of the person's messages that aren't stored yet.
struct Waits {
    entries: Vec<Entry>,
    /// Those of the list that the person took back.
    taken_back: Vec<String>,
}

impl Waits {
    /// Puts them on the list. `true` when one was delivered, so that its stored
    /// row has to be read.
    fn put(self, list: &mut ChatList) -> bool {
        let read = list.waiting(self.entries);
        // These went without being delivered, and no stored row will come.
        list.arrived(&self.taken_back);
        read && !list.delivered().is_empty()
    }
}

/// `None` when they can't be read, which says nothing about them.
async fn waits(app: &AppReader, chat: &Chat) -> Option<Waits> {
    let entries = waiting(app, &chat.session).await?;
    let mut gone = chat
        .change_silently(|list| list.unstored())
        .unwrap_or_default();
    gone.retain(|id| entries.iter().all(|entry| entry.id != *id));
    let taken_back = app.sends.taken_back(&chat.session, gone).await;
    Some(Waits {
        entries,
        taken_back,
    })
}

/// The messages the person sent that aren't stored yet, in the order they were
/// sent. `None` when the list can't be read, which says nothing about them.
pub(super) async fn waiting(app: &AppReader, session: &str) -> Option<Vec<Entry>> {
    let list = app.sends.listed(session).await.ok()?;
    if list.is_empty() {
        return Some(Vec::new());
    }
    let mut words = app.sends.words(session).await;
    let entries = list.into_iter().filter_map(|sent| {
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
    });
    Some(entries.collect())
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
    source.learn_card_writers().await;
    if let Some(notices) = app.notices.get() {
        let sent: Vec<String> = rows
            .iter()
            .flat_map(|row| own_of(row).into_iter().map(|(name, _, _)| name))
            .collect();
        let sent: Vec<&str> = sent.iter().map(String::as_str).collect();
        for some in sent.chunks(crate::notices::wakes::MAX_MESSAGES) {
            let some = some.iter().map(|mid| (*mid).to_owned()).collect();
            let Ok(reply) = notices
                .wake_records(runner, session, some, app.notice_views())
                .await
            else {
                continue;
            };
            for mid in reply["awaiting"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(mid, _)| mid)
            {
                let row = rows.iter().find(|row| mid.starts_with(&row.mid));
                let written = row.and_then(|row| row.written_at).unwrap_or(0);
                let awaits = crate::now_ms().saturating_sub(written) < RECORD_WAIT_MS as i64;
                let of = records.entry(mid.clone()).or_default();
                of.insert(AWAITS_RECORD.into(), awaits.into());
            }
            for (member, name) in [("messages", "wake"), ("notices", "noticeRecord")] {
                for (mid, record) in reply[member].as_object().into_iter().flatten() {
                    let record = record.clone();
                    let of = records.entry(mid.clone()).or_default();
                    of.insert(name.into(), record);
                }
            }
        }
        let handed = rows.iter().flat_map(own_of);
        for (name, _, own) in handed {
            let Some(facts) = records.get_mut(&name) else {
                continue;
            };
            let Some((sender, sends)) = passed_on(own, facts) else {
                continue;
            };
            let entries = notices
                .messages_of(runner, session, &sender, sends, &sent)
                .await;
            facts.insert(PASSED_ON.into(), json!(entries));
        }
    }
    let is_unstamped =
        |row: &Row| row.display["role"] == "assistant" && row.display["replyMethod"].is_null();
    let speaks_in_text = rows.iter().any(is_unstamped) && source.manner().await.tool.is_none();
    let mut calls = Vec::new();
    for part in rows
        .iter()
        .filter_map(|row| row.display["parts"].as_array())
    {
        calls.extend(part.iter().filter_map(CallIdentity::of_part));
    }
    // A call that names its version can be looked up as it is.
    if calls.iter().any(|call| call.schema_pin.is_none()) {
        source.calls_kept().await;
    }
    let key = (runner.clone(), session.clone());
    if let Some(notices) = app.notices.get() {
        super::observe::step("notices_written", notices.written()).await;
    }
    let kept = super::observe::step("call_facts", call_facts(app, &key, &calls)).await;
    let messages = rows
        .into_iter()
        .map(|row| {
            let mut facts_of = |name: &str| {
                let record = records.remove(name).unwrap_or_default();
                let items = record.get("wake").and_then(|wake| wake["items"].as_array());
                Facts {
                    answers_ask: items
                        .is_some_and(|items| items.iter().any(|item| item["kind"] == "ask_answer")),
                    record,
                    ..Facts::default()
                }
            };
            let joined = row.display[JOINED].as_array().into_iter().flatten();
            let joined = joined
                .enumerate()
                .map(|(slot, _)| facts_of(&joined_id(&row.mid, slot)))
                .collect();
            Message {
                facts: Facts {
                    turn: row.run.clone(),
                    joined,
                    speaks_in_text,
                    ..facts_of(&row.mid)
                },
                row,
            }
        })
        .collect();
    (messages, kept)
}

/// The messages in `row` that modules sent, which can have records: the row
/// itself, or those of several that a host stored in it. Each has the name its
/// record is found by, and its slot among several.
fn own_of(row: &Row) -> Vec<(String, Option<usize>, &Value)> {
    let is_modules = |own: &Value| own["role"] == "user" && !own["clientMessageId"].is_string();
    let own = match row.display[JOINED].as_array() {
        Some(joined) => (joined.iter().enumerate())
            .map(|(slot, own)| (joined_id(&row.mid, slot), Some(slot), own))
            .collect(),
        None => vec![(row.mid.clone(), None, &row.display)],
    };
    own.into_iter()
        .filter(|(_, _, own)| is_modules(own))
        .collect()
}

/// One message of a module's, with what is known of it.
struct ModulesOwn<'a> {
    name: String,
    display: &'a Value,
    facts: Option<&'a Facts>,
}

fn of_modules(message: &Message) -> Vec<ModulesOwn<'_>> {
    let own = own_of(&message.row).into_iter();
    own.map(|(name, slot, display)| ModulesOwn {
        name,
        display,
        facts: match slot {
            Some(slot) => message.facts.joined.get(slot),
            None => Some(&message.facts),
        },
    })
    .collect()
}

/// Who wrote the record of the finished voice call that the message `display`
/// tells of, by its `facts`, and the sends it names as passed on to the agent.
fn passed_on(display: &Value, facts: &Map<String, Value>) -> Option<(String, Vec<String>)> {
    let facts = Facts {
        record: facts.clone(),
        ..Facts::default()
    };
    let record = facts
        .voice_call()
        .filter(|_| facts.tells_of_call(display))?;
    let sends = record["data"]["passed_on"].as_array()?;
    let sends = sends.iter().filter_map(|send| send.as_str());
    Some((
        record["sender"].as_str()?.to_owned(),
        sends.map(str::to_owned).collect(),
    ))
}

/// What is kept for each call: its record or start record, its completion,
/// whether it has a detail, and the notices that rode its result.
async fn call_facts(app: &AppReader, (runner, session): &Key, calls: &[CallIdentity]) -> Kept {
    let mut kept: HashMap<String, Map<String, Value>> = HashMap::new();
    for some in calls.chunks(crate::display::app::MAX_CALLS) {
        let records = async {
            let tool = app.tool_display.get()?;
            tool.records(runner, session, some.to_vec()).await.ok()
        };
        let rode = async {
            let (notices, views) = (app.notices.get()?, app.notice_views());
            let keys = some.iter().map(|call| call.call_key.clone()).collect();
            let read = notices.of_calls(runner, session, keys, views);
            read.await.ok()
        };
        // Two files, so neither waits for the other.
        let (records, rode) = futures_util::join!(records, rode);
        for (key, facts) in records
            .iter()
            .filter_map(|reply| reply["calls"].as_object())
            .flatten()
        {
            let facts = facts.as_object().cloned().unwrap_or_default();
            kept.entry(key.clone()).or_default().extend(facts);
        }
        for (key, facts) in rode
            .iter()
            .filter_map(|reply| reply["calls"].as_object())
            .flatten()
        {
            let of = kept.entry(key.clone()).or_default();
            of.insert("notices".into(), facts.clone());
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
    let text = params["text"].as_str();
    let from = params["from"].as_u64().unwrap_or(0) as usize;
    let user = match (open(app, &asked).await, text) {
        (Ok(user), _) => user,
        // The words of a message that waits are kept here, whether its runner is
        // there or not.
        (Err(error), Some(id)) if error.code == "provider_unavailable" => {
            let waiting = waiting(app, &asked.session).await.unwrap_or_default();
            let words = occipital_app_reader::chat_list::words_of(waiting, id, from);
            let (text, length) = words.ok_or(error)?;
            return Ok(json!({ "id": id, "from": from, "text": text, "length": length }));
        }
        (Err(error), _) => return Err(error),
    };
    let chat = &user.0;
    if let Some(id) = text {
        let words = chat.change_silently(|list| list.words(id, from));
        let words = match words.ok_or_else(stopped)? {
            Some(words) => Some(words),
            None => words_apart(app, chat, id, from).await?,
        };
        let (text, length) = words
            .ok_or_else(|| ReadError::new("message_unknown", "this chat has no such words"))?;
        return Ok(json!({ "id": id, "from": from, "text": text, "length": length }));
    }
    let answer = if let Some(ids) = params.get("ids").filter(|ids| !ids.is_null()) {
        let ids = crate::display::app::ids(&json!({ "ids": ids }), "ids", 100)?;
        named(app, chat, &ids).await?
    } else if let Some(around) = params["around"].as_str() {
        around_name(app, chat, &asked, around).await?
    } else if let Some(key) = params["aroundCall"].as_str() {
        around_call(app, chat, &asked, key).await?
    } else if let Some(after) = params["after"].as_str() {
        below(app, chat, &asked, after).await?
    } else {
        page(app, chat, &asked, params["before"].as_str()).await?
    };
    super::observe::answer(format!(
        "view={} asked={} entries={}",
        params["view"].as_str().unwrap_or("full"),
        asked.count,
        answer.entries.len()
    ));
    // A page never says more than the watches were told, so none has to wait.
    let _ = chat.told.send(Told::Now);
    serde_json::to_value(stamped(answer))
        .map_err(|error| ReadError::new("internal", format!("cannot encode the answer: {error}")))
}

fn stopped() -> ReadError {
    ReadError::new("provider_unavailable", "the chat isn't open any more")
        .with_detail(json!({ "retryable": true }))
}

/// Changes the list if it is still the one named `log`. A list that took its
/// place counts otherwise, so what was read for the old one says nothing there.
fn same_list<T>(
    chat: &Chat,
    log: &str,
    change: impl FnOnce(&mut ChatList) -> T,
) -> Result<T, ReadError> {
    let done = chat.change_silently(|list| (list.log() == log).then(|| change(list)));
    done.flatten().ok_or_else(stopped)
}

/// Refuses a page of another history than the list `log` is of: the runner
/// began a new one, and the chat's reader hasn't noticed yet. The app asks
/// again.
fn same_history(log: &str, page: &HistoryPage) -> Result<(), ReadError> {
    let same = is_of(log, page.incarnation.as_deref());
    same.then_some(()).ok_or_else(stopped)
}

async fn source_of(app: &Arc<AppReader>, chat: &Chat) -> Result<Arc<BrocaSource>, ReadError> {
    app.resolver
        .list_source(&chat.session, chat.harness.as_deref())
        .await
}

/// What a page asks of the list before it can answer.
enum Reads {
    Nothing(Answer),
    /// The messages before this one, to go on with what is held, and how many
    /// to read of them.
    Before(u64, u32),
    /// The place stands above what is held.
    Apart,
}

async fn page(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    before: Option<&str>,
) -> Result<Answer, ReadError> {
    let started = Instant::now();
    let mut began = None;
    // Where the runner can tell what the view shows, nothing else is read.
    let mut skips = asked.view == View::Simple && source_of(app, chat).await?.has_outline().await;
    loop {
        let (reads, log) = chat
            .change_silently(|list| {
                let log = list.log().to_owned();
                let oldest = list.oldest().filter(|oldest| *oldest > 1);
                let held = oldest.map(occipital_app_reader::chat_list::stored::first_place);
                let is_apart = |before: &str| {
                    let held = held.as_deref().unwrap_or("");
                    before < held || (before == held && (skips || list.is_full()))
                };
                if !list.from_start() && before.is_some_and(is_apart) {
                    return (Reads::Apart, log);
                }
                let (answer, more) = list.page(asked.view, before, asked.count);
                if skips && more {
                    return match answer.entries.is_empty() {
                        true => (Reads::Apart, log),
                        // The app goes on above it with its next question.
                        false => (Reads::Nothing(answer), log),
                    };
                }
                // Another read may have looked through some of it meanwhile.
                let began = *began.get_or_insert(list.oldest());
                let looked = began.zip(list.oldest());
                let looked = looked.map_or(0, |(began, now)| began.saturating_sub(now));
                let some = looked > 0 && !answer.entries.is_empty();
                let enough = looked >= LOOK_BACK || (some && started.elapsed() > PATIENCE);
                let goes_on = more && !enough && !list.is_full();
                let reads = match oldest.filter(|_| goes_on) {
                    Some(oldest) => {
                        let missing = asked.count.saturating_sub(answer.entries.len());
                        let reach = list.reach(asked.view, missing);
                        Reads::Before(oldest, further(looked, reach))
                    }
                    None => Reads::Nothing(answer),
                };
                (reads, log)
            })
            .ok_or_else(stopped)?;
        let (oldest, many) = match reads {
            Reads::Nothing(answer) => return Ok(answer),
            Reads::Before(oldest, many) => (oldest, many),
            Reads::Apart => {
                if skips {
                    if let Some(answer) = chosen(app, chat, asked, before, &log).await? {
                        return Ok(answer);
                    }
                    skips = false;
                    continue;
                }
                let held = same_list(chat, &log, |list| list.oldest())?;
                let held = held.map(occipital_app_reader::chat_list::stored::first_place);
                let before = before.or(held.as_deref()).unwrap_or_default();
                return above(app, chat, asked, before, &log).await;
            }
        };
        read_back(app, chat, &log, oldest, many).await?;
    }
}

/// The entries of the Simple view before a place, or before what is held, from
/// those messages alone that the runner says can be shown. `None` when its facts
/// don't decide that.
async fn chosen(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    before: Option<&str>,
    log: &str,
) -> Result<Option<Answer>, ReadError> {
    use occipital_app_reader::chat_list::stored::{first_place, ordinal};
    let (held, newest) = same_list(chat, log, |list| (list.oldest(), list.newest()))?;
    let held = held.map(first_place).unwrap_or_default();
    let before = before.unwrap_or(&held);
    let top = before.min(&held);
    // The place can stand in the middle of its message.
    let at = ordinal(top).ok_or_else(|| malformed("before"))?;
    let source = source_of(app, chat).await?;
    let no_say = source.manner().await.tool.is_none();
    let wakes = match app.notices.get() {
        Some(notices) => Some(notices.knows_shown().await),
        None => None,
    };
    let shown = Shown::new(wakes, source.voice_fronts().await, no_say);
    let started = Instant::now();
    let mut from = match top == first_place(at) {
        true => at,
        false => at + 1,
    };
    let mut missing = asked.count;
    let mut rows = Vec::new();
    let mut calls = Vec::new();
    let mut head = None;
    loop {
        let many = chat.chosen.guard().many(missing);
        let version = chat.version.guard().flatten();
        let known = chat.apart.guard().before(version, from, many);
        let (found, start) = match known {
            Some((rows, begins, start)) => {
                from = begins;
                (rows, start)
            }
            None => {
                let patience = PATIENCE.saturating_sub(started.elapsed());
                let look = async |head: &mut Option<Head>| {
                    source
                        .shown_before(newest, from, many, &shown, patience, head)
                        .await
                };
                let page = match look(&mut head).await {
                    // The runner changed a stored message between two answers.
                    Err(error) if error.code == UNSTABLE => {
                        head = None;
                        look(&mut head).await?
                    }
                    page => page?,
                };
                let Some(page) = page else {
                    return Ok(None);
                };
                same_history(log, &page)?;
                let begins = page.begins.unwrap_or(from);
                let start = !page.older;
                let mut apart = chat.apart.guard();
                apart.take(page.history_version, begins, from, start, &page.rows);
                from = begins;
                (page.rows, start)
            }
        };
        let count = found.len();
        let (mut some, facts) = messages(app, &source, &chat.key, found).await;
        some.append(&mut rows);
        rows = some;
        calls.extend(facts);
        let (answer, more) = same_list(chat, log, |list| {
            list.beside(&calls, |list| {
                list.above(&rows, from, start, asked.view, before, asked.count)
            })
        })?;
        // A full answer has room for no more, so it says nothing about the rest.
        if more {
            let shown = (answer.entries.len() + missing).saturating_sub(asked.count);
            chat.chosen.guard().took(count, shown);
        }
        let late = started.elapsed() > PATIENCE;
        if !more || start || late {
            return Ok(Some(answer));
        }
        missing = asked.count.saturating_sub(answer.entries.len());
    }
}

/// Reads `many` messages before `oldest`, where what is held begins, unless
/// another read did so meanwhile.
async fn read_back(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    log: &str,
    oldest: u64,
    many: u32,
) -> Result<(), ReadError> {
    let _one_at_a_time = chat.reads_back.lock().await;
    let found = same_list(chat, log, |list| list.oldest() != Some(oldest))?;
    if found {
        return Ok(());
    }
    let source = source_of(app, chat).await?;
    let page = match source.older(oldest, many).await {
        Ok(page) => page,
        Err(error) if error.sealed_through() == oldest.checked_sub(1) => {
            // The preceding window can be entirely unreadable even when
            // the current page has messages. Never discard that page.
            let Some(detail) = error.detail.clone() else {
                return Err(error);
            };
            chat.publish(|list| {
                if list.log() == log && list.oldest() == Some(oldest) {
                    list.mark_gap(detail);
                }
            });
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    same_history(log, &page)?;
    let from = begins(&page, oldest, many);
    let found_gap = page.older_unavailable.is_some();
    let start = from == 1 && !page.older;
    let (messages, calls) = messages(app, &source, &chat.key, page.rows).await;
    same_list(chat, log, |list| {
        for (key, facts) in calls {
            list.call(key, facts);
        }
        // Another read may have gone further back meanwhile.
        if list.oldest() == Some(oldest) {
            list.extend(from, messages, start);
            if let Some(detail) = page.older_unavailable {
                list.mark_gap(detail);
            }
        }
    })?;
    if found_gap {
        chat.publish(|_| ());
    }
    Ok(())
}

/// How many messages to read next, further back, when `looked` were looked
/// through without finding enough, and the rest probably lies in the next
/// `reach`. One long read is much faster than several short ones, since each
/// waits for the one before it and costs the runner two looks at the chat's
/// state besides.
fn further(looked: u64, reach: u64) -> u32 {
    let page = u64::from(PAGE);
    let most = LOOK_BACK.saturating_sub(looked).clamp(page, CATCH_UP);
    reach.max(2 * looked).clamp(page, most) as u32
}

/// The number a page back from `before` begins at. While what stands above
/// can't be read it begins later than asked, so no entry is taken for missing.
fn begins(page: &HistoryPage, before: u64, count: u32) -> u64 {
    let asked = before.saturating_sub(u64::from(count)).max(1);
    page.begins.unwrap_or(asked).clamp(asked, before)
}

/// The entries before a place that stands above what this chat holds. They are
/// read from the runner, as a stretch of its own.
async fn above(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    before: &str,
    log: &str,
) -> Result<Answer, ReadError> {
    let at = occipital_app_reader::chat_list::stored::ordinal(before)
        .ok_or_else(|| malformed("before"))?;
    let source = source_of(app, chat).await?;
    // The place can stand in the middle of its message.
    let end = at + 1;
    let mut from = end;
    let started = Instant::now();
    let mut missing = asked.count;
    let mut rows = Vec::new();
    let mut calls = Vec::new();
    loop {
        let reach = same_list(chat, log, |list| list.reach(asked.view, missing))?;
        let many = further(end - from, reach);
        let page = match source.older(from, many).await {
            Ok(page) => page,
            Err(error) if from <= at && error.sealed_through() == Some(from - 1) => {
                let Some(detail) = error.detail else {
                    return Err(error);
                };
                chat.publish(|list| {
                    if list.log() == log {
                        list.mark_gap(detail);
                    }
                });
                return same_list(chat, log, |list| {
                    list.beside(&calls, |list| {
                        list.above(&rows, from, true, asked.view, before, asked.count)
                            .0
                    })
                });
            }
            Err(error) => return Err(error),
        };
        same_history(log, &page)?;
        let begin = begins(&page, from, many);
        if begin == from {
            return Err(stopped());
        }
        from = begin;
        let start = (from == 1 && !page.older) || page.older_unavailable.is_some();
        if let Some(detail) = page.older_unavailable {
            chat.publish(|list| {
                if list.log() == log {
                    list.mark_gap(detail);
                }
            });
        }
        let (mut some, facts) = messages(app, &source, &chat.key, page.rows).await;
        some.append(&mut rows);
        rows = some;
        calls.extend(facts);
        let (answer, more) = same_list(chat, log, |list| {
            list.beside(&calls, |list| {
                list.above(&rows, from, start, asked.view, before, asked.count)
            })
        })?;
        let late = !answer.entries.is_empty() && started.elapsed() > PATIENCE;
        if !more || from == 1 || end - from >= LOOK_BACK || late {
            return Ok(answer);
        }
        missing = asked.count.saturating_sub(answer.entries.len());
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
    let (held, log) = chat
        .change_silently(|list| {
            let log = list.log().to_owned();
            (list.below(asked.view, after, asked.count), log)
        })
        .ok_or_else(stopped)?;
    if let Some(answer) = held {
        return Ok(answer);
    }
    let source = source_of(app, chat).await?;
    let found = source.after(from.saturating_sub(1), PAGE).await?;
    same_history(&log, &found.page)?;
    let end = from + u64::from(PAGE);
    let (messages, calls) = messages(app, &source, &chat.key, found.page.rows).await;
    same_list(chat, &log, |list| {
        // The read may have reached what is held here.
        let end = list.oldest().map_or(end, |oldest| end.min(oldest));
        list.beside(&calls, |list| {
            list.island_below(&messages, after, end, asked.view, asked.count)
        })
    })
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
    let half = u32::try_from(asked.count / 2).unwrap_or(PAGE).clamp(1, 50);
    match look_for(app, chat, name, half).await? {
        Some(found) => island(app, chat, asked, name, found).await,
        None => never_seen(chat, asked.view, name),
    }
}

/// Messages apart from those held here, with the one that was looked for.
struct Found {
    log: String,
    source: Arc<BrocaSource>,
    rows: Vec<Row>,
    /// The number of the message that was looked for.
    at: u64,
    /// Nothing stands before them.
    start: bool,
}

/// Reads the message that `name` or one of its entries is called, with `half`
/// messages on each side. `None` when the chat has none of that name.
///
/// A runner finds a message by its own name only. A person's message is called
/// by the app's name for it, and some hosts give a message its name once it is
/// written; those are looked for among the messages before the ones held here.
async fn look_for(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    name: &str,
    half: u32,
) -> Result<Option<Found>, ReadError> {
    let log = chat
        .change_silently(|list| list.log().to_owned())
        .ok_or_else(stopped)?;
    let source = source_of(app, chat).await?;
    let mid = name.split_once('#').map_or(name, |(mid, _)| mid);
    if let Some(found) = by_name(&source, mid, half).await? {
        same_history(&log, &found.page)?;
        let numbered = found.page.rows.iter().any(|row| row.ordinal.is_some());
        if let Some(at) = found.anchor.filter(|_| numbered) {
            let start = !found.page.older;
            return Ok(Some(Found {
                log,
                source,
                rows: found.page.rows,
                at,
                start,
            }));
        }
    }
    // A notice that rode a call's result is only named with what is kept for the
    // call, so such a name can't be looked for.
    if name.starts_with("rode/") {
        return Err(not_found());
    }
    search(chat, log, source, half as usize, |list, row| {
        list.is_called(row, name)
    })
    .await
}

/// The message `mid` and those around it, if the runner can say where it is.
async fn by_name(
    source: &BrocaSource,
    mid: &str,
    half: u32,
) -> Result<Option<Positioned>, ReadError> {
    match source.around(mid, half).await {
        Err(error) if error.code == "unsupported" => Ok(None),
        found => found,
    }
}

/// Looks through the messages before those held here, for a while.
async fn search(
    chat: &Arc<Chat>,
    log: String,
    source: Arc<BrocaSource>,
    half: usize,
    is_it: impl Fn(&ChatList, &Row) -> bool,
) -> Result<Option<Found>, ReadError> {
    let mut oldest = chat
        .change_silently(|list| list.oldest())
        .ok_or_else(stopped)?;
    for _ in 0..SEARCH_PAGES {
        let Some(before) = oldest.filter(|oldest| *oldest > 1) else {
            return Ok(None);
        };
        let page = source.older(before, SEARCH_PAGE).await?;
        same_history(&log, &page)?;
        let begin = begins(&page, before, SEARCH_PAGE);
        if begin == before {
            break;
        }
        let found = same_list(chat, &log, |list| {
            page.rows.iter().rposition(|row| is_it(list, row))
        })?;
        if let Some(at) = found {
            let from = at.saturating_sub(half);
            let start = from == 0 && begin == 1 && !page.older;
            let number = page.rows[at].ordinal.unwrap_or_default();
            let rows = page.rows.into_iter().skip(from).take(2 * half + 1);
            return Ok(Some(Found {
                log,
                source,
                rows: rows.collect(),
                at: number,
                start,
            }));
        }
        oldest = Some(begin);
    }
    Err(not_found())
}

fn not_found() -> ReadError {
    ReadError::new(
        "message_unknown",
        "nothing of that name is among the chat's newer messages",
    )
}

/// These rows as a stretch of their own, around what was looked for.
async fn island(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    asked: &Asked,
    name: &str,
    found: Found,
) -> Result<Answer, ReadError> {
    let mut ordinals = found.rows.iter().filter_map(|row| row.ordinal);
    let from = ordinals.next().unwrap_or(found.at);
    let to = ordinals.next_back().unwrap_or(from);
    let (messages, calls) = messages(app, &found.source, &chat.key, found.rows).await;
    same_list(chat, &found.log, |list| {
        list.beside(&calls, |list| {
            list.island(
                &messages,
                (from, to),
                found.start,
                asked.view,
                name,
                found.at,
                asked.count,
            )
        })
    })
}

/// Says that the chat has nothing called `name`. An entry that isn't stored,
/// such as a message that waits, or one that was withdrawn is still answered as
/// what it is.
fn never_seen(chat: &Chat, view: View, name: &str) -> Result<Answer, ReadError> {
    chat.change_silently(|list| {
        let mut answer = list.nothing(view);
        let (named, rest) = list.named(&[name.to_owned()]);
        answer.entries = named.entries;
        answer.never_seen = rest;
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
    let (held, log) = chat
        .change_silently(|list| (list.call_entry(key), list.log().to_owned()))
        .ok_or_else(stopped)?;
    if let Some(name) = held {
        return around_name(app, chat, asked, &name).await;
    }
    let source = source_of(app, chat).await?;
    let half = (asked.count / 2).clamp(1, 50);
    let found = search(chat, log, source, half, |_, row| {
        let mut parts = row.display["parts"].as_array().into_iter().flatten();
        parts.any(|part| part["callKey"] == key)
    });
    let Some(found) = found.await? else {
        return never_seen(chat, asked.view, key);
    };
    // The call's own entry is what the page is cut around.
    let name = same_list(chat, &found.log, |list| {
        found
            .rows
            .iter()
            .find_map(|row| list.name_of_call(row, key))
    })?;
    island(app, chat, asked, name.as_deref().unwrap_or(key), found).await
}

/// The rest of the words of an entry this chat doesn't hold any more.
async fn words_apart(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    id: &str,
    from: usize,
) -> Result<Option<(String, usize)>, ReadError> {
    let Some(found) = look_for(app, chat, id, 1).await? else {
        return Ok(None);
    };
    let (messages, _) = messages(app, &found.source, &chat.key, found.rows).await;
    same_list(chat, &found.log, |list| {
        list.words_apart(&messages, id, from)
    })
}

/// How many messages a read by name looks up that this chat doesn't hold.
const MOST_NAMED: usize = 20;

/// The entries of these names. One that isn't held is looked up by the message
/// its name begins with. `neverSeen` names only what the chat surely doesn't
/// have: the whole of it is held here, and this computer never accepted such a
/// message. About any other name the answer says nothing.
async fn named(
    app: &Arc<AppReader>,
    chat: &Arc<Chat>,
    ids: &[String],
) -> Result<Answer, ReadError> {
    let ((mut answer, rest), whole, log) = chat
        .change_silently(|list| (list.named(ids), list.from_start(), list.log().to_owned()))
        .ok_or_else(stopped)?;
    if whole {
        for id in rest {
            if !app.sends.accepted(&chat.session, &id).await {
                answer.never_seen.push(id);
            }
        }
        return Ok(answer);
    }
    let mids: BTreeSet<&str> = rest
        .iter()
        .filter_map(|id| id.split_once('#').map(|(mid, _)| mid))
        .collect();
    if mids.is_empty() {
        return Ok(answer);
    }
    let source = source_of(app, chat).await?;
    for mid in mids.into_iter().take(MOST_NAMED) {
        let Some(found) = by_name(&source, mid, 1).await? else {
            continue;
        };
        same_history(&log, &found.page)?;
        let (messages, calls) = messages(app, &source, &chat.key, found.page.rows).await;
        let entries = same_list(chat, &log, |list| {
            list.beside(&calls, |list| list.named_apart(&messages, &rest))
        })?;
        occipital_app_reader::chat_list::add_fitting(&mut answer, entries);
    }
    Ok(answer)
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
                tracing::warn!(method = %WATCH, session = %session, caller = %caller,
                    code = error.code, "app watch refused");
            }
            opened
        });
        match opened.await {
            Ok((asked, user)) => {
                watch_chat(&asked, &user.0, &params, exchange.as_ref(), &mut notices).await
            }
            Err(error) => {
                if error.code == "provider_unavailable" {
                    if let Some(answer) = kept_here(&app, &session, &params).await {
                        emit(exchange.as_ref(), stamped(answer), &mut notices).await;
                    }
                }
                Err(error)
            }
        }
    };
    let (end, result) = tokio::select! {
        biased;
        _ = ended.wait_for(|ended| *ended) => ("route_ended", Ok(())),
        _ = cancelled.cancelled() => ("cancelled", Ok(())),
        result = work => (if result.is_ok() { "stream_ended" } else { "refused" }, result),
    };
    drop(slot);
    tracing::info!(method = %WATCH, session = %session, caller = %caller,
        duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        notices, view = params["view"].as_str().unwrap_or("full"), end, "app watch ended");
    match result {
        Ok(()) => HandlerOutcome::Streamed,
        Err(error) => chat_error(&error),
    }
}

/// What this module itself keeps of a chat whose runner is away: the messages
/// that wait, weren't delivered or were taken back. An app that shows its own copy of the chat
/// gets them on top of it before its watch is refused; otherwise a message
/// would stand there as being sent for as long as the runner is off. Nothing is
/// said about the rest of the chat, and an app without a copy gets nothing,
/// since only the runner knows the log's name.
async fn kept_here(app: &AppReader, session: &str, params: &Value) -> Option<Answer> {
    let log = params["log"].as_str()?;
    let after = params["after"].as_u64()?;
    let view = Asked::parse(params).ok()?.view;
    let mut entries = waiting(app, session).await?;
    let taken_back = app.sends.all_taken_back(session).await;
    if entries.is_empty() && taken_back.is_empty() {
        return None;
    }
    // Below every number of the list that is made once the runner is back, so
    // that the app gets the newest entries of it.
    let as_of = first_number().max(after + 1);
    occipital_app_reader::chat_list::fit_waiting(&mut entries);
    entries.extend(taken_back.into_iter().map(|id| {
        let mut entry = Entry::new(id, Kind::Person);
        entry.place = "~".to_owned();
        entry.simple = true;
        entry.state = State::Withdrawn;
        entry
    }));
    for entry in &mut entries {
        entry.rev = as_of;
    }
    let mut answer = Answer::told(log, view, after, as_of);
    answer.entries = entries;
    Some(answer)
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
        let list = list
            .as_mut()
            .ok_or_else(|| match &*chat.standing.borrow() {
                Standing::Refused(error) => ReadError::clone(error),
                _ => stopped(),
            })?;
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
            Ok(Told::Refused(error)) => return Err(ReadError::clone(&error)),
            Ok(Told::Anew) => return Ok(()),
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
