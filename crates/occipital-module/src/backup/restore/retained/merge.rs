//! Local quick chats win collisions. Copy the tables used when an agent moves
//! computers, but never retry messages: the old copy may predate delivery.

use super::{Outgoing, Pending, FILES};
use crate::{
    moves::rows::{Files, Row, TABLES},
    Error,
};
use rusqlite::Connection;
use std::{collections::BTreeSet, path::Path};

type Ids = BTreeSet<String>;

pub(super) fn quick(id: &str) -> bool {
    id.strip_prefix("quick-session-").is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    })
}

fn tables(file: &str) -> impl Iterator<Item = &'static crate::moves::rows::Table> + '_ {
    TABLES.iter().filter(move |t| match t.name {
        "records" | "call_pins" => file == FILES[1],
        "details" => file == FILES[2],
        "queued_sends" | "send_waits" | "send_words" => file == FILES[0],
        _ => file == FILES[3],
    })
}

fn addresses(conn: &Connection, file: &str) -> rusqlite::Result<Ids> {
    let mut ids = Ids::new();
    let names = tables(file)
        .filter(|t| t.session_column().is_some())
        .map(|t| t.restore_columns().0)
        .chain((file == FILES[0]).then_some("harness_app_send"));
    for table in names {
        let mut stmt = conn.prepare(&format!(
            "SELECT DISTINCT session FROM {table} WHERE session GLOB 'quick-session-*'"
        ))?;
        for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let id = id?;
            if quick(&id) {
                ids.insert(id);
            }
        }
    }
    Ok(ids)
}

impl Pending {
    /// Agent Coordination did not take part in this restore. It knows only
    /// local quick sessions, so none of the incoming quick sessions may win.
    pub(super) fn local_only(
        &self,
        home: &Path,
        files: &Files<'_>,
        now: i64,
    ) -> Result<(Ids, Ids), Error> {
        let mut kept = Ids::new();
        let mut skipped = self.forgotten.clone();
        for (file, store) in [
            (FILES[0], files.store),
            (FILES[1], files.records),
            (FILES[3], files.notices),
        ] {
            skipped.extend(store.with_read(|conn| addresses(conn, file))?);
            for old in &self.outgoing {
                if let Some(ids) = old.read(home, file, now, |conn| Ok(addresses(conn, file)?))? {
                    kept.extend(ids);
                }
            }
        }
        kept.retain(|id| !self.forgotten.contains(id));
        skipped.retain(|id| !kept.contains(id));
        Ok((kept, skipped))
    }

    pub(super) fn merge(
        &self,
        home: &Path,
        files: &Files<'_>,
        now: i64,
        kept: &Ids,
        skip: &Ids,
    ) -> Result<(), Error> {
        let remove = kept.union(skip).cloned().collect::<Ids>();
        if !remove.iter().all(|id| quick(id)) {
            return Err("unexpected quick session address".into());
        }
        if !remove.is_empty() {
            crate::removal::rows::forget(files, &remove)?;
        }
        if !kept.is_empty() {
            let ids = serde_json::to_string(kept)?;
            for old in &self.outgoing {
                old.copy_rows(home, files, now, &ids)?;
            }
        }
        Ok(())
    }
}

