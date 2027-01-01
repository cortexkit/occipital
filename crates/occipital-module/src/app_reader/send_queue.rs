//! The apps' sends that a runner accepted but whose message isn't stored yet, those
//! that ended without being delivered, and those the runner can't confirm, so the
//! apps can show "waiting to reach <agent>", "didn't reach <agent>" or "may not
//! have arrived" instead of a delivered tick.
//!
//! A row is written when a send is accepted and not already delivered. A follower
//! asks the runner (`session.send_status`) until the send settles: delivered removes the row,
//! any undelivered end keeps it as `unsent` with the runner's reason, and a send the
//! runner handed on but can't confirm (`delivered.as: unknown`) keeps it as
//! `unknown`. No row goes by its age: a queued send is the runner's, and the follower
//! settles it however long that takes, and of one that wasn't delivered nobody else
//! tells the person, who may not open the chat for months. It leaves when they take
//! it back or send the same message again.
//!
//! It is its own namespace, not a change to `harness_app_send`, so a build without
//! it can still open the store after a rollback. For the same reason the code a
//! queued send's run ended with lives in a namespace of its own,
//! `harness_app_send_wait`, beside the row it explains.
//!
//! What a queued send waits on, when the runner names it (`send_awaits`, such
//! as a runner restarting), is kept in memory only. It changes while the send
//! waits, and the follower asks the runner again within seconds of a restart,
//! so a store table would add a rollback step for nothing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::Guard as _;

use cortexkit_store::{Migration, SqliteStore};
use rusqlite::params;
use serde_json::{json, Value};

/// The chain `--migration-chains` reports, so the deploy check sees this table.
pub(crate) const NAMESPACE: &str = "harness_app_send_queue";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE harness_app_send_queue (
    session TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    harness TEXT,
    send_id TEXT NOT NULL,
    accepted_at INTEGER NOT NULL,
    steer_until INTEGER,
    state TEXT NOT NULL,
    reason TEXT,
    ended_at INTEGER,
    PRIMARY KEY (session, client_message_id)
);
CREATE INDEX harness_app_send_queue_ended ON harness_app_send_queue(ended_at) WHERE ended_at IS NOT NULL;",
}];

/// The chain for the code an unsent send's run ended with ([`EndedRun`]).
pub(crate) const WAIT_NAMESPACE: &str = "harness_app_send_wait";
pub(crate) const WAIT_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        statements: "
CREATE TABLE harness_app_send_wait (
    session TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    runner_code TEXT NOT NULL,
    retry_after_ms INTEGER,
    PRIMARY KEY (session, client_message_id)
);",
    },
    // The named cause of a host's refusal (runner contract 0.8.58).
    Migration {
        version: 2,
        statements: "ALTER TABLE harness_app_send_wait ADD COLUMN cause TEXT;",
    },
];

/// A folder that could not be opened here is not a folder on another computer.
/// Keep it apart from the rows in the move stream. The trigger removes it
/// with the refusal even if an older program deletes the row after an undo.
pub(crate) const PATH_NAMESPACE: &str = "harness_app_send_wait_local_path";
pub(crate) const PATH_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "CREATE TABLE harness_app_send_wait_local_path (
        session TEXT NOT NULL, client_message_id TEXT NOT NULL, path TEXT NOT NULL,
        PRIMARY KEY(session, client_message_id)
    ) WITHOUT ROWID;
    CREATE TRIGGER forget_local_path AFTER DELETE ON harness_app_send_wait BEGIN
        DELETE FROM harness_app_send_wait_local_path WHERE session=OLD.session AND client_message_id=OLD.client_message_id;
    END;
    CREATE TRIGGER move_local_path AFTER UPDATE OF session ON harness_app_send_wait BEGIN
        UPDATE harness_app_send_wait_local_path SET session=NEW.session WHERE session=OLD.session AND client_message_id=OLD.client_message_id;
    END;",
}];

/// A reset describes the accounts on the computer that refused the send.
/// Older programs can ignore this table and still retire the snapshot with
/// its refusal. Switching the chat to a different harness on this computer
/// changes its session ID, so `move_pool_reset` updates that ID here too.
pub(crate) const RESET_NAMESPACE: &str = "harness_app_send_pool_reset";
pub(crate) const RESET_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "CREATE TABLE harness_app_send_pool_reset (
        session TEXT NOT NULL, client_message_id TEXT NOT NULL, snapshot TEXT NOT NULL,
        PRIMARY KEY(session, client_message_id)
    ) WITHOUT ROWID;
    CREATE TRIGGER forget_pool_reset AFTER DELETE ON harness_app_send_wait BEGIN
        DELETE FROM harness_app_send_pool_reset WHERE session=OLD.session AND client_message_id=OLD.client_message_id;
    END;
    CREATE TRIGGER move_pool_reset AFTER UPDATE OF session ON harness_app_send_wait BEGIN
        UPDATE harness_app_send_pool_reset SET session=NEW.session WHERE session=OLD.session AND client_message_id=OLD.client_message_id;
    END;",
}];

