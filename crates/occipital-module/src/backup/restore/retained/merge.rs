//! Local quick chats win collisions. Copy the tables used when an agent moves
//! computers, but never retry messages: the old copy may predate delivery.

use super::{Outgoing, Pending, FILES};
use crate::{
    display::{cards, details},
    moves::rows::{card_values, Files, Row, TABLES},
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
        "records" | "call_pins" => file == FILES[1] || file == FILES[5],
        "details" => file == FILES[2] || file == FILES[4],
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
    pub(super) fn apply_selection(
        &self,
        home: &Path,
        files: &Files<'_>,
        now: i64,
        selected: Option<(usize, (Ids, Ids))>,
    ) -> Result<(), Error> {
        let (kept, skip) = match selected {
            Some((0, ids)) => ids,
            Some((index, (mut kept, skip))) => {
                // This earlier backup became the owner's active database.
                // Its incoming-only sessions now count as local too.
                let accepted = self
                    .outgoing
                    .get(index - 1)
                    .ok_or("missing prior restore")?;
                kept.extend(accepted.addresses(home, now)?.difference(&skip).cloned());
                let (_, mut discard) = self.local_only(home, files, now)?;
                discard.extend(skip);
                discard.retain(|id| !kept.contains(id));
                return self.merge_from(home, files, now, &kept, &discard, index - 1);
            }
            None => {
                let (kept, skip) = self.local_only(home, files, now)?;
                return self.merge_from(
                    home,
                    files,
                    now,
                    &kept,
                    &skip,
                    self.outgoing.len().saturating_sub(1),
                );
            }
        };
        self.merge(home, files, now, &kept, &skip)
    }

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
        let old = files.old_records.map(|old| (FILES[1], old));
        for (file, store) in [
            (FILES[0], files.store),
            (FILES[5], files.records),
            (FILES[3], files.notices),
        ]
        .into_iter()
        .chain(old)
        {
            skipped.extend(store.with_read(|conn| addresses(conn, file))?);
        }
        if let Some(local) = self.outgoing.last() {
            kept = local.addresses(home, now)?;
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
        self.merge_from(home, files, now, kept, skip, 0)
    }

    fn merge_from(
        &self,
        home: &Path,
        files: &Files<'_>,
        now: i64,
        kept: &Ids,
        skip: &Ids,
        start: usize,
    ) -> Result<(), Error> {
        let remove = kept.union(skip).cloned().collect::<Ids>();
        if !remove.iter().all(|id| quick(id)) {
            return Err("unexpected quick session address".into());
        }
        // An intermediate folder contains an unresolved backup, not a local
        // merge. Select exactly one source per chat, starting before the first
        // exchange. Never combine unrelated calls from colliding chat IDs.
        let mut remaining = kept.clone();
        let mut plan = Vec::new();
        for source in self.outgoing.iter().skip(start).rev() {
            if remaining.is_empty() {
                break;
            }
            let owned = source
                .addresses(home, now)?
                .intersection(&remaining)
                .cloned()
                .collect::<Ids>();
            if owned.is_empty() {
                continue;
            }
            remaining.retain(|id| !owned.contains(id));
            plan.push((source, serde_json::to_string(&owned)?));
        }
        if !remove.is_empty() {
            let cutoff = self
                .outgoing
                .first()
                .ok_or("missing restore boundary")?
                .restored
                .saturating_sub(1);
            crate::removal::rows::forget_before(files, &remove, cutoff)?;
        }
        for (old, ids) in plan {
            old.copy_rows(home, files, now, &ids)?;
        }
        Ok(())
    }
}

