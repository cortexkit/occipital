//! The apps' sends this module keeps and resends because the session's runner
//! couldn't take them: it was restarting for an update, or a call to it failed
//! with no answer. Each is resent under its own send id, in the order the app
//! sent them to that session, until the runner takes it or [`RESEND_LIMIT_MS`]
//! passes, when it is listed unsent with [`RUNNER_UNAVAILABLE`]. A runner
//! answers a repeat of a send id with the send it already has, so a resend
//! never delivers twice. The app's request is kept here, so a restart of this
//! module resumes it. While a send is kept, the apps' list shows its queue row
//! with `held`.
//!
//! It is its own namespace, so a build without it can still open the store
//! after a rollback. That build follows a kept send's queue row as any other,
//! and the runner, which never got it, ends it unsent.

use cortexkit_store::Migration;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

/// The chain `--migration-chains` reports, so the deploy check sees this table.
pub(crate) const NAMESPACE: &str = "harness_app_send_retry";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE harness_app_send_retry (
    session TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    device TEXT,
    params TEXT NOT NULL,
    kept_at INTEGER NOT NULL,
    give_up_at INTEGER NOT NULL,
    PRIMARY KEY (session, client_message_id)
);",
}];

/// How long a send is kept and resent, from when it was kept. A runner's
/// restart takes seconds; this bounds a runner that doesn't come back.
pub const RESEND_LIMIT_MS: i64 = 10 * 60 * 1000;

/// Why a kept send the runner never took within [`RESEND_LIMIT_MS`] is listed
/// as unsent.
pub const RUNNER_UNAVAILABLE: &str = "runner_unavailable";

/// One kept send: what the app asked, from which device (whose uploads its
/// files are), and when it was kept and is given up.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub session: String,
    pub client_message_id: String,
    pub device: Option<String>,
    pub params: Value,
    pub kept_at: i64,
    pub give_up_at: i64,
}

/// A guarded retry is stored as `[app request, selected model and old send ID]`.
/// An older reader refuses the pair instead of ignoring extra fields and
/// sending the message without checking the choice.
pub(super) fn request(params: &Value) -> &Value {
    if params.is_array() {
        &params[0]
    } else {
        params
    }
}

impl Kept {
    pub(super) fn request(&self) -> &Value {
        request(&self.params)
    }
}

pub(super) fn insert(tx: &rusqlite::Transaction<'_>, kept: &Kept) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO harness_app_send_retry(session,client_message_id,device,params,kept_at,give_up_at) \
         VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(session,client_message_id) DO NOTHING",
        params![kept.session, kept.client_message_id, kept.device, kept.params.to_string(), kept.kept_at, kept.give_up_at],
    )?;
    Ok(())
}

pub(super) fn remove(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    id: &str,
) -> rusqlite::Result<usize> {
    tx.execute(
        "DELETE FROM harness_app_send_retry WHERE session=?1 AND client_message_id=?2",
        params![session, id],
    )
}

/// The session's first kept send, in the order the app sent them: rows are
/// numbered as they are written, while several sends can have the same time.
pub(super) fn first(conn: &rusqlite::Connection, session: &str) -> rusqlite::Result<Option<Kept>> {
    conn.query_row(
        "SELECT client_message_id,device,params,kept_at,give_up_at FROM harness_app_send_retry \
         WHERE session=?1 ORDER BY rowid LIMIT 1",
        params![session],
        |row| {
            let params: String = row.get(2)?;
            Ok(Kept {
                session: session.to_owned(),
                client_message_id: row.get(0)?,
                device: row.get(1)?,
                params: serde_json::from_str(&params).unwrap_or(Value::Null),
                kept_at: row.get(3)?,
                give_up_at: row.get(4)?,
            })
        },
    )
    .optional()
}

/// Every session with a kept send.
pub(super) fn sessions(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT DISTINCT session FROM harness_app_send_retry ORDER BY session")?
        .query_map([], |row| row.get(0))?
        .collect()
}

/// How far ahead the limit of a message is set that waits for as long as it takes.
/// It is set anew while the message waits, so it only counts for a program that
/// doesn't run: after a restart, however long this computer was off, such a message
/// goes on waiting. Any other is over by then, also in a store that came back from
/// a backup, where it may have gone out long ago.
pub const HOLD_LIMIT_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const HOLD_STEP_MS: i64 = 24 * 60 * 60 * 1000;

/// Set the limit of the session's sends to [`HOLD_LIMIT_MS`] from `now`, unless it is
/// less than a day short of that, so that this seldom writes. Whether it did.
pub(super) fn extend(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    let limit = now.saturating_add(HOLD_LIMIT_MS);
    let extended = tx.execute(
        "UPDATE harness_app_send_retry SET give_up_at=?2 WHERE session=?1 AND give_up_at<?3",
        params![session, limit, limit - HOLD_STEP_MS],
    )?;
    Ok(extended > 0)
}

/// Give the session's sends no longer than [`RESEND_LIMIT_MS`] from `now`: what they
/// waited for is over, and only their runner still has to take them.
pub(super) fn shorten(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    let limit = now.saturating_add(RESEND_LIMIT_MS);
    let shortened = tx.execute(
        "UPDATE harness_app_send_retry SET give_up_at=?2 WHERE session=?1 AND give_up_at>?2",
        params![session, limit],
    )?;
    Ok(shortened > 0)
}

/// What the app asked with each of the session's kept sends.
pub(super) fn asked(conn: &rusqlite::Connection, session: &str) -> rusqlite::Result<Vec<Value>> {
    conn.prepare("SELECT params FROM harness_app_send_retry WHERE session=?1")?
        .query_map(params![session], |row| row.get::<_, String>(0))?
        .map(|asked| Ok(serde_json::from_str(&asked?).unwrap_or(Value::Null)))
        .collect()
}

/// The app's names of the session's kept sends.
pub(super) fn names(conn: &rusqlite::Connection, session: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT client_message_id FROM harness_app_send_retry WHERE session=?1")?
        .query_map(params![session], |row| row.get(0))?
        .collect()
}

/// Whether this message is kept.
pub(super) fn kept(conn: &rusqlite::Connection, session: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM harness_app_send_retry WHERE session=?1 AND client_message_id=?2",
            params![session, id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}
