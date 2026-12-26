//! `chats.forget`: Agent Coordination deletes a chat, such as a quick session,
//! and everything kept here for it goes, too.
//!
//! It asks before the runner deletes the messages, since only they say which tool
//! calls are the chat's own, and asks again until each chat is answered for. The
//! person has decided already, so a message that still waits for its runner isn't
//! sent any more.

use std::collections::BTreeSet;
use std::time::Duration;

use super::*;

/// How long one call waits for the chats to be read. The reading goes on, so
/// asking again soon succeeds. Callers wait 30 s for an answer by default.
const READ_FOR: Duration = Duration::from_secs(20);
/// The most chats one call takes.
const MAX_CHATS: usize = 50;

impl Removal {
    /// `chats.forget {chats: [{runner, harness, session}]}`: delete the chats' tool
    /// cards with their output, notices and message records, and say of each chat
    /// whether there was anything.
    pub(super) async fn forget(&self, params: Value) -> Result<Value, ReadError> {
        let chats = chats(&params)?;
        self.calls
            .name(&chats, READ_FOR)
            .await
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
        let stores = self.stores.clone();
        let forgotten = tokio::task::spawn_blocking(move || {
            let files = stores.files();
            let forget = |chat: &Session| {
                let sessions = BTreeSet::from([chat.session.clone()]);
                let deleted = rows::forget(&files, &sessions)?;
                let outcome = if deleted > 0 {
                    "deleted"
                } else {
                    "already_gone"
                };
                Ok(json!({"runner": chat.runner, "harness": chat.harness,
                    "session": chat.session, "outcome": outcome}))
            };
            chats.iter().map(forget).collect::<Result<Vec<_>, String>>()
        })
        .await
        .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?
        .map_err(|error| ReadError::new("provider_unavailable", error))?;
        Ok(json!({ "forgotten": forgotten }))
    }
}

/// The request's chats: 1 to [`MAX_CHATS`] different ones, and no other member.
fn chats(params: &Value) -> Result<Vec<Session>, ReadError> {
    let invalid = |message: &str| ReadError::new("invalid_params", message.to_owned());
    let listed = match params.as_object() {
        Some(object) if object.keys().all(|key| key == "chats") => object.get("chats"),
        _ => None,
    };
    let chats: Vec<Session> = listed
        .and_then(|chats| serde_json::from_value(chats.clone()).ok())
        .ok_or_else(|| invalid("params are {chats: [{runner, harness, session}]}"))?;
    if chats.is_empty() || chats.len() > MAX_CHATS {
        return Err(invalid("chats must list 1 to 50 chats"));
    }
    let ok = |id: &String| !id.is_empty() && id.len() <= MAX_ID_BYTES;
    let all_ok = |chat: &Session| ok(&chat.runner) && ok(&chat.harness) && ok(&chat.session);
    if !chats.iter().all(all_ok) {
        return Err(invalid("each name must be 1 to 256 bytes"));
    }
    if chats.iter().collect::<BTreeSet<_>>().len() < chats.len() {
        return Err(invalid("a chat is listed twice"));
    }
    Ok(chats)
}
