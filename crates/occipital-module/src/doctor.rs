//! `ck-occipital doctor`: Chat Views checks its own data on disk for
//! `ck doctor` (`doctor/v1`, served by `cortexkit-doctor`).
//!
//! Every check only reads. The operating system says whether the module runs
//! and holds its stores; then they're skipped as `store.in_use`. The `-wal` and
//! `-shm` files beside a store don't say it, since a module that was ended
//! leaves them behind. No finding has a fix: each sentence says what the person
//! does. The process runs without the daemon, with only `XDG_DATA_HOME` and
//! `XDG_CONFIG_HOME` set, and Chat Views has no settings file, so only the data
//! folder is read.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cortexkit_doctor::module::{self, CheckError, FixOutcome, FixRefusal, PreflightError};
use cortexkit_doctor::store::{NotRead, Store, READ_PRAGMAS};
use cortexkit_doctor::{
    Evidence, EvidenceValue, Finding, FindingId, Fix, Mode, PathCategory, Severity,
};

/// The manifest `cortexkit-log-manifest` writes from the log calls of this
/// crate and of `occipital-app-reader`
/// (`tests/doctor_conformance.rs` checks it is current).
const MANIFEST: &str = include_str!("../doctor-manifest.json");

/// The main store's file in the data folder, beside the others.
const STORE_FILE: &str = "store.db";

/// The files with the output of calls, which no backup has.
const DETAILS: [&str; 2] = [
    crate::display::store::DETAILS_FILE,
    crate::display::store::OLD_DETAILS_FILE,
];

/// The store files, in the order findings name them.
const FILES: [&str; 6] = [
    STORE_FILE,
    crate::display::store::FILE,
    crate::display::store::OLD_FILE,
    crate::display::store::DETAILS_FILE,
    crate::display::store::OLD_DETAILS_FILE,
    crate::notices::FILE,
];

/// Serve the arguments after `doctor`. It runs before anything else the
/// process does (`crate::startup::run`), as the contract requires.
pub fn run(args: &[String]) -> ExitCode {
    module::run(
        args,
        check,
        // No finding has a fix, so neither is ever asked for.
        |_| Err(PreflightError::Failed),
        |_| FixOutcome::refused(FixRefusal::PlanChanged),
        MANIFEST,
    )
}

/// Chat Views' data folder under the data home the runner names.
fn data_folder() -> PathBuf {
    PathBuf::from(cortexkit_store_types::resolve_data_home())
        .join("cortexkit")
        .join(crate::MODULE_ID)
}

/// Every finding for the data in `folder`, in `mode`.
pub(crate) fn findings_in(folder: &Path, mode: Mode) -> Result<Vec<Finding>, CheckError> {
    if !folder.join(STORE_FILE).is_file() {
        return Ok(vec![finding(
            "store.missing",
            Severity::Info,
            "Chat Views hasn't started on this computer yet, so there's nothing to check.",
            Vec::new(),
        )?]);
    }
    let mut findings = Vec::new();
    let mut stores = Vec::new();
    let mut unread: Vec<(PathBuf, NotRead)> = Vec::new();
    for file in FILES {
        let path = folder.join(file);
        match inspect(&path, file, mode) {
            Ok(None) => {}
            Ok(Some(store)) => stores.push(store),
            Err(reason) => unread.push((path, reason)),
        }
    }
    findings.extend(skipped(&unread)?);
    if let Some((file, (found, known))) = stores
        .iter()
        .find_map(|store| Some((store.file, store.ahead.clone()?)))
    {
        findings.push(finding(
            "store.newer_than_program",
            Severity::Error,
            "Chat Views' stores were upgraded by a newer version, so this version won't start \
             on them. Run `ck upgrade` to install the newest release.",
            vec![
                path_evidence("file", &folder.join(file))?,
                evidence("store_version", EvidenceValue::Code(found))?,
                evidence("known_version", EvidenceValue::Code(known))?,
            ],
        )?);
    }
    if let Err(unreadable) = crate::moves::state::check_records(folder) {
        let path = unreadable
            .path
            .unwrap_or_else(|| folder.join(crate::moves::state::DIR));
        findings.push(finding(
            "moves.unreadable",
            Severity::Error,
            "A record of an agent move between computers is damaged, so Chat Views refuses \
             every send until it's repaired. Send a doctor report.",
            vec![path_evidence("file", &path)?],
        )?);
    }
    if let Ok(free) = occipital_files::space::available_bytes(folder) {
        if free < crate::app_reader::uploads::DISK_FLOOR_BYTES {
            findings.push(finding(
                "disk.low",
                Severity::Warning,
                "Less than 2 GB is free on the disk that holds Chat Views' data, so photos and \
                 files sent from the apps are refused until space is freed.",
                vec![evidence("free_bytes", EvidenceValue::Bytes(free))?],
            )?);
        }
    }
    findings.extend(integrity(folder, &stores)?);
    Ok(findings)
}

