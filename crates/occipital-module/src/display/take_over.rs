//! Takes the cards and pins of `display.db` over into the compact file.
//!
//! The old file holds millions of rows, and making it small where it stands keeps
//! providers' writes waiting for ten minutes. So its rows are copied a few hundred at a
//! time while everything goes on, and until that is done whoever looks for one asks
//! both files. What was already in the new file always wins.
//!
//! A step reads the old file while it holds the new one's writer. Who deletes rows
//! deletes them in the old file first, so no step brings back what was deleted.

use cortexkit_store::{SqliteStore, StoreError};
use rusqlite::{params, Connection, OptionalExtension};

use super::cards::{self, Card};
use super::pins::{self, Pinned};
use super::store::Stored;

/// How far each part has come, and when it was done.
pub(crate) const TABLES: &str = "
CREATE TABLE taken (
  part TEXT PRIMARY KEY NOT NULL, upto TEXT NOT NULL, done_at_ms INTEGER) WITHOUT ROWID;";

/// The parts, in the order they are taken over.
const PARTS: [Part; 3] = [Part::Pins, Part::Cards, Part::Writes];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Pins,
    /// Cards in the compact form, which the old file held since 0.1.10.
    Cards,
    /// Those from before.
    Writes,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Pins => "pins",
            Self::Cards => "cards",
            Self::Writes => "writes",
        }
    }
}

fn is_done(conn: &Connection, part: Part) -> rusqlite::Result<Option<i64>> {
    let done = "SELECT done_at_ms FROM taken WHERE part = ?1";
    let mut done = conn.prepare_cached(done)?;
    let done = done.query_row([part.name()], |row| row.get(0)).optional()?;
    Ok(done.flatten())
}

/// When all of it was taken over, in ms.
pub(crate) fn done_at(new: &Connection) -> rusqlite::Result<Option<i64>> {
    let mut last = None;
    for part in PARTS {
        match is_done(new, part)? {
            Some(at) => last = last.max(Some(at)),
            None => return Ok(None),
        }
    }
    Ok(last)
}

/// Begins anew, after another build wrote to the old file once more.
pub(crate) fn begin_again(new: &Connection) -> rusqlite::Result<()> {
    new.execute("DELETE FROM taken", []).map(|_| ())
}

/// Copies the next `limit` rows. Returns whether there may be more.
pub(crate) fn step(
    old: &SqliteStore,
    new: &SqliteStore,
    limit: i64,
    now_ms: i64,
) -> Result<bool, StoreError> {
    new.with_conn_fenced(|tx| {
        let mut part = None;
        for one in PARTS {
            if is_done(tx, one)?.is_none() {
                part = Some(one);
                break;
            }
        }
        let Some(part) = part else {
            return Ok(false);
        };
        let upto: String = tx
            .prepare_cached("SELECT upto FROM taken WHERE part = ?1")?
            .query_row([part.name()], |row| row.get(0))
            .optional()?
            .unwrap_or_default();
        let copied = old.with_read(|old| match part {
            Part::Pins => copy_pins(old, tx, &upto, limit),
            Part::Cards => copy_cards(old, tx, &upto, limit),
            Part::Writes => copy_writes(old, tx, &upto, limit),
        });
        let next = copied.map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
        let done = next.is_none().then_some(now_ms);
        tx.prepare_cached(
            "INSERT INTO taken (part, upto, done_at_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT (part) DO UPDATE SET upto = excluded.upto, done_at_ms = excluded.done_at_ms",
        )?
        .execute(params![part.name(), next.unwrap_or(upto), done])?;
        Ok(true)
    })
}

/// Where a part goes on, as it is kept: the last row's key as JSON.
fn place<T: serde::Serialize>(key: &T) -> rusqlite::Result<String> {
    serde_json::to_string(key).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
}

fn from_place<T: serde::de::DeserializeOwned + Default>(upto: &str) -> T {
    serde_json::from_str(upto).unwrap_or_default()
}

fn copy_pins(
    old: &Connection,
    new: &Connection,
    upto: &str,
    limit: i64,
) -> rusqlite::Result<Option<String>> {
    let (runner, call_key): (String, String) = from_place(upto);
    let mut rows = old.prepare_cached(
        "SELECT runner, call_key, session, pin, seen_at_ms FROM display_call_pins
         WHERE (runner, call_key) > (?1, ?2) ORDER BY runner, call_key LIMIT ?3",
    )?;
    let mut rows = rows.query(params![runner, call_key, limit])?;
    let mut last = None;
    while let Some(row) = rows.next()? {
        let call = Pinned {
            runner: row.get(0)?,
            call_key: row.get(1)?,
            session: row.get(2)?,
            pin: row.get(3)?,
            seen_at_ms: row.get(4)?,
        };
        pins::keep(new, &call, false)?;
        last = Some((call.runner, call.call_key));
    }
    last.as_ref().map(place).transpose()
}

/// Keeps a write in the new file, unless one with its key is there.
fn keep(new: &Connection, card: &Card) -> rusqlite::Result<()> {
    let key = card.key();
    let kept = cards::of_call(new, &card.runner, &card.call_key)?;
    if kept.iter().any(|kept| kept.key() == key) {
        return Ok(());
    }
    cards::insert(new, card)
}

fn copy_cards(
    old: &Connection,
    new: &Connection,
    upto: &str,
    limit: i64,
) -> rusqlite::Result<Option<String>> {
    let (cards, next) = cards::after(old, &from_place(upto), limit)?;
    for card in &cards {
        keep(new, card)?;
    }
    next.as_ref().map(place).transpose()
}

fn copy_writes(
    old: &Connection,
    new: &Connection,
    upto: &str,
    limit: i64,
) -> rusqlite::Result<Option<String>> {
    let upto: String = from_place(upto);
    let mut rows = old.prepare_cached(
        "SELECT key, writer, kind, schema_pin, body, stored_at_ms, runner, call_key
         FROM display_writes WHERE key > CAST(?1 AS BLOB) ORDER BY key LIMIT ?2",
    )?;
    let mut rows = rows.query(params![upto, limit])?;
    let mut last = None;
    while let Some(row) = rows.next()? {
        // A key is a list in JSON, so it is text.
        last = Some(String::from_utf8_lossy(row.get_ref(0)?.as_blob()?).into_owned());
        let kind = serde_json::Value::String(row.get(2)?);
        // One that can't be read was never shown either.
        let (Ok(writer), Ok(kind)) = (
            serde_json::from_str(row.get_ref(1)?.as_str()?),
            serde_json::from_value(kind),
        ) else {
            continue;
        };
        let card = Card {
            runner: row.get(6)?,
            call_key: row.get(7)?,
            stored: Stored {
                writer,
                kind,
                schema_pin: row.get(3)?,
                body: row.get(4)?,
                stored_at_ms: row.get(5)?,
            },
        };
        keep(new, &card)?;
    }
    last.as_ref().map(place).transpose()
}
