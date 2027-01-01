//! Wake records (`wake-record-display/v1`, tool-display's §8): what a module
//! that woke an agent says the wake held, such as the peer messages and room
//! posts in prefrontal's inbox bundle, so the apps draw it as chips instead of the
//! prompt text the model received.
//!
//! The waking module writes the record before it sends the wake, through
//! `display.write` with `kind: "wake"`, keyed by its own send id. The sender is
//! the route's attested writer, never a member of the write. A record is kept
//! once per (session, sender, send id) in `notices.db`, never changed, for as
//! long as a notice. Writes and reads never wait on each other, so a record
//! that misses its writer's deadline is simply absent and the row draws its
//! plain card.
//!
//! The chat list asks by message id for the rows it shows, and a notice that
//! rode a tool result gets its send's record beside it. A row names its send only through the runner's read
//! facts (`sender` and `send_id`, llm-runner's `send_ids` group). So every page
//! read reports which send each of its messages came from: remembered at once,
//! so a records read right after the page finds it, and kept in the file, so
//! one after a restart does too. A record in the row's own session is the
//! row's. A row whose history moved here from another session takes the one
//! record its send has in any session, and none when two sessions hold one.

use std::collections::HashMap;
use std::sync::Arc;

use cortexkit_role_llm_runner::outline;
use cortexkit_role_tool_display::{write_outcome, InvalidParams, WakeWrite, WriteReply};
use occipital_app_reader::chat_list::stored::joined_id;
use rusqlite::OptionalExtension;
use serde_json::Value;
use subc_client_rs::HandlerOutcome;
use subc_protocol::{ErrorBody, Principal};

use super::{NoticeStore, Notices};
use crate::app_reader::Guard as _;
use crate::display::store::now_ms;
use cortexkit_store::StoreError;

/// The most messages one read asks about: a page's worth, as for tool records.
pub const MAX_MESSAGES: usize = crate::display::app::MAX_CALLS;

/// `notices.db` version 5. Each wake record, by the session it was sent to,
/// its sender and its send id; `runner` is the destination the writer named,
/// kept as provenance. Each message a page read named the send of, by runner,
/// session and message id.
pub(super) const TABLES: &str = "CREATE TABLE wake_records (
  session TEXT NOT NULL, sender TEXT NOT NULL, send_id TEXT NOT NULL,
  runner TEXT NOT NULL, body BLOB NOT NULL, written_at_ms INTEGER NOT NULL,
  PRIMARY KEY (session, sender, send_id)) WITHOUT ROWID;
CREATE INDEX wake_records_send ON wake_records (sender, send_id);
CREATE INDEX wake_records_age ON wake_records (written_at_ms);
CREATE TABLE sends (
  runner TEXT NOT NULL, session TEXT NOT NULL, mid TEXT NOT NULL,
  sender TEXT NOT NULL, send_id TEXT NOT NULL, seen_at_ms INTEGER NOT NULL,
  PRIMARY KEY (runner, session, mid)) WITHOUT ROWID;
CREATE INDEX sends_age ON sends (seen_at_ms);";

/// The send a stored message came from, as a page read's entry names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub runner: String,
    pub session: String,
    pub mid: String,
    pub sender: String,
    pub send_id: String,
}

/// Where a message is found: the digest of its runner, session and message id
/// ([`sent_key`]).
pub(super) type SentKey = crate::key_digest::KeyDigest;

pub(super) fn sent_key(runner: &str, session: &str, mid: &str) -> SentKey {
    crate::key_digest::key_digest(&[runner, session, mid])
}

/// A message's send: its sender and send id.
pub(super) type SentBy = (String, String);

/// The sends page reads named, by message, each with whether it has been
/// queued for the file.
pub(super) type Remembered = HashMap<SentKey, (SentBy, bool)>;

impl Sent {
    pub(super) fn key(&self) -> SentKey {
        sent_key(&self.runner, &self.session, &self.mid)
    }
}