/// [`findings_in`] for this computer's data folder.
fn check(mode: Mode) -> Result<Vec<Finding>, CheckError> {
    findings_in(&data_folder(), mode)
}

/// What a check read from one store file.
struct Inspected {
    file: &'static str,
    /// The version it was written at and the newest this build knows, when the
    /// file is ahead.
    ahead: Option<(String, String)>,
    /// A code naming what the integrity check found, in the full mode only.
    /// SQLite's own text can name tables and values, so it never leaves the
    /// process.
    problem: Option<&'static str>,
}

/// Reads `path` if nobody has it in use, changing nothing. `None` when there is
/// no such file.
fn inspect(path: &Path, file: &'static str, mode: Mode) -> Result<Option<Inspected>, NotRead> {
    Store::new(path).read(|uri| {
        let conn = read_only(uri);
        let problem = || {
            let conn = conn.as_ref().ok()?;
            let answer = conn.query_row("PRAGMA quick_check(1)", [], |row| row.get(0));
            answer.ok().map(|found: String| match found.as_str() {
                "ok" => None,
                _ => Some("integrity_problem"),
            })
        };
        Inspected {
            file,
            // A file that can't be read is the integrity check's to name.
            ahead: conn.as_ref().ok().and_then(|conn| ahead(conn, file)),
            problem: match mode {
                Mode::Full => problem().unwrap_or(Some("unreadable")),
                Mode::Quick => None,
            },
        }
    })
}

/// The stores that weren't read, in at most one finding for each id: finding ids
/// are unique in a check's output.
fn skipped(unread: &[(PathBuf, NotRead)]) -> Result<Vec<Finding>, CheckError> {
    let mut findings: Vec<Finding> = Vec::new();
    for (path, reason) in unread {
        let named = reason.finding();
        if findings.iter().any(|finding| finding.id() == named.id()) {
            continue;
        }
        let with_id = |(_, other): &&(PathBuf, NotRead)| other.finding().id() == named.id();
        let count = unread.iter().filter(with_id).count();
        findings.push(match reason {
            NotRead::InUse => finding(
                named.id().as_str(),
                Severity::Info,
                "Chat Views' stores are in use, so this check skipped them.",
                vec![evidence("files", EvidenceValue::Count(count as u64))?],
            )?,
            _ => finding(
                named.id().as_str(),
                Severity::Info,
                named.summary(),
                vec![
                    path_evidence("file", path)?,
                    evidence("files", EvidenceValue::Count(count as u64))?,
                ],
            )?,
        });
    }
    Ok(findings)
}

/// The integrity findings: the backed-up stores in one, and the tool output
/// store, which isn't backed up, in its own.
fn integrity(folder: &Path, stores: &[Inspected]) -> Result<Vec<Finding>, CheckError> {
    let mut findings = Vec::new();
    let damaged = |is_details: bool| {
        stores
            .iter()
            .filter(|store| is_details == DETAILS.contains(&store.file))
            .find_map(|store| Some((store.file, store.problem?)))
    };
    if let Some((file, problem)) = damaged(false) {
        findings.push(finding(
            "store.corrupt",
            Severity::Error,
            &starts_anew(file),
            vec![
                path_evidence("file", &folder.join(file))?,
                evidence("problem", EvidenceValue::Code(problem.into()))?,
            ],
        )?);
    }
    if let Some((file, problem)) = damaged(true) {
        findings.push(finding(
            "details.corrupt",
            Severity::Error,
            &starts_anew(file),
            vec![
                path_evidence("file", &folder.join(file))?,
                evidence("problem", EvidenceValue::Code(problem.into()))?,
            ],
        )?);
    }
    Ok(findings)
}

/// What a person can do about the damaged `file`, and what it costs. Nothing can
/// put a file of a running service back from a backup yet, so none is promised.
/// The module's page says it step by step: a finding holds 200 letters.
fn starts_anew(file: &str) -> String {
    let lost = match file {
        STORE_FILE => "messages that wait",
        crate::notices::FILE => "older notices and calls",
        _ => "older cards of tool calls",
    };
    format!(
        "{file} is damaged; your chats are safe. Run `ck module stop occipital`, move it away \
         with the files named after it, then `ck module start occipital`. You lose {lost}."
    )
}

/// The version `file` was written at and the newest this build knows, when the
/// file is ahead. A table group's version reads `<group>.<version>`.
fn ahead(conn: &rusqlite::Connection, file: &str) -> Option<(String, String)> {
    let user: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .ok()?;
    let known = known_version(file);
    if user > known {
        return Some((user.to_string(), known.to_string()));
    }
    // A file also keeps a version for each table group it migrates.
    for (namespace, version) in namespace_versions(conn)? {
        // A group this build doesn't know was added by a newer one.
        let known = known_namespaces(file)
            .iter()
            .find(|(name, _)| *name == namespace)
            .map_or(0, |(_, known)| *known);
        if version > known {
            return Some((format!("{namespace}.{version}"), known.to_string()));
        }
    }
    None
}

