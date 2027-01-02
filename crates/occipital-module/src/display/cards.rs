//! The writes of the records file in few bytes.
//!
//! A card's words take 270 bytes on average, and its row in `display_writes` took
//! 1,500: the writer, the runner and the tool's version stood in each row, and
//! in two indexes again. Here they stand once ([`NAMES`]), and so does the
//! beginning that all call keys of a chat share. A body is compressed against the
//! first one of the same kind, whose member names it shares. That makes about 180
//! bytes of a card.
//!
//! Writes from before stood in `display_writes`. They are taken over in the background
//! ([`super::take_over`]), and until that is done a write is looked for there as well.

use std::collections::BTreeSet;

use cortexkit_role_tool_display::{idempotency_key, DisplayKind, DisplayWrite, Principal};
use cortexkit_store::Migration;
use rusqlite::{params, Connection, OptionalExtension};

use super::store::{principal_json, Stored};

/// The tables' version is counted on its own, so an earlier build, which doesn't
/// know them, still opens the file after an undo.
pub(crate) const NAMESPACE: &str = "display_cards";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE card_names (
  id INTEGER PRIMARY KEY, writer TEXT NOT NULL, runner TEXT NOT NULL,
  kind TEXT NOT NULL, schema_pin TEXT NOT NULL, sample BLOB NOT NULL,
  UNIQUE (writer, runner, kind, schema_pin));
CREATE TABLE card_chats (id INTEGER PRIMARY KEY, prefix TEXT NOT NULL UNIQUE);
CREATE TABLE cards (
  chat INTEGER NOT NULL, call TEXT NOT NULL, name INTEGER NOT NULL,
  stored_at_ms INTEGER NOT NULL, body BLOB NOT NULL,
  PRIMARY KEY (chat, call, name)) WITHOUT ROWID;
CREATE INDEX cards_age ON cards (stored_at_ms);",
}];

/// How a body is kept: as it is, or compressed against its sample.
const PLAIN: u8 = 0;
const PACKED: u8 = 1;
/// More of a sample doesn't make bodies smaller, and it stands in a table that is
/// read for each card.
const SAMPLE: usize = 4_096;

/// A write with the runner whose call it is for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Card {
    pub runner: String,
    pub call_key: String,
    pub stored: Stored,
}

/// A call key's beginning, which the calls of a chat share, and the rest.
fn split(call_key: &str) -> (&str, &str) {
    let at = call_key.find([':', '/']).unwrap_or(0);
    call_key.split_at(at)
}

fn pack(body: &[u8], sample: &[u8]) -> Vec<u8> {
    let mut packed = vec![PACKED];
    packed.extend(lz4_flex::block::compress_prepend_size_with_dict(
        body, sample,
    ));
    if packed.len() <= body.len() {
        return packed;
    }
    let mut plain = vec![PLAIN];
    plain.extend(body);
    plain
}

fn unpack(kept: &[u8], sample: &[u8]) -> Option<Vec<u8>> {
    match kept.split_first()? {
        (&PLAIN, body) => Some(body.to_vec()),
        (&PACKED, body) => lz4_flex::block::decompress_size_prepended_with_dict(body, sample).ok(),
        _ => None,
    }
}

/// The key a write is known by: its writer, runner, call and kind in one canonical
/// JSON list (`tool-display/v1` §2). A call has at most one write for each key.
pub(crate) fn key(
    writer: &Principal,
    runner: &str,
    call_key: &str,
    kind: &DisplayKind,
) -> Option<Vec<u8>> {
    let write = DisplayWrite::new(
        serde_json::from_str(runner).ok()?,
        call_key.to_owned(),
        kind.clone(),
        String::new(),
        serde_json::Map::new(),
    );
    idempotency_key(writer, &write).ok()
}

impl Card {
    pub(crate) fn key(&self) -> Option<Vec<u8>> {
        let Stored { writer, kind, .. } = &self.stored;
        key(writer, &self.runner, &self.call_key, kind)
    }
}

/// Keeps `card`. The caller has looked that no write with its key is kept.
pub(crate) fn insert(conn: &Connection, card: &Card) -> rusqlite::Result<()> {
    let stored = &card.stored;
    let failed = |error: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    let writer = principal_json(&stored.writer).map_err(failed)?;
    let named = params![writer, card.runner, stored.kind.as_str(), stored.schema_pin];
    let mut find = conn.prepare_cached(
        "SELECT id, sample FROM card_names
         WHERE writer = ?1 AND runner = ?2 AND kind = ?3 AND schema_pin = ?4",
    )?;
    let found = find.query_row(named, |row| Ok((row.get(0)?, row.get(1)?)));
    let (name, sample): (i64, Vec<u8>) = match found.optional()? {
        Some(found) => found,
        None => {
            let sample = &stored.body[..stored.body.len().min(SAMPLE)];
            conn.execute(
                "INSERT INTO card_names (writer, runner, kind, schema_pin, sample)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    writer,
                    card.runner,
                    stored.kind.as_str(),
                    stored.schema_pin,
                    sample
                ],
            )?;
            (conn.last_insert_rowid(), sample.to_vec())
        }
    };
    let (prefix, call) = split(&card.call_key);
    conn.prepare_cached("INSERT OR IGNORE INTO card_chats (prefix) VALUES (?1)")?
        .execute([prefix])?;
    conn.prepare_cached(
        "INSERT OR IGNORE INTO cards (chat, call, name, stored_at_ms, body)
         VALUES ((SELECT id FROM card_chats WHERE prefix = ?1), ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        prefix,
        call,
        name,
        stored.stored_at_ms,
        pack(&stored.body, &sample)
    ])?;
    Ok(())
}