/// At most this many entries come with `session.details`, the newest ones, oldest
/// first; the reply says when more exist. The chat list has every one as an entry.
pub const LIST_CAP: usize = 20;

pub const QUEUED: &str = "queued";
pub const UNSENT: &str = "unsent";
/// The runner can't confirm the send ran, and never sends it again; sending the
/// words again could run them twice, so the apps offer no resend.
pub const UNKNOWN: &str = "unknown";

/// A send the follower still watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    pub session: String,
    pub client_message_id: String,
    pub harness: Option<String>,
    pub send_id: String,
    pub accepted_at: i64,
    /// A worker steer's expiry, kept with the queue row when the session moves.
    pub steer_until: Option<i64>,
}

/// A message in the list, for the person to take back.
#[derive(Debug, Clone)]
pub(super) struct Listed {
    /// It waits; otherwise it ended undelivered or unknown.
    pub waits: bool,
    pub send_id: String,
    pub harness: Option<String>,
    /// Since when it is kept to be resent, if it is (`super::send_retry`).
    pub kept_at: Option<i64>,
}

/// The run that would have carried a queued send ended in an error the runner
/// contract names, such as an account wait, or the runner refused for good a
/// send this module had kept for it. The apps show it on the unsent entry
/// as `runnerCode`, and for an account wait `retryAfterMs`: how long after the
/// entry's `endedAtMs` the same words may go again, as a new send under a new
/// `clientMessageId` (the runner answers the old send id with its record forever).
/// `cause` names why, when the host refused the send for good (`host_refused`)
/// or the refusal named one, so the apps can say what to change before sending
/// the words again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedRun {
    pub pool_reset: Option<Value>,
    pub runner_code: String,
    pub retry_after_ms: Option<i64>,
    pub cause: Option<String>,
    pub path: Option<String>,
}

/// What a session's kept sends wait for, for as long as it takes: the person, or
/// something that the person or an account ends.
pub(super) struct Hold {
    pub party: &'static str,
    pub reason: &'static str,
    pub cause: Option<String>,
    pub path: Option<String>,
    /// Since when, or `None` for since it was noted first.
    pub since: Option<i64>,
}

/// How a followed send ended, for its entry on the apps' list.
pub(super) enum End {
    /// Its message is in a step or a turn: the entry leaves the list.
    Delivered,
    /// The runner ended it undelivered: listed `unsent` with this reason.
    Unsent(String),
    /// It may or may not have run: listed `unknown`, so the apps can say it may
    /// not have arrived. Sending the words again could run them twice, so only
    /// the person decides that.
    Unconfirmed,
}

/// The store, and what each queued send waits on by `(session,
/// client_message_id)`, in the apps' spelling.
pub struct SendQueue(Arc<SqliteStore>, Mutex<HashMap<(String, String), Value>>);

impl SendQueue {
    pub fn open(store: Arc<SqliteStore>) -> Result<Arc<Self>, crate::Error> {
        if store.migrate(NAMESPACE, MIGRATIONS)?.store_ahead() {
            return Err("harness_app_send_queue_schema_ahead".into());
        }
        if store
            .migrate(WAIT_NAMESPACE, WAIT_MIGRATIONS)?
            .store_ahead()
        {
            return Err("harness_app_send_wait_schema_ahead".into());
        }
        if store
            .migrate(PATH_NAMESPACE, PATH_MIGRATIONS)?
            .store_ahead()
        {
            return Err("harness_app_send_wait_local_path_schema_ahead".into());
        }
        if store
            .migrate(RESET_NAMESPACE, RESET_MIGRATIONS)?
            .store_ahead()
        {
            return Err("harness_app_send_pool_reset_schema_ahead".into());
        }
        if store
            .migrate(super::send_retry::NAMESPACE, super::send_retry::MIGRATIONS)?
            .store_ahead()
        {
            return Err("harness_app_send_retry_schema_ahead".into());
        }
        Ok(Arc::new(Self(store, Mutex::default())))
    }

    /// Note what the runner says a queued send waits on: the runner's
    /// `send_awaits` from its latest answer for the send, `None` when that
    /// answer named none or the send has settled. True when the apps' list
    /// changes with it.
    pub(super) fn note_awaits(
        &self,
        session: &str,
        id: &str,
        awaits: Option<&cortexkit_role_llm_runner::awaits::RunAwaits>,
    ) -> bool {
        self.note_wait(
            session,
            id,
            awaits.map(occipital_app_reader::source::awaits_value),
        )
    }

