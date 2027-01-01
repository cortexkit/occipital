//! Earlier parts of a chat that a computer keeps aside, because messages between
//! them and the chat are missing (runner contract §9.44). An app lists them,
//! saves one as a file and deletes one through this module, so that it has one
//! way to a chat.
//!
//! A part stays with the session that wrote it, also after the chat went on in
//! another session with another harness. So a chat's parts are those of its
//! session and of all before it, and the name an app gets for a part says which
//! one holds it. That name is taken only for a session of the chat the app
//! names, since an app could write any other into it.
//!
//! The runner takes a deletion only from the session's owner, so prefrontal
//! sends it. This module passes on what a person asked for in an app, never
//! anything of its own.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cortexkit_role_llm_runner::capabilities::KEPT_PARTS;
use cortexkit_role_llm_runner::kept_parts::{KeptPart, KeptPartsReply};
use serde_json::{json, Value};

use super::{Address, BrocaSource, BrocaSources, ReadOp};
use crate::app_reader::switches::Place;
use crate::app_reader::{Guard, ReadError};

/// Prefrontal's deletion of a part as the session's owner, and the capability
/// by which it says that it takes one from this module.
pub(super) const DROP: &str = "chat.kept_part_drop";
pub(super) const DROP_CAPABILITY: &str = "kept-part-drop/v1";

/// The runner's refusal about a part, which an app gets as it is.
pub(super) fn refusal(code: &str, message: &str, detail: Option<&Value>) -> Option<ReadError> {
    use cortexkit_role_llm_runner::errors;
    let code = [
        errors::KEPT_PART_GONE,
        errors::KEPT_PART_UNREADABLE,
        errors::KEPT_PART_NOT_READY,
        errors::KEPT_PART_CHANGED,
        errors::KEPT_PART_NO_SPACE,
    ]
    .into_iter()
    .find(|known| *known == code)?;
    let refused = ReadError::new(code, message);
    Some(match detail {
        Some(detail) => refused.with_detail(detail.clone()),
        None => refused,
    })
}

fn named(place: &Place, part: &str) -> String {
    URL_SAFE_NO_PAD.encode(json!([place.harness, place.session, part]).to_string())
}

/// The session that holds the part an app names, and the runner's name for it.
fn held(params: &Value) -> Result<(Place, String), ReadError> {
    let read = || {
        let bytes = URL_SAFE_NO_PAD.decode(params["part"].as_str()?).ok()?;
        serde_json::from_slice::<(String, String, String)>(&bytes).ok()
    };
    let (harness, session, part) = read().ok_or_else(|| {
        ReadError::new("invalid_params", "part is missing or malformed")
            .with_detail(json!({"field": "part"}))
    })?;
    Ok((Place { harness, session }, part))
}

fn place(session: &str, harness: Option<&str>) -> Place {
    Place {
        harness: harness.unwrap_or("broca").into(),
        session: session.into(),
    }
}

impl BrocaSource {
    async fn kept_parts(&self) -> Result<Vec<KeptPart>, ReadError> {
        let Some(describe) = self.describe().await else {
            return Err(ReadError::new(
                "provider_unavailable",
                "this session's runner can't describe itself now",
            ));
        };
        if !describe.declares(KEPT_PARTS) {
            return Ok(Vec::new());
        }
        let value = self.remote_read(ReadOp::KeptParts, json!({})).await?;
        let reply: KeptPartsReply = serde_json::from_value(value).map_err(|error| {
            ReadError::new(
                "invalid_provider_reply",
                format!("session.kept_parts: {error}"),
            )
        })?;
        Ok(reply.parts)
    }

    /// How many parts the sessions before this one hold, which this session's
    /// head doesn't count. The chat's state says the sum.
    pub(crate) fn set_kept_before(&self, count: u64) {
        *self.kept_before.guard() = count;
        self.kept_changed.notify_one();
    }

    /// Resolves when a part may have gone or come.
    pub(crate) async fn kept_changed(&self) {
        self.kept_changed.notified().await;
    }
}

impl BrocaSources {
    /// The sessions whose history went on in this one, newest first.
    async fn places_before(&self, now: &Place) -> Result<Vec<Place>, ReadError> {
        super::old_calls::places_before(&self.resolver, self.routes.as_ref(), now).await
    }

    async fn kept_at(&self, place: &Place) -> Result<Vec<KeptPart>, ReadError> {
        let address = self.address(&place.session, Some(&place.harness)).await?;
        self.source_at(&address).await?.kept_parts().await
    }

    /// The parts of the sessions before `now`. One that is gone, or lives on
    /// another computer, holds none here. Any other failure is told, since "none"
    /// would be a guess.
    async fn kept_before_in(&self, now: &Place) -> Result<Vec<(Place, KeptPart)>, ReadError> {
        let mut kept = Vec::new();
        for before in self.places_before(now).await? {
            match self.kept_at(&before).await {
                Ok(parts) => kept.extend(parts.into_iter().map(|part| (before.clone(), part))),
                Err(error)
                    if matches!(error.code, "session_unknown" | "session_held_elsewhere") => {}
                Err(error) => return Err(error),
            }
        }
        Ok(kept)
    }