/// The sends a page read's entries name: each entry with a `sender` and a
/// `send_id` beside its `mid`. Every other entry names none. A message in which a
/// host stored several (`joined_sends`) names the first send itself, and each one
/// under the name its own entry on the chat list has.
pub fn sends_of(entries: &[Value], runner: &str, session: &str) -> Vec<Sent> {
    let text = |entry: &Value, field: &str| {
        entry[field]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let sent = |mid: String, from: &Value| {
        Some(Sent {
            runner: runner.to_owned(),
            session: session.to_owned(),
            mid,
            sender: text(from, "sender")?,
            send_id: text(from, "send_id")?,
        })
    };
    let mut sends = Vec::new();
    for entry in entries {
        let Some(mid) = text(entry, "mid") else {
            continue;
        };
        let joined = entry["joined_sends"].as_array().into_iter().flatten();
        let joined = joined
            .enumerate()
            .filter_map(|(slot, own)| sent(joined_id(&mid, slot), own));
        sends.extend(sent(mid.clone(), entry).into_iter().chain(joined));
    }
    sends
}

impl NoticeStore {
    /// Keep a wake record's canonical `body` for `sender`'s send `send_id` to
    /// `session`, unless it's already kept: the same bytes again are
    /// `already_stored`, different bytes a conflict, as for tool writes. The
    /// outer error is the file's; the inner one is the write's refusal.
    pub fn write_wake(
        &self,
        session: &str,
        sender: &str,
        send_id: &str,
        runner: &str,
        body: &[u8],
        now_ms: i64,
    ) -> Result<Result<WriteReply, ErrorBody>, StoreError> {
        if is_shown(body) {
            self.shown.guard().insert(outline::mark(send_id));
        }
        self.write_once(
            SendTable::Wakes,
            session,
            sender,
            send_id,
            runner,
            body,
            now_ms,
        )
    }

    /// The record for `sender`'s send `send_id`, as the row in `session`
    /// names it: the one kept for that session, else the only one kept for
    /// any session. Two in other sessions name no single send, so none.
    pub fn wake_of(
        &self,
        session: &str,
        sender: &str,
        send_id: &str,
    ) -> Result<Option<Value>, StoreError> {
        Ok(self
            .wake_kept(session, sender, send_id)?
            .map(|(_, record)| record))
    }

    /// [`Self::wake_of`]'s record with the session it was kept for, which is
    /// another session's for a row whose history moved here.
    pub(super) fn wake_kept(
        &self,
        session: &str,
        sender: &str,
        send_id: &str,
    ) -> Result<Option<(String, Value)>, StoreError> {
        let found = self.found_for_send(SendTable::Wakes, session, sender, send_id)?;
        // The body was stored as checked canonical JSON, so it parses.
        Ok(found.and_then(|(kept, body)| Some((kept, serde_json::from_slice(&body).ok()?))))
    }

    /// Keep `body` in `table` for `sender`'s send `send_id` to `session`,
    /// unless it's already kept: the same bytes again are `already_stored`,
    /// different bytes a conflict.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_once(
        &self,
        table: SendTable,
        session: &str,
        sender: &str,
        send_id: &str,
        runner: &str,
        body: &[u8],
        now_ms: i64,
    ) -> Result<Result<WriteReply, ErrorBody>, StoreError> {
        let name = table.name();
        self.file.with_conn_fenced(|tx| {
            let previous: Option<Vec<u8>> = tx
                .query_row(
                    &format!(
                        "SELECT body FROM {name}
                         WHERE session = ?1 AND sender = ?2 AND send_id = ?3"
                    ),
                    rusqlite::params![session, sender, send_id],
                    |row| row.get(0),
                )
                .optional()?;
            let decided = write_outcome(previous.as_deref(), body);
            if matches!(decided, Ok(WriteReply::Stored)) {
                tx.execute(
                    &format!(
                        "INSERT INTO {name} (session, sender, send_id, runner, body, written_at_ms)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
                    ),
                    rusqlite::params![session, sender, send_id, runner, body, now_ms],
                )?;
            }
            Ok(decided)
        })
    }

    /// The body `table` keeps for `sender`'s send `send_id`, as a row in
    /// `session` finds it: the one kept for that session, else the only one
    /// kept for any session, since a row whose history moved here from another
    /// session keeps its send. Two in other sessions name no single send.
    pub(super) fn kept_for_send(
        &self,
        table: SendTable,
        session: &str,
        sender: &str,
        send_id: &str,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self
            .found_for_send(table, session, sender, send_id)?
            .map(|(_, body)| body))
    }

    /// The body `table` keeps for `sender`'s send `send_id` to exactly
    /// `session`, with no fallback to another session.
    pub(super) fn kept_in(
        &self,
        table: SendTable,
        session: &str,
        sender: &str,
        send_id: &str,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        let name = table.name();
        self.file.with_read(|conn| {
            conn.query_row(
                &format!(
                    "SELECT body FROM {name} WHERE session = ?1 AND sender = ?2 AND send_id = ?3"
                ),
                rusqlite::params![session, sender, send_id],
                |row| row.get(0),
            )
            .optional()
        })
    }

    /// [`Self::kept_for_send`]'s body with the session it was kept for.
    fn found_for_send(
        &self,
        table: SendTable,
        session: &str,
        sender: &str,
        send_id: &str,
    ) -> Result<Option<(String, Vec<u8>)>, StoreError> {
        let name = table.name();
        let mut found: Vec<(String, Vec<u8>)> = self.file.with_read(|conn| {
            let mut statement = conn.prepare_cached(&format!(
                "SELECT session, body FROM {name} WHERE sender = ?1 AND send_id = ?2"
            ))?;
            let found = statement
                .query_map(rusqlite::params![sender, send_id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(found)
        })?;
        let position = match found.iter().position(|(kept, _)| kept == session) {
            Some(position) => Some(position),
            None if found.len() == 1 => Some(0),
            None => None,
        };
        Ok(position.map(|position| found.swap_remove(position)))
    }

    /// Keep which send each of `sends` came from. A message's send never
    /// changes, so one kept before stays as it is.
    pub(super) fn keep_sends(&self, sends: &[Sent], now_ms: i64) -> Result<(), StoreError> {
        if sends.is_empty() {
            return Ok(());
        }
        self.file.with_conn_fenced(|tx| {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO sends (runner, session, mid, sender, send_id, seen_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for sent in sends {
                insert.execute(rusqlite::params![
                    sent.runner,
                    sent.session,
                    sent.mid,
                    sent.sender,
                    sent.send_id,
                    now_ms
                ])?;
            }
            Ok(())
        })
    }

    /// The sender and send id a page read named for message `mid`.
    pub(super) fn send_of(
        &self,
        runner: &str,
        session: &str,
        mid: &str,
    ) -> Result<Option<(String, String)>, StoreError> {
        self.file.with_read(|conn| {
            conn.query_row(
                "SELECT sender, send_id FROM sends WHERE runner = ?1 AND session = ?2 AND mid = ?3",
                rusqlite::params![runner, session, mid],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
        })
    }

    /// The message in `runner`'s `session` that `sender`'s send `send_id`
    /// became, once a read has named it. The first of several stored in one has
    /// that message's name and its own; its own is the one the chat list shows.
    fn message_of(
        &self,
        runner: &str,
        session: &str,
        sender: &str,
        send_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.file.with_read(|conn| {
            conn.query_row(
                "SELECT mid FROM sends
                 WHERE runner = ?1 AND session = ?2 AND sender = ?3 AND send_id = ?4
                 ORDER BY length(mid) DESC LIMIT 1",
                rusqlite::params![runner, session, sender, send_id],
                |row| row.get(0),
            )
            .optional()
        })
    }

    /// Drop the wake and notice records written and the sends seen before
    /// `cutoff_ms`, except the notice records of a module whose records are
    /// kept for good (`super::KEPT_MIGRATIONS`), and voice calls. An earlier version
    /// brought those in with an agent's move and didn't name their module. A wake
    /// that points at a kept record stays with it: only it leads there.
    pub(super) fn prune_wakes(&self, cutoff_ms: i64) -> Result<usize, StoreError> {
        self.file.with_conn_fenced(|tx| {
            let records = tx.execute(
                "DELETE FROM wake_records WHERE written_at_ms < ?1
                 AND NOT EXISTS (SELECT 1 FROM notice_records_kept WHERE sender =
                 json_extract(CAST(wake_records.body AS TEXT),'$.notice_record.writer'))",
                [cutoff_ms],
            )? + tx.execute(
                "DELETE FROM notice_records WHERE written_at_ms < ?1
                 AND sender NOT IN (SELECT sender FROM notice_records_kept)
                 AND json_extract(CAST(body AS TEXT),'$.view') IS NOT 'call:1'",
                [cutoff_ms],
            )?;
            let sends = tx.execute("DELETE FROM sends WHERE seen_at_ms < ?1", [cutoff_ms])?;
            Ok(records + sends)
        })
    }
}

/// The two tables that keep a module's record for one of its sends, each row
/// keyed by session, sender and send id.
#[derive(Debug, Clone, Copy)]
pub(super) enum SendTable {
    /// What a wake held.
    Wakes,
    /// A module's own notice, as its notice view draws it
    /// (`super::notice_records`).
    Notices,
}

impl SendTable {
    fn name(self) -> &'static str {
        match self {
            Self::Wakes => "wake_records",
            Self::Notices => "notice_records",
        }
    }
}

/// How many records one look through them takes in, so that it never holds the file
/// for long.
const LEARNED: usize = if cfg!(test) { 50 } else { 5_000 };

/// Whether a wake brought the person's answer to a question, or a voice call.
fn is_shown(body: &[u8]) -> bool {
    let holds = |word: &[u8]| body.windows(word.len()).any(|some| some == word);
    holds(b"\"ask_answer\"") || holds(b"\"voice_call\"")
}

impl NoticeStore {
    /// Finds the sends that the Simple view shows ([`Self::shows`]) in the whole
    /// file. Few are, and only their words say so.
    pub(crate) fn learn_shown(&self) -> Result<(), StoreError> {
        let mut next = Some(Default::default());
        while let Some(last) = next {
            next = self.learn_shown_after(last)?;
        }
        Ok(())
    }

    /// Looks through some records after the one that `last` names, by session,
    /// sender and send. Returns the last of them when more may follow.
    pub(super) fn learn_shown_after(
        &self,
        last: [String; 3],
    ) -> Result<Option<[String; 3]>, StoreError> {
        let (next, shown) = self.file.with_read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT session, sender, send_id, body FROM wake_records
                 WHERE (session, sender, send_id) > (?1, ?2, ?3)
                 ORDER BY session, sender, send_id LIMIT ?4",
            )?;
            let [session, sender, send] = &last;
            let mut rows =
                statement.query(rusqlite::params![session, sender, send, LEARNED as i64])?;
            let (mut count, mut shown, mut next) = (0, Vec::new(), None);
            while let Some(row) = rows.next()? {
                count += 1;
                if row.get_ref(3)?.as_blob().is_ok_and(is_shown) {
                    shown.push(outline::mark(row.get_ref(2)?.as_str()?));
                }
                if count == LEARNED {
                    next = Some([row.get(0)?, row.get(1)?, row.get(2)?]);
                }
            }
            Ok((next, shown))
        })?;
        self.shown.guard().extend(shown);
        Ok(next)
    }

    /// Whether the send with this mark brought the person's answer to a question, or
    /// a voice call.
    pub(crate) fn shows(&self, mark: &str) -> bool {
        self.shown.guard().contains(mark)
    }
}

