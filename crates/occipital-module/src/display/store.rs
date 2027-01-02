//! The display store: what tool providers write for their calls
//! (`tool-display/v1` §2), in two SQLite files beside the module's store.
//!
//! Records, completions and views are backed up: a provider writes each
//! record only once, so one lost in a restore never comes back. Details are
//! not: they are large and can hold file contents. So details live in their
//! own file ([`details`]), which the Engram catalog leaves out. Each file has its own
//! storage namespace, so its single-writer lease never contends with another
//! file's.
//!
//! Every write is stored once per `(attested writer, runner, call key, kind)`
//! and never changes: the same canonical bytes again are `already_stored`,
//! different bytes are refused. Bodies are not checked against a view here,
//! since the view is fetched later and off the write path; the join checks
//! them.
//!
//! Live output, what a running call has produced so far, is the exception
//! (tool-display §4.1): one body per call, which a write with a higher `seq`
//! replaces, until the call's detail arrives and takes its place. It lives
//! with the details, which it is a draft of.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cortexkit_role_tool_display::{
    idempotency_key, validate_write, DisplayKind, DisplayLimits, DisplayWrite, Principal,
    WriteReply,
};
use cortexkit_store::{open_sqlite, SqliteStore, StorageBackend, StorageDescriptor, StoreError};
use occipital_app_reader::tool_times::CallIdentity;
use rusqlite::{params, OptionalExtension};
use subc_protocol::ErrorBody;

use super::cards::{self, Card};
use super::details;
use super::pins::{self, Pinned};
use super::take_over;
use crate::store::OpenError;

/// The records file's name, in the module's data folder: records,
/// completions and views, backed up.
pub const FILE: &str = "cards.db";

/// Where they were kept until the beginning of 2027, in six times the room. What it holds
/// is taken over in the background ([`take_over`]), and the file is deleted some time
/// after that ([`open_old_records`]).
pub const OLD_FILE: &str = "display.db";

/// The details file's name, beside it, left out of backups.
pub const DETAILS_FILE: &str = "details.db";

/// Where details were kept until 2 January 2027, as they came and in no order. It
/// is read until the last of them is too old, and then deleted ([`open_old`]).
pub const OLD_DETAILS_FILE: &str = "display-details.db";

/// The storage namespaces of the files. The lease key is the module, the
/// backend and the namespace, never the path, so a second file under the main
/// store's namespace would wait on the lease this process already holds.
const NAMESPACE: &str = "cards";
const OLD_NAMESPACE: &str = "display";
const DETAILS_NAMESPACE: &str = "details";
const OLD_DETAILS_NAMESPACE: &str = "display-details";

/// Writes, keyed by their idempotency key. The details file keeps the live output
/// there, and the two older files what came before the compact forms ([`cards`],
/// [`details`]).
const WRITES: &str = "CREATE TABLE display_writes (
  key BLOB PRIMARY KEY NOT NULL, writer TEXT NOT NULL, runner TEXT NOT NULL,
  call_key TEXT NOT NULL, kind TEXT NOT NULL, schema_pin TEXT NOT NULL,
  body BLOB NOT NULL, stored_at_ms INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX display_writes_call ON display_writes (runner, call_key);
CREATE INDEX display_writes_age ON display_writes (kind, stored_at_ms);";

/// The view each writer served for a pin, with the writer's `module_version`
/// it was fetched under (tool-provider §2.1). Views are never pruned: an old
/// call still needs its view to draw.
const VIEWS: &str = "CREATE TABLE display_views (
  writer TEXT NOT NULL, pin TEXT NOT NULL, state TEXT NOT NULL,
  manifest BLOB, input_schema BLOB, fetched_at_ms INTEGER NOT NULL,
  module_version TEXT NOT NULL, PRIMARY KEY (writer, pin)) WITHOUT ROWID;";

/// Each call's tool version in the older file, where [`pins`] has them now.
const CALL_PINS: &str = "CREATE TABLE display_call_pins (
  runner TEXT NOT NULL, call_key TEXT NOT NULL, session TEXT NOT NULL,
  pin TEXT NOT NULL, seen_at_ms INTEGER NOT NULL,
  PRIMARY KEY (runner, call_key)) WITHOUT ROWID;
CREATE INDEX display_call_pins_age ON display_call_pins (seen_at_ms);";

/// Version 3: a call is found by its session and key. A call moved here from
/// another runner stays filed under the runner that minted its key, which the
/// app doesn't know, so the join looks the call up in the session it asks
/// about.
const CALL_PINS_BY_SESSION: &str =
    "CREATE INDEX display_call_pins_session ON display_call_pins (session, call_key);";

/// Version 4: writes stored under `prefrontal-core` become `prefrontal`'s.
/// The module was renamed on 19 Nov 2026 and serves views only under its new
/// name, while a write joins a call only through a view its own writer serves
/// (`crate::display::app`), so the writes stored before the rename joined
/// nothing. Prefrontal owns everything it wrote under the old name. A write's
/// key starts with its writer, the contract's `idempotency_key`, so the key is
/// rewritten with it. A `say` message's key already names `prefrontal`, since
/// the contract normalizes that kind's key, so only its writer changes. An old
/// write whose rewritten key prefrontal already holds is dropped, keeping
/// prefrontal's own write.
const PREFRONTAL_RENAME: &str = r#"
DELETE FROM display_writes
 WHERE writer = '{"kind":"reserved","module_id":"prefrontal-core"}'
   AND substr(CAST(key AS TEXT), 1, 51) = '[{"kind":"reserved","module_id":"prefrontal-core"},'
   AND CAST('[{"kind":"reserved","module_id":"prefrontal"},' || substr(CAST(key AS TEXT), 52) AS BLOB)
       IN (SELECT key FROM display_writes);
UPDATE display_writes
   SET key = CASE
         WHEN substr(CAST(key AS TEXT), 1, 51) = '[{"kind":"reserved","module_id":"prefrontal-core"},'
         THEN CAST('[{"kind":"reserved","module_id":"prefrontal"},' || substr(CAST(key AS TEXT), 52) AS BLOB)
         ELSE key END,
       writer = '{"kind":"reserved","module_id":"prefrontal"}'
 WHERE writer = '{"kind":"reserved","module_id":"prefrontal-core"}';
"#;

/// One schema version for the two older files: the number of steps each opens with.
/// Version 2 adds the records file's call pins and version 3 their session
/// index; the details file has nothing new at either. Version 4 renames
/// `prefrontal-core`'s writes in both files.
#[cfg(test)]
const SCHEMA_VERSION: i64 = 4;

/// The records file's steps ([`open_file`]), and those of the one before it. An update
/// neither copies the file nor puts an earlier one back, so every version has to get on
/// with what a newer one wrote. Another form takes another file.
pub(crate) const RECORDS_STEPS: &[&[&str]] = &[&[VIEWS, pins::TABLES, take_over::TABLES]];
pub(crate) const OLD_RECORDS_STEPS: &[&[&str]] = &[
    &[WRITES, VIEWS],
    &[CALL_PINS],
    &[CALL_PINS_BY_SESSION],
    &[PREFRONTAL_RENAME],
];
/// The details file's steps ([`open_file`]), and those of the one before it.
pub(crate) const DETAILS_STEPS: &[&[&str]] = &[&[WRITES]];
pub(crate) const OLD_DETAILS_STEPS: &[&[&str]] = &[&[WRITES], &[], &[], &[PREFRONTAL_RENAME]];

/// The limits this server serves in `role.describe.tool_display`: the
/// contract's ceilings for now. They come down only once a measured week of
/// real records and details says by how much. Start
/// records and live output are accepted and advertised, so providers write
/// them, since the apps read both.
pub fn served_limits() -> DisplayLimits {
    let mut limits = DisplayLimits::new(
        cortexkit_role_tool_display::MAX_RECORD_BYTES,
        cortexkit_role_tool_display::MAX_DETAIL_BYTES,
        cortexkit_role_tool_display::MAX_COMPLETION_BYTES,
        LOADING_WINDOW_MS,
    );
    limits.start = true;
    limits.max_live_bytes = Some(cortexkit_role_tool_display::MAX_LIVE_BYTES);
    limits
}

/// How long after a call's answer a reader shows its record as loading. A
/// provider writes asynchronously right after answering, so a record that
/// hasn't arrived within this is treated as not coming.
const LOADING_WINDOW_MS: u64 = 5_000;

/// How long writes are kept.
#[derive(Debug, Clone, Copy)]
pub struct Retention {
    /// Records and completions: small, and a reopened chat needs them for as
    /// long as its history stays readable.
    pub record_age_ms: i64,
    /// Details: large, and only a tapped row reads one.
    pub detail_age_ms: i64,
    /// The most room the details may take in their file; the oldest go first
    /// beyond it. A safety limit only: the age decides how long a detail is kept.
    pub detail_total_bytes: i64,
}

impl Retention {
    pub const DEFAULT: Self = Self {
        record_age_ms: 180 * DAY_MS,
        detail_age_ms: 14 * DAY_MS,
        // Details were about 430 MB a day at the end of December 2026, mostly
        // command output, which take a quarter of that in the file. So 14 days take
        // less than 2 GB. An earlier limit of 512 MiB, without compression, dropped
        // a diff after about two and a half days.
        detail_total_bytes: 4 * 1024 * 1024 * 1024,
    };
}

/// The room in the file a day of real details took, for checking that
/// [`Retention::DEFAULT`]'s limit leaves its age to decide.
#[cfg(test)]
pub const MEASURED_DETAIL_BYTES_PER_DAY: i64 = 140 * 1000 * 1000;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// What a writer answered for one pin, as kept for good.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewState {
    /// The writer's view, and the input schema of the catalog tool the pin
    /// names, both as canonical JSON bytes. Only this state authorizes a join.
    View {
        manifest: Vec<u8>,
        input_schema: Vec<u8>,
    },
    /// The writer answered `unknown`: it serves no view for the pin.
    Unknown,
    /// No tool in the writer's catalog has this pin, so its view, if any,
    /// can't be the writer's own (tool-display §6).
    NotInCatalog,
}

impl ViewState {
    fn label(&self) -> &'static str {
        match self {
            Self::View { .. } => "view",
            Self::Unknown => "unknown",
            Self::NotInCatalog => "not_in_catalog",
        }
    }
}

/// A kept answer with the writer's `module_version` it was fetched under.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptView {
    pub state: ViewState,
    pub module_version: String,
    /// When the writer was last asked for this pin, in Unix milliseconds:
    /// the first fetch, a replacement or a check that kept the answer.
    pub asked_at_ms: i64,
}

/// One stored write, as the join reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    /// The route's attested opener when the write arrived.
    pub writer: Principal,
    pub kind: DisplayKind,
    /// The pin the writer says it served. The join never trusts it: it uses
    /// the pin the runner stored for the call.
    pub schema_pin: String,
    /// The body's canonical bytes, exactly as first written.
    pub body: Vec<u8>,
    pub stored_at_ms: i64,
}

pub struct DisplayStore {
    /// Records, completions, views and pins: backed up.
    records: Arc<SqliteStore>,
    /// The file they were in before, while there is one.
    old_records: Option<Arc<SqliteStore>>,
    /// Whether nothing in it is missing in the new one.
    is_taken_over: AtomicBool,
    /// Details: left out of backups.
    details: Arc<SqliteStore>,
    /// The details from before that file, while there are any.
    old_details: Option<Arc<SqliteStore>>,
    limits: DisplayLimits,
}

/// The display files, for what copies or deletes a session's rows whole.
pub(crate) struct DisplayFiles<'a> {
    pub records: &'a SqliteStore,
    /// What is deleted goes from this one first ([`take_over`]).
    pub old_records: Option<&'a SqliteStore>,
    pub details: &'a SqliteStore,
    pub old_details: Option<&'a SqliteStore>,
}

