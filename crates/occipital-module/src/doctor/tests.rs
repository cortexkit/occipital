use super::*;
use cortexkit_store::{Isolation, StorageBackend, StorageDescriptor};
use cortexkit_test_support::ScratchDir;

/// A data folder holding the four stores as this build leaves them once
/// stopped by itself: the main store with every table group serving migrates
/// (`crate::serve`'s `start_app_reader`).
fn seeded(name: &str) -> (ScratchDir, PathBuf) {
    let dir = ScratchDir::new(name);
    let folder = dir.path().join("cortexkit").join("occipital");
    std::fs::create_dir_all(&folder).unwrap();
    let descriptor = StorageDescriptor {
        module_id: "occipital".into(),
        storage_namespace: "default".into(),
        isolation: Isolation::Module,
        backend: StorageBackend::Sqlite {
            path: folder.join(STORE_FILE).to_string_lossy().into_owned(),
        },
    };
    {
        let store = crate::store::open(&descriptor).unwrap();
        crate::app_reader::send_store::Receipts::open(store.shared()).unwrap();
        crate::removal::migrate(&store.shared()).unwrap();
        crate::app_reader::uploads::Uploads::open(store.shared(), store.data_root()).unwrap();
        let _display = crate::display::store::DisplayStore::open(&descriptor, &folder).unwrap();
        let _notices = crate::notices::NoticeStore::open(&descriptor, &folder).unwrap();
    }
    (dir, folder)
}

/// Every file in the folder with what it holds.
fn contents(folder: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let entries = std::fs::read_dir(folder).unwrap();
    let paths = entries.map(|entry| entry.unwrap().path());
    let files = paths.filter(|path| path.is_file());
    files
        .map(|path| (path.clone(), std::fs::read(&path).unwrap()))
        .collect()
}

fn ids(findings: &[Finding]) -> Vec<&str> {
    findings
        .iter()
        .map(|finding| finding.id().as_str())
        .collect()
}

fn set_user_version(path: &Path, version: i64) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.pragma_update(None, "journal_mode", "DELETE").unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
}

#[test]
fn stores_this_build_wrote_have_no_findings() {
    let (_dir, folder) = seeded("doctor-clean");
    assert_eq!(ids(&findings_in(&folder, Mode::Full).unwrap()), [""; 0]);
}

#[test]
fn a_folder_with_no_store_has_not_started() {
    let dir = ScratchDir::new("doctor-missing");
    let found = findings_in(&dir.path().join("cortexkit/occipital"), Mode::Full).unwrap();
    assert_eq!(ids(&found), ["store.missing"]);
}

/// A module that was ended, or that won't start, leaves the newest changes in the
/// `-wal` file. The check reads them there and leaves every file as it is.
#[test]
fn a_store_that_was_left_open_is_read_with_its_newest_changes() {
    let (_dir, folder) = seeded("doctor-ended");
    let left_open = |file: &str, sql: &str| {
        let conn = rusqlite::Connection::open(folder.join(file)).unwrap();
        let keeps_log = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        conn.set_db_config(keeps_log, true).unwrap();
        conn.execute_batch(sql).unwrap();
        drop(conn);
        let log = std::fs::metadata(folder.join(format!("{file}-wal"))).unwrap();
        assert!(log.len() > 0, "{file}");
    };
    left_open(crate::notices::FILE, "CREATE TABLE of_today (word TEXT)");
    let before = contents(&folder);
    assert_eq!(ids(&findings_in(&folder, Mode::Full).unwrap()), [""; 0]);
    assert!(contents(&folder) == before, "a file changed");

    left_open(crate::notices::FILE, "PRAGMA user_version = 99");
    let before = contents(&folder);
    let found = findings_in(&folder, Mode::Quick).unwrap();
    assert_eq!(ids(&found), ["store.newer_than_program"]);
    assert!(contents(&folder) == before, "a file changed");
}

/// The stores that weren't read come together under their finding's id, since a
/// check's output has each id once.
#[test]
fn stores_that_were_not_read_are_named_once() {
    let unread = [
        ("store.db", NotRead::InUse),
        ("display.db", NotRead::InterruptedWrite),
        ("notices.db", NotRead::InUse),
        ("display-details.db", NotRead::LogNeedsWrite),
    ]
    .map(|(file, reason)| (std::env::temp_dir().join(file), reason));
    let found = skipped(&unread).unwrap();
    assert_eq!(ids(&found), ["store.in_use", "store.not_checked"]);
    assert_eq!(found[0].evidence()[0].value(), &EvidenceValue::Count(2));
    assert_eq!(found[1].evidence()[1].value(), &EvidenceValue::Count(2));
}

