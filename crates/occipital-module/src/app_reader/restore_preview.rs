//! A local restore plan binds counts to identities. An ordinary local program
//! may request it, so never expose chat names, tool keys or message text.

use super::{refusal, route, HandlerOutcome, RouteBinding};
use crate::moves::{payload::hex, rows::Files, Stores};
use cortexkit_restore::{
    answer::HereNow,
    run::{HereReply, HereSinceRequest},
};
use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
};
use subc_protocol::{Principal, RouteTarget};

pub(super) const METHOD: &str = HereSinceRequest::METHOD;

pub(crate) fn local(binding: Option<&RouteBinding>) -> bool {
    matches!(binding, Some((Some(Principal::Direct), RouteTarget::ManagementSurface {module_id}, None, ..)) if module_id == crate::MODULE_ID)
}

/// A refused preview would prevent restoring the damaged database itself.
pub(crate) fn unreadable(body: Vec<u8>) -> Option<HandlerOutcome> {
    if body.len() > super::MAX_REQUEST_BYTES {
        return None;
    }
    let request = super::request(body, false).ok()?;
    if request.method != METHOD {
        return None;
    }
    serde_json::from_value::<HereSinceRequest>(request.params).ok()?;
    let reply = HereReply::rows(vec![HereNow::unreadable_store()]);
    Some(route::result_outcome(serde_json::to_value(reply).ok()?))
}

#[derive(Default)]
pub(super) struct Preview {
    stores: OnceLock<Arc<Stores>>,
    salt: OnceLock<[u8; 32]>,
    busy: Arc<tokio::sync::Mutex<()>>,
}

impl Preview {
    pub(super) fn open(&self, stores: Arc<Stores>) {
        let _ = self.stores.set(stores);
    }

    pub(super) async fn answer(&self, params: Value) -> HandlerOutcome {
        let Ok(request) = serde_json::from_value::<HereSinceRequest>(params) else {
            return refusal("invalid_request", "expected since_ms");
        };
        let Ok(since) = i64::try_from(request.since_ms) else {
            return refusal("invalid_request", "since_ms is out of range");
        };
        let Ok(guard) = self.busy.clone().try_lock_owned() else {
            return refusal(
                "provider_unavailable",
                "a restore preview is already running",
            );
        };
        let stores = self.stores.get().cloned();
        let salt = *self.salt.get_or_init(|| {
            let mut salt = [0; 32];
            rand::thread_rng().fill_bytes(&mut salt);
            salt
        });
        let work = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            stores.and_then(|stores| count(stores.files(), since, &salt).ok())
        })
        .await;
        let rows = match work {
            Ok(Some(rows)) => rows,
            Ok(None) => vec![HereNow::unreadable_store()],
            Err(_) => return refusal("provider_unavailable", "restore preview interrupted"),
        };
        match serde_json::to_value(HereReply::rows(rows)) {
            Ok(value) => route::result_outcome(value),
            Err(_) => refusal("internal", "restore preview unavailable"),
        }
    }
}

fn opaque(salt: &[u8; 32], parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    hash.update(salt);
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    hex(&hash.finalize()[..16])
}

/// How a runner is named in the `runner` column of its calls' cards.
fn named(runner: &str) -> rusqlite::Result<String> {
    let runner = Principal::Reserved {
        module_id: runner.to_owned(),
    };
    crate::display::store::principal_json(&runner)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
}

/// The calls of one file that were seen since then, or under a broken clock, or have one
/// of `written`: each as its runner and key, with its session.
fn newer_pins(
    conn: &rusqlite::Connection,
    since: i64,
    written: &BTreeSet<(String, String)>,
) -> rusqlite::Result<Vec<((String, String), String)>> {
    let mut pins =
        conn.prepare("SELECT runner,call_key,session,seen_at_ms FROM display_call_pins")?;
    let mut pins = pins.query([])?;
    let mut found = Vec::new();
    while let Some(row) = pins.next()? {
        let (runner, key): (String, String) = (row.get(0)?, row.get(1)?);
        let seen: i64 = row.get(3)?;
        let is_newer = seen >= since || seen <= 0;
        if is_newer || written.contains(&(named(&runner)?, key.clone())) {
            found.push(((runner, key), row.get(2)?));
        }
    }
    Ok(found)
}