    pub(super) async fn count_kept_before(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<u64, ReadError> {
        let kept = self.kept_before_in(&place(session, harness)).await?;
        Ok(kept.len() as u64)
    }

    /// All parts of the chat, oldest first, and whether one can be deleted.
    pub(super) async fn list_kept(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Value, ReadError> {
        let now = place(session, harness);
        let mut kept = self.kept_before_in(&now).await?;
        let own = self.kept_at(&now).await?;
        kept.extend(own.into_iter().map(|part| (now.clone(), part)));
        kept.sort_by_key(|(_, part)| part.kept_since_ms);
        let mut parts = Vec::with_capacity(kept.len());
        for (place, part) in kept {
            let mut shown = super::json_of(&part)?;
            shown["part"] = json!(named(&place, &part.part));
            parts.push(shown);
        }
        let can_drop = !parts.is_empty() && self.routes.drops_kept_parts().await;
        Ok(json!({"parts": parts, "can_drop": can_drop}))
    }

    /// Where the part is that an app names, of the chat it names.
    async fn kept_part(
        &self,
        session: &str,
        harness: Option<&str>,
        params: &Value,
    ) -> Result<(Address, String), ReadError> {
        let now = place(session, harness);
        let (holder, part) = held(params)?;
        if holder != now && !self.places_before(&now).await?.contains(&holder) {
            return Err(
                ReadError::new("kept_part_gone", "this chat has no such part")
                    .with_detail(json!({"part": params["part"]})),
            );
        }
        let address = self.address(&holder.session, Some(&holder.harness)).await?;
        Ok((address, part))
    }

    /// The document made of a part, or a piece of it. The runner's answer and
    /// refusals reach the app unchanged, but for the part's name.
    pub(super) async fn read_kept(
        &self,
        op: ReadOp,
        session: &str,
        harness: Option<&str>,
        params: &Value,
    ) -> Result<Value, ReadError> {
        let (address, part) = self.kept_part(session, harness, params).await?;
        let mut request = json!({ "part": part });
        if matches!(op, ReadOp::KeptPartRead) {
            for name in ["sha256", "offset", "length"] {
                request[name] = params[name].clone();
            }
        }
        let source = self.source_at(&address).await?;
        let read = source.remote_read(op, request).await;
        read.map_err(|error| app_named(error, params))
    }

    /// Deletes a part for good, as the person asked for in the app that
    /// `caller` describes.
    pub(super) async fn drop_kept(
        &self,
        session: &str,
        harness: Option<&str>,
        params: &Value,
        caller: Value,
    ) -> Result<Value, ReadError> {
        let (address, part) = self.kept_part(session, harness, params).await?;
        let request = json!({"method": DROP, "params": {
            "session": {"runner": address.reference.runner, "harness": address.harness,
                "session": address.reference.session},
            "part": part,
            "caller": caller,
        }});
        let dropped = self.routes.drop_kept_part(&request).await;
        let dropped = dropped.map_err(|error| app_named(error, params))?;
        // The chat's state names a number, which just changed.
        let chat = self.address(session, harness).await?;
        if let Ok(source) = self.source_at(&chat).await {
            match self.count_kept_before(session, harness).await {
                Ok(count) => source.set_kept_before(count),
                Err(_) => source.kept_changed.notify_one(),
            }
        }
        Ok(dropped)
    }
}

/// A refusal names the part as the app knows it.
fn app_named(mut error: ReadError, params: &Value) -> ReadError {
    if let Some(part) = error
        .detail
        .as_mut()
        .and_then(|detail| detail.get_mut("part"))
    {
        *part = params["part"].clone();
    }
    error
}

/// Prefrontal's answer to a deletion: the runner's own, or a refusal. A
/// deletion can be asked for again, so one whose answer got lost is no more
/// than unavailable.
pub(super) fn dropped(
    answer: Result<Vec<u8>, subc_client_rs::CallError>,
) -> Result<Value, ReadError> {
    use subc_client_rs::CallError;
    let away = |why: String| ReadError::new("provider_unavailable", format!("{DROP}: {why}"));
    let bytes = match answer {
        Ok(bytes) => bytes,
        Err(CallError::Module(body)) => {
            return Err(match body.code.as_str() {
                "unknown_method" => ReadError::new("unsupported", "no deletion is offered yet"),
                "invalid_params" | "scope_owner_mismatch" | "caller_not_admitted" => {
                    ReadError::new("not_deleted", format!("{DROP}: {}", body.code))
                }
                code => refusal(code, &body.message, body.detail.as_ref())
                    .unwrap_or_else(|| away(code.to_owned())),
            })
        }
        Err(error) => return Err(away(error.to_string())),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|error| away(error.to_string()))?;
    let value = super::result(value)?;
    match value["dropped"].as_bool() {
        Some(_) => Ok(value),
        None => Err(away("no answer".into())),
    }
}