/// A card's place in the file, in which cards are taken over: its chat, its call and
/// its name.
pub(crate) type Place = (i64, String, i64);

/// At most `limit` cards after a place, and the place of the last one, `None` when there
/// are no more.
pub(crate) fn after(
    conn: &Connection,
    place: &Place,
    limit: i64,
) -> rusqlite::Result<(Vec<Card>, Option<Place>)> {
    let mut statement = conn.prepare_cached(
        "SELECT n.writer, n.kind, n.schema_pin, n.sample, c.body, c.stored_at_ms,
                n.runner, h.prefix || c.call, c.chat, c.call, c.name
         FROM cards c JOIN card_names n ON n.id = c.name JOIN card_chats h ON h.id = c.chat
         WHERE (c.chat, c.call, c.name) > (?1, ?2, ?3)
         ORDER BY c.chat, c.call, c.name LIMIT ?4",
    )?;
    let mut rows = statement.query(params![place.0, place.1, place.2, limit])?;
    let (mut cards, mut last) = (Vec::new(), None);
    while let Some(row) = rows.next()? {
        last = Some((row.get(8)?, row.get(9)?, row.get(10)?));
        if let Some(stored) = stored(row)? {
            let (runner, call_key) = (row.get(6)?, row.get(7)?);
            cards.push(Card {
                runner,
                call_key,
                stored,
            });
        }
    }
    Ok((cards, last))
}

/// The write in a row that begins with its writer, kind, pin, sample, body and time.
/// One that can't be read is left out, never guessed.
fn stored(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Stored>> {
    let kind = serde_json::Value::String(row.get(1)?);
    let body = unpack(row.get_ref(4)?.as_blob()?, row.get_ref(3)?.as_blob()?);
    let (Ok(writer), Ok(kind), Some(body)) = (
        serde_json::from_str(row.get_ref(0)?.as_str()?),
        serde_json::from_value(kind),
        body,
    ) else {
        return Ok(None);
    };
    Ok(Some(Stored {
        writer,
        kind,
        schema_pin: row.get(2)?,
        body,
        stored_at_ms: row.get(5)?,
    }))
}

/// The writes kept here for one call of `runner`.
pub(crate) fn of_call(
    conn: &Connection,
    runner: &str,
    call_key: &str,
) -> rusqlite::Result<Vec<Card>> {
    let (prefix, call) = split(call_key);
    let mut statement = conn.prepare_cached(
        "SELECT n.writer, n.kind, n.schema_pin, n.sample, c.body, c.stored_at_ms
         FROM cards c JOIN card_names n ON n.id = c.name
         WHERE c.chat = (SELECT id FROM card_chats WHERE prefix = ?1) AND c.call = ?2
           AND n.runner = ?3",
    )?;
    let mut rows = statement.query([prefix, call, runner])?;
    let mut cards = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(stored) = stored(row)? {
            cards.push(Card {
                runner: runner.to_owned(),
                call_key: call_key.to_owned(),
                stored,
            });
        }
    }
    Ok(cards)
}

/// Deletes the writes for one call that were kept at or before `cutoff_ms`, and
/// what the call's chat was known by with the last of them.
pub(crate) fn delete_call(
    conn: &Connection,
    runner: &str,
    call_key: &str,
    cutoff_ms: i64,
) -> rusqlite::Result<usize> {
    let (prefix, call) = split(call_key);
    let gone = conn
        .prepare_cached(
            "DELETE FROM cards
             WHERE chat = (SELECT id FROM card_chats WHERE prefix = ?1) AND call = ?2
               AND stored_at_ms <= ?4
               AND name IN (SELECT id FROM card_names WHERE runner = ?3)",
        )?
        .execute(params![prefix, call, runner, cutoff_ms])?;
    if gone > 0 {
        conn.prepare_cached(
            "DELETE FROM card_chats WHERE prefix = ?1
             AND NOT EXISTS (SELECT 1 FROM cards WHERE chat = card_chats.id)",
        )?
        .execute([prefix])?;
    }
    Ok(gone)
}

/// When the oldest write here was stored, in ms.
pub(crate) fn oldest_ms(conn: &Connection) -> rusqlite::Result<Option<i64>> {
    conn.query_row("SELECT MIN(stored_at_ms) FROM cards", [], |row| row.get(0))
}