impl Notices {
    /// The store, once it is known which sends the Simple view shows.
    pub(crate) async fn knows_shown(&self) -> Arc<NoticeStore> {
        let mut learned = self.learned.subscribe();
        // It ends only with this module.
        let _ = learned.wait_for(|learned| *learned).await;
        self.store.clone()
    }

    /// The messages in `runner`'s `session` that `sender`'s sends became, in
    /// the sends' order. `read` are messages just read, whose sends may not be
    /// in the file yet. A send no read has named is left out.
    pub(crate) async fn messages_of(
        &self,
        runner: &str,
        session: &str,
        sender: &str,
        sends: Vec<String>,
        read: &[&str],
    ) -> Vec<String> {
        let mut just_read: HashMap<String, String> = {
            let kept = self
                .sends
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            read.iter()
                .filter_map(|mid| {
                    let ((by, send), _) = kept.get(&sent_key(runner, session, mid))?;
                    (by == sender).then(|| (send.clone(), (*mid).to_owned()))
                })
                .collect()
        };
        let store = self.store.clone();
        let of = [runner, session, sender].map(str::to_owned);
        let found = tokio::task::spawn_blocking(move || {
            let [runner, session, sender] = &of;
            sends
                .iter()
                .filter_map(|send| {
                    just_read.remove(send).or_else(|| {
                        store
                            .message_of(runner, session, sender, send)
                            .ok()
                            .flatten()
                    })
                })
                .collect()
        });
        found.await.unwrap_or_default()
    }