    /// As [`Self::note_awaits`], with the wait as the apps read it.
    fn note_wait(&self, session: &str, id: &str, wait: Option<Value>) -> bool {
        let key = (session.to_owned(), id.to_owned());
        let mut held = self.1.guard();
        match wait {
            Some(value) => held.insert(key, value.clone()).as_ref() != Some(&value),
            None => held.remove(&key).is_some(),
        }
    }

    /// Note that the session's kept sends wait for what `hold` says. While they do,
    /// their time doesn't run out. True when the apps' list changes.
    pub(super) fn note_hold(
        &self,
        session: &str,
        hold: &Hold,
        now: i64,
    ) -> Result<bool, crate::Error> {
        let mut changed =
            (self.0).with_conn_fenced(|tx| super::send_retry::extend(tx, session, now))?;
        let names = (self.0).with_read(|conn| super::send_retry::names(conn, session))?;
        let since = |id: &str| {
            let held = self.1.guard();
            let noted = held.get(&(session.to_owned(), id.to_owned()));
            let same = noted.filter(|wait| wait["reason"] == hold.reason);
            same.and_then(|wait| wait["sinceMs"].as_i64())
        };
        for id in names {
            let since = hold.since.or_else(|| since(&id)).unwrap_or(now);
            let mut wait = json!({"party": hold.party, "reason": hold.reason, "sinceMs": since});
            for (name, value) in [("cause", &hold.cause), ("path", &hold.path)] {
                if let Some(value) = value {
                    wait[name] = json!(value);
                }
            }
            changed |= self.note_wait(session, &id, Some(wait));
        }
        Ok(changed)
    }

    /// The session's kept sends wait only for their runner now, so their time runs
    /// again. True when the apps' list changes.
    pub(super) fn limit_again(&self, session: &str, now: i64) -> Result<bool, crate::Error> {
        Ok((self.0).with_conn_fenced(|tx| super::send_retry::shorten(tx, session, now))?)
    }

    /// The files that the session's kept sends name, by their upload ids.
    pub(super) fn kept_files(&self, session: &str) -> Result<Vec<String>, crate::Error> {
        let asked = (self.0).with_read(|conn| super::send_retry::asked(conn, session))?;
        let parsed = asked.iter().filter_map(|asked| {
            occipital_app_reader::send::SendRequest::parse(super::send_retry::request(asked)).ok()
        });
        Ok(parsed
            .flat_map(|request| request.attachments().to_vec())
            .collect())
    }

    /// The session's kept sends no longer wait for what [`Self::note_hold`] noted,
    /// where `over` says so of its reason. True when the apps' list changes.
    pub(super) fn end_hold(
        &self,
        session: &str,
        over: impl Fn(&str) -> bool,
    ) -> Result<bool, crate::Error> {
        let names = (self.0).with_read(|conn| super::send_retry::names(conn, session))?;
        let mut held = self.1.guard();
        let mut changed = false;
        for id in names {
            let key = (session.to_owned(), id);
            let reason = held.get(&key).and_then(|wait| wait["reason"].as_str());
            if reason.is_some_and(&over) {
                changed |= held.remove(&key).is_some();
            }
        }
        Ok(changed)
    }

    /// The session's first kept send, in the order the app sent them.
    pub(super) fn first_kept(
        &self,
        session: &str,
    ) -> Result<Option<super::send_retry::Kept>, crate::Error> {
        Ok(self
            .0
            .with_read(|conn| super::send_retry::first(conn, session))?)
    }

    /// Every session with a kept send, for resuming them after a restart.
    pub(super) fn kept_sessions(&self) -> Result<Vec<String>, crate::Error> {
        Ok(self.0.with_read(super::send_retry::sessions)?)
    }

    /// Whether this message is kept to be resent.
    pub(super) fn is_kept(&self, session: &str, id: &str) -> Result<bool, crate::Error> {
        Ok(self
            .0
            .with_read(|conn| super::send_retry::kept(conn, session, id))?)
    }

