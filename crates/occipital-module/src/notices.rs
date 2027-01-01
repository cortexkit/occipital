//! The notices modules send an agent that ride its tool results, kept so the
//! apps can show each one under the call that carried it.
//!
//! A notice is a module's message to the agent, such as Magic Context's
//! reminders or prefrontal's status line. A runner delivers one either as its own
//! message, which makes an entry of the history, or riding the next
//! tool result, which makes none (llm-runner's `notices` group). A riding
//! notice is learned two ways: a page read lists it in the `notices` display
//! fact of the message holding the call, and the runner's live stream sends
//! `notice_delivered` when it rides. It usually lands seconds after its call's
//! message was read, and the history's version doesn't move for it. So the chat list (`crate::app_reader::chat_list`) reads
//! notices beside pages, by call, and hears when one arrives
//! ([`Notices::arrivals`]).
//!
//! Each notice is kept in `notices.db`, beside the store, by its runner, the
//! carrying call's key, its sender and its send, so one seen twice is kept
//! once. Engram
//! captures the file, and a notice still shows after the runner prunes its own
//! record of it. A notice is kept as long as a tool display record.
//!
//! Page building and the live stream never wait on this: notices go to a task
//! through a bounded queue, and a batch that doesn't fit is dropped. Its
//! notices are kept the next time a page listing them is read.
//!
//! The same file keeps wake records, which say what a wake held
//! ([`wakes`]), and notice records, the data a module's notice view draws its
//! notice from ([`notice_records`]).

pub mod notice_records;
pub mod wakes;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use cortexkit_store::{Migration, SqliteStore, StorageDescriptor, StoreError};
use occipital_app_reader::chat_list::stored::RECORD_WAIT_MS;
use occipital_app_reader::source::ReadError;
use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::app_reader::Guard as _;
use crate::display::store::now_ms;
use crate::store::OpenError;

/// The file, beside the store.
pub const FILE: &str = "notices.db";
/// The file's steps (`crate::display::store::open_file`).
pub(crate) const STEPS: &[&[&str]] = &[
    &[NOTICES],
    &[SPEAKS_FOR],
    &[BY_SENDER],
    &[BY_SESSION],
    &[wakes::TABLES],
    &[notice_records::TABLES],
];
/// Its storage namespace, so its lease is its own.
const NAMESPACE: &str = "notices";

/// The most calls whose notices one read asks about, as for tool records.
pub const MAX_CALLS: usize = crate::display::app::MAX_CALLS;

/// Each riding notice, by runner, call key and send (version 1's key). `position` is the
/// notice's place among the call's notices on a page read, and null for one
/// seen only on the live stream until a page lists it. Version 3 rebuilds the
/// table keyed by sender too ([`BY_SENDER`]).
const NOTICES: &str = "CREATE TABLE notices (
  runner TEXT NOT NULL, call_key TEXT NOT NULL, send_id TEXT NOT NULL,
  session TEXT NOT NULL, sender TEXT NOT NULL, text TEXT NOT NULL,
  delivered_as TEXT NOT NULL, position INTEGER, seen_at_ms INTEGER NOT NULL,
  PRIMARY KEY (runner, call_key, send_id)) WITHOUT ROWID;
CREATE INDEX notices_age ON notices (seen_at_ms);";

/// Version 2: the agent a notice speaks for, when a module carried another
/// agent's words riding a tool result (llm-runner's `message_marks`), such as a
/// peer message to a head. Null for a module's own notice.
const SPEAKS_FOR: &str = "ALTER TABLE notices ADD COLUMN speaks_for TEXT;";

/// Version 3: a notice is one sender's send, so it's keyed by its sender as
/// well as its send id. Each sender chooses its own send ids, and a runner
/// keys sends by sender and send id, so two modules can use the same id. Keyed
/// by send id alone, the second module's notice on the same call was taken for
/// the first's and dropped. SQLite can't change a primary key in place, so the
/// table is rebuilt.
const BY_SENDER: &str = "CREATE TABLE notices_by_sender (
  runner TEXT NOT NULL, call_key TEXT NOT NULL, sender TEXT NOT NULL, send_id TEXT NOT NULL,
  session TEXT NOT NULL, text TEXT NOT NULL, delivered_as TEXT NOT NULL,
  speaks_for TEXT, position INTEGER, seen_at_ms INTEGER NOT NULL,
  PRIMARY KEY (runner, call_key, sender, send_id)) WITHOUT ROWID;
INSERT INTO notices_by_sender (runner, call_key, sender, send_id, session, text,
  delivered_as, speaks_for, position, seen_at_ms)
  SELECT runner, call_key, sender, send_id, session, text, delivered_as, speaks_for,
    position, seen_at_ms FROM notices;
DROP TABLE notices;
ALTER TABLE notices_by_sender RENAME TO notices;
CREATE INDEX notices_age ON notices (seen_at_ms);";

/// Version 4: a call's notices are found by its session and key. A call moved
/// here from another runner stays filed under the runner that minted its key,
/// which the app doesn't know, so a read looks the call up in the session it
/// asks about.
const BY_SESSION: &str = "CREATE INDEX notices_session ON notices (session, call_key);";

// Version 5 adds the wake records and the sends page reads named
// ([`wakes::TABLES`]), and version 6 the notice records
// ([`notice_records::TABLES`]).

/// The modules whose notice records are kept for as long as their chat is: a
/// call's words live nowhere else, so a card from an old call would open
/// empty. The table has a migration chain of its own, so a build from before
/// it still opens the file after a rollback.
pub(crate) const KEPT_NAMESPACE: &str = "notice_records_kept";
pub(crate) const KEPT_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE notice_records_kept (sender TEXT PRIMARY KEY NOT NULL) WITHOUT ROWID;",
}];