impl DisplayStore {
    /// Open the two display files in the folder of the store `main` names,
    /// beside it.
    pub fn open(main: &StorageDescriptor, data_root: &Path) -> Result<Self, OpenError> {
        let records = open_file(main, data_root, NAMESPACE, FILE, RECORDS_STEPS)?;
        let cards = records.migrate(cards::NAMESPACE, cards::MIGRATIONS)?;
        if cards.store_ahead() {
            return Err(OpenError::VersionUnsupported {
                found: cards.recorded.into(),
            });
        }
        let old_records = open_old_records(main, data_root, &records, now_ms())?;
        let taken = records.with_conn(take_over::done_at)?;
        let details = open_file(
            main,
            data_root,
            DETAILS_NAMESPACE,
            DETAILS_FILE,
            DETAILS_STEPS,
        )?;
        let outputs = details.migrate(details::NAMESPACE, details::MIGRATIONS)?;
        if outputs.store_ahead() {
            return Err(OpenError::VersionUnsupported {
                found: outputs.recorded.into(),
            });
        }
        Ok(Self {
            records: Arc::new(records),
            old_records: old_records.map(Arc::new),
            is_taken_over: AtomicBool::new(taken.is_some()),
            details: Arc::new(details),
            old_details: open_old(main, data_root)?.map(Arc::new),
            limits: served_limits(),
        })
    }

    /// The file a write of `kind` lives in.
    fn file_for(&self, kind: &DisplayKind) -> &SqliteStore {
        match kind {
            DisplayKind::Detail | DisplayKind::Live => &self.details,
            _ => &self.records,
        }
    }

    pub fn limits(&self) -> &DisplayLimits {
        &self.limits
    }