impl Outgoing {
    fn copy_rows(&self, home: &Path, files: &Files<'_>, now: i64, ids: &str) -> Result<(), Error> {
        const OWN: &str = "session IN (SELECT value FROM json_each(?1))";
        let mut calls = Vec::new();
        for file in [FILES[1], FILES[2], FILES[3], FILES[0]] {
            self.read(home,file,now,|conn| {
                for table in tables(file) {
                    let (name,mut columns)=table.restore_columns();
                    if table.name=="queued_sends" {
                        columns="session,client_message_id,harness,send_id,accepted_at,NULL,CASE WHEN state='queued' THEN 'unknown' ELSE state END,CASE WHEN state='queued' THEN NULL ELSE reason END,coalesce(ended_at,accepted_at)".into();
                    }
                    let mut batch=Vec::<Row>::new();
                    let mut emit=|row:&rusqlite::Row<'_>|->Result<(),Error>{
                        let values=(0..table.columns()).map(|i|row.get(i)).collect::<rusqlite::Result<Vec<_>>>()?;
                        batch.push((table,values));
                        if batch.len()==32 {files.import(&batch)?;batch.clear();}
                        Ok(())
                    };
                    if table.session_column().is_some(){
                        let mut stmt=conn.prepare(&format!("SELECT {columns} FROM {name} WHERE {OWN}"))?;
                        let mut rows=stmt.query([ids])?;
                        while let Some(row)=rows.next()? {
                            if table.name=="call_pins" {
                                let runner=subc_protocol::Principal::Reserved{module_id:row.get(0)?};
                                calls.push((crate::display::store::principal_json(&runner)?,row.get::<_,String>(1)?));
                            }
                            emit(row)?;
                        }
                    } else {
                        let mut stmt=conn.prepare(&format!("SELECT {columns} FROM {name} WHERE runner=?1 AND call_key=?2"))?;
                        for (runner,key) in &calls {
                            let mut rows=stmt.query([runner,key])?;
                            while let Some(row)=rows.next()? {emit(row)?;}
                        }
                    }
                    files.import(&batch)?;
                }
                if file==FILES[0] {
                    // Repeated app submissions must still find their receipt,
                    // but no record here authorizes background delivery.
                    let mut stmt=conn.prepare(&format!("SELECT session,client_message_id,content_digest,mode,send_id,json_remove(receipt_json,'$.held','$.takingBack'),NULL,created_at FROM harness_app_send WHERE {OWN}"))?;
                    let mut rows=stmt.query([ids])?;
                    while let Some(row)=rows.next()? {
                        let values=(0..8).map(|i|row.get::<_,rusqlite::types::Value>(i)).collect::<rusqlite::Result<Vec<_>>>()?;
                        files.store.with_conn_fenced(|tx|tx.execute("INSERT OR IGNORE INTO harness_app_send(session,client_message_id,content_digest,mode,send_id,receipt_json,follow_until,created_at) VALUES(?,?,?,?,?,?,?,?)",rusqlite::params_from_iter(values)))?;
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::moves::rows::tests::{opened, seed};
    use cortexkit_test_support::ScratchDir;
    const LOCAL: &str = "quick-session-0123456789abcdef0123456789abcdef";
    const DELETED: &str = "quick-session-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER: &str = "quick-session-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn retained_merge_can_restart_and_undo_without_resending() {
        let old_dir = ScratchDir::new("outgoing-quick");
        let old = opened(&old_dir);
        let undo = old.main.data_root().canonicalize().unwrap();
        seed(&old.files(), LOCAL, "broca", "local");
        old.shared
            .with_conn_fenced(|tx| {
                tx.execute(
                    "UPDATE harness_app_send_queue SET state='queued',ended_at=NULL",
                    [],
                )
            })
            .unwrap();
        old.shared.with_conn_fenced(|tx|tx.execute("INSERT INTO harness_app_send VALUES (?1,'m','digest','queue','id','{\"held\":true}',42,7)",[LOCAL])).unwrap();
        drop(old);
        let home_dir = ScratchDir::new("incoming-quick");
        let new = opened(&home_dir);
        let home = new.main.data_root();
        let files = new.files();
        for (session, key) in [
            (LOCAL, "wrong"),
            (DELETED, "deleted"),
            (OTHER, "incoming"),
            ("normal", "normal"),
        ] {
            seed(&files, session, "broca", key);
        }
        super::super::remember(
            home,
            &serde_json::json!({"undo":undo,"restore_run":"test-run"}),
            10,
        )
        .unwrap();
        let pending = super::super::pending(home).unwrap().unwrap();
        let (kept, skip) = pending.local_only(home, &files, 11).unwrap();
        assert_eq!(kept, Ids::from([LOCAL.into()]));
        assert_eq!(skip, Ids::from([OTHER.into(), DELETED.into()]));
        let skip = Ids::from([DELETED.into()]);
        for _ in 0..2 {
            pending.merge(home, &files, 11, &kept, &skip).unwrap();
            let keys=files.records.with_conn(|db|db.query_row("SELECT group_concat(call_key) FROM (SELECT call_key FROM display_call_pins ORDER BY call_key)",[],|row|row.get::<_,String>(0))).unwrap();
            assert_eq!(keys, "incoming,local,normal");
            let state = files
                .store
                .with_conn(|db| {
                    db.query_row(
                        "SELECT state FROM harness_app_send_queue WHERE session=?1",
                        [LOCAL],
                        |row| row.get::<_, String>(0),
                    )
                })
                .unwrap();
            assert_eq!(state, "unknown");
            assert_eq!(files.store.with_conn(|db|db.query_row("SELECT count(*) FROM harness_app_send WHERE follow_until IS NULL AND receipt_json='{}'",[],|row|row.get::<_,i64>(0))).unwrap(),1);
        }
        drop(new);
        let back = opened(&old_dir);
        assert!(!back.main.data_root().join(super::super::FILE).exists());
        assert_eq!(
            back.shared
                .with_conn(|db| db.query_row(
                    "SELECT state FROM harness_app_send_queue",
                    [],
                    |row| row.get::<_, String>(0)
                ))
                .unwrap(),
            "queued"
        );
    }
}
