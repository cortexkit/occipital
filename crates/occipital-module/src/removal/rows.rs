//! Counting and deleting a removal's two groups for a set of chats.
//!
//! A chat's rows are found as an agent move finds them (`crate::moves::rows`):
//! by the session name its tables carry, and its tool records and details
//! through its call pins. Every row here records when it was first kept, so
//! "the rows a review counted" is the rows of those chats kept at or before
//! the review's moment. Counting and deleting use the same rule, so a row
//! written after the review is never removed.

use std::collections::BTreeSet;

use rusqlite::{params, params_from_iter};
use serde::{Deserialize, Serialize};
use subc_protocol::Principal;

use crate::display::details;
use crate::moves::rows::Files;

/// How many calls one delete transaction covers, so a large chat never holds
/// a file's write lock for long.
const CALLS_PER_BATCH: usize = 500;

/// The `display` group's counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DisplayCounts {
    /// The listed chats with anything in this group.
    pub chats: u64,
    /// Tool calls with a card: one call pin each.
    pub cards: u64,
    /// Kept call output (details), and its size.
    pub outputs: u64,
    pub output_bytes: u64,
    /// Notices that rode the chats' calls, and wake and notice records.
    pub notices: u64,
}

impl DisplayCounts {
    /// The group's size in the units its status reports.
    pub(crate) fn items(&self) -> u64 {
        self.cards + self.outputs + self.notices
    }
}

/// The `send_records` group's counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SendCounts {
    pub chats: u64,
    /// Messages Chat Views is still resending. They hold their text and are
    /// never deleted: removing them would stop the resend.
    pub held: u64,
    /// Other messages Chat Views keeps a record of (a receipt, a line in the
    /// waiting list), counted once each.
    pub records: u64,
}

/// A waiting-list row as a review saw it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Queued {
    pub session: String,
    pub client_message_id: String,
    pub state: String,
}

fn sessions_json(sessions: &BTreeSet<String>) -> Result<String, String> {
    serde_json::to_string(sessions).map_err(|error| error.to_string())
}

const IN_SESSIONS: &str = "session IN (SELECT value FROM json_each(?1))";

/// The notice tables of the `display` group, with the column each row's time
/// is in. `sends` maps a chat's messages to their sends and is deleted with
/// the group, but isn't counted: it shows nothing on its own.
const NOTICE_TABLES: [(&str, &str, bool); 4] = [
    ("notices", "seen_at_ms", true),
    ("wake_records", "written_at_ms", true),
    ("notice_records", "written_at_ms", true),
    ("sends", "seen_at_ms", false),
];

/// The chats' calls kept at or before `cutoff`, as `(session, runner, call_key)`.
fn calls(
    files: &Files<'_>,
    sessions: &str,
    cutoff: i64,
) -> Result<Vec<(String, String, String)>, String> {
    let calls = files.calls(sessions).map_err(|error| error.to_string())?;
    let calls = calls.into_iter().filter(|call| call.seen_at_ms <= cutoff);
    Ok(calls
        .map(|call| (call.session, call.runner, call.call_key))
        .collect())
}

/// How the runner that created a call (as its pin names it) is named in the
/// `runner` column of the call's tool records.
fn writer_runner(runner: &str) -> Result<String, String> {
    crate::display::store::principal_json(&Principal::Reserved {
        module_id: runner.into(),
    })
    .map_err(|error| error.to_string())
}

