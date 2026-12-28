//! A single guarded replacement of a message that quota stopped before delivery.
//! The app owns the new message ID. The runner key belongs to the old refusal,
//! so two devices cannot start two turns even after a lost acknowledgement.

use super::*;
use crate::app_reader::{
    send_queue::Queued,
    send_retry::{Kept, RESEND_LIMIT_MS},
    send_store::{Claim, Replacement},
};
use cortexkit_role_llm_runner::head_selection::PlanModel;
use occipital_app_reader::send::validate_client_message_id;

pub(crate) const GROUP: &str = cortexkit_role_llm_runner::capabilities::SELECTED_TURN;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selected {
    model: PlanModel,
    replaces: String,
}

impl Selected {
    pub(super) fn send_id(&self) -> String {
        let key = json!(["occipital-retry", self.replaces]);
        format!("app-{:x}", Sha256::digest(key.to_string()))
    }

    pub(super) fn apply(&self, body: &mut Value) {
        body["delivery"] = json!(GROUP);
        body["replaces"] = json!(cortexkit_role_llm_runner::selected_turn::Replaces::new(
            &self.replaces
        ));
        let mut model = json!(self.model);
        if let Some(tier) = model
            .as_object_mut()
            .and_then(|fields| fields.remove("service_tier"))
        {
            body["service_tier"] = tier;
        }
        body["model"] = model;
    }
}

impl Kept {
    pub(super) fn selection(&self) -> Result<Option<Selected>, SendRefusal> {
        match self.params.as_array() {
            None => Ok(None),
            Some(pair) if pair.len() == 2 => serde_json::from_value(pair[1].clone())
                .map(Some)
                .map_err(|_| invalid()),
            Some(_) => Err(invalid()),
        }
    }
}

fn invalid() -> SendRefusal {
    SendRefusal::new(
        "invalid_request",
        "a retry needs two different message IDs and a model selection",
    )
}
fn stale() -> SendRefusal {
    SendRefusal::new(
        "retry_stale",
        "the original quota refusal is no longer available",
    )
}
fn claimed() -> SendRefusal {
    SendRefusal::new(
        "retry_claimed",
        "another message already replaced this refusal",
    )
}

pub(crate) fn permits(sender: &Value) -> bool {
    sender["modes"]
        .as_array()
        .is_some_and(|modes| modes.iter().any(|mode| mode == "idle_start"))
}

pub(super) fn check_grant(
    description: Option<&RoleDescribe>,
    grant: &SendGrant,
) -> Result<(), SendRefusal> {
    let Some(description) = description else {
        return Err(SendRefusal::new(
            "provider_unavailable",
            "the runner's capabilities are unavailable",
        ));
    };
    if !description.declares(GROUP) {
        return Err(SendRefusal::new(
            "unsupported",
            "the runner cannot guard a retry",
        ));
    }
    if !matches!(grant,SendGrant::Granted(sender) if permits(&Value::Object(sender.clone()))) {
        return Err(SendRefusal::new(
            "enqueue_not_authorized",
            "the session does not allow starting a turn",
        ));
    }
    Ok(())
}

fn selection(params: &Value) -> Result<PlanModel, SendRefusal> {
    let mut fields = params["model"].as_object().cloned().ok_or_else(invalid)?;
    if fields.contains_key("service_tier")
        || fields
            .values()
            .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err(invalid());
    }
    if let Some(tier) = fields.remove("serviceTier") {
        if tier != "standard" {
            fields.insert("service_tier".into(), tier);
        }
    }
    serde_json::from_value(Value::Object(fields)).map_err(|_| invalid())
}