    pub(crate) fn files(&self) -> DisplayFiles<'_> {
        DisplayFiles {
            records: &self.records,
            old_records: self.old_records.as_deref(),
            details: &self.details,
            old_details: self.old_details.as_deref(),
        }
    }

    /// The file from before, as long as it holds something that the new one doesn't.
    fn untaken(&self) -> Option<&SqliteStore> {
        let old = self.old_records.as_deref();
        old.filter(|_| !self.is_taken_over.load(Ordering::Acquire))
    }

    /// Whether the file from before isn't needed any more, or there is none.
    pub(crate) fn is_taken_over(&self) -> bool {
        self.untaken().is_none()
    }

    /// Takes the next rows of the old file over. Returns whether there are more.
    pub(crate) fn take_over(&self, limit: i64, now_ms: i64) -> Result<bool, StoreError> {
        let Some(old) = self.untaken() else {
            return Ok(false);
        };
        if take_over::step(old, &self.records, limit, now_ms)? {
            return Ok(true);
        }
        self.is_taken_over.store(true, Ordering::Release);
        Ok(false)
    }

    /// The cards for one call that only the old file has, or both.
    fn old_cards(
        &self,
        runner: &str,
        call_key: &str,
    ) -> Result<Vec<(Vec<u8>, Stored)>, StoreError> {
        let Some(old) = self.untaken() else {
            return Ok(Vec::new());
        };
        old.with_read(|conn| {
            let mut keyed = writes_in(conn, runner, call_key)?;
            keyed.extend(with_keys(cards::of_call(conn, runner, call_key)?));
            Ok(keyed)
        })
    }

    /// The write with this key from before the compact form of the details.
    fn old_detail(&self, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
        let Some(old) = &self.old_details else {
            return Ok(None);
        };
        old.with_read(|conn| {
            let body = "SELECT body FROM display_writes WHERE key = ?1";
            let mut body = conn.prepare_cached(body)?;
            body.query_row([key], |row| row.get(0)).optional()
        })
    }

    /// Store `write` from `writer`, the route's attested opener, or say why not.
    /// The comparison and the insert run in one fenced transaction, so two
    /// writes racing for one key can't both be `stored`.
    pub fn write(
        &self,
        writer: &Principal,
        write: &DisplayWrite,
        now_ms: i64,
    ) -> Result<WriteReply, ErrorBody> {
        // Also refuses a `say` message record from any writer but prefrontal.
        write.check_writer(writer)?;
        let body = validate_write(write, &self.limits)?;
        let key = idempotency_key(writer, write).map_err(|_| invalid("body"))?;
        let runner_text = principal_json(&write.runner).map_err(|_| invalid("runner"))?;
        if write.kind == DisplayKind::Live {
            return self.write_live(writer, write, &key, &body, now_ms);
        }
        // A stored detail replaces the call's live output from that writer.
        let live_key = match write.kind {
            DisplayKind::Detail => Some(sibling_key(writer, write, DisplayKind::Live)?),
            _ => None,
        };
        let is_detail = write.kind == DisplayKind::Detail;
        let card = Card {
            runner: runner_text.clone(),
            call_key: write.call_key.clone(),
            stored: Stored {
                writer: writer.clone(),
                kind: write.kind.clone(),
                schema_pin: write.schema_pin.clone(),
                body: body.clone(),
                stored_at_ms: now_ms,
            },
        };
        let old = match is_detail {
            true => self.old_detail(&key),
            false => self.old_cards(&runner_text, &write.call_key).map(|old| {
                let same = old.into_iter().find(|(kept, _)| *kept == key);
                same.map(|(_, stored)| stored.body)
            }),
        };
        let old = old.map_err(|error| unavailable(&error))?;
        self.file_for(&write.kind)
            .with_conn_fenced(|tx| {
                let mut previous = old.clone();
                if previous.is_none() {
                    let kept = match is_detail {
                        true => details::of_call(tx, &runner_text, &write.call_key)?,
                        false => cards::of_call(tx, &runner_text, &write.call_key)?,
                    };
                    let mut kept = kept.into_iter();
                    let same = kept.find(|card| card.key().as_ref() == Some(&key));
                    previous = same.map(|card| card.stored.body);
                }
                // A message record that differs from the one kept is refused
                // as a conflict, never silently kept as the first.
                let decided = write.write_outcome(previous.as_deref(), &body);
                if !matches!(decided, Ok(WriteReply::Stored)) {
                    return Ok(decided);
                }
                if is_detail {
                    details::insert(tx, &card)?;
                } else {
                    cards::insert(tx, &card)?;
                }
                if let Some(live_key) = &live_key {
                    tx.execute("DELETE FROM display_writes WHERE key = ?1", [live_key])?;
                }
                Ok(decided)
            })
            .map_err(|error| unavailable(&error))?
    }

    /// Store a call's live output: the first body, or one with a higher `seq`
    /// than the one kept, which it replaces. Once the writer's detail for the
    /// call is stored, live output has nothing left to show and is answered
    /// `already_stored` without being kept (tool-display §4.1).
    fn write_live(
        &self,
        writer: &Principal,
        write: &DisplayWrite,
        key: &[u8],
        body: &[u8],
        now_ms: i64,
    ) -> Result<WriteReply, ErrorBody> {
        let seq = cortexkit_role_tool_display::schema::validate_live(&write.body)
            .map_err(|error| error.refusal())?;
        let detail_key = sibling_key(writer, write, DisplayKind::Detail)?;
        let writer_text = principal_json(writer).map_err(|_| invalid("writer"))?;
        let runner_text = principal_json(&write.runner).map_err(|_| invalid("runner"))?;
        let old = self.old_detail(&detail_key);
        let in_old = old.map_err(|error| unavailable(&error))?.is_some();
        self.details
            .with_conn_fenced(|tx| {
                let writers = details::writers(tx, &runner_text, &write.call_key)?;
                let detail_stored = in_old || writers.contains(&writer_text);
                let previous: Option<Vec<u8>> = tx
                    .query_row(
                        "SELECT body FROM display_writes WHERE key = ?1",
                        [key],
                        |row| row.get(0),
                    )
                    .optional()?;
                let previous_seq = previous.as_deref().and_then(live_seq);
                let decided = cortexkit_role_tool_display::live_write_outcome(
                    previous_seq,
                    seq,
                    detail_stored,
                );
                if decided == WriteReply::Stored {
                    tx.execute(
                        "INSERT INTO display_writes
                         (key, writer, runner, call_key, kind, schema_pin, body, stored_at_ms)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                         ON CONFLICT (key) DO UPDATE SET
                           schema_pin = excluded.schema_pin, body = excluded.body,
                           stored_at_ms = excluded.stored_at_ms",
                        rusqlite::params![
                            key,
                            writer_text,
                            runner_text,
                            write.call_key,
                            write.kind.as_str(),
                            write.schema_pin,
                            body,
                            now_ms
                        ],
                    )?;
                }
                Ok(decided)
            })
            .map_err(|error| unavailable(&error))
    }

    /// Every stored write for one call of `runner`, from all files, oldest
    /// first.
    pub fn writes(&self, runner: &Principal, call_key: &str) -> Result<Vec<Stored>, StoreError> {
        self.call_writes(runner, call_key, true)
    }

    pub(super) fn call_writes(
        &self,
        runner: &Principal,
        call_key: &str,
        with_details: bool,
    ) -> Result<Vec<Stored>, StoreError> {
        let runner =
            principal_json(runner).map_err(|error| StoreError::Backend(error.to_string()))?;
        // The old file first: a card that is taken over in between is then in both, and
        // not in neither.
        let old = self.old_cards(&runner, call_key)?;
        let mut keyed: Vec<(Vec<u8>, Stored)> = self
            .records
            .with_read(|conn| cards::of_call(conn, &runner, call_key).map(with_keys))?;
        for (key, stored) in old {
            if !keyed.iter().any(|(kept, _)| *kept == key) {
                keyed.push((key, stored));
            }
        }
        if with_details {
            keyed.extend(self.details.with_read(|conn| {
                let mut keyed = writes_in(conn, &runner, call_key)?;
                keyed.extend(with_keys(details::of_call(conn, &runner, call_key)?));
                Ok(keyed)
            })?);
            if let Some(old) = &self.old_details {
                keyed.extend(old.with_read(|conn| writes_in(conn, &runner, call_key))?);
            }
        }
        keyed.sort_by(|(a_key, a), (b_key, b)| {
            (a.stored_at_ms, a_key).cmp(&(b.stored_at_ms, b_key))
        });
        Ok(keyed.into_iter().map(|(_, stored)| stored).collect())
    }

    // Everything an app waits for is read beside the writer. Each commit waits for
    // the disk, and providers write all day.

    /// A summary needs to authorize detail-only writers too, but never needs
    /// their detail bodies.
    pub(super) fn detail_writers(
        &self,
        runner: &Principal,
        call_key: &str,
    ) -> Result<Vec<String>, StoreError> {
        let runner =
            principal_json(runner).map_err(|error| StoreError::Backend(error.to_string()))?;
        let mut writers = BTreeSet::new();
        for writer in self
            .details
            .with_read(|conn| details::writers(conn, &runner, call_key))?
        {
            if let Ok(Principal::Reserved { module_id }) = serde_json::from_str(&writer) {
                writers.insert(module_id);
            }
        }
        let Some(old) = &self.old_details else {
            return Ok(writers.into_iter().collect());
        };
        old.with_read(|conn| {
            // The key names the writer and the kind, and the index has it. The
            // row itself lies among bodies of up to megabytes.
            let mut statement = conn.prepare_cached(
                "SELECT key FROM display_writes WHERE runner = ?1 AND call_key = ?2",
            )?;
            for key in statement.query_map([&runner, call_key], |row| row.get::<_, Vec<u8>>(0))? {
                let key: Result<(Principal, Principal, String, DisplayKind), _> =
                    serde_json::from_slice(&key?);
                if let Ok((Principal::Reserved { module_id }, .., DisplayKind::Detail)) = key {
                    writers.insert(module_id);
                }
            }
            Ok(writers.into_iter().collect())
        })
    }

    /// Keep each call's pin as its runner stored it: `(runner, call key,
    /// session, pin)`. A call already kept stays, since a call's pin never
    /// changes.
    pub fn keep_call_pins(
        &self,
        calls: &[(String, String, String, String)],
        now_ms: i64,
    ) -> Result<(), StoreError> {
        if calls.is_empty() {
            return Ok(());
        }
        self.records.with_conn_fenced(|tx| {
            for (runner, call_key, session, pin) in calls {
                let call = Pinned {
                    runner: runner.clone(),
                    call_key: call_key.clone(),
                    session: session.clone(),
                    pin: pin.clone(),
                    seen_at_ms: now_ms,
                };
                pins::keep(tx, &call, true)?;
            }
            Ok(())
        })
    }

    /// When the oldest record, completion or message kept was stored, in ms.
    pub fn oldest_record_ms(&self) -> Result<Option<i64>, StoreError> {
        let new = self.records.with_read(cards::oldest_ms)?;
        let Some(old) = self.untaken() else {
            return Ok(new);
        };
        old.with_read(|conn| {
            let cards = cards::oldest_ms(conn)?;
            let older: Option<i64> = conn.query_row(
                "SELECT MIN(at) FROM (
                   SELECT MIN(stored_at_ms) AS at FROM display_writes WHERE kind = 'record'
                   UNION ALL
                   SELECT MIN(stored_at_ms) FROM display_writes WHERE kind = 'completion'
                   UNION ALL
                   SELECT MIN(stored_at_ms) FROM display_writes WHERE kind = 'message')",
                [],
                |row| row.get(0),
            )?;
            Ok(older.into_iter().chain(cards).chain(new).min())
        })
    }

    /// Files known calls under the session they are seen in now: `(runner, call
    /// key, session)`. A call without a kept pin stays unknown.
    pub fn follow_calls(&self, calls: &[(String, String, String)]) -> Result<(), StoreError> {
        if calls.is_empty() {
            return Ok(());
        }
        let mut known = Vec::new();
        for (runner, call_key, session) in calls {
            let found = self.pinned(runner, call_key)?;
            if let Some(found) = found.filter(|found| found.session != *session) {
                known.push(Pinned {
                    session: session.clone(),
                    ..found
                });
            }
        }
        if known.is_empty() {
            return Ok(());
        }
        self.records.with_conn_fenced(|tx| {
            for call in &known {
                pins::keep(tx, call, true)?;
            }
            Ok(())
        })
    }

    /// The session and pin kept for a call of `runner` (a module id).
    pub fn call_pin(
        &self,
        runner: &str,
        call_key: &str,
    ) -> Result<Option<(String, String)>, StoreError> {
        let found = self.pinned(runner, call_key)?;
        Ok(found.map(|call| (call.session, call.pin)))
    }

    /// Calls with a pin, each once: those of `read` in the new file, and of the others that
    /// the old one has as well.
    fn all_pinned(
        &self,
        mut read: impl FnMut(&rusqlite::Connection, bool) -> rusqlite::Result<Vec<Pinned>>,
    ) -> Result<Vec<Pinned>, StoreError> {
        let old = match self.untaken() {
            Some(old) => old.with_read(|conn| read(conn, true))?,
            None => Vec::new(),
        };
        self.records.with_read(|conn| {
            let mut found = read(conn, false)?;
            for call in old {
                // There it can stand in the session that it was in before.
                if !pins::has(conn, &call.runner, &call.call_key)? {
                    found.push(call);
                }
            }
            Ok(found)
        })
    }

    fn pinned(&self, runner: &str, call_key: &str) -> Result<Option<Pinned>, StoreError> {
        let found = self.all_pinned(|conn, _| {
            pinned_in(conn, "runner = ?1 AND call_key = ?2", &[runner, call_key])
        })?;
        Ok(found.into_iter().next())
    }

    /// The runner a call of `session` is filed under, and its pin: the call
    /// `runner` (the session's runner) filed itself, else the one other
    /// runner's call with that key in the session, which minted it before the
    /// call moved here. `None` when there's no such call, or more than one
    /// other.
    pub fn session_call_pin(
        &self,
        runner: &str,
        session: &str,
        call_key: &str,
    ) -> Result<Option<(String, String)>, StoreError> {
        // A chat can have a hundred thousand calls, and the new file finds one only by
        // its key.
        let found = self.all_pinned(|conn, is_old| match is_old {
            true => pinned_in(conn, "session = ?1 AND call_key = ?2", &[session, call_key]),
            false => pinned_in(
                conn,
                "+session = ?1 AND call_key = ?2",
                &[session, call_key],
            ),
        })?;
        let found: Vec<(String, String)> = found
            .into_iter()
            .map(|call| (call.runner, call.pin))
            .collect();
        if let Some(own) = found.iter().find(|(filed, _)| filed == runner) {
            return Ok(Some(own.clone()));
        }
        Ok(match found.as_slice() {
            [other] => Some(other.clone()),
            _ => None,
        })
    }

    /// The one call of `sessions` whose key ends with `/` and each of `ids`.
    pub fn calls_by_id(
        &self,
        sessions: &[String],
        ids: &HashSet<String>,
    ) -> Result<HashMap<String, CallIdentity>, StoreError> {
        fn id(call_key: &str) -> Option<&str> {
            call_key.rsplit_once('/').map(|(_, id)| id)
        }
        let found = self.all_pinned(|conn, _| {
            let mut found = Vec::new();
            for session in sessions {
                let calls = pinned_in(conn, "session = ?1", &[session])?.into_iter();
                let is_asked =
                    |call: &Pinned| id(&call.call_key).is_some_and(|id| ids.contains(id));
                found.extend(calls.filter(is_asked));
            }
            Ok(found)
        })?;
        let mut calls: HashMap<String, Option<CallIdentity>> = HashMap::new();
        for call in found {
            let Some(id) = id(&call.call_key).map(str::to_owned) else {
                continue;
            };
            let several = calls.contains_key(&id);
            let call = CallIdentity {
                carrier: Some(call.runner),
                call_key: call.call_key,
                schema_pin: Some(call.pin),
            };
            calls.insert(id, (!several).then_some(call));
        }
        let one = |(id, call): (String, Option<_>)| Some((id, call?));
        Ok(calls.into_iter().filter_map(one).collect())
    }

    /// Every writer's kept answer for `pin`, by writer.
    pub fn views_for_pin(&self, pin: &str) -> Result<Vec<(String, KeptView)>, StoreError> {
        let writers: Vec<String> = self.records.with_read(|conn| {
            let mut statement =
                conn.prepare("SELECT writer FROM display_views WHERE pin = ?1 ORDER BY writer")?;
            let writers = statement
                .query_map([pin], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(writers)
        })?;
        let mut kept = Vec::new();
        for writer in writers {
            if let Some(view) = self.kept_view(&writer, pin)? {
                kept.push((writer, view));
            }
        }
        Ok(kept)
    }

    /// Every kept view, by writer and pin, for finding a template by digest.
    pub fn all_views(&self) -> Result<Vec<(String, String, Vec<u8>)>, StoreError> {
        self.records.with_read(|conn| {
            let mut statement = conn.prepare(
                "SELECT writer, pin, manifest FROM display_views
                 WHERE state = 'view' AND manifest IS NOT NULL ORDER BY writer, pin",
            )?;
            let views = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(views)
        })
    }

    /// What `writer` (a module id) answered for `pin`, or `None` when it
    /// hasn't been asked or the asking failed.
    pub fn view(&self, writer: &str, pin: &str) -> Result<Option<ViewState>, StoreError> {
        Ok(self.kept_view(writer, pin)?.map(|kept| kept.state))
    }

    /// The answer kept for `pin` with the writer's version it was fetched
    /// under, or `None` when it hasn't been asked or the asking failed.
    pub fn kept_view(&self, writer: &str, pin: &str) -> Result<Option<KeptView>, StoreError> {
        self.records.with_read(|conn| {
            let kept = conn
                .query_row(
                    "SELECT state, manifest, input_schema, module_version, fetched_at_ms
                     FROM display_views WHERE writer = ?1 AND pin = ?2",
                    rusqlite::params![writer, pin],
                    |row| {
                        let state: String = row.get(0)?;
                        let state = match (state.as_str(), row.get(1)?, row.get(2)?) {
                            ("view", Some(manifest), Some(input_schema)) => ViewState::View {
                                manifest,
                                input_schema,
                            },
                            ("unknown", ..) => ViewState::Unknown,
                            ("not_in_catalog", ..) => ViewState::NotInCatalog,
                            // A row this build can't read is treated as never asked.
                            _ => return Ok(None),
                        };
                        Ok(Some(KeptView {
                            state,
                            module_version: row.get(3)?,
                            asked_at_ms: row.get(4)?,
                        }))
                    },
                )
                .optional()?;
            Ok(kept.flatten())
        })
    }

    /// Keep `writer`'s first answer for `pin`, fetched under `module_version`.
    /// An answer already kept stays: only [`DisplayStore::replace_view`]
    /// changes one, after comparing the two.
    pub fn keep_view(
        &self,
        writer: &str,
        pin: &str,
        state: &ViewState,
        module_version: &str,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        self.put_view(
            "INSERT OR IGNORE",
            writer,
            pin,
            state,
            module_version,
            now_ms,
        )
    }

    /// Replace the answer kept for `pin`: a view with a higher template
    /// revision, or a view where the writer had answered `unknown`.
    pub fn replace_view(
        &self,
        writer: &str,
        pin: &str,
        state: &ViewState,
        module_version: &str,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        self.put_view(
            "INSERT OR REPLACE",
            writer,
            pin,
            state,
            module_version,
            now_ms,
        )
    }

    /// Record that the answer kept for `pin` was checked again under
    /// `module_version` at `now_ms` and stays, so it isn't fetched again until
    /// the writer's version changes or it is due again by age.
    pub fn stamp_view(
        &self,
        writer: &str,
        pin: &str,
        module_version: &str,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        self.records.with_conn_fenced(|tx| {
            tx.execute(
                "UPDATE display_views SET module_version = ?3, fetched_at_ms = ?4
                 WHERE writer = ?1 AND pin = ?2",
                rusqlite::params![writer, pin, module_version, now_ms],
            )?;
            Ok(())
        })
    }

    fn put_view(
        &self,
        verb: &str,
        writer: &str,
        pin: &str,
        state: &ViewState,
        module_version: &str,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let (manifest, input_schema) = match state {
            ViewState::View {
                manifest,
                input_schema,
            } => (Some(manifest), Some(input_schema)),
            _ => (None, None),
        };
        self.records.with_conn_fenced(|tx| {
            tx.execute(
                &format!(
                    "{verb} INTO display_views
                     (writer, pin, state, manifest, input_schema, fetched_at_ms, module_version)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
                ),
                rusqlite::params![
                    writer,
                    pin,
                    state.label(),
                    manifest,
                    input_schema,
                    now_ms,
                    module_version
                ],
            )?;
            Ok(())
        })
    }

    /// Drop records and completions past their age, and details past their
    /// age or beyond the total, oldest first. Returns how many writes went.
    ///
    /// Every read and write of a file waits on its one connection, so the
    /// deletes run in transactions of at most [`PRUNE_CHUNK`] rows and each
    /// finds its rows through an index. A pass over a large file that holds
    /// the connection throughout keeps every reader of it waiting: a full
    /// scan of the records file held a chat's first read after a start for
    /// over ten seconds.
    pub fn prune(&self, now_ms: i64, retention: &Retention) -> Result<usize, StoreError> {
        let cutoff = now_ms.saturating_sub(retention.record_age_ms);
        // A call's pin goes with its records: past that age the call has
        // nothing left to join.
        let mut removed = 0;
        if let Some(old) = self.untaken() {
            in_chunks(old, |tx| {
                tx.execute(
                    "DELETE FROM display_call_pins WHERE (runner, call_key) IN (
                       SELECT runner, call_key FROM display_call_pins
                       WHERE seen_at_ms < ?1 LIMIT ?2)",
                    params![cutoff, PRUNE_LIMIT],
                )
            })?;
            removed += prune_older(old, cutoff)?;
            removed += in_chunks(old, |tx| cards::prune(tx, cutoff, PRUNE_LIMIT))?;
        }
        in_chunks(&self.records, |tx| pins::prune(tx, cutoff, PRUNE_LIMIT))?;
        let cards = in_chunks(&self.records, |tx| cards::prune(tx, cutoff, PRUNE_LIMIT))?;
        if cards > 0 {
            self.records.with_conn_fenced(|tx| cards::prune_chats(tx))?;
        }
        removed += cards;
        let cutoff = now_ms.saturating_sub(retention.detail_age_ms);
        if let Some(old) = &self.old_details {
            removed += prune_older(old, cutoff)?;
        }
        removed += prune_older(&self.details, cutoff)?;
        loop {
            let prune =
                |tx: &rusqlite::Transaction<'_>| details::prune(tx, Some(cutoff), PRUNE_LIMIT);
            let chunk = self.details.with_conn_fenced(prune)?;
            removed += chunk;
            // One from a wrong clock can stand among the oldest and stay.
            if chunk == 0 {
                break;
            }
        }
        removed += self.prune_details_beyond(retention.detail_total_bytes)?;
        Ok(removed)
    }

    /// Drop the oldest details while all of them take more than `limit` bytes in
    /// their file. The index leads to the oldest, so nothing is added up.
    fn prune_details_beyond(&self, limit: i64) -> Result<usize, StoreError> {
        let mut removed = 0;
        loop {
            let used: i64 = self.details.with_read(|conn| {
                conn.query_row(
                    "SELECT (page_count - freelist_count) * page_size
                     FROM pragma_page_count(), pragma_freelist_count(), pragma_page_size()",
                    [],
                    |row| row.get(0),
                )
            })?;
            if used <= limit {
                return Ok(removed);
            }
            let gone = self
                .details
                .with_conn_fenced(|tx| details::prune(tx, None, PRUNE_DETAILS))?;
            if gone == 0 {
                return Ok(removed);
            }
            removed += gone;
        }
    }
}