/// How long a notice, a wake or notice record and a message's send are kept:
/// as long as a tool display record. A voice module's notice records stay
/// ([`KEPT_MIGRATIONS`]).
const KEEP_MS: i64 = crate::display::store::Retention::DEFAULT.record_age_ms;

/// How often old notices are dropped. The first run is at startup.
const PRUNE_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// How many batches wait to be kept before more are dropped.
const QUEUE: usize = 256;

/// How many notices are remembered as already queued, so a page read again
/// and again costs no store write. Past this the memory starts over.
const REMEMBERED: usize = 100_000;

/// How many arrivals wait for a slow watch before it falls behind. A watch
/// that falls behind ends, and the app reads again when it reopens.
const ARRIVALS: usize = 1024;

/// A riding notice, as page reads and the live stream report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The module id of the runner that minted the call's key: the read's
    /// runner, or for a call moved here from another runner with its history,
    /// the one its `call_carrier` names.
    pub runner: String,
    pub session: String,
    /// The key of the call whose tool result carried it.
    pub call_key: String,
    /// The send that delivered it, which makes a notice seen twice the same.
    pub send_id: String,
    /// The module that sent it, as the daemon attested it.
    pub sender: String,
    pub text: String,
    /// How the runner delivered it, as the runner names it: `tool_result`.
    pub delivered_as: String,
    /// The agent whose words these are, when the sending module carried them
    /// for that agent, rather than sending its own notice.
    pub speaks_for: Option<String>,
    /// Its place among the call's notices on a page read, if seen there.
    pub position: Option<i64>,
}

/// The delivery mode of a notice that rode a tool result, which the live
/// event implies.
const TOOL_RESULT: &str = cortexkit_role_llm_runner::delivery_order::modes::TOOL_RESULT;

/// The riding notices a page read's entries list in their `notices` fact,
/// each placed among its call's notices in the order the entry lists them. A
/// notice missing a call key, send, sender or text names nothing an app could
/// show, and is skipped.
pub fn from_entries(entries: &[Value], runner: &str, session: &str) -> Vec<Notice> {
    let mut notices = Vec::new();
    for entry in entries {
        let mut placed: HashMap<String, i64> = HashMap::new();
        for fact in entry["notices"].as_array().into_iter().flatten() {
            let Some(mut notice) = notice_of(fact, runner, session) else {
                continue;
            };
            let position = placed.entry(notice.call_key.clone()).or_insert(0);
            notice.position = Some(*position);
            *position += 1;
            notices.push(notice);
        }
    }
    notices
}

/// The notice a live `notice_delivered` event carries. It has no place yet:
/// only a page read lists a call's notices in order.
pub fn from_event(event: &Value, runner: &str, session: &str) -> Option<Notice> {
    notice_of(event, runner, session)
}

fn notice_of(fact: &Value, runner: &str, session: &str) -> Option<Notice> {
    let text = |field: &str| {
        fact[field]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    Some(Notice {
        runner: text("call_carrier").unwrap_or_else(|| runner.to_owned()),
        session: session.to_owned(),
        call_key: text("call_key")?,
        send_id: text("send_id")?,
        sender: text("sender")?,
        text: text("text")?,
        delivered_as: text("delivered_as").unwrap_or_else(|| TOOL_RESULT.to_owned()),
        speaks_for: fact["speaks_for"]["agent_id"]
            .as_str()
            .filter(|agent| !agent.is_empty())
            .map(str::to_owned),
        position: None,
    })
}

/// A call's kept notice, as the apps are served it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub sender: String,
    pub text: String,
    pub delivered_as: String,
    pub speaks_for: Option<String>,
    /// The send that delivered it, whose wake record the read serves beside it.
    pub send_id: String,
    /// When this module first saw it.
    pub seen_at_ms: i64,
}

/// `notices.db`.
pub struct NoticeStore {
    file: SqliteStore,
    /// The senders whose notice records are kept for good, as the file names them
    /// and as they are queued for it.
    kept: Mutex<BTreeSet<String>>,
    /// The marks of the sends whose wakes the Simple view shows, as a runner's
    /// outline of a chat names them.
    shown: Mutex<HashSet<String>>,
}

impl NoticeStore {
    /// Open the file beside the store `main` names.
    pub fn open(main: &StorageDescriptor, data_root: &Path) -> Result<Self, OpenError> {
        let file = crate::display::store::open_file(main, data_root, NAMESPACE, FILE, STEPS)?;
        let kept = file.migrate(KEPT_NAMESPACE, KEPT_MIGRATIONS)?;
        if kept.store_ahead() {
            return Err(OpenError::VersionUnsupported {
                found: kept.recorded.into(),
            });
        }
        let store = Self {
            file,
            kept: Mutex::default(),
            shown: Mutex::default(),
        };
        store.learn_kept();
        Ok(store)
    }

    /// Takes in the senders that the file names, at the start and after a move
    /// brought records of a module that never ran here.
    pub(crate) fn learn_kept(&self) {
        match self.records_kept_of() {
            Ok(senders) => self.kept.guard().extend(senders),
            Err(error) => {
                tracing::warn!(%error, "cannot read which modules front voice calls");
            }
        }
    }

    /// Never drop the notice records of `senders` for their age.
    fn keep_records_of(&self, senders: &BTreeSet<String>) -> Result<(), StoreError> {
        self.file.with_conn_fenced(|tx| {
            let mut insert =
                tx.prepare("INSERT OR IGNORE INTO notice_records_kept (sender) VALUES (?1)")?;
            for sender in senders {
                insert.execute([sender])?;
            }
            Ok(())
        })
    }