/// A file at a version this build doesn't know, or a table group of the main
/// store at one, or a group it doesn't know at all, was written by a newer
/// build, which start-up refuses.
#[test]
fn a_store_ahead_of_this_build_is_named() {
    for (case, ahead) in [
        ("file", "display.db"),
        ("group", "store.db"),
        ("unknown", "store.db"),
    ] {
        let (_dir, folder) = seeded(&format!("doctor-ahead-{case}"));
        match case {
            "file" => set_user_version(&folder.join(ahead), 9),
            _ => {
                let conn = rusqlite::Connection::open(folder.join(ahead)).unwrap();
                conn.pragma_update(None, "journal_mode", "DELETE").unwrap();
                let namespace = if case == "group" {
                    crate::removal::NAMESPACE
                } else {
                    "a_newer_group"
                };
                conn.execute_batch(
                    "CREATE TABLE IF NOT EXISTS cortexkit_schema_version (namespace TEXT NOT NULL,
                     version INTEGER NOT NULL, applied_at_unix INTEGER NOT NULL,
                     PRIMARY KEY (namespace, version))",
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO cortexkit_schema_version VALUES (?1, 99, 0)",
                    [namespace],
                )
                .unwrap();
            }
        }
        let before = contents(&folder);
        let found = findings_in(&folder, Mode::Quick).unwrap();
        assert!(contents(&folder) == before, "{case}: a file changed");
        assert_eq!(ids(&found), ["store.newer_than_program"], "{case}");
        let evidence = found[0].evidence();
        assert_eq!(
            evidence[0].value(),
            &EvidenceValue::Path {
                category: PathCategory::Data,
                path: folder.join(ahead).to_string_lossy().into_owned(),
            },
            "{case}"
        );
    }
}

/// A move record start-up can't read stops every send, so the check names it.
#[test]
fn a_damaged_move_record_is_named() {
    let (_dir, folder) = seeded("doctor-moves");
    let moves = folder.join(crate::moves::state::DIR);
    std::fs::create_dir_all(&moves).unwrap();
    std::fs::write(moves.join("cut.json"), b"{not json").unwrap();
    let found = findings_in(&folder, Mode::Quick).unwrap();
    assert_eq!(ids(&found), ["moves.unreadable"]);
    assert_eq!(
        found[0].evidence()[0].value(),
        &EvidenceValue::Path {
            category: PathCategory::Data,
            path: moves.join("cut.json").to_string_lossy().into_owned(),
        }
    );
}

/// The full check finds a damaged store; the tool output store, which isn't
/// backed up, is named apart. A quick check opens neither past its version.
#[test]
fn the_full_check_names_a_damaged_store() {
    for (file, id) in [
        (STORE_FILE, "store.corrupt"),
        (crate::notices::FILE, "store.corrupt"),
        (crate::display::store::FILE, "store.corrupt"),
        (crate::display::store::DETAILS_FILE, "details.corrupt"),
    ] {
        let (_dir, folder) = seeded(&format!("doctor-corrupt-{id}"));
        std::fs::write(folder.join(file), b"this is not a database").unwrap();
        assert_eq!(
            ids(&findings_in(&folder, Mode::Quick).unwrap()),
            [""; 0],
            "{file}"
        );
        assert_eq!(
            ids(&findings_in(&folder, Mode::Full).unwrap()),
            [id],
            "{file}"
        );
    }
}

/// A path with characters SQLite's URI form gives a meaning still names the
/// file, also by its canonical path, which is verbatim (`\\?\C:\…`) on Windows.
/// (`?` would be one too, but Windows refuses it in a file name.)
#[test]
fn an_unusual_folder_name_still_opens() {
    let dir = ScratchDir::new("doctor-uri");
    let folder = dir.path().join("data # % x");
    std::fs::create_dir_all(&folder).unwrap();
    set_user_version(&folder.join(STORE_FILE), 99);
    for folder in [folder.clone(), folder.canonicalize().unwrap()] {
        let found = findings_in(&folder, Mode::Quick).unwrap();
        assert_eq!(ids(&found), ["store.newer_than_program"]);
    }
}

/// Count migrations that make an older program refuse the store. A needless
/// backup would roll back messages sent between an upgrade and its undo.
fn release_format(file: &str) -> i64 {
    let groups = known_namespaces(file);
    known_version(file)
        + groups
            .iter()
            .map(|(name, version)| match *name {
                // Older readers ignore these separate tables. Their triggers
                // still move and remove the extra facts with the refusal.
                crate::app_reader::send_queue::PATH_NAMESPACE
                | crate::app_reader::send_queue::RESET_NAMESPACE
                // Cards kept since the update are missing after an undo, and a copy
                // from before it wouldn't have them either.
                | crate::display::cards::NAMESPACE => version - 1,
                _ => *version,
            })
            .sum::<i64>()
}

/// The release manifest names every store with the format this build writes
/// (`scripts/release/assets.py` puts this file in it), for an update to copy. It leaves
/// alone the two whose form never changes, which aren't worth gigabytes of copies.
#[test]
fn the_release_names_every_store_and_its_format() {
    let named: std::collections::BTreeMap<String, i64> =
        serde_json::from_str(include_str!("../../release-stores.json")).unwrap();
    let alone = [
        crate::display::store::FILE,
        crate::display::store::DETAILS_FILE,
    ];
    let written = FILES
        .iter()
        .filter(|file| !alone.contains(*file))
        .map(|file| ((*file).to_owned(), release_format(file)))
        .collect();
    assert_eq!(
        named, written,
        "put the written formats in crates/occipital-module/release-stores.json"
    );
}