/// Runs a delete of at most [`PRUNE_LIMIT`] rows until it finds fewer.
fn in_chunks(
    file: &SqliteStore,
    delete: impl Fn(&rusqlite::Transaction<'_>) -> rusqlite::Result<usize>,
) -> Result<usize, StoreError> {
    let mut removed = 0;
    loop {
        let chunk = file.with_conn_fenced(&delete)?;
        removed += chunk;
        if chunk < PRUNE_CHUNK {
            return Ok(removed);
        }
    }
}

fn with_keys(cards: Vec<Card>) -> Vec<(Vec<u8>, Stored)> {
    let cards = cards.into_iter();
    let keyed = cards.filter_map(|card| Some((card.key()?, card.stored)));
    keyed.collect()
}

/// The calls of one file that a condition on its columns finds.
fn pinned_in(
    conn: &rusqlite::Connection,
    which: &str,
    values: &[&str],
) -> rusqlite::Result<Vec<Pinned>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT runner, call_key, session, pin, seen_at_ms FROM display_call_pins WHERE {which}"
    ))?;
    let calls = statement.query_map(rusqlite::params_from_iter(values), |row| {
        Ok(Pinned {
            runner: row.get(0)?,
            call_key: row.get(1)?,
            session: row.get(2)?,
            pin: row.get(3)?,
            seen_at_ms: row.get(4)?,
        })
    })?;
    calls.collect()
}

/// How many details one transaction drops. They can be large.
const PRUNE_DETAILS: i64 = 100;

/// The writes for one call in one file, each with its key for ordering.
fn writes_in(
    conn: &rusqlite::Connection,
    runner: &str,
    call_key: &str,
) -> rusqlite::Result<Vec<(Vec<u8>, Stored)>> {
    let mut statement = conn.prepare_cached(
        "SELECT key, writer, kind, schema_pin, body, stored_at_ms FROM display_writes
         WHERE runner = ?1 AND call_key = ?2",
    )?;
    let rows = statement.query_map(rusqlite::params![runner, call_key], |row| {
        Ok((
            row.get::<_, Vec<u8>>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Vec<u8>>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    let mut stored = Vec::new();
    for row in rows {
        let (key, writer, kind, schema_pin, body, stored_at_ms) = row?;
        // A writer that no longer decodes is skipped, never guessed.
        let Ok(writer) = serde_json::from_str(&writer) else {
            continue;
        };
        let Ok(kind) = serde_json::from_value(serde_json::Value::String(kind)) else {
            continue;
        };
        stored.push((
            key,
            Stored {
                writer,
                kind,
                schema_pin,
                body,
                stored_at_ms,
            },
        ));
    }
    Ok(stored)
}

/// How many pages gather in a file's write-ahead log before SQLite copies them into
/// the file. Providers write a few small rows each second, which change the same pages
/// again and again, and each is copied once: four times SQLite's own number writes a
/// fourth less.
const CHECKPOINT_PAGES: u32 = 4_000;

/// Open a file beside the main store, under its own storage namespace so its
/// lease never contends with another file's, and bring its schema up to date.
/// `steps[n]` holds the tables version `n + 1` adds, so the file's version is
/// the number of steps. A file at a version this build doesn't know is
/// refused. The display files and the notices file (`crate::notices`) open
/// this way.
pub(crate) fn open_file(
    main: &StorageDescriptor,
    data_root: &Path,
    namespace: &str,
    file: &str,
    steps: &[&[&str]],
) -> Result<SqliteStore, OpenError> {
    let version = i64::try_from(steps.len()).unwrap_or(i64::MAX);
    let descriptor = StorageDescriptor {
        module_id: main.module_id.clone(),
        storage_namespace: namespace.into(),
        isolation: main.isolation.clone(),
        backend: StorageBackend::Sqlite {
            path: data_root.join(file).to_string_lossy().into_owned(),
        },
    };
    let sqlite = open_sqlite(&descriptor)?;
    sqlite.with_conn(|conn| {
        conn.query_row(
            &format!("PRAGMA wal_autocheckpoint = {CHECKPOINT_PAGES}"),
            [],
            |_| Ok(()),
        )
    })?;
    let found = sqlite.with_conn(user_version)?;
    if !(0..=version).contains(&found) {
        return Err(OpenError::VersionUnsupported { found });
    }
    sqlite.with_conn_fenced(|tx| {
        let found = user_version(tx)?;
        if found < version {
            for step in steps.iter().skip(usize::try_from(found).unwrap_or(0)) {
                for table in *step {
                    tx.execute_batch(table)?;
                }
            }
            tx.pragma_update(None, "user_version", version)?;
        }
        Ok(())
    })?;
    Ok(sqlite)
}

/// Opens the details file from before [`DETAILS_FILE`], if there still is one. Once
/// all it held was too old to keep, it goes: a file doesn't get smaller when its
/// rows are deleted.
fn open_old(main: &StorageDescriptor, data_root: &Path) -> Result<Option<SqliteStore>, OpenError> {
    let path = data_root.join(OLD_DETAILS_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    let old = open_file(
        main,
        data_root,
        OLD_DETAILS_NAMESPACE,
        OLD_DETAILS_FILE,
        OLD_DETAILS_STEPS,
    )?;
    let has_rows = old.with_conn(|conn| {
        conn.query_row("SELECT EXISTS (SELECT 1 FROM display_writes)", [], |row| {
            row.get(0)
        })
    })?;
    if has_rows {
        return Ok(Some(old));
    }
    drop(old);
    delete_file(data_root, OLD_DETAILS_FILE);
    Ok(None)
}

/// Deletes a store's file with those that SQLite keeps beside it.
fn delete_file(data_root: &Path, name: &str) {
    for suffix in ["", "-wal", "-shm"] {
        let file = data_root.join(format!("{name}{suffix}"));
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(%error, file = %file.display(), "cannot delete an old file");
            }
            _ => {}
        }
    }
}

/// How long the records file from before stays once all of it was taken over: a version
/// that an undo brings back reads only that one.
const OLD_RECORDS_STAY_MS: i64 = 14 * DAY_MS;

/// Opens the records file from before [`FILE`], if there still is one, and has the new one
/// know its views.
fn open_old_records(
    main: &StorageDescriptor,
    data_root: &Path,
    new: &SqliteStore,
    now_ms: i64,
) -> Result<Option<SqliteStore>, OpenError> {
    if !data_root.join(OLD_FILE).is_file() {
        return Ok(None);
    }
    let old = open_file(main, data_root, OLD_NAMESPACE, OLD_FILE, OLD_RECORDS_STEPS)?;
    let cards = old.migrate(cards::NAMESPACE, cards::MIGRATIONS)?;
    if cards.store_ahead() {
        return Err(OpenError::VersionUnsupported {
            found: cards.recorded.into(),
        });
    }
    if let Some(done) = new.with_conn(take_over::done_at)? {
        // An earlier version wrote there after an undo.
        let last: Option<i64> = old.with_read(|conn| {
            conn.query_row(
                "SELECT max(at) FROM (SELECT max(stored_at_ms) AS at FROM cards
                   UNION ALL SELECT max(seen_at_ms) FROM display_call_pins)",
                [],
                |row| row.get(0),
            )
        })?;
        if last <= Some(done) {
            if done.saturating_add(OLD_RECORDS_STAY_MS) > now_ms {
                return Ok(Some(old));
            }
            drop(old);
            delete_file(data_root, OLD_FILE);
            return Ok(None);
        }
        new.with_conn_fenced(|tx| take_over::begin_again(tx))?;
    }
    let views = old.with_read(|conn| {
        let mut views = conn.prepare(
            "SELECT writer, pin, state, manifest, input_schema, fetched_at_ms, module_version
             FROM display_views",
        )?;
        let views = views.query_map([], |row| {
            (0..7)
                .map(|at| row.get::<_, rusqlite::types::Value>(at))
                .collect()
        })?;
        views.collect::<rusqlite::Result<Vec<Vec<_>>>>()
    })?;
    new.with_conn_fenced(|tx| {
        let mut keep = tx.prepare(
            "INSERT OR IGNORE INTO display_views
             (writer, pin, state, manifest, input_schema, fetched_at_ms, module_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for view in &views {
            keep.execute(rusqlite::params_from_iter(view))?;
        }
        Ok(())
    })?;
    Ok(Some(old))
}

/// The most rows one pruning transaction deletes. A reader of the file waits
/// for its connection while a transaction runs, so a small one keeps that
/// wait short.
const PRUNE_CHUNK: usize = 500;
/// [`PRUNE_CHUNK`] as SQLite takes it.
const PRUNE_LIMIT: i64 = 500;

/// Delete at most `?3` writes of kind `?1` stored before `?2`.
const DELETE_OLDER: &str = "DELETE FROM display_writes WHERE key IN (
    SELECT key FROM display_writes WHERE kind = ?1 AND stored_at_ms < ?2 LIMIT ?3)";

/// Drop the writes in `file` stored before `cutoff_ms`, a chunk at a time.
/// The age index leads with the kind, so the rows are found one kind at a
/// time: a cutoff on its own can't seek it, and a delete that scans it reads
/// every row of the table besides.
fn prune_older(file: &SqliteStore, cutoff_ms: i64) -> Result<usize, StoreError> {
    let kinds = write_kinds(file)?;
    prune_kinds(file, cutoff_ms, kinds)
}

/// Each kind is one seek on the index, however many rows it has.
pub(crate) fn write_kinds(file: &SqliteStore) -> Result<Vec<String>, StoreError> {
    file.with_read(|conn| {
        let mut statement = conn.prepare(
            "WITH RECURSIVE kinds(kind) AS (
               SELECT MIN(kind) FROM display_writes
               UNION ALL
               SELECT (SELECT MIN(kind) FROM display_writes WHERE kind > kinds.kind)
               FROM kinds WHERE kinds.kind IS NOT NULL)
             SELECT kind FROM kinds WHERE kind IS NOT NULL",
        )?;
        let kinds = statement.query_map([], |row| row.get(0))?;
        kinds.collect()
    })
}

fn prune_kinds(
    file: &SqliteStore,
    cutoff_ms: i64,
    kinds: Vec<String>,
) -> Result<usize, StoreError> {
    let mut removed = 0;
    for kind in kinds {
        loop {
            let chunk = file.with_conn_fenced(|tx| {
                tx.execute(DELETE_OLDER, params![kind, cutoff_ms, PRUNE_LIMIT])
            })?;
            removed += chunk;
            if chunk < PRUNE_CHUNK {
                break;
            }
        }
    }
    Ok(removed)
}

/// How often the pruning task runs, and when first: after a start the apps open
/// their chats, which shouldn't wait for it.
const PRUNE_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);
const PRUNE_FIRST: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Prune soon and then every [`PRUNE_EVERY`], for the module's whole life. A
/// failed run is logged and the next one tries again, so the task never ends:
/// health reports a finished background task as stopped work.
pub fn start_pruning(store: Arc<DisplayStore>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let first = tokio::time::Instant::now() + PRUNE_FIRST;
        let mut every = tokio::time::interval_at(first, PRUNE_EVERY);
        loop {
            every.tick().await;
            let store = store.clone();
            let run =
                tokio::task::spawn_blocking(move || store.prune(now_ms(), &Retention::DEFAULT));
            match run.await {
                Ok(Ok(0)) => {}
                Ok(Ok(removed)) => tracing::info!(removed, "pruned display writes"),
                Ok(Err(error)) => tracing::warn!(%error, "cannot prune display writes"),
                Err(error) => tracing::warn!(%error, "display pruning stopped early"),
            }
        }
    })
}

