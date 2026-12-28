//! Durable receipts for the apps' sends, so a repeat is answered and never sent twice.
//!
//! Ported from prefrontal's phone-message table (prefrontal `6b36afc14`,
//! `crates/prefrontal-core-store/src/phone_message.rs` and
//! `migrations/280_phone_message.sql`): one row per session and `clientMessageId`,
//! with the digest of the content it was accepted for, the receipt it was answered
//! with, and its age. Prefrontal also kept a host message id and attachment digests on the
//! row; the runner now keeps the app's id on the user entry itself, and the
//! content digest covers each attached file's bytes, so neither column is
//! carried over.

use super::send_queue::{End, EndedRun, Queued, SendQueue};
use std::sync::Arc;

use cortexkit_store::{Migration, SqliteStore};
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

mod replacement;
pub(super) use replacement::{Claim, Replacement};

/// The chain `--migration-chains` reports, so the deploy check sees this table.
pub(crate) const NAMESPACE: &str = "harness_app_send";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE harness_app_send (
    session TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    content_digest TEXT NOT NULL,
    mode TEXT NOT NULL,
    send_id TEXT NOT NULL,
    receipt_json TEXT NOT NULL,
    follow_until INTEGER,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (session, client_message_id)
);
CREATE INDEX harness_app_send_age ON harness_app_send(created_at);
CREATE INDEX harness_app_send_followed ON harness_app_send(follow_until) WHERE follow_until IS NOT NULL;",
}];

/// Kept separate so a build without run-bound steers can still open the store.
pub(crate) const RUN_NAMESPACE: &str = "harness_app_send_run";
pub(crate) const RUN_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE harness_app_send_run (
    session TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    run_id TEXT NOT NULL,
    PRIMARY KEY (session, client_message_id)
);",
}];

/// The code of the receipt of a message that the person took back: the same
/// send is refused with it from then on.
pub const TAKEN_BACK: &str = "taken_back";

/// The apps retry a send for up to 47 hours, so a receipt answers repeats for 48.
/// A repeat after that is treated as a new send; the runner's own `send_id`
/// check still keeps it from being delivered twice.
pub const RETENTION_MS: i64 = 48 * 60 * 60 * 1000;

/// Rows removed per prune statement, as prefrontal's retention pass removes them: a
/// bounded statement never holds the store's writer for long.
pub const PRUNE_CHUNK: usize = 128;

/// One stored send, as a repeat finds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub digest: String,
    pub mode: String,
    pub send_id: String,
    pub receipt: Value,
    /// Set while a worker steer is held by the runner and not yet delivered or
    /// expired: the time after which the runner must have settled it.
    pub follow_until: Option<i64>,
}

/// A stored worker steer the runner held and no follow-up has settled yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Followed {
    pub session: String,
    pub client_message_id: String,
    pub send_id: String,
    pub follow_until: i64,
    /// Absent for steers accepted by a build that only tracked expiry.
    pub run_id: Option<String>,
}

/// How long a message may take from its words being kept to standing on the
/// waiting list. After that, words of a message on no list are removed.
const LISTED_WITHIN_MS: i64 = 5 * 60 * 1000;

pub struct Receipts(Arc<SqliteStore>, Arc<super::send_queue::SendQueue>);

impl Receipts {
    /// Opens the receipts and, beside them in the same store, the list of sends
    /// not yet delivered.
    pub fn open(store: Arc<SqliteStore>) -> Result<Arc<Self>, crate::Error> {
        if store.migrate(NAMESPACE, MIGRATIONS)?.store_ahead() {
            return Err("harness_app_send_schema_ahead".into());
        }
        if store.migrate(RUN_NAMESPACE, RUN_MIGRATIONS)?.store_ahead() {
            return Err("harness_app_send_run_schema_ahead".into());
        }
        let words = store.migrate(super::send_words::NAMESPACE, super::send_words::MIGRATIONS)?;
        if words.store_ahead() {
            return Err("harness_app_send_words_schema_ahead".into());
        }
        let queue = super::send_queue::SendQueue::open(store.clone())?;
        Ok(Arc::new(Self(store, queue)))
    }

    /// The sends accepted and not yet delivered, and those that ended unsent.
    pub fn queue(&self) -> &Arc<super::send_queue::SendQueue> {
        &self.1
    }