    /// For each of `mids` in `runner`'s `session` whose send has a record, the
    /// record as its writer wrote it, in `messages`. In `notices`, for each
    /// message whose send has a notice record its writer's view serves, as
    /// `serves` tells, or whose wake points at one that qualifies (tool-display
    /// §8.4), the record as the apps read it. A message with neither is left out.
    pub(crate) async fn wake_records(
        &self,
        runner: &str,
        session: &str,
        mids: Vec<String>,
        serves: Option<super::notice_records::ServesView>,
    ) -> Result<Value, occipital_app_reader::source::ReadError> {
        let remembered: HashMap<String, SentBy> = {
            let sends = self
                .sends
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            mids.iter()
                .filter_map(|mid| {
                    sends
                        .get(&sent_key(runner, session, mid))
                        .map(|(send, _)| (mid.clone(), send.clone()))
                })
                .collect()
        };
        let (store, runner, session) = (self.store.clone(), runner.to_owned(), session.to_owned());
        let writers = self.card_writers.guard().clone();
        let read = tokio::task::spawn_blocking(move || {
            let mut awaiting = serde_json::Map::new();
            let mut messages = serde_json::Map::new();
            let mut notices = serde_json::Map::new();
            for mid in mids {
                let send = match remembered.get(&mid) {
                    Some(send) => Some(send.clone()),
                    None => store
                        .send_of(&runner, &session, &mid)
                        .map_err(super::unavailable)?,
                };
                let Some((sender, send_id)) = send else {
                    continue;
                };
                let wake = store
                    .wake_kept(&session, &sender, &send_id)
                    .map_err(super::unavailable)?;
                if let Some(serves) = &serves {
                    if let Some(record) = store
                        .notice_record_for(&session, &sender, &send_id, wake.as_ref(), serves)
                        .map_err(super::unavailable)?
                    {
                        notices.insert(mid.clone(), record);
                    }
                }
                let awaits = writers.contains(&sender)
                    && store
                        .awaits_record(&session, &sender, &send_id, wake.is_some())
                        .map_err(super::unavailable)?;
                if awaits {
                    awaiting.insert(mid.clone(), true.into());
                }
                if let Some((_, record)) = wake {
                    messages.insert(mid, record);
                }
            }
            let mut reply = serde_json::json!({ "messages": messages, "notices": notices });
            if !awaiting.is_empty() {
                reply["awaiting"] = awaiting.into();
            }
            Ok(reply)
        });
        read.await.map_err(|error| {
            occipital_app_reader::source::ReadError::new(
                "internal",
                format!("wake records read stopped: {error}"),
            )
        })?
    }
}

/// Serve one `display.write` with `kind: "wake"`. `writer` is the route's
/// attested opener, `None` before the daemon stamped one. The write is checked
/// whole by the contract (`WakeWrite::check`): a verified writer, ids, the
/// record's kinds and refs, and its 16 KiB and 64-item limits, which are
/// refused rather than cut.
pub async fn write(
    notices: Option<&std::sync::Arc<Notices>>,
    writer: Option<Principal>,
    arguments: &Value,
) -> HandlerOutcome {
    match store(notices, writer, arguments).await {
        Ok(reply) => match serde_json::to_vec(&reply) {
            Ok(bytes) => HandlerOutcome::Response(bytes),
            Err(error) => crate::display::refused(ErrorBody::new("internal", error.to_string())),
        },
        Err(refusal) => crate::display::refused(refusal),
    }
}

/// Store one wake write's `arguments` as `writer`'s, whichever way they
/// arrived: pushed with `display.write`, or read back from the writer with
/// `display.read` after its bus event (`crate::display::pull`).
pub(crate) async fn store(
    notices: Option<&std::sync::Arc<Notices>>,
    writer: Option<Principal>,
    arguments: &Value,
) -> Result<WriteReply, ErrorBody> {
    // Before the notices file is open, or when it couldn't be: the contract's
    // retryable refusal for a server that isn't ready. The writer sends its
    // wake anyway, and the row draws its plain card.
    let Some(notices) = notices else {
        return Err(cortexkit_role_tool_display::not_ready());
    };
    let writer = writer.unwrap_or(Principal::Unverified);
    let sender = sender_of(&writer)?;
    let write: WakeWrite = decode_write(arguments)?;
    let body = write.check(&writer)?;
    let runner = serde_json::to_string(&write.runner).unwrap_or_default();
    let store = notices.store.clone();
    let module = sender.clone();
    let (session, send_id) = (write.session.clone(), write.send_id.clone());
    let stored = tokio::task::spawn_blocking(move || {
        store.write_wake(
            &write.session,
            &module,
            &write.send_id,
            &runner,
            &body,
            now_ms(),
        )
    })
    .await;
    match stored {
        Ok(Ok(result)) => {
            if matches!(result, Ok(WriteReply::Stored)) {
                notices.record_kept(session, sender, send_id);
            }
            result
        }
        Ok(Err(error)) => Err(ErrorBody::new(
            "provider_unavailable",
            format!("notices file unavailable: {error}"),
        )),
        Err(error) => Err(ErrorBody::new("internal", error.to_string())),
    }
}

