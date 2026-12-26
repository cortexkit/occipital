//! What the person wrote in a message that isn't stored in the chat yet, so
//! that every app can show it while it waits: the text and the file parts as
//! the app sent them. The runner's stored message takes its place, and then
//! nothing here may keep the words: a module that the person allowed to change
//! their messages may have taken something out, and the runner contract (§11.2,
//! `replaced_text_dropped`) has nobody keep what stood there before. So they go
//! as soon as their message is delivered or leaves the waiting list.
//!
//! The table has a migration chain of its own (`NAMESPACE`). A build only
//! refuses a store that is ahead on a chain it knows, so one from before this
//! table still opens the store after a rollback.

use cortexkit_store::Migration;
use rusqlite::params;
use serde_json::{json, Map, Value};

pub(crate) const NAMESPACE: &str = "harness_app_send_words";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE harness_app_send_words (
    session TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    text TEXT NOT NULL,
    parts TEXT NOT NULL,
    sent_at INTEGER NOT NULL,
    PRIMARY KEY (session, client_message_id)
);
CREATE INDEX harness_app_send_words_sent ON harness_app_send_words(sent_at);",
}];

pub(super) fn insert(
    conn: &rusqlite::Connection,
    session: &str,
    id: &str,
    content: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    let text = content["text"].as_str().unwrap_or_default();
    conn.execute(
        "INSERT INTO harness_app_send_words(session,client_message_id,text,parts,sent_at) \
         VALUES(?1,?2,?3,?4,?5) ON CONFLICT(session,client_message_id) DO NOTHING",
        params![session, id, text, content["parts"].to_string(), now],
    )?;
    Ok(())
}

/// The session's listed messages, by their ids: `{text, parts}`.
pub(super) fn of(
    conn: &rusqlite::Connection,
    session: &str,
) -> rusqlite::Result<Map<String, Value>> {
    conn.prepare(
        "SELECT w.client_message_id,w.text,w.parts FROM harness_app_send_queue q \
         JOIN harness_app_send_words w ON w.session=q.session \
         AND w.client_message_id=q.client_message_id WHERE q.session=?1",
    )?
    .query_map([session], |row| {
        let parts: String = row.get(2)?;
        let parts = serde_json::from_str(&parts).unwrap_or_else(|_| json!([]));
        Ok((
            row.get(0)?,
            json!({ "text": row.get::<_, String>(1)?, "parts": parts }),
        ))
    })?
    .collect()
}

/// Removes a message's words: it is stored in the chat, or nobody lists it.
pub(super) fn remove(conn: &rusqlite::Connection, session: &str, id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM harness_app_send_words WHERE session=?1 AND client_message_id=?2",
        params![session, id],
    )?;
    Ok(())
}

/// Removes at most `chunk` messages' words that are on no list, of those sent
/// before `before`.
pub(super) fn prune(
    conn: &rusqlite::Connection,
    before: i64,
    chunk: usize,
) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM harness_app_send_words WHERE rowid IN \
         (SELECT w.rowid FROM harness_app_send_words w WHERE w.sent_at<?1 AND NOT EXISTS \
          (SELECT 1 FROM harness_app_send_queue q WHERE q.session=w.session \
           AND q.client_message_id=w.client_message_id) LIMIT ?2)",
        params![before, chunk as i64],
    )
}