/// The calls with a write stored at or after `since_ms`, or under a broken clock, as
/// their runner and key.
pub(crate) fn calls_since(
    conn: &Connection,
    since_ms: i64,
    calls: &mut BTreeSet<(String, String)>,
) -> rusqlite::Result<()> {
    let mut statement = conn.prepare(
        "SELECT n.runner, h.prefix || c.call
         FROM cards c JOIN card_names n ON n.id = c.name JOIN card_chats h ON h.id = c.chat
         WHERE c.stored_at_ms >= ?1 OR c.stored_at_ms <= 0",
    )?;
    for call in statement.query_map([since_ms], |row| Ok((row.get(0)?, row.get(1)?)))? {
        calls.insert(call?);
    }
    Ok(())
}

/// Deletes at most `limit` writes stored before `cutoff_ms`.
pub(crate) fn prune(conn: &Connection, cutoff_ms: i64, limit: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM cards WHERE (chat, call, name) IN (
           SELECT chat, call, name FROM cards WHERE stored_at_ms < ?1 LIMIT ?2)",
        [cutoff_ms, limit],
    )
}

/// Forgets the chats of which nothing is kept any more.
pub(crate) fn prune_chats(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM card_chats WHERE NOT EXISTS (
           SELECT 1 FROM cards WHERE chat = card_chats.id)",
        [],
    )
}

/// Whether the file has these tables: that of an earlier build doesn't.
pub(crate) fn are_there(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'cards')",
        [],
        |row| row.get(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS {
            conn.execute_batch(migration.statements).unwrap();
        }
        conn
    }

    fn card(call_key: &str, kind: DisplayKind, body: &str, at: i64) -> Card {
        let named = |module: &str| Principal::Reserved {
            module_id: module.into(),
        };
        Card {
            runner: principal_json(&named("broca")).unwrap(),
            call_key: call_key.into(),
            stored: Stored {
                writer: named("aft"),
                kind,
                schema_pin: "tp2:read".into(),
                body: body.as_bytes().to_vec(),
                stored_at_ms: at,
            },
        }
    }

    #[test]
    fn a_card_reads_as_it_was_written() {
        let conn = file();
        let body = |path: &str| {
            format!(
                r#"{{"durationMs":12,"outcome":"success","path":"{path}","kind":"file","lines":120}}"#
            )
        };
        let cards = [
            card("h4:1", DisplayKind::Record, &body("src/a.rs"), 10),
            card("h4:1", DisplayKind::Completion, "{}", 11),
            card("h4:2", DisplayKind::Record, &body("src/b.rs"), 12),
            card(
                "ses_1/msg_2/toolu_3",
                DisplayKind::Record,
                &body("ü.rs"),
                13,
            ),
            card("alone", DisplayKind::Record, "", 14),
        ];
        for card in &cards {
            insert(&conn, card).unwrap();
        }
        let of = |call: &str| of_call(&conn, &cards[0].runner, call).unwrap();
        assert_eq!(of("h4:1"), cards[..2]);
        assert_eq!(of("h4:2"), cards[2..3]);
        assert_eq!(of("ses_1/msg_2/toolu_3"), cards[3..4]);
        assert_eq!(of("alone"), cards[4..]);
        assert!(of("h4:").is_empty() && of("h4:10").is_empty() && of("2").is_empty());
        assert!(of_call(&conn, "{}", "h4:1").unwrap().is_empty());
        let size = "SELECT length(body) FROM cards WHERE call = ':2'";
        let size: i64 = conn.query_row(size, [], |row| row.get(0)).unwrap();
        assert!(size < 40, "{size}");
        assert_eq!(oldest_ms(&conn).unwrap(), Some(10));
        let mut calls = BTreeSet::new();
        calls_since(&conn, 13, &mut calls).unwrap();
        let calls: Vec<String> = calls.into_iter().map(|(_, call)| call).collect();
        assert_eq!(calls, ["alone", "ses_1/msg_2/toolu_3"]);
    }

    /// Nothing of a chat stays once its last card is gone.
    #[test]
    fn deleting_leaves_no_trace_of_a_chat() {
        let conn = file();
        let runner = card("h4:1", DisplayKind::Record, "{}", 10).runner;
        for (call, at) in [("h4:1", 10), ("h4:2", 20), ("h5:1", 30)] {
            insert(&conn, &card(call, DisplayKind::Record, "{}", at)).unwrap();
        }
        let chats = || -> Vec<String> {
            let mut all = conn
                .prepare("SELECT prefix FROM card_chats ORDER BY 1")
                .unwrap();
            let all = all.query_map([], |row| row.get(0)).unwrap();
            all.collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(delete_call(&conn, &runner, "h4:1", 9).unwrap(), 0);
        assert_eq!(delete_call(&conn, &runner, "h4:1", 10).unwrap(), 1);
        assert_eq!(chats(), ["h4", "h5"]);
        assert_eq!(delete_call(&conn, &runner, "h4:2", 99).unwrap(), 1);
        assert_eq!(chats(), ["h5"]);
        assert_eq!(prune(&conn, 30, 10).unwrap(), 0);
        assert_eq!(prune(&conn, 31, 10).unwrap(), 1);
        assert_eq!((prune_chats(&conn).unwrap(), chats().len()), (1, 0));
    }
}
