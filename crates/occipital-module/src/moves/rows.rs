//! The rows a move carries for a set of sessions, copied whole from the four
//! files they live in.
//!
//! Every table here is keyed so a row means the same on any computer: by
//! session name, by the runner that minted a call and its call key, or by a
//! sender and its send id. So a row is exported as its column values, and
//! the receiver keeps any existing payload. Pins and riding notices take the
//! incoming session because their call can move between sessions.
//!
//! Tool records and details carry no session; they belong to the sessions
//! whose calls they answer, found through the call pins.

use std::collections::{BTreeMap, BTreeSet};

use cortexkit_store::{SqliteStore, StoreError};
use rusqlite::types::Value as Sql;
use subc_protocol::Principal;

use crate::display::cards::{self, Card};
use crate::display::details;
use crate::display::pins::{self, Pinned};
use crate::display::store::Stored;

/// The four files, as a move reads and writes them.
pub(crate) struct Files<'a> {
    pub records: &'a SqliteStore,
    /// The cards and pins from before that file, which are only read and deleted.
    pub old_records: Option<&'a SqliteStore>,
    pub details: &'a SqliteStore,
    /// The details from before that file, which are only read and deleted.
    pub old_details: Option<&'a SqliteStore>,
    pub notices: &'a SqliteStore,
    pub store: &'a SqliteStore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum File {
    Records,
    Details,
    Notices,
    Store,
}

/// How a table's rows are chosen for a set of sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Belongs {
    /// Its `session` column names one of them.
    Session,
    /// It answers a call the sessions' call pins name: its `runner` column is
    /// the minting runner's principal, its `call_key` the call's key.
    Call,
}

pub(crate) struct Table {
    /// The name a row carries in the stream.
    pub name: &'static str,
    file: File,
    sql_name: &'static str,
    /// Every column, in the order a row carries them. A test checks this
    /// against the table, so a column added later is never left behind.
    columns: &'static [&'static str],
    /// The primary key's columns, which delete a row.
    key: &'static [&'static str],
    belongs: Belongs,
}

impl Table {
    pub(crate) fn restore_columns(&self) -> (&'static str, String) {
        (self.sql_name, self.columns.join(","))
    }
}

const WRITE_COLUMNS: &[&str] = &[
    "key",
    "writer",
    "runner",
    "call_key",
    "kind",
    "schema_pin",
    "body",
    "stored_at_ms",
];

/// Call pins come first: the tool records and details that follow are chosen
/// by them, on export and on delete.
pub(crate) const TABLES: &[Table] = &[
    Table {
        name: "call_pins",
        file: File::Records,
        sql_name: "display_call_pins",
        columns: &["runner", "call_key", "session", "pin", "seen_at_ms"],
        key: &["runner", "call_key"],
        belongs: Belongs::Session,
    },
    Table {
        name: "records",
        file: File::Records,
        sql_name: "display_writes",
        columns: WRITE_COLUMNS,
        key: &["key"],
        belongs: Belongs::Call,
    },
    Table {
        name: "details",
        file: File::Details,
        sql_name: "display_writes",
        columns: WRITE_COLUMNS,
        key: &["key"],
        belongs: Belongs::Call,
    },
    Table {
        name: "notices",
        file: File::Notices,
        sql_name: "notices",
        columns: &[
            "runner",
            "call_key",
            "sender",
            "send_id",
            "session",
            "text",
            "delivered_as",
            "speaks_for",
            "position",
            "seen_at_ms",
        ],
        key: &["runner", "call_key", "sender", "send_id"],
        belongs: Belongs::Session,
    },
    Table {
        name: "wake_records",
        file: File::Notices,
        sql_name: "wake_records",
        columns: &[
            "session",
            "sender",
            "send_id",
            "runner",
            "body",
            "written_at_ms",
        ],
        key: &["session", "sender", "send_id"],
        belongs: Belongs::Session,
    },
    // A computer whose Occipital predates this table refuses the stream as
    // naming an unknown table, so the records are never dropped on the way.
    Table {
        name: "notice_records",
        file: File::Notices,
        sql_name: "notice_records",
        columns: &[
            "session",
            "sender",
            "send_id",
            "runner",
            "body",
            "written_at_ms",
        ],
        key: &["session", "sender", "send_id"],
        belongs: Belongs::Session,
    },
    Table {
        name: "sends",
        file: File::Notices,
        sql_name: "sends",
        columns: &[
            "runner",
            "session",
            "mid",
            "sender",
            "send_id",
            "seen_at_ms",
        ],
        key: &["runner", "session", "mid"],
        belongs: Belongs::Session,
    },
    Table {
        name: "queued_sends",
        file: File::Store,
        sql_name: "harness_app_send_queue",
        columns: &[
            "session",
            "client_message_id",
            "harness",
            "send_id",
            "accepted_at",
            "steer_until",
            "state",
            "reason",
            "ended_at",
        ],
        key: &["session", "client_message_id"],
        belongs: Belongs::Session,
    },
    Table {
        name: "send_waits",
        file: File::Store,
        sql_name: "harness_app_send_wait",
        columns: &[
            "session",
            "client_message_id",
            "runner_code",
            "retry_after_ms",
            "cause",
        ],
        key: &["session", "client_message_id"],
        belongs: Belongs::Session,
    },
    Table {
        name: "send_words",
        file: File::Store,
        sql_name: "harness_app_send_words",
        columns: &["session", "client_message_id", "text", "parts", "sent_at"],
        key: &["session", "client_message_id"],
        belongs: Belongs::Session,
    },
];