    /// The senders given to [`Self::keep_records_of`] so far.
    fn records_kept_of(&self) -> Result<BTreeSet<String>, StoreError> {
        self.file.with_conn(|conn| {
            conn.prepare("SELECT sender FROM notice_records_kept")?
                .query_map([], |row| row.get(0))?
                .collect()
        })
    }

    /// The file, for a move that copies a session's rows whole
    /// (`crate::moves::rows`).
    pub(crate) fn file(&self) -> &SqliteStore {
        &self.file
    }

    /// Keep each of `notices`, and return the ones not kept before. A notice
    /// kept again keeps its text; a place from a page read fills in one the
    /// live stream left out. One seen in another session than before moved
    /// with its call's history, follows it, and counts as new there.
    ///
    /// A page read also settles how the notice was delivered. A live
    /// `notice_delivered` from a runner older than llm-runner 0.8.28 names no
    /// form, which reads as `tool_result`, while the read fact names the form
    /// the runner stored, such as a turn-scoped system note. So a page read's
    /// form replaces a different one kept, and the notice counts as new, so the
    /// apps watching its call read it again.
    pub fn keep(&self, notices: &[Notice], now_ms: i64) -> Result<Vec<Notice>, StoreError> {
        if notices.is_empty() {
            return Ok(Vec::new());
        }
        self.file.with_conn_fenced(|tx| {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO notices (runner, call_key, send_id, session, sender, text,
                 delivered_as, speaks_for, position, seen_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            let mut place = tx.prepare(
                "UPDATE notices SET position = ?5
                 WHERE runner = ?1 AND call_key = ?2 AND sender = ?3 AND send_id = ?4
                   AND position IS NULL",
            )?;
            // A live notice becoming placed only changes the visible order
            // if it passes a sibling: an earlier live notice, or a placed
            // notice whose page position sorts after the new one.
            let mut passes_sibling = tx.prepare(
                "SELECT EXISTS (SELECT 1 FROM notices n JOIN notices s USING (runner,session,call_key)
                 WHERE n.runner=?1 AND n.call_key=?2 AND n.sender=?3 AND n.send_id=?4
                   AND ((s.position IS NULL AND (s.seen_at_ms,s.send_id,s.sender) < (n.seen_at_ms,n.send_id,n.sender))
                     OR (s.position,s.seen_at_ms,s.send_id,s.sender) > (?5,n.seen_at_ms,n.send_id,n.sender)))",
            )?;
            let mut moved = tx.prepare(
                "UPDATE notices SET session = ?5
                 WHERE runner = ?1 AND call_key = ?2 AND sender = ?3 AND send_id = ?4
                   AND session != ?5",
            )?;
            let mut settled = tx.prepare(
                "UPDATE notices SET delivered_as = ?5
                 WHERE runner = ?1 AND call_key = ?2 AND sender = ?3 AND send_id = ?4
                   AND delivered_as != ?5",
            )?;
            let mut fresh = Vec::new();
            for notice in notices {
                let inserted = insert.execute(rusqlite::params![
                    notice.runner,
                    notice.call_key,
                    notice.send_id,
                    notice.session,
                    notice.sender,
                    notice.text,
                    notice.delivered_as,
                    notice.speaks_for,
                    notice.position,
                    now_ms
                ])?;
                if inserted == 1 {
                    fresh.push(notice.clone());
                    continue;
                }
                let followed = moved.execute(rusqlite::params![
                    notice.runner,
                    notice.call_key,
                    notice.sender,
                    notice.send_id,
                    notice.session
                ])?;
                // Only a page read places a notice, so a place marks the form
                // the runner stored.
                let corrected = notice.position.is_some()
                    && settled.execute(rusqlite::params![
                        notice.runner,
                        notice.call_key,
                        notice.sender,
                        notice.send_id,
                        notice.delivered_as
                    ])? == 1;
                let reordered = if let Some(position) = notice.position {
                    let key = rusqlite::params![
                        notice.runner, notice.call_key, notice.sender, notice.send_id, position
                    ];
                    place.execute(key)? == 1 && passes_sibling.query_row(key, |row| row.get::<_,bool>(0))?
                } else {
                    false
                };
                if followed == 1 || corrected || reordered {
                    fresh.push(notice.clone());
                }
            }
            Ok(fresh)
        })
    }