/// Count both groups for `sessions` at `cutoff`, and the waiting-list rows a
/// review keeps the state of.
pub(crate) fn count(
    files: &Files<'_>,
    sessions: &BTreeSet<String>,
    cutoff: i64,
) -> Result<(DisplayCounts, SendCounts, Vec<Queued>), String> {
    let json = sessions_json(sessions)?;
    let mut display = DisplayCounts::default();
    let mut shown: BTreeSet<String> = BTreeSet::new();
    let calls = calls(files, &json, cutoff)?;
    display.cards = calls.len() as u64;
    shown.extend(calls.iter().map(|(session, _, _)| session.clone()));
    for (file, is_old) in files.details_files() {
        file.with_conn(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT count(*), coalesce(sum(length(body)), 0) FROM display_writes
                 WHERE runner = ?1 AND call_key = ?2 AND stored_at_ms <= ?3",
            )?;
            for (_, runner, call_key) in &calls {
                let runner = writer_runner(runner)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
                let (outputs, bytes): (i64, i64) = statement
                    .query_row(params![runner, call_key, cutoff], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?;
                display.outputs += outputs.max(0) as u64;
                display.output_bytes += bytes.max(0) as u64;
                if !is_old {
                    let (outputs, bytes) = details::count_call(conn, &runner, call_key, cutoff)?;
                    display.outputs += outputs.max(0) as u64;
                    display.output_bytes += bytes.max(0) as u64;
                }
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    }
    files
        .notices
        .with_conn(|conn| {
            for (table, time, counted) in NOTICE_TABLES {
                if !counted {
                    continue;
                }
                let mut statement = conn.prepare(&format!(
                    "SELECT session, count(*) FROM {table}
                     WHERE {IN_SESSIONS} AND {time} <= ?2 GROUP BY session"
                ))?;
                let mut rows = statement.query(params![json, cutoff])?;
                while let Some(row) = rows.next()? {
                    shown.insert(row.get(0)?);
                    display.notices += row.get::<_, i64>(1)?.max(0) as u64;
                }
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    display.chats = shown.len() as u64;

    let (held, messages, queued) = files
        .store
        .with_conn(|conn| {
            let held = held(conn, &json)?;
            let messages = messages(conn, &json, cutoff, &held)?;
            let queued = queued(conn, &json, cutoff, &held)?;
            Ok((held, messages, queued))
        })
        .map_err(|error| error.to_string())?;
    let chats: BTreeSet<&String> = held
        .iter()
        .chain(messages.iter())
        .map(|(session, _)| session)
        .collect();
    let send_records = SendCounts {
        chats: chats.len() as u64,
        held: held.len() as u64,
        records: messages.len() as u64,
    };
    Ok((display, send_records, queued))
}

type Message = (String, String);

/// The chats' messages Chat Views is still resending.
fn held(conn: &rusqlite::Connection, sessions: &str) -> rusqlite::Result<BTreeSet<Message>> {
    let mut statement = conn.prepare(&format!(
        "SELECT session, client_message_id FROM harness_app_send_retry WHERE {IN_SESSIONS}"
    ))?;
    let rows = statement
        .query_map([sessions], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    Ok(rows)
}

/// The chats' other messages with a receipt or a waiting-list row kept at or
/// before `cutoff`.
fn messages(
    conn: &rusqlite::Connection,
    sessions: &str,
    cutoff: i64,
    held: &BTreeSet<Message>,
) -> rusqlite::Result<BTreeSet<Message>> {
    let mut statement = conn.prepare(&format!(
        "SELECT session, client_message_id FROM harness_app_send
         WHERE {IN_SESSIONS} AND created_at <= ?2
         UNION
         SELECT session, client_message_id FROM harness_app_send_queue
         WHERE {IN_SESSIONS} AND accepted_at <= ?2"
    ))?;
    let rows = statement
        .query_map(params![sessions, cutoff], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<BTreeSet<Message>>>()?;
    Ok(rows.difference(held).cloned().collect())
}

/// The chats' messages whose words were kept at or before `cutoff`.
fn words(
    conn: &rusqlite::Connection,
    sessions: &str,
    cutoff: i64,
) -> rusqlite::Result<BTreeSet<Message>> {
    conn.prepare(&format!(
        "SELECT session, client_message_id FROM harness_app_send_words
         WHERE {IN_SESSIONS} AND sent_at <= ?2"
    ))?
    .query_map(params![sessions, cutoff], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?
    .collect()
}

/// The chats' waiting-list rows kept at or before `cutoff`, with their state.
fn queued(
    conn: &rusqlite::Connection,
    sessions: &str,
    cutoff: i64,
    held: &BTreeSet<Message>,
) -> rusqlite::Result<Vec<Queued>> {
    let mut statement = conn.prepare(&format!(
        "SELECT session, client_message_id, state FROM harness_app_send_queue
         WHERE {IN_SESSIONS} AND accepted_at <= ?2 ORDER BY session, client_message_id"
    ))?;
    let rows = statement
        .query_map(params![sessions, cutoff], |row| {
            Ok(Queued {
                session: row.get(0)?,
                client_message_id: row.get(1)?,
                state: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter(|row| !held.contains(&(row.session.clone(), row.client_message_id.clone())))
        .collect())
}

/// Delete the `display` group of `sessions` as kept at or before `cutoff`.
/// Returns how many items went, in [`DisplayCounts::items`]' units. Each
/// batch deletes a call's output before its card, so a run cut short is
/// finished by the next without leaving output no card leads to.
pub(crate) fn delete_display(
    files: &Files<'_>,
    sessions: &BTreeSet<String>,
    cutoff: i64,
) -> Result<u64, String> {
    let json = sessions_json(sessions)?;
    let calls = calls(files, &json, cutoff)?;
    let mut items = 0u64;
    for batch in calls.chunks(CALLS_PER_BATCH) {
        let keys = batch
            .iter()
            .map(|(_, runner, call_key)| {
                Ok((runner.clone(), writer_runner(runner)?, call_key.clone()))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let delete_writes = "DELETE FROM display_writes
             WHERE runner = ?1 AND call_key = ?2 AND stored_at_ms <= ?3";
        for (file, is_old) in files.details_files() {
            let delete = |tx: &rusqlite::Transaction<'_>| {
                let mut statement = tx.prepare_cached(delete_writes)?;
                let mut gone = 0;
                for (_, writer, call_key) in &keys {
                    gone += statement.execute(params![writer, call_key, cutoff])?;
                    if !is_old {
                        gone += details::delete_call(tx, writer, call_key, cutoff)?;
                    }
                }
                Ok(gone as u64)
            };
            let deleted = file.with_conn_fenced(delete);
            items += deleted.map_err(|error| error.to_string())?;
        }
        // The old file first: what it still had could be taken over again otherwise.
        if let Some(old) = files.old_records {
            old.with_conn_fenced(|tx| {
                let mut writes = tx.prepare_cached(delete_writes)?;
                // Its session there can be one that the call was in before.
                let mut pins = tx.prepare_cached(
                    "DELETE FROM display_call_pins
                     WHERE runner = ?1 AND call_key = ?2 AND seen_at_ms <= ?3",
                )?;
                for (runner, writer, call_key) in &keys {
                    writes.execute(params![writer, call_key, cutoff])?;
                    crate::display::cards::delete_call(tx, writer, call_key, cutoff)?;
                    pins.execute(params![runner, call_key, cutoff])?;
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        }
        files
            .records
            .with_conn_fenced(|tx| {
                for (runner, writer, call_key) in &keys {
                    crate::display::cards::delete_call(tx, writer, call_key, cutoff)?;
                    crate::display::pins::delete(tx, runner, call_key, &json, cutoff)?;
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        items += keys.len() as u64;
    }
    files
        .records
        .with_conn_fenced(|tx| crate::display::pins::forget_sessions(tx, &json))
        .map_err(|error| error.to_string())?;
    items += files
        .notices
        .with_conn_fenced(|tx| {
            let mut gone = 0u64;
            for (table, time, counted) in NOTICE_TABLES {
                let deleted = tx.execute(
                    &format!("DELETE FROM {table} WHERE {IN_SESSIONS} AND {time} <= ?2"),
                    params![json, cutoff],
                )? as u64;
                if counted {
                    gone += deleted;
                }
            }
            Ok(gone)
        })
        .map_err(|error| error.to_string())?;
    Ok(items)
}

/// Delete the `send_records` group of `sessions` as kept at or before
/// `cutoff`, never touching a message still being resent. A waiting-list row
/// whose state is no longer the one in `reviewed` is kept with the rest of
/// its message's records. Returns `(deleted, changed)` messages.
pub(crate) fn delete_send_records(
    files: &Files<'_>,
    sessions: &BTreeSet<String>,
    cutoff: i64,
    reviewed: &[Queued],
) -> Result<(u64, u64), String> {
    let json = sessions_json(sessions)?;
    let reviewed: BTreeSet<&Queued> = reviewed.iter().collect();
    files
        .store
        .with_conn_fenced(|tx| {
            let held = held(tx, &json)?;
            let messages = messages(tx, &json, cutoff, &held)?;
            let now: Vec<Queued> = queued(tx, &json, cutoff, &held)?;
            let changed: BTreeSet<Message> = now
                .iter()
                .filter(|row| !reviewed.contains(row))
                .map(|row| (row.session.clone(), row.client_message_id.clone()))
                .collect();
            let mut deleted = 0u64;
            for message in messages.difference(&changed) {
                let key = [message.0.as_str(), message.1.as_str()];
                for table in [
                    "harness_app_send",
                    "harness_app_send_run",
                    "harness_app_send_queue",
                    "harness_app_send_wait",
                ] {
                    tx.prepare_cached(&format!(
                        "DELETE FROM {table} WHERE session = ?1 AND client_message_id = ?2"
                    ))?
                    .execute(params_from_iter(key))?;
                }
                deleted += 1;
            }
            // A refused message has words but no receipt, so the words go by
            // chat and time, and stay only where their message does.
            let mut stay = held;
            stay.extend(changed.iter().cloned());
            for message in words(tx, &json, cutoff)?.difference(&stay) {
                tx.prepare_cached(
                    "DELETE FROM harness_app_send_words WHERE session = ?1 AND client_message_id = ?2",
                )?
                .execute([&message.0, &message.1])?;
            }
            Ok((deleted, changed.len() as u64))
        })
        .map_err(|error| error.to_string())
}

/// Delete everything kept for `sessions`, whenever it was written, and the messages
/// still being resent, too. Returns how many rows went.
pub(crate) fn forget(files: &Files<'_>, sessions: &BTreeSet<String>) -> Result<u64, String> {
    forget_before(files, sessions, i64::MAX)
}

/// Providers can write new records while the session owner starts. Only the
/// display rows predating the restore are candidates for replacement. Sends
/// remain blocked until the session owner has confirmed the merge.
pub(crate) fn forget_before(
    files: &Files<'_>,
    sessions: &BTreeSet<String>,
    display_cutoff: i64,
) -> Result<u64, String> {
    let json = sessions_json(sessions)?;
    let resent = files
        .store
        .with_conn_fenced(|tx| {
            tx.execute(
                &format!("DELETE FROM harness_app_send_retry WHERE {IN_SESSIONS}"),
                [&json],
            )
        })
        .map_err(|error| error.to_string())? as u64;
    let shown = delete_display(files, sessions, display_cutoff)?;
    let queued = files
        .store
        .with_conn(|conn| queued(conn, &json, i64::MAX, &BTreeSet::new()))
        .map_err(|error| error.to_string())?;
    let (sent, _) = delete_send_records(files, sessions, i64::MAX, &queued)?;
    Ok(resent + shown + sent)
}
