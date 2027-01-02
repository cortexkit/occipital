//! What Engram backs up: `engram-catalog.json` in the module's data folder.
//!
//! Engram reads every module's catalog at its nightly capture, so writing the
//! file is the whole registration. Its paths are relative to the data folder.
//!
//! - **The store** is captured whole while the module keeps writing, through
//!   SQLite's online backup. On a replacement restore the daemon marks the copy
//!   before startup. Pending sends become unconfirmed and uploads are forgotten
//!   before any background work starts (see [restore]).
//! - **Partial uploads** are left out. They are useless after their 24 hours.
//! - **Tool display records** (`cards.db`: records, completions, views and call pins)
//!   use page backups in WAL mode. Until all of the file before it was taken over, that
//!   one, `display.db`, is backed up in its place; a restored one is taken over again. A provider writes each record only
//!   once, so a record lost in a restore would never come back. A restored
//!   older copy only lacks the newest records, whose calls then draw as the
//!   plain tool row the apps show without a record.
//! - **Tool display details** (`details.db`, and `display-details.db` from before) are
//!   left out. They are large and can hold file contents, and only a tapped row reads one.
//! - **Notices** (`notices.db`: the notices modules sent the agent that rode
//!   its tool results) also use page backups in WAL mode. A runner may prune
//!   its own record of one, so a notice lost in a restore might never come
//!   back. A restored older copy only lacks the newest notices.

use std::io::{self, Write};
use std::path::Path;

pub(crate) mod restore;

/// The catalog's file name, beside the store.
pub const FILE: &str = "engram-catalog.json";

/// The catalog's bytes for a store file named `store_file`. A store that holds
/// anything new must be described here before it ships.
fn catalog(store_file: &str, display: bool, notices: bool, is_taken_over: bool) -> Vec<u8> {
    let mechanism = |pages| if pages { "page-db" } else { "whole-db" };
    let interaction = |pages| {
        if pages {
            "read-transaction-live"
        } else {
            "backup-api-live"
        }
    };
    // One entry for the cards, whichever file has them: an entry that ends keeps its
    // last copy in the cloud until a person releases it.
    let (cards, other, reason) = match is_taken_over {
        true => (
            crate::display::store::FILE,
            crate::display::store::OLD_FILE,
            "everything in it is in cards.db",
        ),
        false => (
            crate::display::store::OLD_FILE,
            crate::display::store::FILE,
            "being filled from display.db, for minutes",
        ),
    };
    let catalog = serde_json::json!({
        "schema_version": 1,
        "module_id": crate::manifest::MODULE_ID,
        "entries": [
            {
                "entry_id": "occipital/store",
                "class": "portable",
                "mechanism": "whole-db",
                "path": store_file,
                "writer_interaction": "backup-api-live",
            },
            {
                "entry_id": "occipital/upload-blobs",
                "class": "excluded",
                "path": crate::app_reader::uploads::BLOB_DIR,
                "reason": "partial uploads, useless after 24 hours",
            },
            {
                "entry_id": "occipital/display",
                "class": "portable",
                "mechanism": mechanism(display),
                "path": cards,
                "writer_interaction": interaction(display),
            },
            {
                "entry_id": "occipital/other-display",
                "class": "excluded",
                "path": other,
                "reason": reason,
            },
            {
                "entry_id": "occipital/display-details",
                "class": "excluded",
                "path": crate::display::store::DETAILS_FILE,
                "reason": "tool call details: large, and can hold file contents",
            },
            {
                "entry_id": "occipital/old-details",
                "class": "excluded",
                "path": crate::display::store::OLD_DETAILS_FILE,
                "reason": "tool call details: large, and can hold file contents",
            },
            {
                "entry_id": "occipital/notices",
                "class": "portable",
                "mechanism": mechanism(notices),
                "path": crate::notices::FILE,
                "writer_interaction": interaction(notices),
            },
        ],
    });
    let mut bytes = catalog.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

/// SQLite can decline WAL without an error, for example on a network drive.
pub(crate) fn wal(store: &cortexkit_store::SqliteStore) -> Option<bool> {
    store
        .with_conn(|conn| conn.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0)))
        .ok()
        .map(|mode| mode.eq_ignore_ascii_case("wal"))
}