impl Outgoing {
    fn addresses(&self, home: &Path, now: i64) -> Result<Ids, Error> {
        let mut ids = Ids::new();
        for file in [FILES[0], FILES[1], FILES[5], FILES[3]] {
            if let Some(found) = self.read(home, file, now, |conn| Ok(addresses(conn, file)?))? {
                ids.extend(found);
            }
        }
        Ok(ids)
    }
    fn copy_rows(&self, home: &Path, files: &Files<'_>, now: i64, ids: &str) -> Result<(), Error> {
        const OWN: &str = "session IN (SELECT value FROM json_each(?1))";
        let mut calls = Vec::new();
        // The newer form last: it knows in which chat a moved call is now.
        for file in [FILES[1], FILES[5], FILES[2], FILES[4], FILES[3], FILES[0]] {
            self.read(home,file,now,|conn| {
                // The other computer's build may be from before them.
                let has_cards=file==FILES[5]||file==FILES[1]&&cards::are_there(conn)?;
                // Only the file that holds live output besides, and the older ones, have it.
                let has_writes=file!=FILES[5];
                for table in tables(file) {
                    let (name,mut columns)=table.restore_columns();
                    if table.name=="queued_sends" {
                        columns="session,client_message_id,harness,send_id,accepted_at,NULL,CASE WHEN state='queued' THEN 'unknown' ELSE state END,CASE WHEN state='queued' THEN NULL ELSE reason END,coalesce(ended_at,accepted_at)".into();
                    }
                    let mut batch=Vec::<Row>::new();
                    let values=|row:&rusqlite::Row<'_>|(0..table.columns()).map(|i|row.get(i)).collect::<rusqlite::Result<Vec<_>>>();
                    let mut emit=|values|->Result<(),Error>{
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
                            emit(values(row)?)?;
                        }
                    } else {
                        let select=format!("SELECT {columns} FROM {name} WHERE runner=?1 AND call_key=?2");
                        let mut stmt=has_writes.then(||conn.prepare(&select)).transpose()?;
                        for (runner,key) in &calls {
                            if let Some(stmt)=&mut stmt {
                                let mut rows=stmt.query([runner,key])?;
                                while let Some(row)=rows.next()? {emit(values(row)?)?;}
                            }
                            let mut compact=Vec::new();
                            if has_cards {compact=cards::of_call(conn,runner,key)?;}
                            if file==FILES[4] {compact=details::of_call(conn,runner,key)?;}
                            for card in compact {
                                if let Some(values)=card_values(card) {emit(values)?;}
                            }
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
    fn pending_backup_does_not_override_an_earlier_local_copy() {
        let local = ScratchDir::new("local");
        let old = opened(&local);
        seed(&old.files(), LOCAL, "broca", "local");
        let undo = old.main.data_root().canonicalize().unwrap();
        drop(old);
        let intermediate = ScratchDir::new("intermediate");
        let first = opened(&intermediate);
        let home = first.main.data_root().canonicalize().unwrap();
        for (id, key) in [(LOCAL, "wrong"), (OTHER, "admitted"), (DELETED, "deleted")] {
            seed(&first.files(), id, "broca", key);
        }
        super::super::remember(
            &home,
            &serde_json::json!({"undo":undo,"restore_run":"first"}),
            10,
        )
        .unwrap();
        drop(first);
        for (index, expected) in [
            (Some(0), "admitted,local"),
            (Some(1), "admitted,local"),
            (None, "local"),
        ] {
            let fresh = ScratchDir::new("second");
            let current = opened(&fresh);
            let root = current.main.data_root();
            let files = current.files();
            seed(&files, LOCAL, "broca", "newest");
            seed(&files, DELETED, "broca", "suppressed");
            super::super::remember(
                root,
                &serde_json::json!({"undo":home,"restore_run":"second"}),
                20,
            )
            .unwrap();
            let state = super::super::pending(root).unwrap().unwrap();
            let decision = index.map(|i| {
                let mut kept = Ids::from([LOCAL.into()]);
                if i == 0 {
                    kept.insert(OTHER.into());
                }
                (i, (kept, Ids::from([DELETED.into()])))
            });
            files.notices.with_conn_fenced(|tx|tx.execute("INSERT INTO wake_records(session,sender,send_id,runner,body,written_at_ms) VALUES (?1,'prefrontal','new-write','broca',X'7B7D',21)",[LOCAL])).unwrap();
            for _ in 0..2 {
                state
                    .apply_selection(root, &files, 22, decision.clone())
                    .unwrap();
                let keys=files.records.with_conn(|db|db.query_row("SELECT group_concat(call_key) FROM (SELECT call_key FROM display_call_pins ORDER BY call_key)",[],|row|row.get::<_,String>(0))).unwrap();
                assert_eq!(keys, expected, "{index:?}");
                assert_eq!(
                    files
                        .notices
                        .with_conn(|db| db.query_row(
                            "SELECT count(*) FROM wake_records WHERE send_id='new-write'",
                            [],
                            |row| row.get::<_, i64>(0)
                        ))
                        .unwrap(),
                    1
                );
            }
        }
    }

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
        for attempt in 0..3 {
            if attempt == 1 {
                // A restart after removing the backup and committing only the
                // first database must also rebuild the other two databases.
                files
                    .store
                    .with_conn_fenced(|tx| {
                        tx.execute(
                            "DELETE FROM harness_app_send_queue WHERE session=?1",
                            [LOCAL],
                        )
                    })
                    .unwrap();
                files
                    .notices
                    .with_conn_fenced(|tx| {
                        tx.execute("DELETE FROM notice_records WHERE session=?1", [LOCAL])
                    })
                    .unwrap();
            }
            let resumed = super::super::pending(home).unwrap().unwrap();
            resumed.merge(home, &files, 11, &kept, &skip).unwrap();
            assert_eq!(
                files
                    .notices
                    .with_conn(|db| db.query_row(
                        "SELECT count(*) FROM notice_records WHERE session=?1",
                        [LOCAL],
                        |row| row.get::<_, i64>(0)
                    ))
                    .unwrap(),
                1
            );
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