    /// The notices kept for a call of `runner`'s `session`: in the order a
    /// page listed them, then any seen only live, in the order they came. They
    /// are the ones `runner` filed, else those of the one other runner that
    /// filed the call in this session, which minted its key before the call
    /// moved here; none when more than one other did.
    pub fn for_call(
        &self,
        runner: &str,
        session: &str,
        call_key: &str,
    ) -> Result<Vec<Kept>, StoreError> {
        let found: Vec<(String, Kept)> = self.file.with_read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT runner, sender, text, delivered_as, speaks_for, send_id, seen_at_ms FROM notices
                 WHERE session = ?1 AND call_key = ?2
                 ORDER BY position IS NULL, position, seen_at_ms, send_id, sender",
            )?;
            let kept = statement
                .query_map(rusqlite::params![session, call_key], |row| {
                    Ok((
                        row.get(0)?,
                        Kept {
                            sender: row.get(1)?,
                            text: row.get(2)?,
                            delivered_as: row.get(3)?,
                            speaks_for: row.get(4)?,
                            send_id: row.get(5)?,
                            seen_at_ms: row.get(6)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(kept)
        })?;
        let filed_by = if found.iter().any(|(filed, _)| filed == runner) {
            runner.to_owned()
        } else {
            let others: std::collections::BTreeSet<&str> =
                found.iter().map(|(filed, _)| filed.as_str()).collect();
            match others.into_iter().collect::<Vec<_>>().as_slice() {
                [other] => (*other).to_owned(),
                _ => return Ok(Vec::new()),
            }
        };
        Ok(found
            .into_iter()
            .filter(|(filed, _)| *filed == filed_by)
            .map(|(_, kept)| kept)
            .collect())
    }

    /// Drop the notices first seen, and the wake and notice records written,
    /// before `cutoff_ms`, except the notice records kept for good. Returns how
    /// many went.
    pub fn prune(&self, cutoff_ms: i64) -> Result<usize, StoreError> {
        let notices = self.file.with_conn_fenced(|tx| {
            tx.execute("DELETE FROM notices WHERE seen_at_ms < ?1", [cutoff_ms])
        })?;
        Ok(notices + self.prune_wakes(cutoff_ms)?)
    }
}

type QueuedKey = crate::key_digest::KeyDigest;

fn notice_key(notice: &Notice) -> QueuedKey {
    crate::key_digest::key_digest(&[
        &notice.runner,
        &notice.call_key,
        &notice.sender,
        &notice.send_id,
    ])
}

/// A notice newly kept for a call of `runner`'s `session`, announced to the
/// chat's open list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrived {
    pub runner: String,
    pub session: String,
    pub call_key: String,
}

/// A wake or notice record newly kept for `sender`'s send `send_id` to
/// `session`. It can come after its message: a record read back from its
/// writer takes a way of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordKept {
    pub session: String,
    pub sender: String,
    pub send_id: String,
}

/// What reporters queue for the task that writes the file.
enum Batch {
    Notices(Vec<Notice>),
    Sends(Vec<wakes::Sent>),
    /// Modules whose notice records are kept for good.
    Kept(BTreeSet<String>),
    /// Somebody waits until what was queued before is written. Dropping the
    /// sender tells them.
    Waits(oneshot::Sender<()>),
}

/// How long a page waits at most for the notices it just read to be written.
const WRITTEN_WAIT: Duration = Duration::from_secs(1);

/// Where page reads and the live stream report notices, once the file is open.
pub type NoticeSlot = Arc<OnceLock<Arc<Notices>>>;

/// Keeping and serving riding notices.
pub struct Notices {
    store: Arc<NoticeStore>,
    queue: mpsc::Sender<Batch>,
    /// The latest session and whether a page has placed the notice there.
    queued: Mutex<HashMap<QueuedKey, (String, bool)>>,
    /// The send each message a page read named came from, by runner, session
    /// and message id, with whether it has been queued for the file. A wake
    /// records read looks here first, so it finds a send the file doesn't
    /// hold yet.
    sends: Mutex<wakes::Remembered>,
    arrivals: broadcast::Sender<Arrived>,
    records: broadcast::Sender<RecordKept>,
    /// The modules that write a record for every notice they send.
    card_writers: Mutex<Arc<HashSet<String>>>,
    /// Whether the file was looked through for the wakes the Simple view shows.
    learned: Arc<watch::Sender<bool>>,
    /// How many batches of notices aren't written yet.
    unwritten: Arc<AtomicUsize>,
}