/// How many rows are taken over at once.
const TAKE: i64 = 500;
/// The room that has to stay free beside what the new file takes, which is a fourth of
/// the old one or less.
const TAKE_ROOM: u64 = 1024 * 1024 * 1024;

fn has_room(data_root: &Path) -> bool {
    let old = std::fs::metadata(data_root.join(OLD_FILE)).map_or(0, |old| old.len());
    occipital_files::available_bytes(data_root).is_ok_and(|free| free > TAKE_ROOM + old / 2)
}

/// Takes what the old records file holds over into the new one, for as long as that takes.
/// It begins after the apps have opened their chats, and rests after each step as long as
/// the step took, so that half of the time the file is free for everybody else.
/// Once all of it is there, and not when there was nothing to take over, it calls `done`.
pub fn start_taking_over(
    store: Arc<DisplayStore>,
    data_root: PathBuf,
    done: impl FnOnce(&DisplayStore) + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(PRUNE_FIRST / 2).await;
        let started = tokio::time::Instant::now();
        let mut steps = 0_u64;
        loop {
            let (store, root) = (store.clone(), data_root.clone());
            let step = tokio::task::spawn_blocking(move || {
                let began = std::time::Instant::now();
                if store.untaken().is_some() && !has_room(&root) {
                    return Ok(None);
                }
                store
                    .take_over(TAKE, now_ms())
                    .map(|more| Some((more, began.elapsed())))
            });
            match step.await {
                Ok(Ok(Some((true, took)))) => {
                    steps += 1;
                    tokio::time::sleep(took).await;
                }
                Ok(Ok(Some((false, _)))) => break,
                // Later, when there is room or the file can be read.
                Ok(Ok(None)) => tokio::time::sleep(PRUNE_EVERY).await,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "cannot take old cards over");
                    tokio::time::sleep(PRUNE_FIRST).await;
                }
                Err(error) => {
                    tracing::warn!(%error, "taking old cards over stopped early");
                    tokio::time::sleep(PRUNE_FIRST).await;
                }
            }
        }
        if steps > 0 {
            let seconds = started.elapsed().as_secs();
            tracing::info!(steps, seconds, "old cards taken over");
            // It asks the files how they write.
            let done = tokio::task::spawn_blocking(move || done(&store)).await;
            if let Err(error) = done {
                tracing::warn!(%error, "cannot finish taking old cards over");
            }
        }
        // Health reports a background task that ended as stopped work.
        std::future::pending::<()>().await;
    })
}

/// The time a write is stored at, in Unix milliseconds. A clock before 1970
/// reads as 0, which only makes such writes the first to be pruned.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

