//! The details of calls in few bytes.
//!
//! A detail is mostly a command's output or a file's lines: 8 KB on average, and
//! up to megabytes. Deflate makes a quarter of it. They are kept one after the
//! other in the order they came, so that a new one changes the end of the file
//! and not a page somewhere in gigabytes, and the oldest go from its beginning.
//!
//! New details are kept here. Those from before stay in a file of their own
//! ([`super::store::DETAILS_FILE`]) until they are too old to keep, so a detail is
//! always looked for in both.

use std::collections::BTreeSet;
use std::io::{Read, Write};

use cortexkit_store::Migration;
use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::cards::{split, Card};
use super::store::{principal_json, Stored};

pub(crate) const NAMESPACE: &str = "display_outputs";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE detail_names (
  id INTEGER PRIMARY KEY, writer TEXT NOT NULL, runner TEXT NOT NULL,
  kind TEXT NOT NULL, schema_pin TEXT NOT NULL,
  UNIQUE (writer, runner, kind, schema_pin));
CREATE TABLE details (
  id INTEGER PRIMARY KEY, find INTEGER NOT NULL, name INTEGER NOT NULL,
  call_key TEXT NOT NULL, stored_at_ms INTEGER NOT NULL, size INTEGER NOT NULL,
  body BLOB NOT NULL);
CREATE INDEX details_find ON details (find);",
}];

/// A short stand-in for a call, which the index is made of. Two calls can share
/// one, so the row names its call as well. Its first half is that of the chat, so
/// that what a chat writes changes the same page of the index again and again.
fn find(runner: &str, call_key: &str) -> i64 {
    let half = |of: &str| {
        let digest = Sha256::new()
            .chain_update(runner)
            .chain_update([0])
            .chain_update(of)
            .finalize();
        let first = digest.iter().take(4);
        first.fold(0, |sum, byte| (sum << 8) | i64::from(*byte))
    };
    (half(split(call_key).0) << 32) | half(call_key)
}

fn pack(body: &[u8]) -> rusqlite::Result<Vec<u8>> {
    let failed = |error: std::io::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    let mut packed = DeflateEncoder::new(Vec::new(), Compression::default());
    packed.write_all(body).map_err(failed)?;
    packed.finish().map_err(failed)
}

/// The body, unless it isn't as long as it was.
fn unpack(packed: &[u8], size: i64) -> Option<Vec<u8>> {
    let size = usize::try_from(size).ok()?;
    let mut body = Vec::with_capacity(size);
    let unpacked = DeflateDecoder::new(packed).take(size as u64 + 1);
    let mut unpacked = unpacked;
    unpacked.read_to_end(&mut body).ok()?;
    (body.len() == size).then_some(body)
}

/// Keeps a detail. The caller has looked that no write with its key is kept.
pub(crate) fn insert(conn: &Connection, detail: &Card) -> rusqlite::Result<()> {
    let stored = &detail.stored;
    let failed = |error: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    let writer = principal_json(&stored.writer).map_err(failed)?;
    let named = params![
        writer,
        detail.runner,
        stored.kind.as_str(),
        stored.schema_pin
    ];
    let known: Option<i64> = conn
        .prepare_cached(
            "SELECT id FROM detail_names
             WHERE writer = ?1 AND runner = ?2 AND kind = ?3 AND schema_pin = ?4",
        )?
        .query_row(named, |row| row.get(0))
        .optional()?;
    let name = match known {
        Some(name) => name,
        None => {
            conn.execute(
                "INSERT INTO detail_names (writer, runner, kind, schema_pin) VALUES (?1, ?2, ?3, ?4)",
                named,
            )?;
            conn.last_insert_rowid()
        }
    };
    conn.prepare_cached(
        "INSERT INTO details (find, name, call_key, stored_at_ms, size, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        find(&detail.runner, &detail.call_key),
        name,
        detail.call_key,
        stored.stored_at_ms,
        stored.body.len() as i64,
        pack(&stored.body)?
    ])?;
    Ok(())
}

/// The details kept here for one call of `runner`. One that can't be read is left
/// out, never guessed.
pub(crate) fn of_call(
    conn: &Connection,
    runner: &str,
    call_key: &str,
) -> rusqlite::Result<Vec<Card>> {
    let mut statement = conn.prepare_cached(
        "SELECT n.writer, n.kind, n.schema_pin, d.size, d.body, d.stored_at_ms
         FROM details d JOIN detail_names n ON n.id = d.name
         WHERE d.find = ?1 AND d.call_key = ?2 AND n.runner = ?3",
    )?;
    let mut rows = statement.query(params![find(runner, call_key), call_key, runner])?;
    let mut details = Vec::new();
    while let Some(row) = rows.next()? {
        let kind = serde_json::Value::String(row.get(1)?);
        let body = unpack(row.get_ref(4)?.as_blob()?, row.get(3)?);
        let (Ok(writer), Ok(kind), Some(body)) = (
            serde_json::from_str(row.get_ref(0)?.as_str()?),
            serde_json::from_value(kind),
            body,
        ) else {
            continue;
        };
        details.push(Card {
            runner: runner.to_owned(),
            call_key: call_key.to_owned(),
            stored: Stored {
                writer,
                kind,
                schema_pin: row.get(2)?,
                body,
                stored_at_ms: row.get(5)?,
            },
        });
    }
    Ok(details)
}

/// Who wrote a detail for the call, each as the principal in its canonical form.
/// The bodies aren't read.
pub(crate) fn writers(
    conn: &Connection,
    runner: &str,
    call_key: &str,
) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached(
        "SELECT DISTINCT n.writer FROM details d JOIN detail_names n ON n.id = d.name
         WHERE d.find = ?1 AND d.call_key = ?2 AND n.runner = ?3",
    )?
    .query_map(params![find(runner, call_key), call_key, runner], |row| {
        row.get(0)
    })?
    .collect()
}

