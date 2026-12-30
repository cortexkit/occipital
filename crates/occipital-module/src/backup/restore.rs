//! A runner's backup and ours can be minutes apart. Even a message still
//! waiting for its first try here may have been delivered after our copy.

use crate::store::Store;
use cortexkit_restore::folder::Restored;
use std::{fs, io};

pub(crate) mod retained;

/// Once Chat Views refuses a restore, the service puts the old databases
/// back. Reopening the restored databases now could write to the wrong copy.
pub(crate) fn refused(ack: &subc_protocol::ModuleHelloAckBody) -> Result<bool, crate::Error> {
    let Ok(descriptor) = crate::store::descriptor_from_ack(ack) else {
        return Ok(false);
    };
    let cortexkit_store::StorageBackend::Sqlite { path } = descriptor.backend else {
        return Ok(false);
    };
    let Some(root) = std::path::Path::new(&path)
        .parent()
        .filter(|p| p.is_absolute())
    else {
        return Ok(false);
    };
    Ok(Restored::refusal(root)?.is_some())
}

pub(crate) fn prepare(store: &Store) -> Result<bool, crate::Error> {
    let marker = store.data_root().join("restored.json");
    match fs::symlink_metadata(&marker) {
        Ok(meta) if meta.is_file() => (),
        Ok(_) => return Err("invalid restore marker".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let note: serde_json::Value = serde_json::from_slice(&fs::read(&marker)?)?;
    if note["format"] != "engram-restore/v1" || note["module"] != crate::manifest::MODULE_ID {
        return Err("unrecognized restore marker".into());
    }
    let restored = note["restored_at_ms"]
        .as_i64()
        .ok_or("missing restore time")?;
    retained::remember(store.data_root(), &note, restored)?;
    store.shared().with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        // Keep the receipt so a repeat from the app still finds the same send.
        // The queue, not the receipt, tells the person whether it got there.
        tx.execute(
            "UPDATE harness_app_send SET follow_until=NULL,
            receipt_json=json_remove(receipt_json,'$.held','$.takingBack'), created_at=?1
            WHERE follow_until IS NOT NULL OR (session, client_message_id) IN
            (SELECT session, client_message_id FROM harness_app_send_queue WHERE state='queued')",
            [restored],
        )?;
        tx.execute(
            "UPDATE harness_app_send_queue SET state='unknown', ended_at=?1,
            steer_until=NULL, reason=NULL WHERE state='queued'",
            [restored],
        )?;
        // Old upload paths cannot authorize placement or cleanup here. A
        // removal review is for one computer and one set of chat copies only.
        tx.execute_batch(
            "DELETE FROM harness_app_send_retry;
            DELETE FROM harness_app_send_run;
            DELETE FROM harness_app_upload;
            DELETE FROM chat_removal_run;
            DELETE FROM chat_removal_review;",
        )?;
        tx.commit()
    })?;
    Ok(true)
}

/// Removing the marker tells the daemon all three databases opened. If the
/// process stops first, the next start runs `prepare` again on the same copy.
pub(crate) fn accept(store: &Store) -> Result<(), crate::Error> {
    fs::remove_file(store.data_root().join("restored.json"))?;
    crate::durable::sync_dir(store.data_root())?;
    Ok(())
}

