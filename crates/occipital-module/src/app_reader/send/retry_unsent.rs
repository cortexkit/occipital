//! A single guarded replacement of an undelivered message. The app supplies
//! IDs, never a reconstruction of another device's text or attachments.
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
    pub(super) uploads: Vec<String>,
    // A held retry can outlive the 48-hour receipt that answered the app.
    pub(super) digest: String,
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
        "a retry needs the chat and two different message IDs, not message content",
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

pub(super) fn incomplete() -> SendRefusal {
    SendRefusal::new(
        "retry_incomplete",
        "the complete original message is not available",
    )
}

impl Sender {
    async fn confirm_files(
        &self,
        target: &dyn SendTarget,
        request: &SendRequest,
        files: &[(String, u64)],
        meta: &HeadMeta,
        description: Option<&RoleDescribe>,
    ) -> Result<Vec<String>, SendRefusal> {
        if request.attachments().is_empty() {
            return Ok(Vec::new());
        }
        if !description.is_some_and(|d| {
            d.declares("attachments")
                && (!request.text.trim().is_empty() || d.declares("media_only_send"))
        }) {
            return Err(incomplete());
        }
        let uploads = self.uploads.clone().ok_or_else(incomplete)?;
        let reference = target.reference();
        let runner = format!("{}/{}", reference.runner, reference.session);
        let ids = request.attachments().to_vec();
        let session = request.session.clone();
        let files = files.to_vec();
        let copies = tokio::task::spawn_blocking(move || {
            let mut copies = Vec::new();
            for (id, (sha, size)) in ids.iter().zip(files) {
                let upload = uploads
                    .sent_copy(&session, id, &runner, &sha, size)
                    .map_err(|e| store_error(e.to_string()))?
                    .ok_or_else(incomplete)?;
                copies.push(upload);
            }
            Ok::<_, SendRefusal>(copies)
        })
        .await
        .map_err(|e| store_error(e.to_string()))??;
        self.validate_prompt_files(meta, &copies).await?;
        let mut ids = Vec::with_capacity(copies.len());
        for file in copies {
            let id = file.runner_upload.ok_or_else(incomplete)?.upload_id;
            match target
                .call("session.upload_status", json!({"upload_id":id}))
                .await
            {
                Ok(status)
                    if status["state"] == "committed"
                        && status["received"]
                            .as_u64()
                            .is_none_or(|size| size == file.size) =>
                {
                    ids.push(id)
                }
                Err(RunnerError::Unreachable(_)) => {
                    return Err(SendRefusal::new(
                        "provider_unavailable",
                        "the runner cannot confirm the original files",
                    ))
                }
                _ => return Err(incomplete()),
            }
        }
        Ok(ids)
    }

    pub(crate) async fn retry_unsent(
        &self,
        _device: Option<&str>,
        params: Value,
    ) -> Result<Value, SendRefusal> {
        if params.as_object().ok_or_else(invalid)?.keys().any(|key| {
            !matches!(
                key.as_str(),
                "session" | "harness" | "previousClientMessageId" | "clientMessageId" | "model"
            )
        }) {
            return Err(invalid());
        }
        let previous = validate_client_message_id(params.get("previousClientMessageId"))?
            .ok_or_else(invalid)?;
        let id = validate_client_message_id(params.get("clientMessageId"))?.ok_or_else(invalid)?;
        let id = id.as_str();
        let harness = params["harness"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if previous == id {
            return Err(invalid());
        }
        let model = params
            .get("model")
            .map(|_| selection(&params))
            .transpose()?;
        let automatic = model.is_some();
        let session = params["session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?
            .to_owned();
        let session = &session;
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
        let _id = same.reached().await;
        let _turn = turn.reached().await;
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
            if saved.mode != mode {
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
        // A local hold that expired before acceptance has no runner record
        // against which the replacement can prove non-delivery.
        if old.receipt["held"] == true
            || old.send_id.is_empty()
            || old.receipt["code"] == super::super::send_store::TAKEN_BACK
        {
            return Err(stale());
        }
        let model = match model {
            Some(model) => model,
            None => {
                // The head says more than a selection, such as the effort the
                // runner sends by default, which no send may name as chosen.
                let named = head["model"].as_object().ok_or_else(stale)?;
                let chosen = ["provider", "model", "variant"]
                    .into_iter()
                    .filter_map(|name| Some((name.to_owned(), named.get(name)?.clone())));
                let mut current = Value::Object(chosen.collect());
                if let Some(tier) = head.get("service_tier").filter(|v| !v.is_null()) {
                    current["serviceTier"] = tier.clone();
                }
                selection(&json!({"model":current}))?
            }
        };
        let words = receipts
            .original(session, &previous, harness, automatic)
            .map_err(|e| store_error(e.to_string()))?
            .ok_or_else(stale)?;
        let mut params = json!({"session":session,"harness":harness,"clientMessageId":id,"text":words["text"],"parts":words["parts"]});
        let mut files = Vec::new();
        for part in params["parts"].as_array_mut().into_iter().flatten() {
            let obj = part.as_object_mut().ok_or_else(incomplete)?;
            let sha = obj
                .remove("sha256")
                .and_then(|v| v.as_str().map(str::to_owned))
                .ok_or_else(incomplete)?;
            let size = obj
                .remove("byteCount")
                .and_then(|v| v.as_u64())
                .ok_or_else(incomplete)?;
            files.push((sha, size));
        }
        let request = SendRequest::parse(&params).map_err(|_| incomplete())?;
        let digest = content_digest(&request, &files);
        if digest != old.digest {
            return Err(incomplete());
        }
        let uploads = self
            .confirm_files(
                target.as_ref(),
                &request,
                &files,
                &meta,
                description.as_ref(),
            )
            .await?;
        let selected = Selected {
            model,
            replaces: old.send_id,
            uploads,
            digest: digest.clone(),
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
            words,
            automatic,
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
                device: None,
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
                self.tell_person_wrote(target, session.clone(), now);
                self.resume(session.clone());
                Ok(receipt)
            }
        }
    }
}