/// How many details the call has that were kept at or before `cutoff_ms`, and how
/// long they are together.
pub(crate) fn count_call(
    conn: &Connection,
    runner: &str,
    call_key: &str,
    cutoff_ms: i64,
) -> rusqlite::Result<(i64, i64)> {
    conn.prepare_cached(
        "SELECT count(*), coalesce(sum(size), 0) FROM details
         WHERE find = ?1 AND call_key = ?2 AND stored_at_ms <= ?4
           AND name IN (SELECT id FROM detail_names WHERE runner = ?3)",
    )?
    .query_row(
        params![find(runner, call_key), call_key, runner, cutoff_ms],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// Deletes the details for one call that were kept at or before `cutoff_ms`.
pub(crate) fn delete_call(
    conn: &Connection,
    runner: &str,
    call_key: &str,
    cutoff_ms: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(
        "DELETE FROM details WHERE find = ?1 AND call_key = ?2 AND stored_at_ms <= ?4
           AND name IN (SELECT id FROM detail_names WHERE runner = ?3)",
    )?
    .execute(params![find(runner, call_key), call_key, runner, cutoff_ms])
}

/// The calls with a detail stored at or after `since_ms`, or under a broken clock, as
/// their runner and key.
pub(crate) fn calls_since(
    conn: &Connection,
    since_ms: i64,
    calls: &mut BTreeSet<(String, String)>,
) -> rusqlite::Result<()> {
    let mut statement = conn.prepare(
        "SELECT n.runner, d.call_key FROM details d JOIN detail_names n ON n.id = d.name
         WHERE d.stored_at_ms >= ?1 OR d.stored_at_ms <= 0",
    )?;
    for call in statement.query_map([since_ms], |row| Ok((row.get(0)?, row.get(1)?)))? {
        calls.insert(call?);
    }
    Ok(())
}

/// Deletes those of the `limit` oldest details that were stored before `cutoff_ms`, or
/// all of them. The oldest are the first in the file, so no index by age is needed,
/// which each new detail would change. One that came with an agent from another computer counts from that day.
pub(crate) fn prune(
    conn: &Connection,
    cutoff_ms: Option<i64>,
    limit: i64,
) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM details WHERE id IN (
           SELECT id FROM (SELECT id, stored_at_ms FROM details ORDER BY id LIMIT ?2)
           WHERE stored_at_ms < ?1)",
        params![cutoff_ms.unwrap_or(i64::MAX), limit],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortexkit_role_tool_display::{DisplayKind, Principal};

    fn file() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS {
            conn.execute_batch(migration.statements).unwrap();
        }
        conn
    }

    fn detail(writer: &str, call_key: &str, body: &str, at: i64) -> Card {
        let named = |module: &str| Principal::Reserved {
            module_id: module.into(),
        };
        Card {
            runner: principal_json(&named("broca")).unwrap(),
            call_key: call_key.into(),
            stored: Stored {
                writer: named(writer),
                kind: DisplayKind::Detail,
                schema_pin: "tp2:bash".into(),
                body: body.as_bytes().to_vec(),
                stored_at_ms: at,
            },
        }
    }

    #[test]
    fn a_detail_reads_as_it_was_written_and_takes_little_room() {
        let conn = file();
        let output = r#"{"output":"test a_row_is_kept ... ok\n"}"#.repeat(500);
        let details = [
            detail("aft", "h4:1", &output, 10),
            detail("cerebellum", "h4:1", "{}", 11),
            detail("aft", "h4:2", "", 12),
        ];
        for detail in &details {
            insert(&conn, detail).unwrap();
        }
        let runner = &details[0].runner;
        let of = |call: &str| of_call(&conn, runner, call).unwrap();
        assert_eq!(of("h4:1"), details[..2]);
        assert_eq!(of("h4:2"), details[2..]);
        assert!(of("h4:3").is_empty());
        assert!(of_call(&conn, "{}", "h4:1").unwrap().is_empty());
        assert_eq!(writers(&conn, runner, "h4:1").unwrap().len(), 2);
        let kept: i64 = conn
            .query_row("SELECT max(length(body)) FROM details", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(kept < output.len() as i64 / 20, "{kept}");

        let length = output.len() as i64;
        assert_eq!(count_call(&conn, runner, "h4:1", 10).unwrap(), (1, length));
        assert_eq!(
            count_call(&conn, runner, "h4:1", 11).unwrap(),
            (2, length + 2)
        );
        let mut calls = BTreeSet::new();
        calls_since(&conn, 11, &mut calls).unwrap();
        assert_eq!(calls.len(), 2);

        assert_eq!(delete_call(&conn, runner, "h4:1", 10).unwrap(), 1);
        assert_eq!(of("h4:1"), details[1..2]);
        // The oldest go first.
        assert_eq!(prune(&conn, Some(11), 5).unwrap(), 0);
        assert_eq!(prune(&conn, None, 1).unwrap(), 1);
        assert!(of("h4:1").is_empty());
        assert_eq!(of("h4:2").len(), 1);
    }

    /// A body that was damaged on the disk isn't shown as something else.
    #[test]
    fn a_damaged_detail_is_left_out() {
        let conn = file();
        let one = detail("aft", "h4:1", "some output", 10);
        insert(&conn, &one).unwrap();
        for broken in [
            "UPDATE details SET size = size - 1",
            "UPDATE details SET body = x'00'",
        ] {
            conn.execute(broken, []).unwrap();
            assert!(of_call(&conn, &one.runner, "h4:1").unwrap().is_empty());
        }
    }
}
