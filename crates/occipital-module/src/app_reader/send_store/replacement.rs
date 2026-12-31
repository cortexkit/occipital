//! A retry changes the waiting list before the runner sees anything. A crash
//! leaves either the original refusal or the guarded send, never both.

use super::*;
use crate::app_reader::{send_retry, send_words};
use serde_json::json;

pub(crate) struct Replacement {
    pub automatic: bool,
    pub previous: String,
    pub replaces: String,
    pub queued: Queued,
    pub digest: String,
    pub mode: String,
    pub receipt: Value,
    pub words: Value,
    pub kept: send_retry::Kept,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Claim {
    Accepted,
    Claimed,
    Stale,
    Conflict,
}

impl Receipts {
    /// Fetch only the requested refusal. Unlike `send_words::of`, this must
    /// never turn unreadable file metadata into a text-only message.
    pub(crate) fn original(
        &self,
        session: &str,
        id: &str,
        harness: &str,
        automatic: bool,
    ) -> Result<Option<Value>, crate::Error> {
        use rusqlite::OptionalExtension;
        let row = self.0.with_read(|conn| {
            conn.query_row(
                "SELECT m.text,m.parts FROM harness_app_send_queue q
             JOIN harness_app_send_words m USING(session,client_message_id)
             LEFT JOIN harness_app_send_wait w USING(session,client_message_id)
             WHERE q.session=?1 AND q.client_message_id=?2 AND coalesce(q.harness,'broca')=?3
               AND q.state='unsent' AND (NOT ?4 OR w.runner_code='account_limit_exhausted')",
                params![session, id, harness, automatic],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
        })?;
        Ok(row.and_then(|(text, raw)| {
            let parts = serde_json::from_str::<Value>(&raw).ok()?;
            Some(json!({"text":text,"parts":parts}))
        }))
    }

    pub(crate) fn replace_unsent(&self, retry: &Replacement) -> Result<Claim, crate::Error> {
        let q = &retry.queued;
        let session = &q.session;
        let id = &q.client_message_id;
        self.0.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let old = tx.query_row(
                "SELECT s.content_digest, s.send_id, json_extract(s.receipt_json,'$.retryClaimed'),
                        q.state='unsent' AND (NOT ?5 OR w.runner_code='account_limit_exhausted')
                        AND q.send_id=s.send_id AND coalesce(q.harness,'broca')=?3
                 FROM harness_app_send s
                 LEFT JOIN harness_app_send_queue q USING(session,client_message_id)
                 LEFT JOIN harness_app_send_wait w USING(session,client_message_id)
                 WHERE s.session=?1 AND s.client_message_id=?2 AND s.created_at>=?4",
                params![session,retry.previous,q.harness,q.accepted_at.saturating_sub(RETENTION_MS),retry.automatic],
                |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,Option<bool>>(2)?,row.get::<_,Option<bool>>(3)?)),
            ).optional()?;
            let Some((digest, send, claimed, eligible)) = old else { return Ok(Claim::Stale) };
            if claimed == Some(true) { return Ok(Claim::Claimed); }
            if eligible != Some(true) || send != retry.replaces { return Ok(Claim::Stale); }
            if digest != retry.digest { return Ok(Claim::Conflict); }
            // Do not match other messages by their words: two independent
            // refusals can have identical text, or no text at all.
            let inserted=tx.execute(
                "INSERT INTO harness_app_send(session,client_message_id,content_digest,mode,send_id,receipt_json,created_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(session,client_message_id) DO NOTHING",
                params![session,id,retry.digest,retry.mode,q.send_id,retry.receipt.to_string(),q.accepted_at],
            )?;
            if inserted != 1 {return Ok(Claim::Conflict);}
            Self::took_back(&tx, session, &retry.previous, q.accepted_at)?;
            tx.execute("UPDATE harness_app_send SET receipt_json=json_set(receipt_json,'$.retryClaimed',1) WHERE session=?1 AND client_message_id=?2",params![session,retry.previous])?;
            send_words::insert(&tx,session,id,&retry.words,q.accepted_at)?;
            SendQueue::insert(&tx,q,false)?;
            send_retry::insert(&tx,&retry.kept)?;
            tx.commit()?;
            Ok(Claim::Accepted)
        }).map_err(Into::into)
    }
}