fn user_version(conn: &rusqlite::Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

/// A principal in its canonical JSON form, so equal principals compare equal.
pub(crate) fn principal_json(principal: &Principal) -> Result<String, serde_json::Error> {
    serde_jcs::to_string(principal)
}

fn invalid(field: &str) -> ErrorBody {
    cortexkit_role_tool_display::InvalidParams::new(field).refusal()
}

/// The key the same writer's write of `kind` for the same call is stored
/// under: a detail and the live output it replaces find each other by it.
fn sibling_key(
    writer: &Principal,
    write: &DisplayWrite,
    kind: DisplayKind,
) -> Result<Vec<u8>, ErrorBody> {
    let sibling = DisplayWrite::new(
        write.runner.clone(),
        write.call_key.clone(),
        kind,
        write.schema_pin.clone(),
        serde_json::Map::new(),
    );
    idempotency_key(writer, &sibling).map_err(|_| invalid("body"))
}

/// The `seq` of a kept live body: a validated body always has one.
fn live_seq(body: &[u8]) -> Option<u64> {
    serde_json::from_slice::<serde_json::Value>(body).ok()?["seq"].as_u64()
}

/// A store failure, as the provider sees it: retryable, and the write wasn't
/// stored. Providers may retry it or drop it, as for any refused write.
fn unavailable(error: &dyn std::fmt::Display) -> ErrorBody {
    ErrorBody::new(
        "provider_unavailable",
        format!("display store unavailable: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortexkit_test_support::ScratchDir;
    use serde_json::{json, Map, Value};

    fn reserved(module: &str) -> Principal {
        Principal::Reserved {
            module_id: module.into(),
        }
    }

    fn body(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn record(call: &str, value: Value) -> DisplayWrite {
        DisplayWrite::new(
            reserved("broca"),
            call,
            DisplayKind::Record,
            "tp1:bash:0123:1",
            body(value),
        )
    }

    /// The display file opened beside a main store in the same process, as at
    /// startup: each holds its own lease.
    /// The records file from before, as its last version left it.
    fn old_file(dir: &ScratchDir) -> SqliteStore {
        let descriptor = crate::store::tests::descriptor(dir);
        let main = crate::store::open(&descriptor).unwrap();
        let (root, steps) = (main.data_root(), OLD_RECORDS_STEPS);
        let old = open_file(&descriptor, root, OLD_NAMESPACE, OLD_FILE, steps).unwrap();
        old.migrate(cards::NAMESPACE, cards::MIGRATIONS).unwrap();
        old
    }

    /// Keeps a write in the old file as versions before 0.1.10 did.
    fn write_old(old: &SqliteStore, writer: &Principal, write: &DisplayWrite, at: i64) {
        let values = params![
            idempotency_key(writer, write).unwrap(),
            principal_json(writer).unwrap(),
            principal_json(&write.runner).unwrap(),
            write.call_key,
            write.kind.as_str(),
            write.schema_pin,
            validate_write(write, &served_limits()).unwrap(),
            at
        ];
        let sql = "INSERT INTO display_writes VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
        old.with_conn_fenced(|tx| tx.execute(sql, values)).unwrap();
    }

    fn pin_old(old: &SqliteStore, call: &str, session: &str, at: i64) {
        let sql = "INSERT INTO display_call_pins VALUES ('broca', ?1, ?2, 'tp1:bash:0123:1', ?3)";
        old.with_conn_fenced(|tx| tx.execute(sql, params![call, session, at]))
            .unwrap();
    }

    fn opened(dir: &ScratchDir) -> (crate::store::Store, DisplayStore) {
        let descriptor = crate::store::tests::descriptor(dir);
        let main = crate::store::open(&descriptor).unwrap();
        let display = DisplayStore::open(&descriptor, main.data_root()).unwrap();
        (main, display)
    }

    /// On Apple systems every file flushes the drive's cache on each commit and
    /// checkpoint, so a power failure loses nothing a commit reported done. It
    /// costs about half a millisecond a commit, which no write path here
    /// notices.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn every_file_flushes_the_drive_cache_on_every_commit() {
        let dir = ScratchDir::new("occipital-display-flush");
        let (main, display) = opened(&dir);
        let notices = crate::notices::NoticeStore::open(
            &crate::store::tests::descriptor(&dir),
            main.data_root(),
        )
        .unwrap();
        let flushes = |file: &SqliteStore| {
            file.with_conn(|conn| {
                let read =
                    |name: &str| conn.pragma_query_value(None, name, |row| row.get::<_, i64>(0));
                Ok((read("fullfsync")?, read("checkpoint_fullfsync")?))
            })
            .unwrap()
        };
        let files = display.files();
        for file in [
            &*main.shared(),
            files.records,
            files.details,
            notices.file(),
        ] {
            assert_eq!(flushes(file), (1, 1));
        }
    }

    #[test]
    fn a_write_is_stored_once_and_never_replaced() {
        let dir = ScratchDir::new("occipital-display-once");
        let (_main, store) = opened(&dir);
        let first = record("call-1", json!({"durationMs": 5, "outcome": "success"}));
        assert_eq!(
            store.write(&reserved("aft"), &first, 100),
            Ok(WriteReply::Stored)
        );
        // The same content in another member order is the same canonical bytes.
        let reordered = record("call-1", json!({"outcome": "success", "durationMs": 5}));
        assert_eq!(
            store.write(&reserved("aft"), &reordered, 200),
            Ok(WriteReply::AlreadyStored)
        );
        let changed = record("call-1", json!({"durationMs": 6, "outcome": "success"}));
        let refused = store.write(&reserved("aft"), &changed, 300).unwrap_err();
        assert_eq!(refused.code, "display_write_conflict");
        let stored = store.writes(&reserved("broca"), "call-1").unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].body, br#"{"durationMs":5,"outcome":"success"}"#);
        assert_eq!(stored[0].stored_at_ms, 100);
        assert_eq!(stored[0].writer, reserved("aft"));
        assert_eq!(stored[0].schema_pin, "tp1:bash:0123:1");
    }

    /// A card from before the compact form is found with the new ones of its call,
    /// counts when it's written again, and goes when it's too old.
    #[test]
    fn cards_from_before_the_compact_form_are_kept_in_place() {
        let dir = ScratchDir::new("occipital-display-before");
        let aft = reserved("aft");
        let write = record("call-1", json!({"durationMs": 5, "outcome": "success"}));
        write_old(&old_file(&dir), &aft, &write, 100);
        let (_main, store) = opened(&dir);
        assert_eq!(
            store.write(&aft, &write, 200),
            Ok(WriteReply::AlreadyStored)
        );
        let other = record("call-1", json!({"durationMs": 6, "outcome": "success"}));
        let refused = store.write(&aft, &other, 300).unwrap_err();
        assert_eq!(refused.code, "display_write_conflict");
        let done = DisplayWrite::new(
            reserved("broca"),
            "call-1",
            DisplayKind::Completion,
            "tp1:bash:0123:1",
            body(json!({"exitCode": 0})),
        );
        assert_eq!(store.write(&aft, &done, 400), Ok(WriteReply::Stored));
        let at = |store: &DisplayStore| -> Vec<i64> {
            let writes = store.writes(&reserved("broca"), "call-1").unwrap();
            writes.iter().map(|stored| stored.stored_at_ms).collect()
        };
        assert_eq!(at(&store), [100, 400]);
        assert_eq!(store.oldest_record_ms().unwrap(), Some(100));
        let retention = Retention {
            record_age_ms: 500,
            ..Retention::DEFAULT
        };
        assert_eq!(store.prune(700, &retention).unwrap(), 1);
        assert_eq!(at(&store), [400]);
        assert_eq!(store.oldest_record_ms().unwrap(), Some(400));
        assert_eq!(store.prune(1_000, &retention).unwrap(), 1);
        assert_eq!(store.oldest_record_ms().unwrap(), None);
    }

    /// Another module's write for the same call takes its own slot, so it can't
    /// block the real provider's write; the join picks the writer later.
    #[test]
    fn another_writer_gets_its_own_slot_for_the_same_call() {
        let dir = ScratchDir::new("occipital-display-writers");
        let (_main, store) = opened(&dir);
        let squatter = record("call-1", json!({"durationMs": 1, "outcome": "error"}));
        let real = record("call-1", json!({"durationMs": 5, "outcome": "success"}));
        assert_eq!(
            store.write(&reserved("intruder"), &squatter, 1),
            Ok(WriteReply::Stored)
        );
        assert_eq!(
            store.write(&reserved("aft"), &real, 2),
            Ok(WriteReply::Stored)
        );
        let writers: Vec<_> = store
            .writes(&reserved("broca"), "call-1")
            .unwrap()
            .into_iter()
            .map(|stored| stored.writer)
            .collect();
        assert_eq!(writers, [reserved("intruder"), reserved("aft")]);
        // Another runner's call with the same key is a different call.
        assert!(store
            .writes(&reserved("thalamus-harness"), "call-1")
            .unwrap()
            .is_empty());
    }

    /// Keeping never overwrites the first answer for a writer's pin, and each
    /// writer's answer is its own; only a replace changes one, and a stamp
    /// changes only the version it was checked under and when it was asked.
    #[test]
    fn the_first_view_kept_stays_until_replaced() {
        let dir = ScratchDir::new("occipital-display-views");
        let (_main, store) = opened(&dir);
        let view = ViewState::View {
            manifest: b"{}".to_vec(),
            input_schema: b"{}".to_vec(),
        };
        assert_eq!(store.view("aft", "pin").unwrap(), None);
        store
            .keep_view("aft", "pin", &ViewState::Unknown, "1.0", 1)
            .unwrap();
        store.keep_view("aft", "pin", &view, "1.0", 2).unwrap();
        store.keep_view("core", "pin", &view, "2.0", 3).unwrap();
        assert_eq!(store.view("aft", "pin").unwrap(), Some(ViewState::Unknown));
        assert_eq!(store.view("core", "pin").unwrap(), Some(view.clone()));

        let kept = |writer| store.kept_view(writer, "pin").unwrap().unwrap();
        assert_eq!(kept("aft").asked_at_ms, 1);
        store.stamp_view("aft", "pin", "1.1", 5).unwrap();
        assert_eq!(
            kept("aft"),
            KeptView {
                state: ViewState::Unknown,
                module_version: "1.1".into(),
                asked_at_ms: 5,
            }
        );
        store.replace_view("aft", "pin", &view, "1.2", 6).unwrap();
        assert_eq!(
            kept("aft"),
            KeptView {
                state: view,
                module_version: "1.2".into(),
                asked_at_ms: 6,
            }
        );
        assert_eq!(kept("core").module_version, "2.0");
    }

    /// Records and completions go to the backed-up file and details to the
    /// other, and a call's writes read back from both, oldest first.
    #[test]
    fn details_live_apart_from_records() {
        let dir = ScratchDir::new("occipital-display-split");
        let (main, store) = opened(&dir);
        let finished = json!({"outcome": "success", "durationMs": 5});
        for (kind, value, at) in [
            (DisplayKind::Detail, json!({"text": "line"}), 1),
            (DisplayKind::Record, finished.clone(), 2),
            (DisplayKind::Completion, finished, 3),
        ] {
            let write = DisplayWrite::new(
                reserved("broca"),
                "call-1",
                kind,
                "tp1:bash:0123:1",
                body(value),
            );
            assert_eq!(
                store.write(&reserved("aft"), &write, at),
                Ok(WriteReply::Stored)
            );
        }
        let kinds_in = |file: &str| {
            let conn = rusqlite::Connection::open(main.data_root().join(file)).unwrap();
            let kinds = match file {
                FILE => "SELECT kind FROM cards JOIN card_names ON id = name ORDER BY kind",
                _ => "SELECT kind FROM details d JOIN detail_names n ON n.id = d.name",
            };
            let mut statement = conn.prepare(kinds).unwrap();
            statement
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds_in(FILE), ["completion", "record"]);
        assert_eq!(kinds_in(DETAILS_FILE), ["detail"]);
        let kinds: Vec<DisplayKind> = store
            .writes(&reserved("broca"), "call-1")
            .unwrap()
            .into_iter()
            .map(|stored| stored.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                DisplayKind::Detail,
                DisplayKind::Record,
                DisplayKind::Completion
            ]
        );
    }

    /// What the old file holds is found before, while and after it is taken over, each card
    /// once, and a call that moved meanwhile stays in the session it moved to.
    #[test]
    fn old_cards_and_pins_are_taken_over_while_they_are_read() {
        let dir = ScratchDir::new("occipital-display-take-over");
        let (aft, broca) = (reserved("aft"), reserved("broca"));
        let done =
            |call: &str, at: i64| record(call, json!({"durationMs": at, "outcome": "success"}));
        let old = old_file(&dir);
        for at in 0..7 {
            write_old(&old, &aft, &done(&format!("h:{at}"), at), at);
            pin_old(&old, &format!("h:{at}"), "before", at);
        }
        let compact = Card {
            runner: principal_json(&broca).unwrap(),
            call_key: "h:9".into(),
            stored: Stored {
                writer: aft.clone(),
                kind: DisplayKind::Record,
                schema_pin: "tp1:bash:0123:1".into(),
                body: br#"{"durationMs":9,"outcome":"success"}"#.to_vec(),
                stored_at_ms: 9,
            },
        };
        old.with_conn_fenced(|tx| cards::insert(tx, &compact))
            .unwrap();
        pin_old(&old, "h:9", "before", 9);
        drop(old);
        let (main, store) = opened(&dir);
        let moved = ("broca".to_owned(), "h:3".to_owned(), "after".to_owned());
        store.follow_calls(&[moved]).unwrap();
        store.write(&aft, &done("h:8", 8), 8).unwrap();
        store
            .keep_call_pins(
                &[("broca".into(), "h:8".into(), "before".into(), "p".into())],
                8,
            )
            .unwrap();
        let all_found = |store: &DisplayStore| {
            for at in 0..10 {
                let call = format!("h:{at}");
                let found = store.writes(&broca, &call).unwrap();
                let times: Vec<i64> = found.iter().map(|stored| stored.stored_at_ms).collect();
                assert_eq!(times, if at == 7 { vec![] } else { vec![at] }, "{call}");
                let session = store
                    .call_pin("broca", &call)
                    .unwrap()
                    .map(|(session, _)| session);
                let expected = match at {
                    3 => Some("after"),
                    7 => None,
                    _ => Some("before"),
                };
                assert_eq!(session.as_deref(), expected, "{call}");
                let here = store.session_call_pin("broca", "before", &call).unwrap();
                assert_eq!(here.is_some(), expected == Some("before"), "{call}");
            }
            let again = store.write(&aft, &done("h:2", 2), 50);
            assert_eq!(again, Ok(WriteReply::AlreadyStored));
            assert_eq!(
                store.write(&aft, &done("h:2", 3), 50).unwrap_err().code,
                "display_write_conflict"
            );
        };
        all_found(&store);
        let mut steps = 0;
        while store.take_over(2, 1_000).unwrap() {
            all_found(&store);
            steps += 1;
        }
        // Four of pins, one of cards, four of writes, and one that ends each.
        assert_eq!(steps, 4 + 1 + 1 + 1 + 4 + 1);
        assert!(store.is_taken_over());
        all_found(&store);
        drop(store);

        // An undo brings back a version that writes to the old file, and the next update
        // takes that over as well.
        let root = main.data_root().to_owned();
        drop(main);
        let old = old_file(&dir);
        write_old(&old, &aft, &done("h:10", 10), 2_000);
        pin_old(&old, "h:10", "before", 2_000);
        drop(old);
        let (main, store) = opened(&dir);
        assert!(!store.is_taken_over());
        assert_eq!(store.writes(&broca, "h:10").unwrap().len(), 1);
        while store.take_over(500, now_ms()).unwrap() {}
        all_found(&store);
        assert_eq!(store.writes(&broca, "h:10").unwrap().len(), 1);
        drop((store, main));

        // The old file stays for two weeks.
        let (main, store) = opened(&dir);
        assert!(store.is_taken_over() && root.join(OLD_FILE).exists());
        let long_ago = now_ms() - OLD_RECORDS_STAY_MS - 1;
        let sql = "UPDATE taken SET done_at_ms = ?1";
        store
            .records
            .with_conn_fenced(|tx| tx.execute(sql, [long_ago]))
            .unwrap();
        drop((store, main));
        let (_main, store) = opened(&dir);
        assert!(!root.join(OLD_FILE).exists());
        all_found(&store);
    }

    /// What is deleted while the old file is taken over doesn't come back.
    #[test]
    fn a_step_brings_nothing_back_that_was_deleted() {
        let dir = ScratchDir::new("occipital-display-take-over-deleted");
        let aft = reserved("aft");
        let old = old_file(&dir);
        for (call, session) in [("h:1", "gone"), ("h:2", "stays"), ("h:3", "gone")] {
            let write = record(call, json!({"durationMs": 1, "outcome": "success"}));
            write_old(&old, &aft, &write, 1);
            pin_old(&old, call, session, 1);
        }
        drop(old);
        let opened = crate::moves::rows::tests::opened(&dir);
        let store = opened.display.clone();
        assert!(store.take_over(1, 10).unwrap());
        let gone = BTreeSet::from(["gone".to_owned()]);
        crate::removal::rows::delete_display(&opened.files(), &gone, 5).unwrap();
        while store.take_over(1, 10).unwrap() {}
        let kept = |call: &str| !store.writes(&reserved("broca"), call).unwrap().is_empty();
        assert!(!kept("h:1") && kept("h:2") && !kept("h:3"));
        assert_eq!(store.call_pin("broca", "h:1").unwrap(), None);
        assert!(store.call_pin("broca", "h:2").unwrap().is_some());
    }

    /// The details of an earlier build stay where they are and count as kept, and
    /// their file goes with the last of them.
    #[test]
    fn details_from_before_are_read_until_they_are_too_old() {
        let dir = ScratchDir::new("occipital-display-old-details");
        let (main, store) = opened(&dir);
        drop(store);
        let descriptor = crate::store::tests::descriptor(&dir);
        let aft = reserved("aft");
        let detail = |call: &str, text: &str| {
            DisplayWrite::new(
                reserved("broca"),
                call,
                DisplayKind::Detail,
                "tp1:bash:0123:1",
                body(json!({"out": text})),
            )
        };
        let root = main.data_root();
        let old = open_file(
            &descriptor,
            root,
            OLD_DETAILS_NAMESPACE,
            OLD_DETAILS_FILE,
            OLD_DETAILS_STEPS,
        )
        .unwrap();
        let write = detail("before", "a");
        let key = idempotency_key(&aft, &write).unwrap();
        let text = |principal: &Principal| principal_json(principal).unwrap();
        old.with_conn_fenced(|tx| {
            tx.execute(
                "INSERT INTO display_writes VALUES (?1, ?2, ?3, 'before', 'detail', ?4, ?5, 100)",
                params![
                    key,
                    text(&aft),
                    text(&reserved("broca")),
                    write.schema_pin,
                    br#"{"out":"a"}"#
                ],
            )
        })
        .unwrap();
        drop(old);

        let store = DisplayStore::open(&descriptor, root).unwrap();
        let runner = reserved("broca");
        assert_eq!(store.writes(&runner, "before").unwrap().len(), 1);
        assert_eq!(store.detail_writers(&runner, "before").unwrap(), ["aft"]);
        let again = store.write(&aft, &write, 200);
        assert_eq!(again, Ok(WriteReply::AlreadyStored));
        let other = store.write(&aft, &detail("before", "b"), 200).unwrap_err();
        assert_eq!(other.code, "display_write_conflict");
        let live = DisplayWrite::new(
            runner.clone(),
            "before",
            DisplayKind::Live,
            "tp1:bash:0123:1",
            body(json!({"seq": 1, "out": "a"})),
        );
        let late = store.write(&aft, &live, 200);
        assert_eq!(late, Ok(WriteReply::AlreadyStored));
        let new = store.write(&aft, &detail("after", "c"), 200);
        assert_eq!(new, Ok(WriteReply::Stored));
        assert_eq!(store.writes(&runner, "before").unwrap().len(), 1);

        let retention = Retention {
            detail_age_ms: 850,
            ..Retention::DEFAULT
        };
        assert_eq!(store.prune(1_000, &retention).unwrap(), 1);
        assert!(root.join(OLD_DETAILS_FILE).exists());
        drop(store);
        let store = DisplayStore::open(&descriptor, root).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let file = root.join(format!("{OLD_DETAILS_FILE}{suffix}"));
            assert!(!file.exists(), "{}", file.display());
        }
        assert!(store.writes(&runner, "before").unwrap().is_empty());
        assert_eq!(store.writes(&runner, "after").unwrap().len(), 1);
    }

    /// A call's live output is one body, replaced only by a higher `seq`, and
    /// the writer's detail takes its place: the body goes, and a late live
    /// write is answered `already_stored` without being kept. Another
    /// writer's live output for the call is its own.
    #[test]
    fn live_output_is_replaced_by_seq_until_the_detail_arrives() {
        let dir = ScratchDir::new("occipital-display-live");
        let (_main, store) = opened(&dir);
        let write = |kind: DisplayKind, value: Value| {
            DisplayWrite::new(
                reserved("broca"),
                "call-1",
                kind,
                "tp1:bash:0123:1",
                body(value),
            )
        };
        let live =
            |seq: u64, text: &str| write(DisplayKind::Live, json!({"seq": seq, "out": text}));
        let aft = reserved("aft");
        for (seq, text, answer) in [
            (1, "a", WriteReply::Stored),
            (1, "b", WriteReply::AlreadyStored),
            (3, "abc", WriteReply::Stored),
            (2, "ab", WriteReply::AlreadyStored),
        ] {
            assert_eq!(
                store.write(&aft, &live(seq, text), seq as i64),
                Ok(answer),
                "{seq}"
            );
        }
        assert_eq!(
            store.write(&reserved("other"), &live(1, "x"), 4),
            Ok(WriteReply::Stored)
        );
        let kept = |writer: &str| -> Vec<(DisplayKind, Value)> {
            store
                .writes(&reserved("broca"), "call-1")
                .unwrap()
                .into_iter()
                .filter(|stored| stored.writer == reserved(writer))
                .map(|stored| (stored.kind, serde_json::from_slice(&stored.body).unwrap()))
                .collect()
        };
        assert_eq!(
            kept("aft"),
            [(DisplayKind::Live, json!({"seq": 3, "out": "abc"}))]
        );
        assert_eq!(
            store.write(&aft, &write(DisplayKind::Detail, json!({"out": "abcd"})), 5),
            Ok(WriteReply::Stored)
        );
        assert_eq!(
            store.write(&aft, &live(4, "abcd"), 6),
            Ok(WriteReply::AlreadyStored)
        );
        assert_eq!(kept("aft"), [(DisplayKind::Detail, json!({"out": "abcd"}))]);
        assert_eq!(
            kept("other"),
            [(DisplayKind::Live, json!({"seq": 1, "out": "x"}))]
        );
        // A start record is stored once, as a record is.
        let start = |value: Value| write(DisplayKind::Start, value);
        assert_eq!(
            store.write(&aft, &start(json!({"command": "ls"})), 7),
            Ok(WriteReply::Stored)
        );
        assert_eq!(
            store
                .write(&aft, &start(json!({"command": "pwd"})), 8)
                .unwrap_err()
                .code,
            "display_write_conflict"
        );
    }

    #[tokio::test]
    async fn record_summary_reads_detail_presence_without_its_body() {
        use crate::display::app::ToolDisplay;
        use std::sync::Arc;
        let dir = ScratchDir::new("display-summary");
        let (_main, store) = opened(&dir);
        let store = Arc::new(store);
        let pin = "tp1:bash:0123:1";
        let write = DisplayWrite::new(
            reserved("broca"),
            "call",
            DisplayKind::Detail,
            pin,
            body(json!({"text":"line"})),
        );
        store.write(&reserved("aft"), &write, 1).unwrap();
        store
            .keep_call_pins(
                &[("broca".into(), "call".into(), "chat".into(), pin.into())],
                1,
            )
            .unwrap();
        store
            .keep_view(
                "aft",
                pin,
                &ViewState::View {
                    manifest: vec![],
                    input_schema: vec![],
                },
                "v",
                1,
            )
            .unwrap();
        // SQLite cannot return this value as a BLOB. A summary must not ask for it.
        store
            .details
            .with_conn_fenced(|tx| tx.execute("UPDATE details SET body = 42", []))
            .unwrap();
        let display = Arc::new(ToolDisplay::new(
            store,
            None,
            tokio::sync::broadcast::channel(4).0,
        ));
        let result = display
            .records("broca", "chat", vec![CallIdentity::named("call".into())])
            .await
            .unwrap();
        assert_eq!(result["calls"]["call"], json!({"detail":true}));
    }

    /// The apps read a call's record and completion only as its view's record
    /// schema allows (tool-display §3.1): an undeclared field is dropped, a
    /// field that breaks its kind or a missing required one leaves the body out.
    #[tokio::test]
    async fn served_bodies_follow_the_views_record_schema() {
        use crate::display::app::ToolDisplay;
        use cortexkit_role_tool_provider::views::ViewManifest;
        use std::sync::Arc;
        let dir = ScratchDir::new("display-record-schema");
        let (_main, store) = opened(&dir);
        let store = Arc::new(store);
        let pin = "tp1:bash:0123:1";
        let schema = serde_json::from_value(json!({
            "name": "aft.bash",
            "revision": 1,
            "fields": {"exitCode": "integer", "phase": "code"},
            "completion_fields": {"tail": "text_lines"},
        }))
        .unwrap();
        let manifest = ViewManifest::new(schema, vec![], json!({"row": {"source": "x"}}));
        store
            .keep_view(
                "aft",
                pin,
                &ViewState::View {
                    manifest: serde_json::to_vec(&manifest).unwrap(),
                    input_schema: b"{}".to_vec(),
                },
                "v",
                1,
            )
            .unwrap();
        let calls = [
            (
                "undeclared",
                DisplayKind::Record,
                json!({"durationMs": 5, "outcome": "success", "exitCode": 0, "tail": [], "later": "x"}),
            ),
            (
                "wrong-kind",
                DisplayKind::Record,
                json!({"durationMs": 5, "outcome": "success", "exitCode": "0"}),
            ),
            (
                "no-outcome",
                DisplayKind::Record,
                json!({"durationMs": 5, "phase": "running"}),
            ),
            (
                "completion",
                DisplayKind::Completion,
                json!({"outcome": "error", "exitCode": 1, "tail": [{"text": "boom", "tone": "danger"}]}),
            ),
        ];
        let mut pins = Vec::new();
        for (call, kind, value) in &calls {
            let write = DisplayWrite::new(
                reserved("broca"),
                *call,
                kind.clone(),
                pin,
                body(value.clone()),
            );
            store.write(&reserved("aft"), &write, 1).unwrap();
            pins.push(("broca".into(), (*call).into(), "chat".into(), pin.into()));
        }
        store.keep_call_pins(&pins, 1).unwrap();
        let display = Arc::new(ToolDisplay::new(
            store,
            None,
            tokio::sync::broadcast::channel(4).0,
        ));
        let result = display
            .records(
                "broca",
                "chat",
                ["undeclared", "wrong-kind", "no-outcome", "completion"]
                    .map(|key| CallIdentity::named(key.to_owned()))
                    .to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(
            result["calls"],
            json!({
                // `tail` is declared only for completions, and `later` not at all.
                "undeclared": {"detail": false, "record": {"durationMs": 5, "outcome": "success", "exitCode": 0}},
                "completion": {"detail": false, "completion": {"outcome": "error", "exitCode": 1, "tail": [{"text": "boom", "tone": "danger"}]}},
            }),
        );
    }

    #[test]
    fn refused_writes_store_nothing() {
        let dir = ScratchDir::new("occipital-display-refused");
        let (_main, store) = opened(&dir);
        let write = record("call-1", json!({"durationMs": 5, "outcome": "success"}));
        for writer in [Principal::Direct, Principal::Unverified] {
            let refused = store.write(&writer, &write, 1).unwrap_err();
            assert_eq!(refused.code, "display_writer_unverified", "{writer:?}");
        }
        let large = record(
            "call-1",
            json!({"durationMs": 5, "outcome": "success", "x": "a".repeat(20_000)}),
        );
        let refused = store.write(&reserved("aft"), &large, 1).unwrap_err();
        assert_eq!(refused.code, "display_too_large");
        let mut unknown = write.clone();
        unknown.kind = DisplayKind::Unknown("summary".into());
        let refused = store.write(&reserved("aft"), &unknown, 1).unwrap_err();
        assert_eq!(refused.code, "invalid_params");
        assert_eq!(refused.detail, Some(json!({"field": "kind"})));
        assert!(store
            .writes(&reserved("broca"), "call-1")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn pruning_drops_old_writes_and_the_oldest_details_beyond_the_total() {
        let dir = ScratchDir::new("occipital-display-prune");
        let (_main, store) = opened(&dir);
        let detail = |call: &str, size: usize| {
            DisplayWrite::new(
                reserved("broca"),
                call,
                DisplayKind::Detail,
                "tp1:edit:0123:1",
                body(json!({"diff": "d".repeat(size)})),
            )
        };
        let aft = reserved("aft");
        store
            .write(
                &aft,
                &record("old", json!({"durationMs": 1, "outcome": "success"})),
                0,
            )
            .unwrap();
        store
            .write(
                &aft,
                &record("new", json!({"durationMs": 1, "outcome": "success"})),
                900,
            )
            .unwrap();
        for (call, at) in [("d1", 600), ("d2", 700), ("d3", 800)] {
            store.write(&aft, &detail(call, 100), at).unwrap();
        }
        let retention = Retention {
            record_age_ms: 500,
            detail_age_ms: 350,
            ..Retention::DEFAULT
        };
        // At 1,000: "old" is past the record age and d1 past the detail age.
        assert_eq!(store.prune(1_000, &retention).unwrap(), 2);
        let kept = |call: &str| !store.writes(&reserved("broca"), call).unwrap().is_empty();
        assert!(!kept("old") && kept("new"));
        assert!(!kept("d1") && kept("d2") && kept("d3"));
    }

    /// Beyond the limit the oldest go, and only as many as it takes.
    #[test]
    fn the_oldest_details_go_while_they_take_too_much_room() {
        let dir = ScratchDir::new("occipital-display-prune-room");
        let (_main, store) = opened(&dir);
        // Words that don't get smaller.
        let noise = |mut at: u64| -> String {
            let next = |_| {
                at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                char::from(b'a' + (at >> 33) as u8 % 26)
            };
            (0..30_000).map(next).collect()
        };
        for at in 0..250 {
            let write = DisplayWrite::new(
                reserved("broca"),
                format!("d{at}"),
                DisplayKind::Detail,
                "tp1:edit:0123:1",
                body(json!({"diff": noise(at as u64)})),
            );
            store.write(&reserved("aft"), &write, at).unwrap();
        }
        let roomy = Retention {
            detail_total_bytes: 4_000_000,
            ..Retention::DEFAULT
        };
        assert_eq!(store.prune(1_000, &roomy).unwrap(), 100);
        let kept = |call: &str| !store.writes(&reserved("broca"), call).unwrap().is_empty();
        assert!(!kept("d99") && kept("d100") && kept("d249"));
        assert_eq!(store.prune(1_000, &roomy).unwrap(), 0);
    }

    /// Pruning finds the old writes of each kind through the age index and
    /// deletes them a chunk at a time, so it never scans the table while every
    /// reader of the file waits on its connection. More than a chunk of one
    /// kind goes over several transactions, and a kind no build writes now
    /// is pruned too.
    #[test]
    fn pruning_seeks_each_kind_and_deletes_in_chunks() {
        let dir = ScratchDir::new("occipital-display-prune-chunks");
        let aft = reserved("aft");
        let old = old_file(&dir);
        let count = PRUNE_CHUNK + 7;
        for n in 0..count {
            let call = format!("old{n}");
            let write = record(&call, json!({"durationMs": 1, "outcome": "success"}));
            write_old(&old, &aft, &write, 10);
        }
        old.with_conn_fenced(|tx| {
            tx.execute(
                "UPDATE display_writes SET kind = 'retired' WHERE call_key = 'old0'",
                [],
            )
        })
        .unwrap();
        drop(old);
        let (_main, store) = opened(&dir);
        let new = record("new", json!({"durationMs": 1, "outcome": "success"}));
        store.write(&aft, &new, 900).unwrap();
        let plan: Vec<String> = store
            .untaken()
            .unwrap()
            .with_read(|conn| {
                let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {DELETE_OLDER}"))?;
                let rows = statement.query_map(params!["record", 500, 2], |row| row.get(3))?;
                rows.collect()
            })
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("SEARCH display_writes USING COVERING INDEX display_writes_age (kind=? AND stored_at_ms<?)")),
            "{plan:?}"
        );
        assert!(
            !plan
                .iter()
                .any(|step| step.starts_with("SCAN display_writes")),
            "{plan:?}"
        );
        let retention = Retention {
            record_age_ms: 500,
            ..Retention::DEFAULT
        };
        assert_eq!(store.prune(1_000, &retention).unwrap(), count);
        let kept = |call: &str| !store.writes(&reserved("broca"), call).unwrap().is_empty();
        assert!(kept("new"));
        assert!(!kept("old0") && !kept("old1") && !kept(&format!("old{}", count - 1)));
    }

    /// A call is found in the session the app asks about: under the session's
    /// own runner, else under the one other runner that minted its key before
    /// the call moved here. Seen in a new session, it follows its call there.
    #[test]
    fn a_moved_call_is_found_in_its_session() {
        let dir = ScratchDir::new("occipital-display-moved-calls");
        let (_main, store) = opened(&dir);
        let call = |runner: &str, session: &str, pin: &str| {
            (
                runner.to_owned(),
                "ck".to_owned(),
                session.to_owned(),
                pin.to_owned(),
            )
        };
        store
            .keep_call_pins(&[call("thalamus-pi", "s", "tp1:bash:00:1")], 1)
            .unwrap();
        let found =
            |runner: &str, session: &str| store.session_call_pin(runner, session, "ck").unwrap();
        let minted = Some(("thalamus-pi".to_owned(), "tp1:bash:00:1".to_owned()));
        assert_eq!(found("thalamus-harness", "s"), minted);
        assert_eq!(found("thalamus-harness", "other"), None);
        // The session's own runner's call comes first.
        store
            .keep_call_pins(&[call("thalamus-harness", "s", "tp1:read:00:1")], 2)
            .unwrap();
        assert_eq!(
            found("thalamus-harness", "s"),
            Some(("thalamus-harness".to_owned(), "tp1:read:00:1".to_owned()))
        );
        // Two other runners' calls with one key in one session: neither.
        assert_eq!(found("broca", "s"), None);
        // Seen in a new session, the call moves there with its pin.
        store
            .keep_call_pins(&[call("thalamus-pi", "s2", "tp1:bash:00:1")], 3)
            .unwrap();
        assert_eq!(found("broca", "s2"), minted);
        assert_eq!(
            store.call_pin("thalamus-pi", "ck").unwrap(),
            Some(("s2".to_owned(), "tp1:bash:00:1".to_owned()))
        );
    }

    /// A call's pin is kept once, read back by runner and call key, and pruned
    /// with the records.
    #[test]
    fn a_calls_pin_is_kept_once_and_pruned_with_its_records() {
        let dir = ScratchDir::new("occipital-display-call-pins");
        let (_main, store) = opened(&dir);
        let call = |runner: &str, key: &str, pin: &str| {
            (
                runner.to_owned(),
                key.to_owned(),
                "ses_1".to_owned(),
                pin.to_owned(),
            )
        };
        store
            .keep_call_pins(&[call("thalamus-harness", "ck_1", "tp1:bash:00:1")], 10)
            .unwrap();
        // A second sighting with another pin changes nothing: a call's pin
        // never changes, so the first one stays.
        store
            .keep_call_pins(
                &[
                    call("thalamus-harness", "ck_1", "tp1:bash:00:2"),
                    call("broca", "ck_1", "tp1:read:00:1"),
                ],
                900,
            )
            .unwrap();
        assert_eq!(
            store.call_pin("thalamus-harness", "ck_1").unwrap(),
            Some(("ses_1".into(), "tp1:bash:00:1".into()))
        );
        assert_eq!(
            store.call_pin("broca", "ck_1").unwrap(),
            Some(("ses_1".into(), "tp1:read:00:1".into()))
        );
        assert_eq!(store.call_pin("broca", "ck_2").unwrap(), None);
        store
            .prune(
                1_000,
                &Retention {
                    record_age_ms: 500,
                    ..Retention::DEFAULT
                },
            )
            .unwrap();
        assert_eq!(store.call_pin("thalamus-harness", "ck_1").unwrap(), None);
        assert!(store.call_pin("broca", "ck_1").unwrap().is_some());
    }

    /// The limit on all details together holds the details of the whole
    /// age at the rate measured, so the age, not the limit, decides when a
    /// detail goes.
    #[test]
    fn the_detail_limit_holds_the_whole_age_at_the_measured_rate() {
        let days = Retention::DEFAULT.detail_age_ms / DAY_MS;
        assert!(
            Retention::DEFAULT.detail_total_bytes >= days * MEASURED_DETAIL_BYTES_PER_DAY,
            "{days} days need more than the limit"
        );
    }

    #[test]
    fn views_are_listed_by_pin_and_in_whole() {
        let dir = ScratchDir::new("occipital-display-view-lists");
        let (_main, store) = opened(&dir);
        let view = |manifest: &[u8]| ViewState::View {
            manifest: manifest.to_vec(),
            input_schema: b"{}".to_vec(),
        };
        store
            .keep_view("core", "pin-a", &view(b"{\"c\":1}"), "1", 1)
            .unwrap();
        store
            .keep_view("aft", "pin-a", &ViewState::NotInCatalog, "1", 1)
            .unwrap();
        store
            .keep_view("aft", "pin-b", &view(b"{\"a\":1}"), "1", 1)
            .unwrap();
        store
            .keep_view("aft", "pin-c", &ViewState::Unknown, "1", 1)
            .unwrap();
        let writers: Vec<_> = store
            .views_for_pin("pin-a")
            .unwrap()
            .into_iter()
            .map(|(writer, kept)| (writer, kept.state))
            .collect();
        assert_eq!(
            writers,
            [
                ("aft".to_owned(), ViewState::NotInCatalog),
                ("core".to_owned(), view(b"{\"c\":1}"))
            ]
        );
        assert_eq!(
            store.all_views().unwrap(),
            [
                ("aft".to_owned(), "pin-b".to_owned(), b"{\"a\":1}".to_vec()),
                ("core".to_owned(), "pin-a".to_owned(), b"{\"c\":1}".to_vec())
            ]
        );
    }

    /// A version 1 records file, which has no call pins table, gains it and
    /// keeps every write and view.
    #[test]
    fn a_version_1_file_is_brought_up_to_date_and_keeps_its_rows() {
        let dir = ScratchDir::new("occipital-display-upgrade");
        let descriptor = crate::store::tests::descriptor(&dir);
        let main = crate::store::open(&descriptor).unwrap();
        {
            let conn = rusqlite::Connection::open(main.data_root().join(OLD_FILE)).unwrap();
            conn.execute_batch(WRITES).unwrap();
            conn.execute_batch(VIEWS).unwrap();
            conn.execute(
                "INSERT INTO display_views VALUES ('aft', 'pin', 'unknown', NULL, NULL, 1, 'v1')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let store = DisplayStore::open(&descriptor, main.data_root()).unwrap();
        assert_eq!(store.view("aft", "pin").unwrap(), Some(ViewState::Unknown));
        store
            .keep_call_pins(
                &[("broca".into(), "ck".into(), "s".into(), "pin".into())],
                1,
            )
            .unwrap();
        assert!(store.call_pin("broca", "ck").unwrap().is_some());
        let conn = rusqlite::Connection::open(main.data_root().join(OLD_FILE)).unwrap();
        assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
    }

    /// A version 3 store's writes under `prefrontal-core` become `prefrontal`'s,
    /// each with the key the contract gives a write from `prefrontal`, so the
    /// write path still finds it. An old write whose new key prefrontal already
    /// holds gives way to prefrontal's. Other writers are untouched.
    #[test]
    fn a_version_3_store_files_prefrontal_core_writes_under_prefrontal() {
        let dir = ScratchDir::new("occipital-display-rename");
        let descriptor = crate::store::tests::descriptor(&dir);
        let main = crate::store::open(&descriptor).unwrap();
        let old = reserved("prefrontal-core");
        let new = reserved("prefrontal");
        let only_old = record("call-1", json!({"outcome": "success"}));
        let both_old = record("call-2", json!({"outcome": "error"}));
        let both_new = record("call-2", json!({"outcome": "success"}));
        let detail = DisplayWrite::new(
            reserved("broca"),
            "call-1",
            DisplayKind::Detail,
            "tp1:bash:0123:1",
            body(json!({"text": "out"})),
        );
        let aft = record("call-3", json!({"outcome": "success"}));
        let rows = [
            (OLD_FILE, &old, &only_old),
            (OLD_FILE, &old, &both_old),
            (OLD_FILE, &new, &both_new),
            (OLD_FILE, &reserved("aft"), &aft),
            (OLD_DETAILS_FILE, &old, &detail),
        ];
        for file in [OLD_FILE, OLD_DETAILS_FILE] {
            let conn = rusqlite::Connection::open(main.data_root().join(file)).unwrap();
            conn.execute_batch(WRITES).unwrap();
            if file == OLD_FILE {
                conn.execute_batch(VIEWS).unwrap();
                conn.execute_batch(CALL_PINS).unwrap();
                conn.execute_batch(CALL_PINS_BY_SESSION).unwrap();
            }
            for (into, writer, write) in rows {
                if into != file {
                    continue;
                }
                conn.execute(
                    "INSERT INTO display_writes VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
                    rusqlite::params![
                        idempotency_key(writer, write).unwrap(),
                        principal_json(writer).unwrap(),
                        principal_json(&write.runner).unwrap(),
                        write.call_key,
                        write.kind.as_str(),
                        write.schema_pin,
                        validate_write(write, &served_limits()).unwrap(),
                    ],
                )
                .unwrap();
            }
            conn.pragma_update(None, "user_version", 3).unwrap();
        }
        let store = DisplayStore::open(&descriptor, main.data_root()).unwrap();
        let writes = |call: &str, kind: DisplayKind| -> Vec<(Principal, Vec<u8>)> {
            store
                .writes(&reserved("broca"), call)
                .unwrap()
                .into_iter()
                .filter(|stored| stored.kind == kind)
                .map(|stored| (stored.writer, stored.body))
                .collect()
        };
        let success = br#"{"outcome":"success"}"#.to_vec();
        assert_eq!(
            writes("call-1", DisplayKind::Record),
            [(new.clone(), success.clone())]
        );
        assert_eq!(
            writes("call-1", DisplayKind::Detail),
            [(new.clone(), br#"{"text":"out"}"#.to_vec())]
        );
        assert_eq!(
            writes("call-2", DisplayKind::Record),
            [(new.clone(), success.clone())]
        );
        assert_eq!(
            writes("call-3", DisplayKind::Record),
            [(reserved("aft"), success)]
        );
        // The write path finds each renamed write under prefrontal's key.
        assert_eq!(
            store.write(&new, &only_old, 2),
            Ok(WriteReply::AlreadyStored)
        );
        assert_eq!(store.write(&new, &detail, 2), Ok(WriteReply::AlreadyStored));
    }
}