    pub(super) fn insert(
        tx: &rusqlite::Transaction<'_>,
        entry: &Queued,
        unknown: bool,
    ) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO harness_app_send_queue(session,client_message_id,harness,send_id,accepted_at,steer_until,state,ended_at) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(session,client_message_id) DO NOTHING",
            params![entry.session, entry.client_message_id, entry.harness, entry.send_id, entry.accepted_at, entry.steer_until, if unknown { UNKNOWN } else { QUEUED }, unknown.then_some(entry.accepted_at)],
        )?;
        Ok(())
    }

    /// The session's messages that ended undelivered and have the same words and files
    /// as the message `id`: what the person now sent again.
    pub(super) fn sent_before(
        tx: &rusqlite::Transaction<'_>,
        session: &str,
        id: &str,
    ) -> rusqlite::Result<Vec<String>> {
        tx.prepare(
            "SELECT q.client_message_id FROM harness_app_send_words w \
             JOIN harness_app_send_words o ON o.session=w.session AND o.text=w.text \
             AND (SELECT json_group_array(value->>'$.sha256') FROM json_each(o.parts))\
             =(SELECT json_group_array(value->>'$.sha256') FROM json_each(w.parts)) \
             JOIN harness_app_send_queue q ON q.session=o.session \
             AND q.client_message_id=o.client_message_id \
             WHERE w.session=?1 AND w.client_message_id=?2 AND w.text<>'' \
             AND q.client_message_id<>?2 AND q.state='unsent'",
        )?
        .query_map(params![session, id], |row| row.get(0))?
        .collect()
    }

    pub(super) fn update(
        tx: &rusqlite::Transaction<'_>,
        session: &str,
        id: &str,
        end: &End,
        ended: Option<&EndedRun>,
        now: i64,
    ) -> rusqlite::Result<bool> {
        let changed = match end {
            End::Delivered => {
                super::send_words::remove(tx, session, id)?;
                tx.execute("DELETE FROM harness_app_send_wait WHERE session=?1 AND client_message_id=?2", params![session,id])?;
                tx.execute("DELETE FROM harness_app_send_queue WHERE session=?1 AND client_message_id=?2", params![session,id])?
            }
            End::Unsent(reason) => {
                let changed = tx.execute("UPDATE harness_app_send_queue SET state='unsent', reason=?3, ended_at=?4 WHERE session=?1 AND client_message_id=?2 AND state='queued'", params![session,id,reason,now])?;
                if let (true, Some(ended)) = (changed > 0, ended) {
                    tx.execute("INSERT OR REPLACE INTO harness_app_send_wait(session,client_message_id,runner_code,retry_after_ms,cause) VALUES(?1,?2,?3,?4,?5)", params![session,id,ended.runner_code,ended.retry_after_ms,ended.cause])?;
                    if let Some(snapshot) = &ended.pool_reset {
                        tx.execute("INSERT OR REPLACE INTO harness_app_send_pool_reset(session,client_message_id,snapshot) VALUES(?1,?2,?3)",params![session,id,snapshot.to_string()])?;
                    }
                    if let Some(path) = &ended.path {
                        tx.execute("INSERT OR REPLACE INTO harness_app_send_wait_local_path(session,client_message_id,path) VALUES(?1,?2,?3)",params![session,id,path])?;
                    }
                }
                changed
            }
            End::Unconfirmed => tx.execute("UPDATE harness_app_send_queue SET state=?3, ended_at=?4 WHERE session=?1 AND client_message_id=?2 AND state='queued'", params![session,id,UNKNOWN,now])?,
        };
        Ok(changed > 0)
    }

    #[cfg(test)]
    pub fn queue(&self, entry: &Queued) -> Result<(), crate::Error> {
        Ok(self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            Self::insert(&tx, entry, false)?;
            tx.commit()
        })?)
    }

    #[cfg(test)]
    fn update_alone(
        &self,
        session: &str,
        id: &str,
        end: End,
        ended: Option<&EndedRun>,
        now: i64,
    ) -> Result<bool, crate::Error> {
        Ok(self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let changed = Self::update(&tx, session, id, &end, ended, now)?;
            tx.commit()?;
            Ok(changed)
        })?)
    }

    #[cfg(test)]
    pub fn delivered(&self, session: &str, id: &str) -> Result<bool, crate::Error> {
        self.update_alone(session, id, End::Delivered, None, 0)
    }
    #[cfg(test)]
    pub fn unsent(
        &self,
        session: &str,
        id: &str,
        reason: &str,
        ended: Option<&EndedRun>,
        now: i64,
    ) -> Result<bool, crate::Error> {
        self.update_alone(session, id, End::Unsent(reason.into()), ended, now)
    }
    /// The person took it back.
    #[cfg(test)]
    fn taken_back(&self, session: &str, id: &str) -> bool {
        let gone = self.0.with_conn(|conn| {
            conn.execute(
                "DELETE FROM harness_app_send_queue WHERE session=?1 AND client_message_id=?2",
                params![session, id],
            )
        });
        gone.unwrap() == 1
    }

    #[cfg(test)]
    pub fn unconfirmed(&self, session: &str, id: &str, now: i64) -> Result<bool, crate::Error> {
        self.update_alone(session, id, End::Unconfirmed, None, now)
    }

    #[cfg(test)]
    pub fn queued_heads(&self, limit: usize) -> Result<Vec<Queued>, crate::Error> {
        self.queued_after(limit, &Default::default())
    }

    /// Queued sends after `after`, in key order. A worker send that came here
    /// when its agent moved from another computer has only its queue row, since
    /// a move carries no receipts; a worker send made here is followed through the
    /// run its receipt names, even before its recovery batch is read. A send kept
    /// to be resent is left to its resender: the runner hasn't got it to answer for.
    pub(super) fn queued_after(
        &self,
        limit: usize,
        after: &(String, String),
    ) -> Result<Vec<Queued>, crate::Error> {
        Ok(self.0.with_read(|conn| {
            conn.prepare(
                "SELECT session,client_message_id,harness,send_id,accepted_at,steer_until FROM harness_app_send_queue q \
                 WHERE state='queued' AND (session,client_message_id)>(?2,?3) AND (steer_until IS NULL OR NOT EXISTS \
                 (SELECT 1 FROM harness_app_send s WHERE s.session=q.session AND s.client_message_id=q.client_message_id AND s.follow_until IS NOT NULL)) \
                 AND NOT EXISTS (SELECT 1 FROM harness_app_send_retry r WHERE r.session=q.session AND r.client_message_id=q.client_message_id) \
                 ORDER BY session,client_message_id LIMIT ?1",
            )?
            .query_map(params![limit as i64, after.0, after.1], |row| {
                Ok(Queued {
                    session: row.get(0)?,
                    client_message_id: row.get(1)?,
                    harness: row.get(2)?,
                    send_id: row.get(3)?,
                    accepted_at: row.get(4)?,
                    steer_until: row.get(5)?,
                })
            })?
            .collect()
        })?)
    }

    pub(super) fn pending_id(
        &self,
        session: &str,
        id: &str,
    ) -> Result<Option<String>, crate::Error> {
        use rusqlite::OptionalExtension;
        Ok(self.0.with_read(|conn| conn.query_row("SELECT send_id FROM harness_app_send_queue WHERE session=?1 AND client_message_id=?2 AND state='queued'", params![session,id], |r| r.get(0)).optional())?)
    }

    /// The session's list as a page reply carries it: at most [`LIST_CAP`] of
    /// [`Self::all`].
    /// `None` when there are none; the flag says more than the cap exist.
    pub fn list(&self, session: &str) -> Result<Option<(Value, bool)>, crate::Error> {
        let mut rows = self.all(session)?;
        let truncated = rows.len() > LIST_CAP;
        rows.drain(..rows.len().saturating_sub(LIST_CAP));
        Ok((!rows.is_empty()).then_some((Value::Array(rows), truncated)))
    }

    /// Every queued send of the session and those that ended unsent or unknown, oldest
    /// first.
    pub fn all(&self, session: &str) -> Result<Vec<Value>, crate::Error> {
        let rows =
            self.0.with_read(|conn| {
                conn.prepare(
                "SELECT q.client_message_id,q.send_id,q.accepted_at,q.state,q.reason,q.ended_at,\
                 w.runner_code,w.retry_after_ms,w.cause,r.kept_at,r.give_up_at,p.path,t.snapshot FROM harness_app_send_queue q \
                 LEFT JOIN harness_app_send_pool_reset t ON t.session=q.session AND t.client_message_id=q.client_message_id \
                 LEFT JOIN harness_app_send_wait w \
                 ON w.session=q.session AND w.client_message_id=q.client_message_id \
                 LEFT JOIN harness_app_send_wait_local_path p \
                 ON w.cause='workdir_missing' AND p.session=w.session AND p.client_message_id=w.client_message_id \
                 LEFT JOIN harness_app_send_retry r \
                 ON r.session=q.session AND r.client_message_id=q.client_message_id \
                 WHERE q.session=?1 \
                 ORDER BY q.accepted_at, q.client_message_id",
            )?
            .query_map(
                params![session],
                |row| {
                    let mut entry = json!({
                        "clientMessageId": row.get::<_, String>(0)?,
                        "effectId": row.get::<_, String>(1)?,
                        "acceptedAtMs": row.get::<_, i64>(2)?,
                        "state": row.get::<_, String>(3)?,
                    });
                    if let Some(reason) = row.get::<_, Option<String>>(4)? {
                        entry["reason"] = json!(reason);
                    }
                    if let Some(ended) = row.get::<_, Option<i64>>(5)? {
                        entry["endedAtMs"] = json!(ended);
                    }
                    if let Some(code) = row.get::<_, Option<String>>(6)? {
                        entry["runnerCode"] = json!(code);
                    }
                    if let Some(after) = row.get::<_, Option<i64>>(7)? {
                        entry["retryAfterMs"] = json!(after);
                    }
                    match row.get::<_, Option<String>>(8)? {
                        // The apps read it where a run's error has it.
                        Some(cause) if cause == super::send::DECLINED => {
                            entry["detail"] = json!({"limit": {"reason": cause}});
                        }
                        Some(cause) => entry["cause"] = json!(cause),
                        None => {}
                    }
                    if let Some(snapshot)=row.get::<_,Option<String>>(12)?.and_then(|s|serde_json::from_str::<Value>(&s).ok()) {
                        entry["poolReset"]=snapshot;
                    }
                    if let Some(path) = row.get::<_, Option<String>>(11)? {
                        entry["path"] = json!(path);
                    }
                    // Kept to be resent: the runner hasn't taken it yet, and
                    // this module gives up at `untilMs`.
                    if let (Some(since), Some(until)) =
                        (row.get::<_, Option<i64>>(9)?, row.get::<_, Option<i64>>(10)?)
                    {
                        entry["held"] = json!({"sinceMs": since, "untilMs": until});
                    }
                    Ok(entry)
                },
            )?
            .collect::<Result<Vec<_>, _>>()
            })?;
        let mut rows = rows;
        // What a queued send waits on, as the runner last named it. Only a
        // queued entry carries it: a settled one waits on nothing.
        let awaits = self.1.guard();
        for entry in rows.iter_mut().filter(|entry| entry["state"] == QUEUED) {
            let id = entry["clientMessageId"].as_str().unwrap_or_default();
            if let Some(wait) = awaits.get(&(session.to_owned(), id.to_owned())) {
                entry["awaits"] = wait.clone();
            }
        }
        Ok(rows)
    }

    /// Whether any chat but `session` has a message that wasn't delivered, or
    /// that still waits and may end so.
    pub(super) fn others(&self, session: &str) -> Result<bool, crate::Error> {
        Ok(self.0.with_read(|conn| {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM harness_app_send_queue WHERE session<>?1)",
                params![session],
                |row| row.get(0),
            )
        })?)
    }

    /// Puts what ended undelivered or unknown in the chats `from`, with its
    /// words, onto the list of the chat `to`, in which they went on. A message
    /// that still waits stays where it is, since it may yet be delivered.
    /// Answers how many moved.
    pub(super) fn bring(
        &self,
        from: &[String],
        to: &str,
        harness: Option<&str>,
    ) -> Result<usize, crate::Error> {
        Ok(self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut brought = 0;
            for session in from {
                brought += tx.execute(
                    "UPDATE OR IGNORE harness_app_send_queue SET session=?2, harness=?3 \
                     WHERE session=?1 AND state<>'queued'",
                    params![session, to, harness],
                )?;
                for beside in ["harness_app_send_wait", "harness_app_send_words"] {
                    tx.execute(
                        &format!(
                            "UPDATE OR IGNORE {beside} SET session=?2 WHERE session=?1 \
                             AND NOT EXISTS (SELECT 1 FROM harness_app_send_queue q \
                             WHERE q.session=?1 AND q.client_message_id={beside}.client_message_id) \
                             AND EXISTS (SELECT 1 FROM harness_app_send_queue q \
                             WHERE q.session=?2 AND q.client_message_id={beside}.client_message_id)"
                        ),
                        params![session, to],
                    )?;
                }
            }
            tx.commit()?;
            Ok(brought)
        })?)
    }

    /// The message's entry in the list, if it has one.
    pub(super) fn listed(&self, session: &str, id: &str) -> Result<Option<Listed>, crate::Error> {
        use rusqlite::OptionalExtension;
        Ok(self.0.with_read(|conn| {
            conn.query_row(
                "SELECT q.state='queued', q.send_id, q.harness, r.kept_at \
                 FROM harness_app_send_queue q LEFT JOIN harness_app_send_retry r \
                 ON r.session=q.session AND r.client_message_id=q.client_message_id \
                 WHERE q.session=?1 AND q.client_message_id=?2",
                params![session, id],
                |row| {
                    Ok(Listed {
                        waits: row.get(0)?,
                        send_id: row.get(1)?,
                        harness: row.get(2)?,
                        kept_at: row.get(3)?,
                    })
                },
            )
            .optional()
        })?)
    }

    pub(super) fn delivery_unknown(&self, session: &str, id: &str) -> Result<bool, crate::Error> {
        Ok(self.0.with_read(|conn|conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM harness_app_send_queue WHERE session=?1 AND client_message_id=?2 AND state='unknown')",
            params![session,id],|row|row.get(0)
        ))?)
    }

    /// Remove the waits whose entry left the list.
    pub fn prune_waits(&self) -> Result<usize, crate::Error> {
        Ok(self.0.with_conn(|conn| {
            conn.execute(
                "DELETE FROM harness_app_send_wait WHERE NOT EXISTS (SELECT 1 FROM harness_app_send_queue q \
                 WHERE q.session=harness_app_send_wait.session \
                 AND q.client_message_id=harness_app_send_wait.client_message_id)",
                [],
            )
        })?)
    }
}