pub(crate) fn table(name: &str) -> Option<&'static Table> {
    TABLES.iter().find(|table| table.name == name)
}

impl Table {
    pub(crate) fn columns(&self) -> usize {
        self.columns.len()
    }

    /// Where a row of this table names its session, if it does.
    pub(crate) fn session_column(&self) -> Option<usize> {
        self.columns.iter().position(|name| *name == "session")
    }

    fn position(&self, column: &str) -> usize {
        // Every name looked up here is one of the table's own columns, which
        // the schema test checks.
        self.columns
            .iter()
            .position(|name| *name == column)
            .unwrap_or(0)
    }
}

/// One row: its table and its column values.
pub(crate) type Row = (&'static Table, Vec<Sql>);

/// A card or a detail as the row that a stream carries, in [`WRITE_COLUMNS`]'
/// order.
pub(crate) fn card_values(card: Card) -> Option<Vec<Sql>> {
    let key = card.key()?;
    let writer = crate::display::store::principal_json(&card.stored.writer).ok()?;
    let Card {
        runner,
        call_key,
        stored,
    } = card;
    Some(vec![
        Sql::Blob(key),
        Sql::Text(writer),
        Sql::Text(runner),
        Sql::Text(call_key),
        Sql::Text(stored.kind.as_str().to_owned()),
        Sql::Text(stored.schema_pin),
        Sql::Blob(stored.body),
        Sql::Integer(stored.stored_at_ms),
    ])
}

/// Keeps a carried row of `records`, or of `details`, unless a write with its key is
/// here. Returns whether it was kept.
fn import_card(
    conn: &rusqlite::Connection,
    values: &[Sql],
    is_detail: bool,
) -> rusqlite::Result<bool> {
    let [Sql::Blob(key), Sql::Text(writer), Sql::Text(runner), Sql::Text(call_key), Sql::Text(kind), Sql::Text(schema_pin), Sql::Blob(body), Sql::Integer(at)] =
        values
    else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    let failed = |error: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    let card = Card {
        runner: runner.clone(),
        call_key: call_key.clone(),
        stored: Stored {
            writer: serde_json::from_str(writer).map_err(failed)?,
            kind: serde_json::from_value(kind.clone().into()).map_err(failed)?,
            schema_pin: schema_pin.clone(),
            body: body.clone(),
            stored_at_ms: *at,
        },
    };
    let same = |kept: &Card| kept.key().as_ref() == Some(key);
    let kept = match is_detail {
        true => details::of_call(conn, runner, call_key)?,
        false => cards::of_call(conn, runner, call_key)?,
    };
    if kept.iter().any(same) {
        return Ok(false);
    }
    match is_detail {
        true => details::insert(conn, &card)?,
        false => cards::insert(conn, &card)?,
    }
    Ok(true)
}

/// A carried row of `call_pins`, in the order of that table's columns.
fn carried_pin(values: &[Sql]) -> rusqlite::Result<Pinned> {
    let [Sql::Text(runner), Sql::Text(call_key), Sql::Text(session), Sql::Text(pin), Sql::Integer(at)] =
        values
    else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    Ok(Pinned {
        runner: runner.clone(),
        call_key: call_key.clone(),
        session: session.clone(),
        pin: pin.clone(),
        seen_at_ms: *at,
    })
}

/// Whether a carried write is of this kind. Live output comes with the details and
/// stays in the table it is replaced in.
fn is_kind(values: &[Sql], kind: &str) -> bool {
    matches!(values.get(4), Some(Sql::Text(of)) if of == kind)
}

/// A message that this module keeps for a runner that couldn't take it goes
/// along as one that wasn't delivered because of the move, which it is: only this
/// computer would send it again, and it goes on doing so when the move is broken
/// off.
const KEPT: &str = "state='queued' AND EXISTS (SELECT 1 FROM harness_app_send_retry r \
    WHERE r.session=harness_app_send_queue.session \
    AND r.client_message_id=harness_app_send_queue.client_message_id)";

/// The SQL that reads `column` for the stream of a move.
fn read_as(table: &Table, column: &str) -> String {
    let told = match (table.name, column) {
        ("queued_sends", "state") => "'unsent'",
        ("queued_sends", "reason") => "'session_moving'",
        ("queued_sends", "ended_at") => "accepted_at",
        _ => return column.to_owned(),
    };
    format!("CASE WHEN {KEPT} THEN {told} ELSE {column} END")
}

impl Files<'_> {
    /// The calls of the sessions in a JSON list, each once. The old file can still have
    /// one in the session that it was in before.
    pub(crate) fn calls(&self, sessions: &str) -> Result<Vec<Pinned>, StoreError> {
        let of_sessions = |conn: &rusqlite::Connection| {
            let mut calls = conn.prepare(
                "SELECT runner, call_key, session, pin, seen_at_ms FROM display_call_pins
                 WHERE session IN (SELECT value FROM json_each(?1))",
            )?;
            let calls = calls.query_map([sessions], |row| {
                Ok(Pinned {
                    runner: row.get(0)?,
                    call_key: row.get(1)?,
                    session: row.get(2)?,
                    pin: row.get(3)?,
                    seen_at_ms: row.get(4)?,
                })
            })?;
            calls.collect::<rusqlite::Result<Vec<_>>>()
        };
        let old = match self.old_records {
            Some(old) => old.with_read(of_sessions)?,
            None => Vec::new(),
        };
        self.records.with_read(|conn| {
            let mut calls = of_sessions(conn)?;
            for call in old {
                if !pins::has(conn, &call.runner, &call.call_key)? {
                    calls.push(call);
                }
            }
            Ok(calls)
        })
    }

    /// The files that hold details, and whether it is the older one, which has
    /// them as they came.
    pub(crate) fn details_files(&self) -> impl Iterator<Item = (&SqliteStore, bool)> {
        let old = self.old_details.map(|old| (old, true));
        std::iter::once((self.details, false)).chain(old)
    }

    fn file(&self, file: File) -> &SqliteStore {
        match file {
            File::Records => self.records,
            File::Details => self.details,
            File::Notices => self.notices,
            File::Store => self.store,
        }
    }

    /// Write matching rows directly from SQLite's cursor. Only pin identities
    /// cross database boundaries: a detail lives in a different file from
    /// the pin that places it in a session.
    pub(crate) fn export(
        &self,
        sessions: &BTreeSet<String>,
        mut each: impl FnMut(Row) -> Result<(), String>,
    ) -> Result<BTreeMap<&'static str, u64>, String> {
        let sessions = serde_json::to_string(sessions).map_err(|e| e.to_string())?;
        let calls = self.calls(&sessions).map_err(|e| e.to_string())?;
        let mut counts = BTreeMap::new();
        for table in TABLES {
            let mut count = 0;
            let mut emit = |values: Vec<Sql>| -> rusqlite::Result<()> {
                each((table, values)).map_err(|e| {
                    rusqlite::Error::ToSqlConversionFailure(std::io::Error::other(e).into())
                })?;
                count += 1;
                Ok(())
            };
            let values = |row: &rusqlite::Row<'_>| -> rusqlite::Result<Vec<Sql>> {
                (0..table.columns()).map(|i| row.get(i)).collect()
            };
            let columns = table.columns.iter();
            let columns: Vec<String> = columns.map(|column| read_as(table, column)).collect();
            let select = format!("SELECT {} FROM {}", columns.join(","), table.sql_name);
            if table.name == "call_pins" {
                for call in &calls {
                    let call = call.clone();
                    emit(vec![
                        Sql::Text(call.runner),
                        Sql::Text(call.call_key),
                        Sql::Text(call.session),
                        Sql::Text(call.pin),
                        Sql::Integer(call.seen_at_ms),
                    ])
                    .map_err(|e| e.to_string())?;
                }
            } else if table.belongs == Belongs::Call {
                let by_call = format!("{select} WHERE runner=?1 AND call_key=?2");
                let older = |conn: &rusqlite::Connection, runner: &str, call: &str| {
                    let mut stmt = conn.prepare_cached(&by_call)?;
                    let rows = stmt.query_map([runner, call], values)?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()
                };
                for call in &calls {
                    let runner = crate::display::store::principal_json(&Principal::Reserved {
                        module_id: call.runner.clone(),
                    })
                    .map_err(|e| e.to_string())?;
                    let mut rows = Vec::new();
                    if table.file == File::Records {
                        // The old file first, as everybody reads the two.
                        if let Some(old) = self.old_records {
                            let taken = |conn: &rusqlite::Connection| {
                                let mut rows = older(conn, &runner, &call.call_key)?;
                                let cards = cards::of_call(conn, &runner, &call.call_key)?;
                                rows.extend(cards.into_iter().filter_map(card_values));
                                Ok(rows)
                            };
                            rows = old.with_read(taken).map_err(|e| e.to_string())?;
                        }
                        let of_call = |conn: &rusqlite::Connection| {
                            cards::of_call(conn, &runner, &call.call_key)
                        };
                        let cards = self.records.with_read(of_call).map_err(|e| e.to_string())?;
                        let cards: Vec<_> = cards.into_iter().filter_map(card_values).collect();
                        let is_new = |row: &Vec<Sql>| !cards.iter().any(|card| card[0] == row[0]);
                        rows.retain(is_new);
                        rows.extend(cards);
                    } else {
                        for (file, is_old) in self.details_files() {
                            let taken = |conn: &rusqlite::Connection| {
                                let mut rows = older(conn, &runner, &call.call_key)?;
                                if !is_old {
                                    let kept = details::of_call(conn, &runner, &call.call_key)?;
                                    rows.extend(kept.into_iter().filter_map(card_values));
                                }
                                Ok(rows)
                            };
                            rows.extend(file.with_read(taken).map_err(|e| e.to_string())?);
                        }
                    }
                    for row in rows {
                        emit(row).map_err(|e| e.to_string())?;
                    }
                }
            } else {
                const MOVED: &str = "session IN (SELECT value FROM json_each(?1))";
                // An exact-session record goes along. A row carried from another
                // session resolves only a unique sender/send.
                let named = |name: &str| {
                    format!(
                        "({MOVED} OR ((sender,send_id) IN (SELECT sender,send_id FROM sends WHERE {MOVED} UNION SELECT sender,send_id FROM notices WHERE {MOVED}) AND NOT EXISTS (SELECT 1 FROM {name} other WHERE other.sender={name}.sender AND other.send_id={name}.send_id AND other.session!={name}.session)))"
                    )
                };
                let which = match table.name {
                    "wake_records" => named("wake_records"),
                    // A wake can be drawn with a record that its writer keeps for
                    // the wake's session, which no send names.
                    "notice_records" => format!(
                        "{} OR (session,sender,send_id) IN (SELECT session, json_extract(CAST(body AS TEXT),'$.notice_record.writer'), json_extract(CAST(body AS TEXT),'$.notice_record.id') FROM wake_records WHERE {})",
                        named("notice_records"),
                        named("wake_records"),
                    ),
                    // The words of a message that nobody lists any more are about to
                    // be removed here.
                    "send_words" => format!(
                        "{MOVED} AND EXISTS (SELECT 1 FROM harness_app_send_queue q WHERE q.session=harness_app_send_words.session AND q.client_message_id=harness_app_send_words.client_message_id)"
                    ),
                    _ => MOVED.to_owned(),
                };
                let select = format!("{select} WHERE {which}");
                self.file(table.file)
                    .with_conn(|conn| {
                        let mut stmt = conn.prepare(&select)?;
                        let mut rows = stmt.query([&sessions])?;
                        while let Some(row) = rows.next()? {
                            emit(values(row)?)?;
                        }
                        Ok(())
                    })
                    .map_err(|e| e.to_string())?;
            }
            counts.insert(table.name, count);
        }
        Ok(counts)
    }

    /// Delete only waiting-send keys recorded in the prepared stream.
    pub(crate) fn delete_waiting_sends(&self, rows: &[Row]) -> Result<u64, String> {
        self.store
            .with_conn_fenced(|tx| {
                let mut n = 0;
                for (table, row) in rows.iter().filter(|(table, _)| table.file == File::Store) {
                    let predicate = table
                        .key
                        .iter()
                        .map(|col| format!("{col} = ?"))
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    let mut stmt = tx.prepare_cached(&format!(
                        "DELETE FROM {} WHERE {predicate}",
                        table.sql_name
                    ))?;
                    n += stmt.execute(rusqlite::params_from_iter(
                        table.key.iter().map(|col| &row[table.position(col)]),
                    ))? as u64;
                }
                Ok(n)
            })
            .map_err(|e| e.to_string())
    }

    /// Insert missing payloads and follow the stream's call associations.
    /// Each file's share of this batch is committed in one transaction.
    /// Returns how many rows were inserted or reassociated.
    pub(crate) fn import(&self, rows: &[Row]) -> Result<u64, String> {
        let mut by_file: BTreeMap<File, Vec<&Row>> = BTreeMap::new();
        for row in rows {
            by_file.entry(row.0.file).or_default().push(row);
        }
        let mut inserted = 0;
        for (file, rows) in by_file {
            inserted += self
                .file(file)
                .with_conn_fenced(|tx| {
                    let mut n = 0;
                    for (table, values) in rows {
                        if table.name == "call_pins" {
                            n += u64::from(pins::keep(tx, &carried_pin(values)?, true)?);
                            continue;
                        }
                        let is_detail = table.name == "details" && is_kind(values, "detail");
                        if table.name == "records" || is_detail {
                            n += u64::from(import_card(tx, values, is_detail)?);
                            continue;
                        }
                        let mut insert = format!(
                            "INSERT OR IGNORE INTO {} ({}) VALUES ({})",
                            table.sql_name,
                            table.columns.join(", "),
                            (1..=table.columns.len())
                                .map(|i| format!("?{i}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        if table.name == "notices" {
                            insert.push_str(&format!(" ON CONFLICT ({}) DO UPDATE SET session=excluded.session WHERE session!=excluded.session",table.key.join(",")));
                        }
                        let mut statement = tx.prepare_cached(&insert)?;
                        n += statement.execute(rusqlite::params_from_iter(values.iter()))? as u64;
                        if table.name == "notice_records" {
                            // The words of a call live nowhere else, and this
                            // computer may not have met its voice module yet.
                            tx.execute(
                                "INSERT OR IGNORE INTO notice_records_kept (sender) SELECT ?1 \
                                 WHERE json_extract(CAST(?2 AS TEXT),'$.view') = 'call:1'",
                                rusqlite::params![values[1], values[4]],
                            )?;
                        }
                    }
                    Ok(n)
                })
                .map_err(|error| error.to_string())?;
        }
        Ok(inserted)
    }
}

#[cfg(test)]
pub(crate) mod tests;
