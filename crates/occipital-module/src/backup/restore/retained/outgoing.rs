//! Read only the old files identified at exchange. Never let SQLite create a
//! shared-memory file or checkpoint a log inside the folder used for Undo.

use super::{real_folder, CopyFile, Outgoing, FILES, MAX_AGE};
use cortexkit_doctor::store::{NotRead, Store, READ_PRAGMAS};
use rusqlite::{config::DbConfig, Connection, OpenFlags};
use std::{fs, io, path::Path};

#[test]
fn outgoing_wal_is_read_but_never_changed() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let undo = base.join("undo");
    fs::create_dir(&undo).unwrap();
    let source = Connection::open(base.join("source.db")).unwrap();
    source.execute_batch("PRAGMA journal_mode=WAL;CREATE TABLE test(n INTEGER);PRAGMA wal_checkpoint(TRUNCATE);INSERT INTO test VALUES(9);").unwrap();
    for suffix in ["", "-wal"] {
        fs::copy(
            base.join(format!("source.db{suffix}")),
            undo.join(format!("store.db{suffix}")),
        )
        .unwrap();
    }
    let bytes = || ["store.db", "store.db-wal"].map(|name| fs::read(undo.join(name)).unwrap());
    let before = bytes();
    super::remember(
        &base,
        &serde_json::json!({"undo":undo,"restore_run":"test"}),
        1,
    )
    .unwrap();
    let pending = super::pending(&base).unwrap().unwrap();
    let row = || {
        pending.outgoing[0].read(&base, "store.db", 2, |conn| {
            Ok(conn.query_row("SELECT n FROM test", [], |r| r.get::<_, i64>(0))?)
        })
    };
    assert_eq!(row().unwrap(), Some(9));
    assert_eq!(bytes(), before);
    assert!(!undo.join("store.db-shm").exists());
    fs::rename(undo.join("store.db"), undo.join("previous.db")).unwrap();
    fs::write(undo.join("store.db"), &before[0]).unwrap();
    assert!(row().is_err());
    fs::remove_dir_all(&undo).unwrap();
    assert_eq!(row().unwrap(), None);
}

impl Outgoing {
    fn unchanged(&self, name: &str) -> bool {
        match CopyFile::identify(&self.root.join(name)) {
            Ok(id) => self.files.get(name) == Some(&id),
            Err(error) => error.kind() == io::ErrorKind::NotFound && !self.files.contains_key(name),
        }
    }

    pub(super) fn read<T>(
        &self,
        home: &Path,
        name: &str,
        now: i64,
        read: impl FnOnce(&Connection) -> Result<T, crate::Error>,
    ) -> Result<Option<T>, crate::Error> {
        let wal = format!("{name}-wal");
        if !FILES.contains(&name)
            || !self.files.contains_key(name)
            || self.restored.saturating_add(MAX_AGE) <= now
        {
            return Ok(None);
        }
        // A missing undo folder has been retired by the service. A folder
        // that is still present but inaccessible is not an empty backup.
        match fs::symlink_metadata(&self.root) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
            Ok(_) => (),
        }
        if !real_folder(&self.root) || !self.unchanged(name) || !self.unchanged(&wal) {
            return Err("outgoing restore file cannot be verified".into());
        }
        let path = self.root.join(name);
        if let Ok(active) = CopyFile::identify(&home.join(name)) {
            if self
                .files
                .get(name)
                .is_some_and(|id| active.volume == id.volume && active.index == id.index)
            {
                return Err("outgoing file is the active database".into());
            }
        }
        let mut read = Some(read);
        let mut apply = |conn: &Connection| read.take().ok_or("restore file read twice")?(conn);
        match Store::new(&path).read(|uri| apply(&crate::doctor::read_only(uri)?)) {
            Ok(result) => return result.transpose(),
            // The doctor needs the writer lock file to rule out a concurrent
            // writer, and the shared-memory file to read the log in place.
            // The service sets Undo aside, so we can rebuild the log index
            // privately without opening the original database for writing.
            Err(NotRead::LogWithoutLease | NotRead::LogNeedsWrite) => (),
            Err(NotRead::InUse) => return Err("outgoing restore file in use".into()),
            Err(_) => return Err("outgoing restore database cannot be read".into()),
        }
        let dir = home.join(format!(".restore-read-{:032x}", rand::random::<u128>()));
        crate::app_reader::uploads::destination::create_private_dir(&dir)?;
        let result = (|| {
            let link = dir.join(name);
            fs::hard_link(&path, &link)?;
            if self.files.get(name) != Some(&CopyFile::identify(&link)?) || !self.unchanged(&wal) {
                return Err("outgoing database changed before reading".into());
            }
            fs::copy(self.root.join(&wal), dir.join(&wal))?;
            if !self.unchanged(&wal) {
                return Err("outgoing database log changed before reading".into());
            }
            let conn = Connection::open_with_flags(link, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
            conn.execute_batch(READ_PRAGMAS)?;
            apply(&conn).map(Some)
        })();
        fs::remove_dir_all(dir)?;
        result
    }
}