impl Notices {
    /// Serve `store`, and start the task that keeps reported notices in it,
    /// announces each new one, and drops old ones.
    pub fn start(store: Arc<NoticeStore>) -> (Arc<Self>, tokio::task::JoinHandle<()>) {
        let (queue, mut batches) = mpsc::channel::<Batch>(QUEUE);
        let arrivals = broadcast::channel(ARRIVALS).0;
        let notices = Arc::new(Self {
            store: store.clone(),
            queue,
            queued: Mutex::new(HashMap::new()),
            sends: Mutex::new(HashMap::new()),
            arrivals: arrivals.clone(),
            records: broadcast::channel(ARRIVALS).0,
            card_writers: Mutex::default(),
            learned: Arc::new(watch::Sender::new(false)),
            unwritten: Arc::default(),
        });
        let unwritten = notices.unwritten.clone();
        let (learner, learned) = (Arc::downgrade(&notices), notices.learned.clone());
        tokio::task::spawn_blocking(move || {
            let mut next = Some(Default::default());
            // The file is let go between two steps, so that no stop waits for it.
            while let (Some(last), Some(notices)) = (next.take(), learner.upgrade()) {
                match notices.store.learn_shown_after(last) {
                    Ok(more) => next = more,
                    Err(error) => {
                        tracing::warn!(%error, "cannot read which wakes hold an answer");
                    }
                }
            }
            learned.send_replace(true);
        });
        let reporter = Arc::downgrade(&notices);
        let task = tokio::spawn(async move {
            let mut prune = tokio::time::interval(PRUNE_EVERY);
            loop {
                let batch = tokio::select! {
                    _ = prune.tick() => {
                        let store = store.clone();
                        let pruned = tokio::task::spawn_blocking(move || {
                            store.prune(now_ms().saturating_sub(KEEP_MS))
                        })
                        .await;
                        if let Ok(Err(error)) = pruned {
                            tracing::warn!(%error, "cannot drop old notices");
                        }
                        continue;
                    }
                    batch = batches.recv() => batch,
                };
                // Every reporter holds the sender through `Notices`, so this
                // ends only when the module does.
                let Some(first) = batch else { break };
                let (mut notices, mut sends) = (Vec::new(), Vec::new());
                let mut fronts = BTreeSet::new();
                // Dropped when this round ends, whichever way it does.
                let mut waiting = Vec::new();
                let mut batches_taken = 0;
                for batch in
                    std::iter::once(first).chain(std::iter::from_fn(|| batches.try_recv().ok()))
                {
                    match batch {
                        Batch::Notices(batch) => {
                            batches_taken += 1;
                            notices.extend(batch);
                        }
                        Batch::Waits(asker) => waiting.push(asker),
                        Batch::Sends(batch) => sends.extend(batch),
                        Batch::Kept(batch) => fronts.extend(batch),
                    }
                }
                if !fronts.is_empty() {
                    let store = store.clone();
                    let senders = fronts.clone();
                    let kept =
                        tokio::task::spawn_blocking(move || store.keep_records_of(&senders)).await;
                    if !matches!(kept, Ok(Ok(()))) {
                        tracing::warn!("cannot mark notice records to be kept");
                        // Forgotten, so that the next page read reports them
                        // again.
                        if let Some(reporter) = reporter.upgrade() {
                            if let Ok(mut kept) = reporter.store.kept.lock() {
                                kept.retain(|sender| !fronts.contains(sender));
                            }
                        }
                    }
                }
                if !sends.is_empty() {
                    let store = store.clone();
                    let keys: Vec<_> = sends.iter().map(wakes::Sent::key).collect();
                    let kept =
                        tokio::task::spawn_blocking(move || store.keep_sends(&sends, now_ms()));
                    let result = kept.await;
                    if !matches!(result, Ok(Ok(()))) {
                        if let Some(reporter) = reporter.upgrade() {
                            if let Ok(mut remembered) = reporter.sends.lock() {
                                for key in keys {
                                    remembered.remove(&key);
                                }
                            }
                        }
                    }
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => tracing::warn!(%error, "cannot keep messages' sends"),
                        Err(error) => {
                            tracing::warn!(%error, "keeping messages' sends stopped early")
                        }
                    }
                }
                let store = store.clone();
                let keys: Vec<_> = notices.iter().map(notice_key).collect();
                let kept = tokio::task::spawn_blocking(move || store.keep(&notices, now_ms()));
                let kept = kept.await;
                unwritten.fetch_sub(batches_taken, Ordering::AcqRel);
                match kept {
                    Ok(Ok(fresh)) => {
                        for notice in fresh {
                            // No watch open is no one to tell.
                            let _ = arrivals.send(Arrived {
                                runner: notice.runner,
                                session: notice.session,
                                call_key: notice.call_key,
                            });
                        }
                        continue;
                    }
                    Ok(Err(error)) => tracing::warn!(%error, "cannot keep notices"),
                    Err(error) => tracing::warn!(%error, "keeping notices stopped early"),
                }
                if let Some(reporter) = reporter.upgrade() {
                    if let Ok(mut queued) = reporter.queued.lock() {
                        for key in keys {
                            queued.remove(&key);
                        }
                    }
                }
            }
        });
        (notices, task)
    }

    /// Report notices a page read or the live stream carried. Notices already
    /// queued are skipped, unless this one brings the place the earlier one
    /// lacked. Never waits.
    pub fn seen(&self, notices: Vec<Notice>) {
        if notices.is_empty() {
            return;
        }
        let Ok(mut queued) = self.queued.lock() else {
            return;
        };
        let fresh: Vec<Notice> = notices
            .into_iter()
            .filter(|notice| match queued.get(&notice_key(notice)) {
                Some((session, placed)) => {
                    *session != notice.session || (notice.position.is_some() && !placed)
                }
                None => true,
            })
            .collect();
        if fresh.is_empty() {
            return;
        }
        if queued.len() + fresh.len() > REMEMBERED {
            queued.clear();
        }
        let keys: Vec<_> = fresh
            .iter()
            .map(|notice| {
                (
                    notice_key(notice),
                    (notice.session.clone(), notice.position.is_some()),
                )
            })
            .collect();
        // Remembered only once queued, so a dropped batch is reported again.
        self.unwritten.fetch_add(1, Ordering::AcqRel);
        match self.queue.try_send(Batch::Notices(fresh)) {
            Ok(()) => queued.extend(keys),
            Err(_) => {
                self.unwritten.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    /// Waits until the notices reported so far can be read from the file. A page
    /// reports those it holds and then reads them back with their records, and
    /// nobody is told of one that is written only afterwards, unless the chat's
    /// open list holds its message.
    pub(crate) async fn written(&self) {
        if self.unwritten.load(Ordering::Acquire) == 0 {
            return;
        }
        let (asker, answer) = oneshot::channel();
        if self.queue.try_send(Batch::Waits(asker)).is_ok() {
            let _ = tokio::time::timeout(WRITTEN_WAIT, answer).await;
        }
    }

    /// Report the sends a page read's messages came from. Each is remembered
    /// at once, and queued for the file unless it was already queued. Never waits.
    pub fn sent(&self, sends: Vec<wakes::Sent>) {
        if sends.is_empty() {
            return;
        }
        let Ok(mut remembered) = self.sends.lock() else {
            return;
        };
        let fresh: Vec<wakes::Sent> = sends
            .into_iter()
            .filter(|sent| {
                !remembered
                    .get(&sent.key())
                    .is_some_and(|(_, queued)| *queued)
            })
            .collect();
        if fresh.is_empty() {
            return;
        }
        if remembered.len() + fresh.len() > REMEMBERED {
            remembered.clear();
        }
        for sent in &fresh {
            remembered.insert(
                sent.key(),
                ((sent.sender.clone(), sent.send_id.clone()), false),
            );
        }
        let keys: Vec<_> = fresh.iter().map(wakes::Sent::key).collect();
        // Marked queued only once queued, so a dropped batch is queued again
        // by the next page read naming it.
        if self.queue.try_send(Batch::Sends(fresh)).is_ok() {
            for key in keys {
                if let Some((_, queued)) = remembered.get_mut(&key) {
                    *queued = true;
                }
            }
        }
    }

    /// Report the modules that front voice calls: their notice records hold
    /// what was said, and stay however old they are. Never waits.
    pub fn keep_records_of(&self, fronts: &HashSet<String>) {
        let Ok(mut kept) = self.store.kept.lock() else {
            return;
        };
        let new: BTreeSet<String> = fronts
            .iter()
            .filter(|m| !kept.contains(*m))
            .cloned()
            .collect();
        if !new.is_empty() && self.queue.try_send(Batch::Kept(new.clone())).is_ok() {
            kept.extend(new);
        }
    }

    /// The modules that front voice calls as far as this computer ever learned:
    /// [`Self::keep_records_of`] names only those the daemon verified. Theirs
    /// stay hand-offs when the module is off or gone.
    pub fn voice_modules(&self) -> BTreeSet<String> {
        self.store.kept.guard().clone()
    }

    /// Report the modules that write a record for every notice they send. One that
    /// is off later still counts, since its notices stand as they were drawn.
    pub fn records_each(&self, writers: HashSet<String>) {
        let mut known = self.card_writers.guard();
        if !writers.is_subset(&known) {
            *known = Arc::new(known.union(&writers).cloned().collect());
        }
    }

    /// Each wake and notice record kept from now on.
    pub fn records(&self) -> broadcast::Receiver<RecordKept> {
        self.records.subscribe()
    }

    /// Tells that a record was kept. With no chat open there is no one to tell.
    fn record_kept(&self, session: String, sender: String, send_id: String) {
        let _ = self.records.send(RecordKept {
            session,
            sender,
            send_id,
        });
    }

    /// Every notice newly kept from now on.
    pub fn arrivals(&self) -> broadcast::Receiver<Arrived> {
        self.arrivals.subscribe()
    }

    /// For each of `call_keys` in `runner`'s `session` that a notice rode, its
    /// notices as `{sender, sendId, text, deliveredAs}`, in order, with
    /// `speaksFor: {agentId}` on one that carries another agent's words, `wake`
    /// on one whose send has a wake record, and `noticeRecord` on one whose send
    /// has a record its writer's view serves, as `serves` tells, or whose wake
    /// points at one that qualifies (tool-display §8.4). One of a module
    /// that records each notice, and whose record isn't here, has `awaitsRecord`,
    /// `true` while it can still come, and `seenAtMs`, when it was first seen
    /// here. A call no notice rode is left out.
    pub(crate) async fn of_calls(
        &self,
        runner: &str,
        session: &str,
        call_keys: Vec<String>,
        serves: Option<notice_records::ServesView>,
    ) -> Result<Value, ReadError> {
        let (store, runner, session) = (self.store.clone(), runner.to_owned(), session.to_owned());
        let writers = self.card_writers.guard().clone();
        let read = tokio::task::spawn_blocking(move || {
            let mut calls = Map::new();
            for call_key in call_keys {
                let kept = store
                    .for_call(&runner, &session, &call_key)
                    .map_err(unavailable)?;
                if kept.is_empty() {
                    continue;
                }
                let mut notices = Vec::with_capacity(kept.len());
                for kept in kept {
                    let wake = store
                        .wake_kept(&session, &kept.sender, &kept.send_id)
                        .map_err(unavailable)?;
                    let record = match &serves {
                        Some(serves) => store
                            .notice_record_for(
                                &session,
                                &kept.sender,
                                &kept.send_id,
                                wake.as_ref(),
                                serves,
                            )
                            .map_err(unavailable)?,
                        None => None,
                    };
                    let mut notice = json!({
                        "sender": kept.sender,
                        "sendId": kept.send_id,
                        "text": kept.text,
                        "deliveredAs": kept.delivered_as,
                    });
                    let awaits = writers.contains(&kept.sender)
                        && store
                            .awaits_record(&session, &kept.sender, &kept.send_id, wake.is_some())
                            .map_err(unavailable)?;
                    if awaits {
                        let stood = now_ms().saturating_sub(kept.seen_at_ms);
                        notice["awaitsRecord"] = json!(stood < RECORD_WAIT_MS as i64);
                        notice["seenAtMs"] = json!(kept.seen_at_ms);
                    }
                    if let Some(agent) = kept.speaks_for {
                        notice["speaksFor"] = json!({ "agentId": agent });
                    }
                    if let Some((_, wake)) = wake {
                        notice["wake"] = wake;
                    }
                    if let Some(record) = record {
                        notice["noticeRecord"] = record;
                    }
                    notices.push(notice);
                }
                calls.insert(call_key, Value::Array(notices));
            }
            Ok(json!({ "calls": calls }))
        });
        read.await
            .map_err(|error| ReadError::new("internal", format!("notices read stopped: {error}")))?
    }
}

fn unavailable(error: impl std::fmt::Display) -> ReadError {
    ReadError::new(
        "provider_unavailable",
        format!("notices store unavailable: {error}"),
    )
    .with_detail(json!({ "retryable": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortexkit_test_support::ScratchDir;

    fn opened(dir: &ScratchDir) -> (crate::store::Store, NoticeStore) {
        let descriptor = crate::store::tests::descriptor(dir);
        let main = crate::store::open(&descriptor).unwrap();
        let notices = NoticeStore::open(&descriptor, main.data_root()).unwrap();
        (main, notices)
    }

    fn notice(send_id: &str, text: &str, position: Option<i64>) -> Notice {
        Notice {
            runner: "broca".into(),
            session: "s".into(),
            call_key: "ck".into(),
            send_id: send_id.into(),
            sender: "magic-context".into(),
            text: text.into(),
            delivered_as: TOOL_RESULT.into(),
            speaks_for: None,
            position,
        }
    }

    #[tokio::test]
    async fn page_repairs_failed_notice_writes_and_follows_a_returning_call() {
        let dir = ScratchDir::new("notices-repair");
        let (_main, store) = opened(&dir);
        let store = Arc::new(store);
        let (reporter, worker) = Notices::start(store.clone());
        let mut arrivals = reporter.arrivals();
        let placed = notice("send-1", "kept", Some(0));
        store.file.with_conn_fenced(|tx| tx.execute_batch("CREATE TRIGGER stop_notice BEFORE INSERT ON notices WHEN NEW.send_id='send-1' BEGIN SELECT RAISE(ABORT,'busy'); END")).unwrap();
        reporter.seen(vec![placed.clone()]);
        // A later batch committing proves the worker handled the failed batch.
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut i = 0;
            loop {
                reporter.seen(vec![notice(&format!("marker-{i}"), "marker", None)]);
                if arrivals.try_recv().is_ok() {
                    break;
                }
                i += 1;
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        store
            .file
            .with_conn_fenced(|tx| tx.execute_batch("DROP TRIGGER stop_notice"))
            .unwrap();
        reporter.seen(vec![placed.clone()]);
        drop(reporter);
        worker.await.unwrap();
        assert!(texts(&store).contains(&String::from("kept")));
        let (reporter, worker) = Notices::start(store.clone());
        for session in ["s", "other", "s"] {
            reporter.seen(vec![Notice {
                session: session.into(),
                ..placed.clone()
            }]);
        }
        drop(reporter);
        worker.await.unwrap();
        assert!(texts(&store).contains(&String::from("kept")));
    }

    fn texts(store: &NoticeStore) -> Vec<String> {
        store
            .for_call("broca", "s", "ck")
            .unwrap()
            .into_iter()
            .map(|kept| kept.text)
            .collect()
    }

    /// A notice is kept once per send: seen again it isn't new and keeps its
    /// text. A call's notices come in the order a page listed them, and one
    /// first seen on the live stream takes its place once a page lists it.
    /// Only the call's own session sees them, and they age out.
    #[test]
    fn notices_are_kept_once_and_served_in_page_order() {
        let dir = ScratchDir::new("occipital-notices");
        let (_main, store) = opened(&dir);
        // The first notice is seen only live, then a page lists a later one.
        let live = notice("send-1", "first", None);
        assert_eq!(
            store.keep(std::slice::from_ref(&live), 100).unwrap(),
            [live]
        );
        let later = notice("send-2", "second", Some(1));
        assert_eq!(
            store.keep(std::slice::from_ref(&later), 200).unwrap(),
            [later]
        );
        assert_eq!(texts(&store), ["second", "first"]);
        // A watch must reread the call when the live notice takes its place.
        let page = [
            notice("send-1", "changed", Some(0)),
            notice("send-2", "second", Some(1)),
        ];
        assert_eq!(store.keep(&page, 300).unwrap(), page[..1]);
        assert!(store.keep(&page, 301).unwrap().is_empty());
        assert_eq!(texts(&store), ["first", "second"]);
        assert!(store.for_call("broca", "other", "ck").unwrap().is_empty());
        assert_eq!(store.prune(150).unwrap(), 1);
        assert_eq!(texts(&store), ["second"]);
    }

    /// A live event from a runner older than llm-runner 0.8.28 names no form,
    /// so a turn note seen live is kept as a ride. The page read that lists it
    /// settles the form the runner stored and counts it as new, so the apps
    /// read it again; a later live event can't undo that.
    #[test]
    fn a_page_read_settles_how_a_notice_was_delivered() {
        let dir = ScratchDir::new("occipital-notices-form");
        let (_main, store) = opened(&dir);
        let forms = |store: &NoticeStore| -> Vec<String> {
            store
                .for_call("broca", "s", "ck")
                .unwrap()
                .into_iter()
                .map(|kept| kept.delivered_as)
                .collect()
        };
        let live = notice("send-1", "note", None);
        assert_eq!(
            store.keep(std::slice::from_ref(&live), 100).unwrap().len(),
            1
        );
        assert_eq!(forms(&store), [TOOL_RESULT]);
        let mut read = notice("send-1", "note", Some(0));
        read.delivered_as = "turn_system".into();
        assert_eq!(
            store.keep(std::slice::from_ref(&read), 200).unwrap(),
            [read.clone()]
        );
        assert_eq!(forms(&store), ["turn_system"]);
        // Read again, nothing is new; seen live again, the stored form stands.
        assert!(store
            .keep(std::slice::from_ref(&read), 300)
            .unwrap()
            .is_empty());
        assert!(store.keep(&[live], 400).unwrap().is_empty());
        assert_eq!(forms(&store), ["turn_system"]);
    }

    /// A page's facts are placed per call in the order each entry lists them,
    /// a live event carries none, and a fact missing what an app would show
    /// is skipped.
    #[test]
    fn facts_and_events_become_notices() {
        let entries = [json!({"mid": "m1", "notices": [
            {"part": 0, "call_key": "ck_a", "send_id": "s1", "sender": "magic-context",
             "text": "one", "delivered_as": "tool_result"},
            {"part": 1, "call_key": "ck_b", "send_id": "s2", "sender": "prefrontal-core",
             "text": "two", "delivered_as": "tool_result"},
            {"part": 1, "call_key": "ck_b", "send_id": "s3", "sender": "magic-context",
             "text": "three", "delivered_as": "tool_result"},
            {"part": 1, "call_key": "ck_b", "send_id": "s4", "sender": "magic-context",
             "text": ""}
        ]})];
        let notices = from_entries(&entries, "broca", "s");
        let placed: Vec<_> = notices
            .iter()
            .map(|notice| {
                (
                    notice.call_key.as_str(),
                    notice.text.as_str(),
                    notice.position,
                )
            })
            .collect();
        assert_eq!(
            placed,
            [
                ("ck_a", "one", Some(0)),
                ("ck_b", "two", Some(0)),
                ("ck_b", "three", Some(1))
            ]
        );
        let event = json!({"type": "notice_delivered", "mid": "m1", "part": 2,
            "call_key": "ck_c", "send_id": "s5", "sender": "magic-context", "text": "late"});
        let live = from_event(&event, "broca", "s").unwrap();
        assert_eq!(
            (live.delivered_as.as_str(), live.position, live.speaks_for),
            (TOOL_RESULT, None, None)
        );
        let carried = json!({"type": "notice_delivered", "mid": "m1", "part": 2,
            "call_key": "ck_c", "send_id": "s6", "sender": "prefrontal-core", "text": "hi",
            "speaks_for": {"agent_id": "agent_1"}});
        assert_eq!(
            from_event(&carried, "broca", "s")
                .unwrap()
                .speaks_for
                .as_deref(),
            Some("agent_1")
        );
    }

    /// A version 1 file, from before notices named the agent they speak for,
    /// gains the column and keeps its notices, and a notice kept after names
    /// its agent.
    /// Two modules may choose the same send id, since each picks its own. On
    /// one call, their notices are two notices, each kept and served.
    #[test]
    fn notices_from_two_senders_with_one_send_id_are_both_kept() {
        let dir = ScratchDir::new("occipital-notices-senders");
        let (_main, store) = opened(&dir);
        let mut second = notice("status", "from core", Some(1));
        second.sender = "prefrontal-core".into();
        let first = notice("status", "from magic context", Some(0));
        assert_eq!(
            store.keep(&[first.clone(), second.clone()], 1).unwrap(),
            [first, second]
        );
        assert_eq!(texts(&store), ["from magic context", "from core"]);
    }

    #[test]
    fn a_version_1_file_is_brought_up_to_date_and_keeps_its_notices() {
        let dir = ScratchDir::new("occipital-notices-upgrade");
        let descriptor = crate::store::tests::descriptor(&dir);
        let main = crate::store::open(&descriptor).unwrap();
        {
            let conn = rusqlite::Connection::open(main.data_root().join(FILE)).unwrap();
            conn.execute_batch(NOTICES).unwrap();
            conn.execute(
                "INSERT INTO notices VALUES ('broca', 'ck', 'send-1', 's', 'magic-context',
                 'first', 'tool_result', 0, 1)",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let store = NoticeStore::open(&descriptor, main.data_root()).unwrap();
        let mut carried = notice("send-2", "second", Some(1));
        carried.speaks_for = Some("agent_1".into());
        store.keep(&[carried], 2).unwrap();
        let kept = store.for_call("broca", "s", "ck").unwrap();
        let agents: Vec<_> = kept
            .iter()
            .map(|kept| (kept.text.as_str(), kept.speaks_for.as_deref()))
            .collect();
        assert_eq!(agents, [("first", None), ("second", Some("agent_1"))]);
    }

    /// A notice on a call another runner minted is filed under that runner,
    /// from its fact's `call_carrier`, and read in the session the app asks
    /// about: the session's own runner's notices first, else the one other
    /// runner's. Seen in a new session, it follows its call there.
    #[test]
    fn a_moved_calls_notices_are_read_in_its_session() {
        let fact = json!({"call_key": "ck", "call_carrier": "thalamus-pi", "send_id": "send-1",
            "sender": "magic-context", "text": "moved", "delivered_as": "tool_result"});
        let moved = from_event(&fact, "thalamus-harness", "s").unwrap();
        assert_eq!(moved.runner, "thalamus-pi");
        let dir = ScratchDir::new("occipital-notices-moved");
        let (_main, store) = opened(&dir);
        assert_eq!(
            store.keep(std::slice::from_ref(&moved), 1).unwrap().len(),
            1
        );
        let read = |runner: &str, session: &str| -> Vec<String> {
            store
                .for_call(runner, session, "ck")
                .unwrap()
                .into_iter()
                .map(|kept| kept.text)
                .collect()
        };
        assert_eq!(read("thalamus-harness", "s"), ["moved"]);
        assert_eq!(read("thalamus-pi", "s"), ["moved"]);
        // The session's own runner's notices come before another's.
        let mut own = notice("send-2", "own", Some(0));
        own.runner = "thalamus-harness".into();
        store.keep(&[own], 2).unwrap();
        assert_eq!(read("thalamus-harness", "s"), ["own"]);
        // Two other runners' notices on one key in one session: neither.
        let mut third = notice("send-3", "third", Some(0));
        third.runner = "elsewhere".into();
        store.keep(&[third], 3).unwrap();
        assert!(read("broca", "s").is_empty());
        // Seen again in a new session, it moves there, and is new there.
        let mut followed = moved.clone();
        followed.session = "s2".into();
        assert_eq!(
            store
                .keep(std::slice::from_ref(&followed), 4)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(read("broca", "s2"), ["moved"]);
        // It left session s, where two other runners' notices now share the key.
        assert!(read("thalamus-pi", "s").is_empty());
    }
}