/// Write the catalog into `data_root`, owner-only, unless it already holds
/// these bytes. The new file is written beside it, flushed and renamed over
/// it, so Engram never reads a half-written catalog.
pub(crate) fn write_catalog(
    data_root: &Path,
    store_file: &str,
    display: Option<bool>,
    notices: Option<bool>,
    is_taken_over: bool,
) -> io::Result<()> {
    let path = data_root.join(FILE);
    let previous = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let old = serde_json::from_slice::<serde_json::Value>(&previous).ok();
    // A switch in either direction costs one full upload. An unavailable
    // connection must not change the last known choice for that file.
    let previous_pages = |id: &str| {
        let prior = old
            .as_ref()?
            .get("entries")?
            .as_array()?
            .iter()
            .find(|e| e["entry_id"] == id)?;
        Some(prior["mechanism"] == "page-db")
    };
    let old_display = previous_pages("occipital/display");
    let old_notices = previous_pages("occipital/notices");
    let display_pages = display.or(old_display).unwrap_or(false);
    let notices = notices.or(old_notices).unwrap_or(false);
    let bytes = catalog(store_file, display_pages, notices, is_taken_over);
    if previous == bytes {
        return Ok(());
    }
    let staged = data_root.join(format!(".{FILE}.new"));
    // A file left by a write that stopped part way would refuse the create.
    match std::fs::remove_file(&staged) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = crate::app_reader::uploads::destination::create_private_file(&staged)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&staged, &path)?;
    crate::durable::sync_dir(data_root)?;
    if old_display != Some(display_pages) || old_notices != Some(notices) {
        tracing::info!(
            display_pages = display_pages,
            notice_pages = notices,
            "backup methods selected"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// With no WAL support the three databases are captured whole,
    /// live; partial uploads and display details are left out, each with a
    /// reason.
    #[test]
    fn the_catalog_captures_the_store_display_records_and_notices_only() {
        let catalog: Value =
            serde_json::from_slice(&catalog("store.db", false, false, false)).unwrap();
        assert_eq!(catalog["schema_version"], 1);
        assert_eq!(catalog["module_id"], "occipital");
        let entries = catalog["entries"].as_array().unwrap();
        // Engram refuses the whole catalog when one id is outside the module's own.
        assert!(entries.iter().all(|entry| entry["entry_id"]
            .as_str()
            .unwrap()
            .starts_with("occipital/")));
        let (portable, excluded): (Vec<&Value>, Vec<&Value>) = entries
            .iter()
            .partition(|entry| entry["class"] == "portable");
        let paths = |entries: &[&Value]| -> Vec<String> {
            entries
                .iter()
                .map(|entry| entry["path"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(paths(&portable), ["store.db", "display.db", "notices.db"]);
        for entry in &portable {
            assert_eq!(entry["mechanism"], "whole-db", "{entry}");
            assert_eq!(entry["writer_interaction"], "backup-api-live", "{entry}");
        }
        assert_eq!(
            paths(&excluded),
            [
                "upload-blobs",
                "cards.db",
                "details.db",
                "display-details.db"
            ]
        );
        for entry in &excluded {
            assert_eq!(entry["class"], "excluded", "{entry}");
            assert!(!entry["reason"].as_str().unwrap().is_empty());
            assert!(entry.get("mechanism").is_none());
        }
    }

    /// The paths are the ones the module really writes: the store file the
    /// daemon names, the folder uploads keep their partial files in, the two
    /// display files and the notices file.
    /// The cards stay one entry when they change their file: an entry that ends keeps its
    /// last copy in the cloud.
    #[test]
    fn the_cards_keep_their_entry_in_another_file() {
        for (is_taken_over, file, other) in [
            (false, "display.db", "cards.db"),
            (true, "cards.db", "display.db"),
        ] {
            let bytes = catalog("store.db", true, true, is_taken_over);
            let catalog: Value = serde_json::from_slice(&bytes).unwrap();
            let of = |path: &str| {
                let mut entries = catalog["entries"].as_array().unwrap().iter();
                entries.find(|entry| entry["path"] == path).unwrap().clone()
            };
            assert_eq!(of(file)["entry_id"], "occipital/display");
            assert_eq!(of(file)["class"], "portable");
            assert_eq!(of(other)["class"], "excluded");
        }
    }

    #[tokio::test]
    async fn the_catalog_paths_are_where_the_module_writes() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-backup-paths");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = crate::store::open(&descriptor).unwrap();
        let uploads =
            crate::app_reader::uploads::Uploads::open(store.shared(), store.data_root()).unwrap();
        drop(uploads);
        let display =
            crate::display::store::DisplayStore::open(&descriptor, store.data_root()).unwrap();
        let notices = crate::notices::NoticeStore::open(&descriptor, store.data_root()).unwrap();
        let modes = (wal(display.files().records), wal(notices.file()));
        assert_eq!(modes, (Some(true), Some(true)));
        write_catalog(store.data_root(), store.file_name(), modes.0, modes.1, true).unwrap();
        let catalog: Value =
            serde_json::from_slice(&std::fs::read(store.data_root().join(FILE)).unwrap()).unwrap();
        for entry in catalog["entries"].as_array().unwrap() {
            // Only a computer that had an earlier build has them.
            let old = [
                crate::display::store::OLD_DETAILS_FILE,
                crate::display::store::OLD_FILE,
            ];
            if old.iter().any(|old| entry["path"] == *old) {
                continue;
            }
            if entry["class"] == "portable" {
                if entry["path"] == store.file_name() {
                    assert_eq!(entry["mechanism"], "whole-db");
                } else {
                    assert_eq!(entry["mechanism"], "page-db");
                    assert_eq!(entry["writer_interaction"], "read-transaction-live");
                }
            }
            let path = store.data_root().join(entry["path"].as_str().unwrap());
            assert!(
                path.exists(),
                "{} is not where the module writes",
                path.display()
            );
        }
    }

    #[test]
    fn a_missing_mode_preserves_only_that_files_previous_choice() {
        let dir = cortexkit_test_support::ScratchDir::new("backup-methods");
        for (display, notices, want) in [
            (None, None, (false, false)),
            (Some(true), Some(false), (true, false)),
            (None, Some(true), (true, true)),
            (Some(false), None, (false, true)),
            (None, None, (false, true)),
        ] {
            write_catalog(dir.path(), "store.db", display, notices, false).unwrap();
            assert_eq!(
                std::fs::read(dir.path().join(FILE)).unwrap(),
                catalog("store.db", want.0, want.1, false)
            );
        }
    }

    #[test]
    fn the_catalog_is_owner_only_and_rewritten_only_when_it_changes() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-backup-write");
        write_catalog(dir.path(), "store.db", None, None, false).unwrap();
        let path = dir.path().join(FILE);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            catalog("store.db", false, false, false)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Unchanged bytes leave the file alone; a rewrite would rename a new
        // file into place, with a new inode.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let inode = std::fs::metadata(&path).unwrap().ino();
            write_catalog(dir.path(), "store.db", None, None, false).unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().ino(), inode);
        }
        // A changed catalog replaces the old one, through a staged file left
        // over from an earlier write that stopped.
        std::fs::write(dir.path().join(format!(".{FILE}.new")), b"stale").unwrap();
        write_catalog(dir.path(), "other.db", None, None, false).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            catalog("other.db", false, false, false)
        );
        assert!(!dir.path().join(format!(".{FILE}.new")).exists());
    }
}