/// Add the session's list to an app reply: `queuedSends`, and
/// `queuedSendsTruncated: true` when more than [`LIST_CAP`] exist. Absent when empty.
pub fn attach(reply: &mut Value, list: Option<(Value, bool)>) {
    let Some(object) = reply.as_object_mut() else {
        return;
    };
    object.remove("queuedSends");
    object.remove("queuedSendsTruncated");
    if let Some((entries, truncated)) = list {
        object.insert("queuedSends".into(), entries);
        if truncated {
            object.insert("queuedSendsTruncated".into(), json!(true));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue() -> Arc<SendQueue> {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::tests::shared(&dir.path().join("store.db"));
        // The store outlives the test's directory handle.
        std::mem::forget(dir);
        super::super::send_store::Receipts::open(store)
            .unwrap()
            .queue()
            .clone()
    }

    #[test]
    fn local_path_goes_with_its_refusal() {
        let q = queue();
        q.queue(&entry("a", 10)).unwrap();
        let missing = EndedRun {
            pool_reset: None,
            runner_code: "invalid_params".into(),
            retry_after_ms: None,
            cause: Some("workdir_missing".into()),
            path: Some("/example/orchard".into()),
        };
        assert!(q
            .unsent("ses", "a", "start_refused", Some(&missing), 20)
            .unwrap());
        assert_eq!(q.all("ses").unwrap()[0]["path"], "/example/orchard");
        assert_eq!(q.bring(&["ses".into()], "next", Some("broca")).unwrap(), 1);
        assert_eq!(q.all("next").unwrap()[0]["path"], "/example/orchard");
        q.0.with_conn_fenced(|tx| tx.execute("DELETE FROM harness_app_send_wait", []))
            .unwrap();
        assert_eq!(
            q.0.with_read(|cx| cx.query_row(
                "SELECT count(*) FROM harness_app_send_wait_local_path",
                [],
                |row| row.get::<_, i64>(0)
            ))
            .unwrap(),
            0
        );
    }

    fn entry(id: &str, at: i64) -> Queued {
        Queued {
            session: "ses".into(),
            client_message_id: id.into(),
            harness: Some("opencode2".into()),
            send_id: format!("send-{id}"),
            accepted_at: at,
            steer_until: None,
        }
    }

    #[test]
    fn a_send_is_listed_until_delivered_and_an_unsent_one_for_a_month() {
        let q = queue();
        assert_eq!(q.list("ses").unwrap(), None);
        q.queue(&entry("a", 10)).unwrap();
        q.queue(&entry("b", 20)).unwrap();
        // A repeat changes nothing.
        q.queue(&entry("a", 99)).unwrap();
        let (list, truncated) = q.list("ses").unwrap().unwrap();
        assert!(!truncated);
        assert_eq!(
            list,
            json!([
                {"clientMessageId":"a","effectId":"send-a","acceptedAtMs":10,"state":"queued"},
                {"clientMessageId":"b","effectId":"send-b","acceptedAtMs":20,"state":"queued"},
            ])
        );
        assert!(q.delivered("ses", "a").unwrap());
        assert!(q.unsent("ses", "b", "superseded", None, 40).unwrap());
        // An unsent send can't end twice.
        assert!(!q.unsent("ses", "b", "not_sent", None, 50).unwrap());
        assert_eq!(
            q.list("ses").unwrap().unwrap().0,
            json!([{"clientMessageId":"b","effectId":"send-b","acceptedAtMs":20,
                "state":"unsent","reason":"superseded","endedAtMs":40}])
        );
        assert!(q.queued_heads(10).unwrap().is_empty());
    }

    /// An unsent send whose run ended on a contract code lists it, with the wait
    /// for an account wait, and the wait row goes with its entry.
    #[test]
    fn pool_reset_follows_only_the_refusal() {
        let q = queue();
        q.queue(&entry("a", 10)).unwrap();
        let snapshot =
            json!({"accounts":7,"resetsAtMs":1798480800000_i64,"limitWindow":"seven_day"});
        let wait = EndedRun {
            runner_code: "account_limit_exhausted".into(),
            retry_after_ms: Some(900000),
            cause: None,
            path: None,
            pool_reset: Some(snapshot.clone()),
        };
        assert!(q.unsent("ses", "a", "error", Some(&wait), 40).unwrap());
        let original = q.all("ses").unwrap();
        assert_eq!(original[0]["poolReset"], snapshot);
        assert_eq!(original[0]["retryAfterMs"], 900000);
        assert_eq!(q.bring(&["ses".into()], "next", Some("broca")).unwrap(), 1);
        assert_eq!(q.all("next").unwrap()[0]["poolReset"], snapshot);
        q.0.with_conn_fenced(|tx| tx.execute("DELETE FROM harness_app_send_wait", []))
            .unwrap();
        assert!(q.all("next").unwrap()[0].get("poolReset").is_none());
    }

    #[test]
    fn an_unsent_send_lists_the_code_its_run_ended_with() {
        let q = queue();
        q.queue(&entry("a", 10)).unwrap();
        q.queue(&entry("b", 20)).unwrap();
        let wait = EndedRun {
            pool_reset: None,
            runner_code: "account_limit_exhausted".into(),
            retry_after_ms: Some(120_000),
            cause: None,
            path: None,
        };
        assert!(q.unsent("ses", "a", "error", Some(&wait), 40).unwrap());
        let final_code = EndedRun {
            pool_reset: None,
            runner_code: "account_selection_final".into(),
            retry_after_ms: None,
            cause: None,
            path: None,
        };
        assert!(q
            .unsent("ses", "b", "error", Some(&final_code), 50)
            .unwrap());
        assert_eq!(
            q.list("ses").unwrap().unwrap().0,
            json!([
                {"clientMessageId":"a","effectId":"send-a","acceptedAtMs":10,"state":"unsent",
                    "reason":"error","endedAtMs":40,"runnerCode":"account_limit_exhausted",
                    "retryAfterMs":120000},
                {"clientMessageId":"b","effectId":"send-b","acceptedAtMs":20,"state":"unsent",
                    "reason":"error","endedAtMs":50,"runnerCode":"account_selection_final"},
            ])
        );
        let waits = |q: &SendQueue| {
            q.0.with_read(|conn| {
                conn.query_row("SELECT count(*) FROM harness_app_send_wait", [], |row| {
                    row.get::<_, i64>(0)
                })
            })
            .unwrap()
        };
        assert_eq!(waits(&q), 2);
        assert!(q.taken_back("ses", "a"));
        assert_eq!(q.prune_waits().unwrap(), 1);
        assert_eq!(waits(&q), 1);
        // A later send under the same id starts clean.
        assert!(q.delivered("ses", "b").unwrap());
        assert_eq!(waits(&q), 0);
    }

    #[test]
    fn the_list_is_capped_to_the_newest_and_says_so() {
        let q = queue();
        for n in 0..=LIST_CAP as i64 {
            q.queue(&entry(&format!("{n:02}"), n)).unwrap();
        }
        let (list, truncated) = q.list("ses").unwrap().unwrap();
        assert!(truncated);
        assert_eq!(list.as_array().unwrap().len(), LIST_CAP);
        assert_eq!(list[0]["clientMessageId"], "01");
        let mut reply = json!({"messages": []});
        attach(&mut reply, Some((list, truncated)));
        assert_eq!(reply["queuedSendsTruncated"], true);
        attach(&mut reply, None);
        assert!(reply.get("queuedSends").is_none() && reply.get("queuedSendsTruncated").is_none());
    }

    /// The published sample set's synthetic `unsent` file is exactly what this list
    /// produces for the same three sends, so the phone pins the module's own shape.
    #[test]
    fn the_published_unsent_sample_is_what_the_list_produces() {
        let q = queue();
        let send = |id: &str, effect: &str, at: i64| Queued {
            session: "ses".into(),
            client_message_id: id.into(),
            harness: Some("opencode2".into()),
            send_id: effect.into(),
            accepted_at: at,
            steer_until: None,
        };
        let (a, b, c) = (
            "00000000-0000-4000-8000-00000000000a",
            "00000000-0000-4000-8000-00000000000b",
            "00000000-0000-4000-8000-00000000000c",
        );
        q.queue(&send(a, "app-synthetic-a", 1_792_522_200_000))
            .unwrap();
        q.queue(&send(b, "app-synthetic-b", 1_793_213_401_000))
            .unwrap();
        q.queue(&send(c, "app-synthetic-c", 1_793_213_402_000))
            .unwrap();
        assert!(q
            .unsent("ses", a, "hold_expired", None, 1_793_213_400_000)
            .unwrap());
        assert!(q
            .unsent("ses", b, "not_sent", None, 1_793_213_460_000)
            .unwrap());
        let mut notice = json!({});
        attach(&mut notice, q.list("ses").unwrap());
        let published: Value = serde_json::from_slice(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/synthetic-send-answers/unsent-entries.json"
            ))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(notice, published);
    }
}