    /// Keeps what the person wrote, for the apps to show while it waits
    /// (`super::send_words`).
    pub fn keep_words(
        &self,
        session: &str,
        id: &str,
        content: &Value,
        now: i64,
    ) -> Result<(), crate::Error> {
        Ok(self
            .0
            .with_conn(|conn| super::send_words::insert(conn, session, id, content, now))?)
    }

    /// What the person wrote in the session's listed messages, by their ids.
    pub fn words(&self, session: &str) -> Result<serde_json::Map<String, Value>, crate::Error> {
        Ok(self
            .0
            .with_read(|conn| super::send_words::of(conn, session))?)
    }

    /// The ids of all messages whose words are still kept, listed or not.
    #[cfg(test)]
    pub fn kept_words(&self) -> Vec<String> {
        let ids = "SELECT client_message_id FROM harness_app_send_words ORDER BY 1";
        let read = self.0.with_read(|conn| {
            conn.prepare(ids)?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()
        });
        read.unwrap()
    }

    /// Removes at most [`PRUNE_CHUNK`] messages' words that no list shows, such
    /// as those of a message that the runner refused at once.
    pub fn prune_words(&self, now: i64) -> Result<usize, crate::Error> {
        let before = now.saturating_sub(LISTED_WITHIN_MS);
        Ok(self
            .0
            .with_conn(|conn| super::send_words::prune(conn, before, PRUNE_CHUNK))?)
    }

