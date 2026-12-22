use super::*;
use cortexkit_store::{Isolation, StorageBackend, StorageDescriptor};
use cortexkit_test_support::ScratchDir;

/// A data folder holding the four stores as this build leaves them once
/// stopped, with no `-wal` or `-shm` beside them: the main store with every
/// table group serving migrates (`crate::serve`'s `start_app_reader`).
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
    for file in FILES {
        assert!(!held(&folder, file), "{file} is still held");
    }
    (dir, folder)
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

/// A file the running module holds is skipped, and a check of the others
/// goes on.
#[test]
fn a_held_store_is_skipped() {
    let (_dir, folder) = seeded("doctor-held");
    std::fs::write(folder.join("display.db-wal"), b"").unwrap();
    set_user_version(&folder.join(crate::notices::FILE), 99);
    let found = findings_in(&folder, Mode::Quick).unwrap();
    assert_eq!(ids(&found), ["store.in_use", "store.newer_than_program"]);
    assert_eq!(found[0].evidence()[0].value(), &EvidenceValue::Count(1));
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
        let found = findings_in(&folder, Mode::Quick).unwrap();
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
        // No file was written beside a store the check read.
        for file in FILES {
            assert!(!held(&folder, file), "{case}: {file}");
        }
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
/// file. (`?` would be one too, but Windows refuses it in a file name.)
#[test]
fn an_unusual_folder_name_still_opens() {
    let dir = ScratchDir::new("doctor-uri");
    let folder = dir.path().join("data # % x");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(STORE_FILE);
    set_user_version(&path, 7);
    let version: i64 = immutable(&path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 7);
}

/// A canonical Windows path is verbatim (`\\?\C:\…`); SQLite's URI takes the
/// drive path, and a share path keeps its `//`.
#[cfg(windows)]
#[test]
fn a_verbatim_windows_path_becomes_a_drive_uri() {
    assert_eq!(
        immutable_uri(Path::new(r"\\?\C:\Users\a b\store.db")),
        "file:/C:/Users/a%20b/store.db?immutable=1"
    );
    assert_eq!(
        immutable_uri(Path::new(r"C:\data # %\store.db")),
        "file:/C:/data%20%23%20%25/store.db?immutable=1"
    );
    assert_eq!(
        immutable_uri(Path::new(r"\\?\UNC\server\share\store.db")),
        "file:////server/share/store.db?immutable=1"
    );
}

/// The same folder opened by its canonical path, verbatim on Windows.
#[test]
fn a_canonical_folder_still_opens() {
    let dir = ScratchDir::new("doctor-canonical");
    let folder = dir.path().join("data # % x");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(STORE_FILE);
    set_user_version(&path, 7);
    let version: i64 = immutable(&path.canonicalize().unwrap())
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 7);
}

/// The format number a release names for `file`, which moves with every
/// migration this build adds to it: the main store's counts the steps of all
/// its table groups. `ck upgrade` copies a store whose number moved, so its
/// undo puts back data the older program can open.
fn release_format(file: &str) -> i64 {
    let groups: i64 = if file == STORE_FILE {
        known_namespaces().iter().map(|(_, version)| version).sum()
    } else {
        0
    };
    known_version(file) + groups
}

/// The release manifest names every store with the format this build writes
/// (`scripts/release/assets.py` puts this file in it).
#[test]
fn the_release_names_every_store_and_its_format() {
    let named: std::collections::BTreeMap<String, i64> =
        serde_json::from_str(include_str!("../../release-stores.json")).unwrap();
    let written = FILES
        .iter()
        .map(|file| ((*file).to_owned(), release_format(file)))
        .collect();
    assert_eq!(
        named, written,
        "put the written formats in crates/occipital-module/release-stores.json"
    );
}