/// If even the main store failed, the daemon's descriptor is still available.
/// A failed write leaves the marker in place, never a false acknowledgement.
pub(crate) fn refuse(ack: &subc_protocol::ModuleHelloAckBody, newer: bool) {
    let Ok(descriptor) = crate::store::descriptor_from_ack(ack) else {
        return;
    };
    let cortexkit_store::StorageBackend::Sqlite { path } = descriptor.backend else {
        return;
    };
    let Some(root) = std::path::Path::new(&path).parent() else {
        return;
    };
    if root.join("restored.json").is_file() {
        let code = if newer {
            "update_required"
        } else {
            "folder_unreadable"
        };
        let _ = Restored::refuse_in(root, code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_reader::{send_store::Receipts, uploads::Uploads},
        store,
    };
    use cortexkit_test_support::ScratchDir;

    fn open(home: &ScratchDir) -> Store {
        let store = store::open(&store::tests::descriptor(home)).unwrap();
        Receipts::open(store.shared()).unwrap();
        crate::removal::migrate(&store.shared()).unwrap();
        Uploads::open(store.shared(), store.data_root()).unwrap();
        store
    }

    #[test]
    fn replacement_home_service_documents() {
        // These restored.json examples are synthetic, not service recordings.
        for case in [
            "from-another-computer",
            "from-this-computer",
            "restored-by-hand",
        ] {
            let dir = ScratchDir::new("restore-document");
            let store = open(&dir);
            let home = store.data_root();
            let undo = dir.path().join("empty");
            fs::create_dir(&undo).unwrap();
            let mut note: serde_json::Value = serde_json::from_slice(
                &fs::read(format!("tests/data/restored-v1/{case}.json")).unwrap(),
            )
            .unwrap();
            if note.get("undo").is_some() {
                note["undo"] = serde_json::json!(undo.canonicalize().unwrap());
            }
            fs::write(home.join("restored.json"), note.to_string()).unwrap();
            let restored = Restored::take(home).unwrap().unwrap();
            assert_eq!(
                restored.restored_at_ms,
                note["restored_at_ms"].as_u64().unwrap()
            );
            assert!(prepare(&store).unwrap());
            let gate = retained::Gate::default();
            gate.arm(home).unwrap();
            assert_eq!(gate.waiting(), case == "from-another-computer");
            restored.done().unwrap();
            assert!(!prepare(&store).unwrap());
        }
    }

    #[test]
    fn replacement_home_keeps_words_but_never_resumes_work() {
        let old = ScratchDir::new("old-home");
        let new = ScratchDir::new("new-home");
        let store = open(&old);
        let original = store.data_root().join("store.db");
        store.shared().with_conn(|db| db.execute_batch(r#"
            INSERT INTO harness_app_send VALUES ('s','a','digest','queue','id','{"ok":true,"held":true}',NULL,1);
            INSERT INTO harness_app_send VALUES ('s','b','digest','steer','id2','{"ok":true}',999,2);
            INSERT INTO harness_app_send_queue VALUES ('s','a',NULL,'id',1,NULL,'queued',NULL,NULL),
                ('s','b',NULL,'id2',2,999,'queued',NULL,NULL), ('s','c',NULL,'id3',3,NULL,'unsent','expired',4);
            INSERT INTO harness_app_send_words VALUES ('s','a','hello','[]',1);
            INSERT INTO harness_app_send_retry VALUES ('s','a','old-device','{}',1,9999999999999);
            INSERT INTO harness_app_send_run VALUES ('s','b','run');
            INSERT INTO harness_app_upload (upload_id,device,session,project_root,name,mime,size,sha256,committed,state,created_at,expires_at)
                VALUES ('u','old-device','s','/home/first/project','a','text/plain',1,'hash',0,'partial',0,1);
            INSERT INTO chat_removal_review VALUES ('digest','project','old',0,'{}');
            INSERT INTO chat_removal_run VALUES ('id','digest',0,'{}',0);
        "#)).unwrap();
        drop(store);
        let root = new.path().join("cortexkit/occipital");
        fs::create_dir_all(&root).unwrap();
        fs::copy(original, root.join("store.db")).unwrap();
        let store = open(&new);
        let receipts = Receipts::open(store.shared()).unwrap();
        assert!(!prepare(&store).unwrap());
        assert_eq!(receipts.followed(5).unwrap().len(), 1);
        let marker = root.join("restored.json");
        fs::write(&marker, b"{}").unwrap();
        assert!(prepare(&store).is_err());
        assert!(marker.exists());
        for same in [false, true] {
            let note = serde_json::json!({"format":"engram-restore/v1","module":"occipital","restored_at_ms":500000000,"this_computer":same,"extra":true});
            fs::write(&marker, note.to_string()).unwrap();
            assert!(prepare(&store).unwrap());
            assert!(marker.exists());
            accept(&store).unwrap();
            assert!(!marker.exists());
            assert!(receipts.followed(5).unwrap().is_empty());
            let rows = receipts.queue().list("s").unwrap().unwrap().0;
            let rows = rows.as_array().unwrap();
            assert_eq!(rows.len(), 3);
            for row in &rows[..2] {
                assert_eq!(row["state"], "unknown");
                assert_eq!(row["endedAtMs"], 500000000);
                assert!(row.get("held").is_none());
            }
            assert_eq!(rows[2]["state"], "unsent");
            assert_eq!(receipts.kept_words(), ["a"]);
            let receipt = receipts.get("s", "a", 500000001).unwrap().unwrap();
            assert_eq!(receipt.receipt, serde_json::json!({"ok":true}));
            let remaining:i64 = store.shared().with_read(|db| db.query_row("SELECT
                (SELECT count(*) FROM harness_app_send_retry) + (SELECT count(*) FROM harness_app_send_run) +
                (SELECT count(*) FROM harness_app_upload) + (SELECT count(*) FROM chat_removal_review) +
                (SELECT count(*) FROM chat_removal_run)",[],|row| row.get(0))).unwrap();
            assert_eq!(remaining, 0);
        }
    }
}