/// The `user_version` this build writes in `file`.
fn known_version(file: &str) -> i64 {
    let steps = |steps: &[&[&str]]| i64::try_from(steps.len()).unwrap_or(i64::MAX);
    match file {
        STORE_FILE => crate::store::SCHEMA_VERSION,
        crate::display::store::FILE => steps(crate::display::store::RECORDS_STEPS),
        crate::display::store::OLD_FILE => steps(crate::display::store::OLD_RECORDS_STEPS),
        crate::display::store::DETAILS_FILE => steps(crate::display::store::DETAILS_STEPS),
        crate::display::store::OLD_DETAILS_FILE => steps(crate::display::store::OLD_DETAILS_STEPS),
        _ => steps(crate::notices::STEPS),
    }
}

/// Each table group migrated in `file`, and the newest version of it this
/// build knows.
fn known_namespaces(file: &str) -> Vec<(&'static str, i64)> {
    use crate::app_reader::{send_queue, send_retry, send_store, send_words, uploads};
    let length = |migrations: &[cortexkit_store::Migration]| {
        i64::try_from(migrations.len()).unwrap_or(i64::MAX)
    };
    if file == crate::notices::FILE {
        return vec![(
            crate::notices::KEPT_NAMESPACE,
            length(crate::notices::KEPT_MIGRATIONS),
        )];
    }
    if [crate::display::store::FILE, crate::display::store::OLD_FILE].contains(&file) {
        use crate::display::cards;
        return vec![(cards::NAMESPACE, length(cards::MIGRATIONS))];
    }
    if file == crate::display::store::DETAILS_FILE {
        use crate::display::details;
        return vec![(details::NAMESPACE, length(details::MIGRATIONS))];
    }
    if file != STORE_FILE {
        return Vec::new();
    }
    vec![
        (send_store::NAMESPACE, length(send_store::MIGRATIONS)),
        (
            send_store::RUN_NAMESPACE,
            length(send_store::RUN_MIGRATIONS),
        ),
        (
            send_queue::RESET_NAMESPACE,
            length(send_queue::RESET_MIGRATIONS),
        ),
        (send_queue::NAMESPACE, length(send_queue::MIGRATIONS)),
        (
            send_queue::PATH_NAMESPACE,
            length(send_queue::PATH_MIGRATIONS),
        ),
        (
            send_queue::WAIT_NAMESPACE,
            length(send_queue::WAIT_MIGRATIONS),
        ),
        (send_retry::NAMESPACE, length(send_retry::MIGRATIONS)),
        (send_words::NAMESPACE, length(send_words::MIGRATIONS)),
        (
            uploads::store::NAMESPACE,
            length(uploads::store::MIGRATIONS),
        ),
        (
            crate::removal::NAMESPACE,
            length(crate::removal::MIGRATIONS),
        ),
    ]
}

/// Each table group's newest recorded version in a file
/// (`cortexkit-store` keeps them in `cortexkit_schema_version`).
fn namespace_versions(conn: &rusqlite::Connection) -> Option<Vec<(String, i64)>> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'cortexkit_schema_version')",
            [],
            |row| row.get(0),
        )
        .ok()?;
    if !exists {
        return Some(Vec::new());
    }
    let mut statement = conn
        .prepare("SELECT namespace, MAX(version) FROM cortexkit_schema_version GROUP BY namespace")
        .ok()?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .ok()?;
    rows.collect::<Result<_, _>>().ok()
}

/// The store at the URI that [`Store::read`] gives, set up as it asks.
pub(crate) fn read_only(uri: &str) -> rusqlite::Result<rusqlite::Connection> {
    use rusqlite::{config::DbConfig, OpenFlags};
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let conn = rusqlite::Connection::open_with_flags(uri, flags)?;
    // Otherwise closing the connection could move the log into the store.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    conn.execute_batch(READ_PRAGMAS)?;
    Ok(conn)
}

fn finding(
    id: &str,
    severity: Severity,
    summary: &str,
    evidence: Vec<Evidence>,
) -> Result<Finding, CheckError> {
    let id = FindingId::new(id).map_err(|_| CheckError)?;
    Finding::new(id, severity, summary, evidence, Fix::none(false)).map_err(|_| CheckError)
}

fn evidence(name: &str, value: EvidenceValue) -> Result<Evidence, CheckError> {
    Evidence::new(name, value).map_err(|_| CheckError)
}

fn path_evidence(name: &str, path: &Path) -> Result<Evidence, CheckError> {
    evidence(
        name,
        EvidenceValue::Path {
            category: PathCategory::Data,
            path: path.to_string_lossy().into_owned(),
        },
    )
}

#[cfg(test)]
mod tests;