impl Sender {
    pub(crate) async fn retry_unsent(
        &self,
        device: Option<&str>,
        params: Value,
    ) -> Result<Value, SendRefusal> {
        let request = SendRequest::parse(&params)?;
        let previous = validate_client_message_id(params.get("previousClientMessageId"))?
            .ok_or_else(invalid)?;
        let id = request.client_message_id.as_deref().ok_or_else(invalid)?;
        let harness = request.harness.as_deref().ok_or_else(invalid)?;
        if previous == id || request.mode.is_some() || request.send_id.is_some() {
            return Err(invalid());
        }
        let model = selection(&params)?;
        let session = &request.session;
        // Keep the content digest comparable to ordinary sends. The guarded
        // delivery mode also identifies the predecessor and the full selection.
        let mode = format!(
            "selected_turn:{:x}",
            Sha256::digest(json!([harness, previous, model]).to_string())
        );
        let receipts = self
            .receipts
            .clone()
            .ok_or_else(|| store_error("no receipt store".into()))?;
        if let Some(cuts) = self.moves.get() {
            cuts.check_readable()?;
        }
        // Reserve both places before yielding, just as an ordinary send does.
        let same = Place::take(self.lock(session, id));
        let turn = Place::take(self.lock(session, ""));
        let files = self.files(device, &request).await?;
        let _id = same.reached().await;
        let _turn = turn.reached().await;
        let digest = content_digest(&request, &files);
        let read_error = |e: ReadError| SendRefusal {
            code: e.code,
            message: e.message,
            detail: e.detail,
        };
        if let Some(saved) = self.stored(session, id)? {
            self.targets
                .validate(session, Some(harness))
                .await
                .map_err(read_error)?;
            if saved.digest != digest || saved.mode != mode {
                return Err(conflict());
            }
            let mut receipt = saved.receipt;
            receipt["duplicate"] = json!(true);
            return Ok(receipt);
        }
        let admitted = self
            .moves
            .get()
            .map(|cuts| cuts.admit(session))
            .transpose()?;
        let target = self
            .targets
            .open(session, Some(harness))
            .await
            .map_err(read_error)?;
        let call = |error| match error {
            RunnerError::Refused {
                code,
                message,
                detail,
            } => refused(&code, &message, detail.as_ref()),
            RunnerError::Unreachable(message) => SendRefusal::new("provider_unavailable", message),
        };
        let head = target.call("session.head", json!({})).await.map_err(call)?;
        let meta = super::super::broca::head_meta(&head).map_err(read_error)?;
        let description = target
            .call("role.describe", json!({}))
            .await
            .map_err(call)?;
        let description = serde_json::from_value(description).ok();
        let grant = super::super::broca::send_grant(&meta, description.as_ref(), false);
        check_grant(description.as_ref(), &grant)?;
        let old = self.stored(session, &previous)?.ok_or_else(stale)?;
        if old.receipt["retryClaimed"] == 1 {
            return Err(claimed());
        }
        if old.send_id.is_empty() || old.receipt["code"] == super::super::send_store::TAKEN_BACK {
            return Err(stale());
        }
        if old.digest != digest {
            return Err(conflict());
        }
        if let Some(uploads) = self.uploads.clone().filter(|_| !files.is_empty()) {
            let owner = device.ok_or_else(invalid)?.to_owned();
            let ids = request.attachments().to_vec();
            let chat = session.clone();
            tokio::task::spawn_blocking(move || {
                ids.iter()
                    .try_for_each(|id| uploads.prompt_file(&owner, &chat, id).map(|_| ()))
            })
            .await
            .map_err(|e| store_error(e.to_string()))?
            .map_err(read_error)?;
        }
        let selected = Selected {
            model,
            replaces: old.send_id,
        };
        let send_id = selected.send_id();
        let now = (self.clock)();
        let mut receipt = accepted(&send_id, &request);
        receipt["held"] = json!(true);
        let replacement = Replacement {
            previous,
            replaces: selected.replaces.clone(),
            digest,
            mode,
            receipt: receipt.clone(),
            words: request.content_to_show(&files),
            queued: Queued {
                session: session.clone(),
                client_message_id: id.into(),
                harness: Some(harness.into()),
                send_id,
                accepted_at: now,
                steer_until: None,
            },
            kept: Kept {
                session: session.clone(),
                client_message_id: id.into(),
                device: device.map(str::to_owned),
                params: json!([params, selected]),
                kept_at: now,
                give_up_at: now.saturating_add(RESEND_LIMIT_MS),
            },
        };
        let result = tokio::task::spawn_blocking(move || {
            let _admitted = admitted;
            receipts.replace_unsent(&replacement)
        })
        .await
        .map_err(|e| store_error(e.to_string()))?
        .map_err(|e| store_error(e.to_string()))?;
        match result {
            Claim::Stale => Err(stale()),
            Claim::Conflict => Err(conflict()),
            Claim::Claimed => Err(claimed()),
            Claim::Accepted => {
                let _ = self.queue_changed.send(session.clone());
                self.tell_person_wrote(
                    target,
                    session.clone(),
                    now.saturating_sub(request.age_ms.unwrap_or(0)),
                );
                self.resume(session.clone());
                Ok(receipt)
            }
        }
    }
}