    /// The receipt for this message, unless it is older than [`RETENTION_MS`].
    pub fn get(&self, session: &str, id: &str, now: i64) -> Result<Option<Stored>, crate::Error> {
        let row = self.0.with_read(|conn| {
            conn.query_row(
                "SELECT content_digest,mode,send_id,receipt_json,follow_until FROM harness_app_send \
                 WHERE session=?1 AND client_message_id=?2 AND created_at>=?3",
                params![session, id, now.saturating_sub(RETENTION_MS)],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                },
            )
            .optional()
        })?;
        row.map(|(digest, mode, send_id, receipt, follow_until)| {
            Ok(Stored {
                digest,
                mode,
                send_id,
                receipt: serde_json::from_str(&receipt)?,
                follow_until,
            })
        })
        .transpose()
    }

    /// Record the first receipt. An expired row for the same message is replaced:
    /// past retention the id names a new send. A held steer's deadline and target
    /// run are committed together so recovery never loses the run binding.
    #[allow(clippy::too_many_arguments)]
    #[cfg(test)]
    pub fn record(
        &self,
        session: &str,
        id: &str,
        digest: &str,
        mode: &str,
        send_id: &str,
        receipt: &Value,
        follow: Option<(i64, &str)>,
        now: i64,
    ) -> Result<(), crate::Error> {
        self.record_send(
            session, id, digest, mode, send_id, receipt, follow, now, None,
        )
        .map(|_| ())
    }

    /// `true` when an undelivered message left the list, because this is the same
    /// one sent again.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_send(
        &self,
        session: &str,
        id: &str,
        digest: &str,
        mode: &str,
        send_id: &str,
        receipt: &Value,
        follow: Option<(i64, &str)>,
        now: i64,
        queued: Option<(&Queued, bool)>,
    ) -> Result<bool, crate::Error> {
        Ok(self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut sent_again = false;
            let changed = tx.execute(
                "INSERT INTO harness_app_send(session,client_message_id,content_digest,mode,send_id,receipt_json,follow_until,created_at) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8) \
                 ON CONFLICT(session,client_message_id) DO UPDATE SET content_digest=excluded.content_digest,mode=excluded.mode,\
                 send_id=excluded.send_id,receipt_json=excluded.receipt_json,follow_until=excluded.follow_until,created_at=excluded.created_at \
                 WHERE harness_app_send.created_at < ?9",
                params![session, id, digest, mode, send_id, receipt.to_string(), follow.map(|(until, _)| until), now, now.saturating_sub(RETENTION_MS)],
            )?;
            if changed > 0 {
                sent_again = Self::sent_again(&tx, session, id, now)?;
                match queued {
                    Some((queued, unknown)) => SendQueue::insert(&tx, queued, unknown)?,
                    // The runner has it, so nobody shows these words any more.
                    None => super::send_words::remove(&tx, session, id)?,
                }
                tx.execute(
                    "DELETE FROM harness_app_send_run WHERE session=?1 AND client_message_id=?2",
                    params![session, id],
                )?;
                if let Some((_, run_id)) = follow {
                    tx.execute(
                        "INSERT INTO harness_app_send_run(session,client_message_id,run_id) VALUES(?1,?2,?3)",
                        params![session, id, run_id],
                    )?;
                }
            }
            tx.commit()?;
            Ok(sent_again)
        })?)
    }

    /// The message `id` was accepted, so the same message that ended undelivered
    /// before is taken back: the person sent it again, and not every app takes the
    /// old one back itself. `true` when there was one.
    fn sent_again(
        tx: &rusqlite::Transaction<'_>,
        session: &str,
        id: &str,
        now: i64,
    ) -> rusqlite::Result<bool> {
        let before = SendQueue::sent_before(tx, session, id)?;
        for id in &before {
            Self::took_back(tx, session, id, now)?;
        }
        Ok(!before.is_empty())
    }

    /// Commit the list change and the worker's final receipt together: recovery must
    /// not lose its follower while the list still says the send is queued.
    pub(super) fn settle(
        &self,
        session: &str,
        id: &str,
        receipt: Option<&Value>,
        end: &End,
        ended: Option<&EndedRun>,
        now: i64,
    ) -> Result<bool, crate::Error> {
        Ok(self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let taking_back: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM harness_app_send WHERE session=?1 AND client_message_id=?2 \
                 AND json_extract(receipt_json,'$.takingBack'))",
                params![session, id],
                |row| row.get(0),
            )?;
            if taking_back && matches!(end, End::Unsent(_)) {
                Self::took_back(&tx, session, id, now)?;
                tx.commit()?;
                return Ok(true);
            }
            tx.execute("UPDATE harness_app_send SET receipt_json=COALESCE(?3,receipt_json), follow_until=NULL WHERE session=?1 AND client_message_id=?2 AND follow_until IS NOT NULL",params![session,id,receipt.map(Value::to_string)])?;
            tx.execute("DELETE FROM harness_app_send_run WHERE session=?1 AND client_message_id=?2", params![session,id])?;
            let changed = SendQueue::update(&tx, session,id,end,ended,now)?;
            tx.commit()?;
            Ok(changed)
        })?)
    }

    /// Keep a send to be resent (`super::send_retry`), in one step with the
    /// receipt a repeat is answered with and its queue row, which the apps list
    /// with `held` while it is kept. A message already recorded within
    /// [`RETENTION_MS`] keeps its receipt, as in [`Self::record_send`]; its
    /// queue row and kept request stay as first written.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep(
        &self,
        kept: &super::send_retry::Kept,
        digest: &str,
        mode: &str,
        send_id: &str,
        receipt: &Value,
        harness: Option<&str>,
    ) -> Result<(), crate::Error> {
        let (session, id, now) = (&kept.session, &kept.client_message_id, kept.kept_at);
        self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO harness_app_send(session,client_message_id,content_digest,mode,send_id,receipt_json,follow_until,created_at) \
                 VALUES(?1,?2,?3,?4,?5,?6,NULL,?7) \
                 ON CONFLICT(session,client_message_id) DO UPDATE SET content_digest=excluded.content_digest,mode=excluded.mode,\
                 send_id=excluded.send_id,receipt_json=excluded.receipt_json,follow_until=NULL,created_at=excluded.created_at \
                 WHERE harness_app_send.created_at < ?8",
                params![session, id, digest, mode, send_id, receipt.to_string(), now, now.saturating_sub(RETENTION_MS)],
            )?;
            let queued = Queued {
                session: session.clone(),
                client_message_id: id.clone(),
                harness: harness.map(str::to_owned),
                send_id: send_id.to_owned(),
                accepted_at: now,
                steer_until: None,
            };
            Self::sent_again(&tx, session, id, now)?;
            SendQueue::insert(&tx, &queued, false)?;
            super::send_retry::insert(&tx, kept)?;
            tx.commit()
        })?;
        Ok(())
    }

    /// The runner took a kept send: it is no longer kept, its receipt becomes
    /// the runner's answer, and its queue row goes on as a fresh send's would.
    /// `end` is `None` while the runner holds it (it stays listed `queued` and
    /// is followed until `follow`'s deadline, for a worker steer); otherwise it
    /// ended at once, delivered, unconfirmed or unsent.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn taken(
        &self,
        session: &str,
        id: &str,
        send_id: &str,
        receipt: &Value,
        follow: Option<(i64, &str)>,
        end: Option<&End>,
        ended: Option<&EndedRun>,
        now: i64,
    ) -> Result<(), crate::Error> {
        self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "UPDATE harness_app_send SET send_id=?3, receipt_json=?4, follow_until=?5 \
                 WHERE session=?1 AND client_message_id=?2",
                params![session, id, send_id, receipt.to_string(), follow.map(|(until, _)| until)],
            )?;
            // A worker's steer goes out under its own send id and deadline.
            tx.execute(
                "UPDATE harness_app_send_queue SET send_id=?3, steer_until=?4 \
                 WHERE session=?1 AND client_message_id=?2 AND state='queued'",
                params![session, id, send_id, follow.map(|(until, _)| until)],
            )?;
            tx.execute(
                "DELETE FROM harness_app_send_run WHERE session=?1 AND client_message_id=?2",
                params![session, id],
            )?;
            if let Some((_, run_id)) = follow {
                tx.execute(
                    "INSERT INTO harness_app_send_run(session,client_message_id,run_id) VALUES(?1,?2,?3)",
                    params![session, id, run_id],
                )?;
            }
            if let Some(end) = end {
                SendQueue::update(&tx, session, id, end, ended, now)?;
            }
            super::send_retry::remove(&tx, session, id)?;
            tx.commit()
        })?;
        Ok(())
    }

    /// Take a message off the apps' list with everything kept to send it. Its
    /// receipt stays, or is made, so the same send is refused if it comes again
    /// or only now.
    pub(super) fn take_back(&self, session: &str, id: &str, now: i64) -> Result<(), crate::Error> {
        self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            Self::took_back(&tx, session, id, now)?;
            tx.commit()
        })?;
        Ok(())
    }

    /// The session's messages that were taken back within [`RETENTION_MS`].
    pub(super) fn all_taken_back(
        &self,
        session: &str,
        now: i64,
    ) -> Result<Vec<String>, crate::Error> {
        Ok(self.0.with_read(|conn| {
            conn.prepare(
                "SELECT client_message_id FROM harness_app_send WHERE session=?1 AND created_at>=?2 \
                 AND json_extract(receipt_json,'$.code')=?3",
            )?
            .query_map(
                params![session, now.saturating_sub(RETENTION_MS), TAKEN_BACK],
                |row| row.get(0),
            )?
            .collect()
        })?)
    }

    fn took_back(
        tx: &rusqlite::Transaction<'_>,
        session: &str,
        id: &str,
        now: i64,
    ) -> rusqlite::Result<()> {
        for table in [
            "harness_app_send_queue",
            "harness_app_send_wait",
            "harness_app_send_words",
            "harness_app_send_retry",
            "harness_app_send_run",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE session=?1 AND client_message_id=?2"),
                params![session, id],
            )?;
        }
        let receipt = serde_json::json!({"ok": false, "code": TAKEN_BACK, "terminal": true});
        tx.execute(
            "INSERT INTO harness_app_send(session,client_message_id,content_digest,mode,send_id,receipt_json,follow_until,created_at) \
             VALUES(?1,?2,'','','',?3,NULL,?4) \
             ON CONFLICT(session,client_message_id) DO UPDATE SET \
             receipt_json=excluded.receipt_json,follow_until=NULL,created_at=excluded.created_at",
            params![session, id, receipt.to_string(), now],
        )?;
        Ok(())
    }

    /// Note that the runner is being asked to withdraw this message, or that it
    /// declined. While it is noted, a message that ends undelivered was taken
    /// back, though the runner's answer was lost.
    pub(super) fn taking_back(
        &self,
        session: &str,
        id: &str,
        asked: bool,
    ) -> Result<(), crate::Error> {
        self.0.with_conn(|conn| {
            conn.execute(
                "UPDATE harness_app_send SET receipt_json=json_set(receipt_json,'$.takingBack',json(?3)) \
                 WHERE session=?1 AND client_message_id=?2",
                params![session, id, if asked { "true" } else { "false" }],
            )
        })?;
        Ok(())
    }

    /// Stop resending a kept send: it is listed as ended by `end`, with what the
    /// runner's refusal said.
    pub(super) fn give_up(
        &self,
        session: &str,
        id: &str,
        end: &End,
        refused: Option<&EndedRun>,
        now: i64,
    ) -> Result<(), crate::Error> {
        self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            SendQueue::update(&tx, session, id, end, refused, now)?;
            super::send_retry::remove(&tx, session, id)?;
            tx.commit()
        })?;
        Ok(())
    }

    #[cfg(test)]
    pub fn followed(&self, limit: usize) -> Result<Vec<Followed>, crate::Error> {
        self.followed_after(limit, &Default::default())
    }

    pub(super) fn followed_after(
        &self,
        limit: usize,
        after: &(String, String),
    ) -> Result<Vec<Followed>, crate::Error> {
        Ok(self.0.with_read(|conn| {
            conn.prepare(
                "SELECT s.session,s.client_message_id,s.send_id,s.follow_until,r.run_id FROM harness_app_send s \
                 LEFT JOIN harness_app_send_run r ON s.session=r.session AND s.client_message_id=r.client_message_id \
                 WHERE s.follow_until IS NOT NULL AND (s.session,s.client_message_id)>(?2,?3) ORDER BY s.session,s.client_message_id LIMIT ?1",
            )?
            .query_map(params![limit as i64, after.0, after.1], |row| {
                Ok(Followed {
                    session: row.get(0)?,
                    client_message_id: row.get(1)?,
                    send_id: row.get(2)?,
                    follow_until: row.get(3)?,
                    run_id: row.get(4)?,
                })
            })?
            .collect()
        })?)
    }

    /// Remove at most [`PRUNE_CHUNK`] rows older than [`RETENTION_MS`], oldest first.
    pub fn prune(&self, now: i64) -> Result<usize, crate::Error> {
        Ok(self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "DELETE FROM harness_app_send_run WHERE (session,client_message_id) IN \
                 (SELECT session,client_message_id FROM harness_app_send WHERE created_at < ?1 ORDER BY created_at LIMIT ?2)",
                params![now.saturating_sub(RETENTION_MS), PRUNE_CHUNK as i64],
            )?;
            let removed = tx.execute(
                "DELETE FROM harness_app_send WHERE rowid IN (SELECT rowid FROM harness_app_send WHERE created_at < ?1 ORDER BY created_at LIMIT ?2)",
                params![now.saturating_sub(RETENTION_MS), PRUNE_CHUNK as i64],
            )?;
            tx.commit()?;
            Ok(removed)
        })?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn run_bindings_follow_receipt_replacement_settlement_and_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::tests::shared(&dir.path().join("store.db"));
        let receipts = Receipts::open(store.clone()).unwrap();
        let record = |id: &str, run: &str, now| {
            receipts
                .record(
                    "s",
                    id,
                    "digest",
                    "queue",
                    "send",
                    &json!({"ok": true}),
                    Some((now + 1_800_000, run)),
                    now,
                )
                .unwrap()
        };
        let bindings = || {
            store
                .with_read(|conn| {
                    conn.query_row("SELECT count(*) FROM harness_app_send_run", [], |row| {
                        row.get::<_, i64>(0)
                    })
                })
                .unwrap()
        };
        record("w1", "r1", 100);
        record("w1", "r2", 101);
        assert_eq!(
            receipts.followed(1).unwrap()[0].run_id.as_deref(),
            Some("r1")
        );
        record("w1", "r2", 101 + RETENTION_MS);
        assert_eq!(
            receipts.followed(1).unwrap()[0].run_id.as_deref(),
            Some("r2")
        );
        receipts
            .settle("s", "w1", None, &End::Delivered, None, 101)
            .unwrap();
        assert_eq!(bindings(), 0);
        record("w2", "r3", 100);
        assert_eq!(bindings(), 1);
        assert_eq!(receipts.prune(101 + RETENTION_MS).unwrap(), 1);
        assert_eq!(bindings(), 0);
    }

    #[test]
    fn legacy_followed_receipts_have_no_invented_run_binding() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::tests::shared(&dir.path().join("store.db"));
        let receipts = Receipts::open(store.clone()).unwrap();
        receipts
            .record(
                "s",
                "w1",
                "d",
                "queue",
                "send",
                &json!({"ok": true}),
                None,
                100,
            )
            .unwrap();
        store
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE harness_app_send SET follow_until=60100 WHERE session='s'",
                    [],
                )
            })
            .unwrap();
        let rows = receipts.followed(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].run_id, None);
        // The original chain is still version 1, even after the new namespace opens.
        assert!(!store.migrate(NAMESPACE, MIGRATIONS).unwrap().store_ahead());
    }
}