fn count(files: Files<'_>, since: i64, salt: &[u8; 32]) -> Result<Vec<HereNow>, crate::Error> {
    let mut chats = BTreeSet::new();
    for (store, sql) in [
        (files.store, "SELECT session FROM harness_app_send WHERE created_at>=?1 OR created_at<=0
            UNION SELECT session FROM harness_app_send_queue WHERE accepted_at>=?1 OR accepted_at<=0 OR ended_at>=?1
            UNION SELECT session FROM harness_app_send_words WHERE sent_at>=?1 OR sent_at<=0
            UNION SELECT session FROM harness_app_send_retry WHERE kept_at>=?1 OR kept_at<=0"),
        (files.notices, "SELECT session FROM notices WHERE seen_at_ms>=?1 OR seen_at_ms<=0
            UNION SELECT session FROM sends WHERE seen_at_ms>=?1 OR seen_at_ms<=0
            UNION SELECT session FROM wake_records WHERE written_at_ms>=?1 OR written_at_ms<=0
            UNION SELECT session FROM notice_records WHERE written_at_ms>=?1 OR written_at_ms<=0"),
    ] {
        store.with_read(|conn| {
            let mut stmt = conn.prepare(sql)?;
            for session in stmt.query_map([since], |row| row.get::<_,String>(0))? {
                chats.insert(session?);
            }
            Ok(())
        })?;
    }
    // A detail may be newer than its pin. Collect changed calls from both
    // files before looking up their owners, without nesting store locks.
    let mut calls = BTreeSet::new();
    let details = files.details_files().map(|(file, _)| file);
    for store in files.old_records.into_iter().chain(details) {
        let kinds = crate::display::store::write_kinds(store)?;
        store.with_read(|conn| {
            let mut stmt = conn.prepare("SELECT runner,call_key FROM display_writes WHERE kind=?1 AND stored_at_ms>=?2
                UNION ALL SELECT runner,call_key FROM display_writes WHERE kind=?1 AND stored_at_ms<=0")?;
            for kind in kinds {
            for key in stmt.query_map((&kind,since), |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?)))? {
                calls.insert(key?);
            }
            }
            Ok(())
        })?;
    }
    let of_details = crate::display::details::calls_since;
    files
        .details
        .with_read(|conn| of_details(conn, since, &mut calls))?;
    for store in std::iter::once(files.records).chain(files.old_records) {
        store.with_read(|conn| crate::display::cards::calls_since(conn, since, &mut calls))?;
    }
    // Those of the old file count only where the new one doesn't know the call, which
    // can be in another chat by now.
    let found = files
        .records
        .with_read(|conn| newer_pins(conn, since, &calls))?;
    let mut of_old = match files.old_records {
        Some(old) => old.with_read(|conn| newer_pins(conn, since, &calls))?,
        None => Vec::new(),
    };
    files.records.with_read(|conn| {
        let mut kept = Vec::new();
        for (call, session) in of_old.drain(..) {
            if !crate::display::pins::has(conn, &call.0, &call.1)? {
                kept.push((call, session));
            }
        }
        of_old = kept;
        Ok(())
    })?;
    for ((runner, key), session) in found.into_iter().chain(of_old) {
        calls.remove(&(named(&runner)?, key));
        chats.insert(session);
    }
    let mut rows = Vec::new();
    for (what, mut ids) in [
        (
            "chats",
            chats
                .iter()
                .map(|session| opaque(salt, &[session]))
                .collect::<Vec<_>>(),
        ),
        (
            "records",
            calls
                .iter()
                .map(|(runner, key)| opaque(salt, &[runner, key]))
                .collect(),
        ),
    ] {
        if !ids.is_empty() {
            ids.sort_unstable();
            rows.push(HereNow::from_all(what, ids, None)?);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moves::rows::tests::{opened, seed};
    use cortexkit_test_support::ScratchDir;

    #[tokio::test]
    async fn restore_preview_missing_store_never_means_empty() {
        let preview = Preview::default();
        assert!(matches!(
            preview.answer(serde_json::json!({"since_ms":-1})).await,
            HandlerOutcome::Error { .. }
        ));
        let HandlerOutcome::Response(body) =
            preview.answer(serde_json::json!({"since_ms":5})).await
        else {
            panic!("no preview")
        };
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            value["result"]["here_now"],
            serde_json::json!([{"what":"unreadable"}])
        );
    }

    #[test]
    fn restore_preview_includes_late_details_and_unknown_times() {
        let dir = ScratchDir::new("preview-age");
        let db = opened(&dir);
        let files = db.files();
        seed(&files, "example-chat", "broca", "private-call");
        for at in [0, 999, 1000, 1001] {
            files
                .details
                .with_conn_fenced(|tx| {
                    tx.execute("UPDATE display_writes SET stored_at_ms=?1", [at])
                })
                .unwrap();
            let rows = count(db.files(), 1000, &[0; 32]).unwrap();
            assert_eq!(rows.is_empty(), at == 999);
            if let Some(first) = rows.first() {
                assert_eq!(first.what.as_str(), "chats");
                assert_eq!(first.count, Some(1));
            }
        }
    }

    #[test]
    fn restore_preview_counts_chats_and_unassigned_calls_once() {
        let dir = ScratchDir::new("preview");
        let db = opened(&dir);
        let files = db.files();
        seed(&files, "example-chat", "broca", "private-call");
        let rows = count(db.files(), 0, &[0; 32]).unwrap();
        let result = serde_json::to_value(HereReply::rows(rows)).unwrap();
        assert_eq!(result["here_now"][0]["count"], 1);
        assert_eq!(result["here_now"][0]["what"], "chats");
        assert!(result["here_now"][1].is_null());
        assert!(!result.to_string().contains("example-chat"));
        files
            .records
            .with_conn_fenced(|tx| tx.execute("DELETE FROM pins", []))
            .unwrap();
        let rows = count(db.files(), 0, &[0; 32]).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].count, Some(1));
        assert_ne!(rows[1].ids, count(db.files(), 0, &[1; 32]).unwrap()[1].ids);
        assert!(!serde_json::to_string(&rows)
            .unwrap()
            .contains("private-call"));
        assert!(count(db.files(), i64::MAX, &[0; 32]).unwrap().is_empty());
    }
}