/// The module a write came from, as the route attests it, or the contract's
/// refusal for any other opener.
pub(super) fn sender_of(writer: &Principal) -> Result<String, ErrorBody> {
    cortexkit_role_tool_display::check_writer(writer)?;
    match writer {
        Principal::Reserved { module_id } => Ok(module_id.clone()),
        // `check_writer` admits only reserved writers. Should it admit another
        // kind, that writer still names no module to key its record by.
        _ => Err(ErrorBody::new(
            cortexkit_role_tool_display::DISPLAY_WRITER_UNVERIFIED,
            "a record's writer must be a module",
        )),
    }
}

/// Decode a wake or notice write, whose envelopes share their members. The
/// contract's types take no other member, so a `sender` claimed in the payload
/// is refused, as the sender comes only from the route. A refusal names the
/// first member that's missing, unknown or malformed, as `invalid_params`
/// requires.
pub(super) fn decode_write<T: serde::de::DeserializeOwned>(
    arguments: &Value,
) -> Result<T, ErrorBody> {
    if let Ok(write) = serde_json::from_value::<T>(arguments.clone()) {
        return Ok(write);
    }
    const MEMBERS: [&str; 5] = ["kind", "runner", "session", "send_id", "body"];
    let field = arguments
        .as_object()
        .and_then(|members| {
            MEMBERS
                .into_iter()
                .find(|member| !members.contains_key(*member))
                .map(str::to_owned)
                .or_else(|| {
                    members
                        .keys()
                        .find(|member| !MEMBERS.contains(&member.as_str()))
                        .cloned()
                })
        })
        .unwrap_or_else(|| "body".to_owned());
    Err(InvalidParams::new(field).refusal())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortexkit_test_support::ScratchDir;
    use serde_json::json;
    use std::sync::Arc;

    /// The contract's own wake vectors, packaged with tool-display.
    fn vectors() -> Value {
        let (_, text) = cortexkit_role_tool_display::vectors::FILES
            .iter()
            .find(|(name, _)| *name == "wakes.json")
            .unwrap();
        serde_json::from_str(text).unwrap()
    }

    fn started(dir: &ScratchDir) -> (crate::store::Store, Arc<Notices>) {
        let descriptor = crate::store::tests::descriptor(dir);
        let main = crate::store::open(&descriptor).unwrap();
        let file = Arc::new(NoticeStore::open(&descriptor, main.data_root()).unwrap());
        let (notices, _task) = Notices::start(file);
        (main, notices)
    }

    fn writer(module: &str) -> Option<Principal> {
        Some(Principal::Reserved {
            module_id: module.into(),
        })
    }

    /// The reply's body, or its error code.
    fn answer(outcome: HandlerOutcome) -> Result<Value, String> {
        match outcome {
            HandlerOutcome::Response(bytes) => Ok(serde_json::from_slice(&bytes).unwrap()),
            HandlerOutcome::Error { code, .. } | HandlerOutcome::ErrorWithDetail { code, .. } => {
                Err(code)
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    /// Which wakes the Simple view shows is known for new ones, and after a start
    /// for those of before.
    #[tokio::test]
    async fn the_wakes_with_answers_are_known_after_a_start() {
        let dir = ScratchDir::new("occipital-wake-shown");
        let (_main, notices) = started(&dir);
        let store = notices.knows_shown().await;
        let many = 2 * LEARNED + 7;
        for at in 0..many {
            let kind = if at % 10 == 3 { "ask_answer" } else { "peer" };
            let body = json!({"items": [{"kind": kind}]}).to_string();
            let (session, send) = (format!("ses_{}", at % 9), format!("send_{at}"));
            let kept = store.write_wake(&session, "prefrontal", &send, "broca", body.as_bytes(), 1);
            assert!(kept.unwrap().is_ok());
        }
        let check = || {
            for at in 0..many {
                let mark = outline::mark(&format!("send_{at}"));
                assert_eq!(store.shows(&mark), at % 10 == 3, "{at}");
            }
        };
        check();
        store.shown.guard().clear();
        store.learn_shown().unwrap();
        check();
    }

    /// Each of the contract's writes is stored once, the same bytes again are
    /// already stored, and different bytes at the same send are a conflict.
    /// The record read back is the body as written.
    #[tokio::test]
    async fn the_contract_writes_are_stored_once_and_served_as_written() {
        let dir = ScratchDir::new("occipital-wake-writes");
        let (_main, notices) = started(&dir);
        for case in vectors()["writes"].as_array().unwrap() {
            let write = &case["write"];
            let tag = &case["tag"];
            for expected in ["stored", "already_stored"] {
                let reply = answer(write_one(&notices, "wake-writer", write).await);
                assert_eq!(reply, Ok(json!({"result": expected})), "{tag}");
            }
            let kept = notices
                .store
                .wake_of(
                    write["session"].as_str().unwrap(),
                    "wake-writer",
                    write["send_id"].as_str().unwrap(),
                )
                .unwrap();
            assert_eq!(kept.as_ref(), Some(&write["body"]), "{tag}");
        }
        let mut changed = vectors()["writes"][0]["write"].clone();
        changed["body"]["items"][0]["excerpt"] = json!("Different words.");
        assert_eq!(
            answer(write_one(&notices, "wake-writer", &changed).await),
            Err("display_write_conflict".into())
        );
    }

    /// Prefrontal's wake records with each item's `refs.subject` (wake records
    /// v1.1: one line naming the room, work, campaign, flow or question the
    /// item is about), copied unchanged with their checksums into
    /// `tests/data/prefrontal-wake-records-v1.1/`. Each is stored and served as
    /// written, the subject with it, and the notice without one has none.
    #[tokio::test]
    async fn prefrontal_wake_records_keep_their_subjects() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/prefrontal-wake-records-v1.1");
        let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
        let digest = |bytes: &[u8]| -> String {
            use sha2::Digest;
            format!("{:x}", sha2::Sha256::digest(bytes))
        };
        assert!(digest(&sums).starts_with("70a6f5b67e5123c8"));
        let sums = String::from_utf8(sums).unwrap();
        assert_eq!(sums.lines().count(), 9);
        let dir = ScratchDir::new("occipital-wake-subjects");
        let (_main, notices) = started(&dir);
        for line in sums.lines() {
            let (expected, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(root.join(name)).unwrap();
            assert_eq!(digest(&bytes), expected, "{name}");
            let case: Value = serde_json::from_slice(&bytes).unwrap();
            let write = &case["write"];
            let reply = answer(write_one(&notices, "prefrontal", write).await);
            assert_eq!(reply, Ok(json!({"result": "stored"})), "{name}");
            let kept = notices
                .store
                .wake_of(
                    write["session"].as_str().unwrap(),
                    "prefrontal",
                    write["send_id"].as_str().unwrap(),
                )
                .unwrap()
                .unwrap();
            assert_eq!(kept, write["body"], "{name}");
            let subject = &kept["items"][0]["refs"]["subject"];
            if name == "notice_without_subject.json" {
                assert!(subject.is_null(), "{name}");
            } else {
                assert!(subject.as_str().is_some_and(|s| !s.is_empty()), "{name}");
            }
        }
    }

    async fn write_one(notices: &Arc<Notices>, sender: &str, write: &Value) -> HandlerOutcome {
        super::write(Some(notices), writer(sender), write).await
    }

    /// A wake record a module announces on the bus and serves with
    /// `display.read` is kept with the notices, as the same write pushed is,
    /// under the module the read went to.
    #[tokio::test]
    async fn a_pulled_wake_write_is_kept_with_the_notices() {
        use crate::display::pull::{pull, Providers, Pulled, Sink};
        struct Serves(Value);
        #[async_trait::async_trait]
        impl Providers for Serves {
            async fn standing(&self, _: &str) -> Result<crate::display::pull::Standing, String> {
                Ok(crate::display::pull::Standing::Verified)
            }
            async fn read(
                &self,
                _: &str,
                _: &str,
            ) -> Result<Value, crate::display::daemon::CallFailure> {
                Ok(self.0.clone())
            }
        }
        let dir = ScratchDir::new("occipital-pulled-wake");
        let (_main, notices) = started(&dir);
        let write = vectors()["writes"][0]["write"].clone();
        assert_eq!(write["kind"], "wake");
        // No display store: a wake must not need one.
        let sink = Sink {
            state: None,
            views: None,
            hints: None,
            notices: Some(notices.clone()),
        };
        let provider = Serves(write.clone());
        assert_eq!(
            pull(&provider, &sink, "wake-writer", "rec-1").await,
            Pulled::Stored
        );
        assert_eq!(
            pull(&provider, &sink, "wake-writer", "rec-1").await,
            Pulled::Stored
        );
        let kept = notices
            .store
            .wake_of(
                write["session"].as_str().unwrap(),
                "wake-writer",
                write["send_id"].as_str().unwrap(),
            )
            .unwrap();
        assert_eq!(kept.as_ref(), Some(&write["body"]));
    }

    /// Each of the contract's refusals is refused with its code, and nothing
    /// is kept for it.
    #[tokio::test]
    async fn the_contract_refusals_are_refused_with_their_codes() {
        let dir = ScratchDir::new("occipital-wake-refusals");
        let (_main, notices) = started(&dir);
        for case in vectors()["refusals"].as_array().unwrap() {
            let principal: Principal = serde_json::from_value(case["writer"].clone()).unwrap();
            let reply = answer(super::write(Some(&notices), Some(principal), &case["write"]).await);
            assert_eq!(
                reply,
                Err(case["code"].as_str().unwrap().into()),
                "{}",
                case["tag"]
            );
            let write = &case["write"];
            let kept = notices
                .store
                .wake_of(
                    write["session"].as_str().unwrap(),
                    "wake-writer",
                    write["send_id"].as_str().unwrap(),
                )
                .unwrap();
            assert!(kept.is_none(), "{}", case["tag"]);
        }
    }

    /// A peer message's id is opaque (tool-display 0.1.7): prefrontal delivers room
    /// invites, removals and probe messages under ids like `room-invite-<hex>`,
    /// not only `pm_…`, and those wakes are stored like any other. An id that
    /// breaks the opaque-field rule (empty, or with a space) is still refused.
    #[tokio::test]
    async fn a_peer_message_wake_takes_any_opaque_id() {
        let dir = ScratchDir::new("occipital-wake-peer-ids");
        let (_main, notices) = started(&dir);
        let base = vectors()["writes"][0]["write"].clone();
        assert_eq!(base["body"]["items"][0]["kind"], "peer_message");
        for (index, id) in [
            "room-invite-9f3c2a1b",
            "room-removal-4d5e6f70",
            "scenario-peer:s10",
            "ad_0a1b2c3d",
        ]
        .into_iter()
        .enumerate()
        {
            let mut write = base.clone();
            write["send_id"] = json!(format!("send-opaque-{index}"));
            write["body"]["items"][0]["refs"]["id"] = json!(id);
            assert_eq!(
                answer(write_one(&notices, "wake-writer", &write).await),
                Ok(json!({"result": "stored"})),
                "{id}"
            );
        }
        for (index, id) in ["", "room invite"].into_iter().enumerate() {
            let mut write = base.clone();
            write["send_id"] = json!(format!("send-bad-{index}"));
            write["body"]["items"][0]["refs"]["id"] = json!(id);
            assert!(
                answer(write_one(&notices, "wake-writer", &write).await).is_err(),
                "{id:?}"
            );
        }
    }

    /// The sender comes only from the route: a write naming one is refused,
    /// naming the member; so is one before the daemon stamped a writer, and
    /// one before the file is open.
    #[tokio::test]
    async fn a_write_claiming_its_sender_or_without_a_writer_is_refused() {
        let dir = ScratchDir::new("occipital-wake-sender");
        let (_main, notices) = started(&dir);
        let mut claimed = vectors()["writes"][0]["write"].clone();
        claimed["sender"] = json!("prefrontal-core");
        match super::write(Some(&notices), writer("wake-writer"), &claimed).await {
            HandlerOutcome::ErrorWithDetail { code, detail, .. } => {
                assert_eq!(code, "invalid_params");
                assert_eq!(detail["field"], "sender");
            }
            other => panic!("{other:?}"),
        }
        let write = &vectors()["writes"][0]["write"];
        assert_eq!(
            answer(super::write(Some(&notices), None, write).await),
            Err("display_writer_unverified".into())
        );
        assert_eq!(
            answer(super::write(None, writer("wake-writer"), write).await),
            Err(cortexkit_role_tool_display::not_ready().code)
        );
    }

    /// The contract's lookups: a record in the row's session is the row's; a
    /// moved row takes the only record its send has; two sessions holding one
    /// name no record; another module's record with the same send id is never
    /// the row's.
    #[test]
    fn the_contract_lookups_find_the_rows_record() {
        for case in vectors()["lookups"].as_array().unwrap() {
            let dir = ScratchDir::new("occipital-wake-lookups");
            let descriptor = crate::store::tests::descriptor(&dir);
            let main = crate::store::open(&descriptor).unwrap();
            let store = NoticeStore::open(&descriptor, main.data_root()).unwrap();
            for record in case["records"].as_array().unwrap() {
                let session = record["session"].as_str().unwrap();
                // Each record says which session it was written for.
                let body = serde_json::to_vec(
                    &json!({"items": [], "omittedItems": 0, "session": session}),
                )
                .unwrap();
                store
                    .write_wake(
                        session,
                        record["sender"].as_str().unwrap(),
                        record["send_id"].as_str().unwrap(),
                        "{}",
                        &body,
                        1,
                    )
                    .unwrap()
                    .unwrap();
            }
            let row = &case["row"];
            let found = store
                .wake_of(
                    row["session"].as_str().unwrap(),
                    row["sender"].as_str().unwrap(),
                    row["send_id"].as_str().unwrap(),
                )
                .unwrap();
            assert_eq!(
                found.map(|record| record["session"].clone()),
                Some(case["matched_session"].clone()).filter(|session| !session.is_null()),
                "{}",
                case["tag"]
            );
        }
    }

    /// A page read's entries name their sends. A records read right after
    /// finds the record through what was remembered, and one from a fresh
    /// start of the file finds it through what was kept. A message whose send
    /// has no record, and one from no module send, are left out.
    #[tokio::test]
    async fn a_page_reads_sends_find_their_records_now_and_after_a_restart() {
        let dir = ScratchDir::new("occipital-wake-sends");
        let descriptor = crate::store::tests::descriptor(&dir);
        let main = crate::store::open(&descriptor).unwrap();
        let file = Arc::new(NoticeStore::open(&descriptor, main.data_root()).unwrap());
        let (notices, task) = Notices::start(file.clone());
        let write = vectors()["writes"][0]["write"].clone();
        assert!(matches!(
            write_one(&notices, "prefrontal-core", &write).await,
            HandlerOutcome::Response(_)
        ));
        let entries = [
            json!({"mid": "m1", "sender": "prefrontal-core", "send_id": "send-example"}),
            json!({"mid": "m2", "sender": "prefrontal-core", "send_id": "send-unrecorded"}),
            json!({"mid": "m3"}),
        ];
        let sends = sends_of(&entries, "runner", "session-example");
        assert_eq!(sends.len(), 2);
        notices.sent(sends);
        let mids = ["m1", "m2", "m3"].map(str::to_owned).to_vec();
        let expected = json!({"messages": {"m1": write["body"]}, "notices": {}});
        let read = notices
            .wake_records("runner", "session-example", mids.clone(), None)
            .await
            .unwrap();
        assert_eq!(read, expected);

        for _ in 0..1_000 {
            if file
                .send_of("runner", "session-example", "m1")
                .unwrap()
                .is_some()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        task.abort();
        let (restarted, _task) = Notices::start(file);
        let read = restarted
            .wake_records("runner", "session-example", mids, None)
            .await
            .unwrap();
        assert_eq!(read, expected);
    }

    /// A riding notice's read carries its send's record as `wake`.
    #[tokio::test]
    async fn a_riding_notice_carries_its_sends_record() {
        let dir = ScratchDir::new("occipital-wake-riding");
        let (_main, notices) = started(&dir);
        let case = vectors()["writes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["tag"] == "keyed_riding_notice")
            .unwrap()
            .clone();
        let write = &case["write"];
        assert!(matches!(
            write_one(&notices, "prefrontal-core", write).await,
            HandlerOutcome::Response(_)
        ));
        let entry = json!({"mid": "m1", "notices": [{"part": 0, "call_key": "ck_one",
            "send_id": case["notice"]["send_id"], "sender": "prefrontal-core",
            "text": "Work updated.", "delivered_as": "tool_result"}]});
        let session = write["session"].as_str().unwrap();
        // Kept now: the notices task drops old notices when it starts, and one
        // dated far in the past could go before the read.
        notices
            .store
            .keep(
                &crate::notices::from_entries(&[entry], "runner", session),
                now_ms(),
            )
            .unwrap();
        let read = notices
            .of_calls("runner", session, vec!["ck_one".into()], None)
            .await
            .unwrap();
        assert_eq!(read["calls"]["ck_one"][0]["wake"], write["body"]);
    }

    /// What was said on a call stays however old it is, once an app has read a
    /// chat while the module that fronts calls was there, and after a restart.
    #[tokio::test]
    async fn a_voice_modules_notice_records_are_never_dropped_for_their_age() {
        let dir = ScratchDir::new("occipital-kept-records");
        let descriptor = crate::store::tests::descriptor(&dir);
        let main = crate::store::open(&descriptor).unwrap();
        let store = Arc::new(NoticeStore::open(&descriptor, main.data_root()).unwrap());
        let (notices, task) = Notices::start(store.clone());
        notices.keep_records_of(&["voice".to_owned()].into());
        let marked = || {
            store.file.with_conn(|conn| {
                conn.query_row("SELECT count(*) FROM notice_records_kept", [], |row| {
                    row.get::<_, i64>(0)
                })
            })
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while marked().unwrap() == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the module is marked in the file");
        drop(notices.knows_shown().await);
        drop(notices);
        task.await.unwrap();
        drop(store);

        let store = NoticeStore::open(&descriptor, main.data_root()).unwrap();
        for (table, sender) in [
            (SendTable::Notices, "voice"),
            (SendTable::Notices, "shells"),
            (SendTable::Wakes, "voice"),
        ] {
            store
                .write_once(table, "s", sender, "old", "{}", b"{}", 10)
                .unwrap()
                .unwrap();
        }
        // Agent Coordination hands over a call for the voice module, and a
        // command's end for the other.
        for (sender, writer) in [("call", "voice"), ("command", "shells")] {
            let body = json!({"notice_record": {"writer": writer, "id": "old"}}).to_string();
            store
                .write_once(
                    SendTable::Wakes,
                    "s",
                    sender,
                    "old",
                    "{}",
                    body.as_bytes(),
                    10,
                )
                .unwrap()
                .unwrap();
        }
        store.prune(20).unwrap();
        let there = |table, sender| store.kept_in(table, "s", sender, "old").unwrap().is_some();
        assert!(there(SendTable::Wakes, "call"));
        assert!(!there(SendTable::Wakes, "command"));
        assert!(there(SendTable::Notices, "voice"));
        assert!(!there(SendTable::Notices, "shells"));
        assert!(!there(SendTable::Wakes, "voice"));
    }

    /// Records and sends go with the notices once they're as old as a tool
    /// display record.
    #[test]
    fn old_records_and_sends_are_dropped() {
        let dir = ScratchDir::new("occipital-wake-prune");
        let descriptor = crate::store::tests::descriptor(&dir);
        let main = crate::store::open(&descriptor).unwrap();
        let store = NoticeStore::open(&descriptor, main.data_root()).unwrap();
        store
            .write_wake("s", "core", "old", "{}", b"{\"items\":[]}", 10)
            .unwrap()
            .unwrap();
        store
            .write_wake("s", "core", "new", "{}", b"{\"items\":[]}", 30)
            .unwrap()
            .unwrap();
        let sent = |mid: &str| Sent {
            runner: "r".into(),
            session: "s".into(),
            mid: mid.into(),
            sender: "core".into(),
            send_id: mid.into(),
        };
        store.keep_sends(&[sent("old")], 10).unwrap();
        store.keep_sends(&[sent("new")], 30).unwrap();
        assert_eq!(store.prune(20).unwrap(), 2);
        assert!(store.wake_of("s", "core", "old").unwrap().is_none());
        assert!(store.wake_of("s", "core", "new").unwrap().is_some());
        assert!(store.send_of("r", "s", "old").unwrap().is_none());
        assert!(store.send_of("r", "s", "new").unwrap().is_some());
    }
}
