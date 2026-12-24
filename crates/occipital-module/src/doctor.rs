//! `ck-occipital doctor`: Chat Views checks its own data on disk for
//! `ck doctor` (`doctor/v1`, served by `cortexkit-doctor`).
//!
//! Every check only reads. A store file the running module holds (its `-wal`
//! or `-shm` file is there) is skipped as `store.in_use`; one it doesn't is
//! opened immutable, so not even SQLite's read mark is written. No finding has
//! a fix: each sentence says what the person does. The process runs without
//! the daemon, with only `XDG_DATA_HOME` and `XDG_CONFIG_HOME` set, and Chat
//! Views has no settings file, so only the data folder is read.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cortexkit_doctor::module::{self, CheckError, FixOutcome, FixRefusal, PreflightError};
use cortexkit_doctor::{
    Evidence, EvidenceValue, Finding, FindingId, Fix, Mode, PathCategory, Severity,
};

/// The manifest `cortexkit-log-manifest` writes from this crate's log calls
/// (`tests/doctor_conformance.rs` checks it is current).
const MANIFEST: &str = include_str!("../doctor-manifest.json");

/// The main store's file in the data folder, beside the other three.
const STORE_FILE: &str = "store.db";

/// The store files, in the order findings name them.
const FILES: [&str; 4] = [
    STORE_FILE,
    crate::display::store::FILE,
    crate::display::store::DETAILS_FILE,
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
    let (in_use, idle): (Vec<&'static str>, Vec<&'static str>) = FILES
        .iter()
        .copied()
        .filter(|file| folder.join(file).is_file())
        .partition(|file| held(folder, file));
    if !in_use.is_empty() {
        findings.push(finding(
            "store.in_use",
            Severity::Info,
            "Chat Views' stores are in use, so this check skipped them.",
            vec![evidence(
                "files",
                EvidenceValue::Count(in_use.len() as u64),
            )?],
        )?);
    }
    if let Some((file, found, known)) = idle.iter().find_map(|file| ahead(folder, file)) {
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
    if mode == Mode::Full {
        findings.extend(integrity(folder, &idle)?);
    }
    Ok(findings)
}

/// [`findings_in`] for this computer's data folder.
fn check(mode: Mode) -> Result<Vec<Finding>, CheckError> {
    findings_in(&data_folder(), mode)
}

/// Whether the running module holds `file`: SQLite keeps its write-ahead log
/// and shared memory beside a file it has open, and even a read-only reader
/// in that mode can write to the shared memory.
fn held(folder: &Path, file: &str) -> bool {
    ["-wal", "-shm"]
        .iter()
        .any(|suffix| folder.join(format!("{file}{suffix}")).exists())
}

/// The integrity findings for the idle files: the backed-up stores in one, and
/// the tool output store, which isn't backed up, in its own.
fn integrity(folder: &Path, idle: &[&'static str]) -> Result<Vec<Finding>, CheckError> {
    let mut findings = Vec::new();
    let damaged = |file: &&'static str| -> Option<(&'static str, String)> {
        let problem = quick_check(&folder.join(file))?;
        Some((*file, problem))
    };
    if let Some((file, problem)) = idle
        .iter()
        .filter(|file| **file != crate::display::store::DETAILS_FILE)
        .find_map(damaged)
    {
        findings.push(finding(
            "store.corrupt",
            Severity::Error,
            "A Chat Views store failed its integrity check. Restore Chat Views from Backup & \
             Restore in Alfonso Desktop.",
            vec![
                path_evidence("file", &folder.join(file))?,
                evidence("problem", EvidenceValue::Code(problem))?,
            ],
        )?);
    }
    if let Some((_, problem)) = idle
        .iter()
        .filter(|file| **file == crate::display::store::DETAILS_FILE)
        .find_map(damaged)
    {
        findings.push(finding(
            "details.corrupt",
            Severity::Error,
            "Chat Views' store of tool output failed its integrity check. It isn't backed up, \
             so send a doctor report.",
            vec![evidence("problem", EvidenceValue::Code(problem))?],
        )?);
    }
    Ok(findings)
}

/// SQLite's integrity check of `path`, opened immutable: `None` when it
/// passes, else a code naming the first problem. SQLite's own text can name
/// tables and values, so it never leaves the process.
fn quick_check(path: &Path) -> Option<String> {
    let checked = immutable(path).and_then(|conn| {
        conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
    });
    match checked {
        Ok(result) if result == "ok" => None,
        Ok(_) => Some("integrity_problem".into()),
        Err(_) => Some("unreadable".into()),
    }
}

/// The version `file` was written at and the newest this build knows, when
/// the file is ahead; a file that can't be read is the integrity check's. A
/// table group's version reads `<group>.<version>`.
fn ahead(folder: &Path, file: &'static str) -> Option<(&'static str, String, String)> {
    let conn = immutable(&folder.join(file)).ok()?;
    let user: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .ok()?;
    let known = known_version(file);
    if user > known {
        return Some((file, user.to_string(), known.to_string()));
    }
    // A file also keeps a version for each table group it migrates.
    for (namespace, version) in namespace_versions(&conn)? {
        let known = known_namespaces(file)
            .iter()
            .find(|(name, _)| *name == namespace)
            .map(|(_, known)| *known);
        match known {
            Some(known) if version <= known => {}
            // A group this build doesn't know was added by a newer one.
            Some(known) => {
                return Some((file, format!("{namespace}.{version}"), known.to_string()))
            }
            None => return Some((file, format!("{namespace}.{version}"), "0".into())),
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
        crate::display::store::DETAILS_FILE => steps(crate::display::store::DETAILS_STEPS),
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
    if file != STORE_FILE {
        return Vec::new();
    }
    vec![
        (send_store::NAMESPACE, length(send_store::MIGRATIONS)),
        (
            send_store::RUN_NAMESPACE,
            length(send_store::RUN_MIGRATIONS),
        ),
        (send_queue::NAMESPACE, length(send_queue::MIGRATIONS)),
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

/// `path` opened read-only and immutable: SQLite reads it as it is, writing
/// nothing beside it.
fn immutable(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    use rusqlite::OpenFlags;
    rusqlite::Connection::open_with_flags(
        immutable_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
}

/// A SQLite URI for `path`, opened immutable. Every byte outside the plain
/// path characters is escaped, so a folder named with `#`, `?` or `%` still
/// names the file. On Windows a verbatim path (`\\?\C:\…`, which a
/// canonical path is) loses its prefix, a drive path takes a leading `/`, and
/// a share path keeps its `//`.
fn immutable_uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut uri = String::from("file:");
    let path = if cfg!(windows) {
        let plain = match text.strip_prefix(r"\\?\UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
        };
        let plain = plain.replace('\\', "/");
        uri.push_str(if plain.starts_with("//") { "//" } else { "/" });
        plain
    } else {
        text.into_owned()
    };
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                uri.push(char::from(byte))
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri.push_str("?immutable=1");
    uri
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
