//! `session.chat_take_back {session, harness?, ids}`: the person deletes
//! messages from the chat's waiting list, or takes them back to edit them.
//! `ids` are the messages' `clientMessageId`s.
//!
//! The answer is `{gone, stays}`. `gone` lists those that aren't on the list
//! any more and never run, also when the same is asked again. `stays` names
//! each other one with why:
//!
//! - `delivered`: the agent has it.
//! - `unavailable`: it goes on waiting, and the person can try again.
//! - `unsupported`: it goes on waiting, and its runner can't take it back.
//! - `unknown`: the runner was asked and its answer got lost, or it knows
//!   nothing any more of a message it took. The check that goes on for every
//!   waiting send finds out, and the list then says so. A message to a worker
//!   whose answer got lost is on no list, so nothing follows it: asked again
//!   within [`REMEMBERED`], this is said again.
//!
//! One that already ended undelivered is only taken off the list. One that
//! waits is withdrawn at its runner (`session.retract`, runner contract §9.2),
//! which holds the queue and so alone can say whether the message or this came
//! first. A message is `gone` only once the runner said so, or when it never
//! got the message.
use super::super::send_store::{Stored, TAKEN_BACK};
use super::*;
use cortexkit_role_llm_runner::{
    errors, ops,
    retract::{RetractReply, RetractRequest},
};

pub const OPERATION: &str = "session.chat_take_back";

/// The most messages one request names.
const MOST: usize = 100;

const DELIVERED: &str = "delivered";
const UNSUPPORTED: &str = "unsupported";
const UNAVAILABLE: &str = "unavailable";
const UNKNOWN: &str = "unknown";

/// How long a send without an answer may still reach its runner. Longer than
/// any call to a runner is waited for.
const IN_FLIGHT: Duration = Duration::from_secs(60);

/// How long an unanswered send is remembered, which is longer than one is kept
/// to be resent.
const REMEMBERED: Duration = Duration::from_secs(60 * 60);

/// The sends that a runner was given without answering, with when that was
/// last. One that is kept to be resent and isn't here never left this module.
#[derive(Default)]
pub(super) struct Unanswered(HashMap<(String, String), tokio::time::Instant>);

impl Unanswered {
    pub(super) fn note(&mut self, session: &str, id: &str) {
        let now = tokio::time::Instant::now();
        self.0.retain(|_, at| now.duration_since(*at) < REMEMBERED);
        self.0.insert((session.into(), id.into()), now);
    }

    pub(super) fn last(&self, session: &str, id: &str) -> Option<tokio::time::Instant> {
        let at = self.0.get(&(session.into(), id.into())).copied();
        at.filter(|at| at.elapsed() < REMEMBERED)
    }
}

impl Sender {
    pub async fn take_back(&self, params: Value) -> Result<Value, ReadError> {
        let invalid = |field: &str| {
            ReadError::new(
                "invalid_request",
                format!("{OPERATION} needs a valid {field}"),
            )
            .with_detail(json!({ "field": field }))
        };
        let session = params["session"].as_str().unwrap_or_default().to_owned();
        if session.is_empty() {
            return Err(invalid("session"));
        }
        let harness = match &params["harness"] {
            Value::Null => None,
            Value::String(harness) if !harness.is_empty() => Some(harness.as_str()),
            _ => return Err(invalid("harness")),
        };
        let ids = crate::display::app::ids(&params, "ids", MOST)?;
        let mut gone = Vec::new();
        let mut stays = serde_json::Map::new();
        for id in ids {
            match self.take_one_back(&session, harness, &id).await? {
                None => gone.push(id),
                Some(why) => {
                    stays.insert(id, json!(why));
                }
            }
        }
        Ok(json!({ "gone": gone, "stays": stays }))
    }

    /// Takes back one message, or says why it stays.
    async fn take_one_back(
        &self,
        session: &str,
        harness: Option<&str>,
        id: &str,
    ) -> Result<Option<&'static str>, ReadError> {
        let receipts = self.receipts.clone().ok_or_else(unreadable)?;
        // A send or resend of the same message ends first, or finds it gone.
        let lock = self.lock(session, id);
        let _guard = lock.lock().await;
        let (of, asked, now) = (session.to_owned(), id.to_owned(), (self.clock)());
        let listed = {
            let receipts = receipts.clone();
            tokio::task::spawn_blocking(move || {
                Ok::<_, crate::Error>((
                    receipts.queue().listed(&of, &asked)?,
                    receipts.get(&of, &asked, now)?,
                ))
            })
        };
        let Ok(Ok((listed, receipt))) = listed.await else {
            return Err(unreadable());
        };
        let says = |receipt: &Option<Stored>, member: &str, value: Value| {
            let receipt = receipt.as_ref();
            receipt.is_some_and(|stored| stored.receipt[member] == value)
        };
        let why = match &listed {
            Some(listed) if listed.waits => self.withdraw(session, harness, id, listed).await,
            // It ended undelivered, or nobody can say how.
            Some(_) => None,
            // Not listed: the agent has it, or it never came or was taken back.
            None if says(&receipt, "ok", json!(true)) => Some(DELIVERED),
            None if says(&receipt, "code", json!(TAKEN_BACK)) => None,
            // It went out, and its answer was lost.
            None if self.unanswered.guard().last(session, id).is_some() => Some(UNKNOWN),
            None => None,
        };
        if why.is_some() {
            return Ok(why);
        }
        let (of, asked, changed) = (
            session.to_owned(),
            id.to_owned(),
            self.queue_changed.clone(),
        );
        // The list is told with the write itself: the request may end first,
        // while another of its messages takes its time.
        let taken = tokio::task::spawn_blocking(move || {
            receipts.take_back(&of, &asked, now)?;
            let _ = changed.send(of);
            Ok::<_, crate::Error>(())
        });
        match taken.await {
            Ok(Ok(())) => {}
            // The runner may have withdrawn it already; asked again, it says so.
            _ => return Err(unreadable()),
        }
        tracing::info!(target: "app_send", %session, client_message_id = %id,
            waited = listed.is_some_and(|listed| listed.waits), "message taken back");
        Ok(None)
    }

    /// Withdraws a waiting message at its runner, or says why it stays.
    async fn withdraw(
        &self,
        session: &str,
        harness: Option<&str>,
        id: &str,
        listed: &super::super::send_queue::Listed,
    ) -> Option<&'static str> {
        let unanswered = self.unanswered.guard().last(session, id);
        if let (Some(kept_at), None) = (listed.kept_at, unanswered) {
            // Kept by this process, whose tries all ended before the send: the
            // runner never got it.
            if kept_at >= self.began {
                return None;
            }
        }
        let harness = harness.or(listed.harness.as_deref());
        let target = match self.targets.open(session, harness).await {
            Ok(target) => target,
            Err(_) => return Some(UNAVAILABLE),
        };
        // Asked twice at most: the message can go from waiting to started
        // between the two calls.
        for _ in 0..2 {
            let status = target
                .call(SESSION_SEND_STATUS, json!({"send_id": listed.send_id}))
                .await;
            if let Err(RunnerError::Refused { code, .. }) = &status {
                if code == super::OUTCOME_UNKNOWN {
                    return Some(UNKNOWN);
                }
                if code == errors::UNKNOWN_SEND {
                    let on_its_way = unanswered.is_some_and(|at| at.elapsed() < IN_FLIGHT);
                    return match listed.kept_at {
                        // The runner took it once, so it may have run.
                        None => Some(UNKNOWN),
                        Some(_) if on_its_way => Some(UNAVAILABLE),
                        Some(_) => None,
                    };
                }
            }
            let submission = match (head_fate(status.as_ref()), &status) {
                (Fate::Waiting, Ok(reply)) => match reply["submission_id"].as_str() {
                    Some(submission) => submission.to_owned(),
                    // A runner that can take messages back names a waiting one.
                    None if reply["state"] == states::PENDING => return Some(UNSUPPORTED),
                    None => return Some(DELIVERED),
                },
                (Fate::Delivered | Fate::Unconfirmed, _) => return Some(DELIVERED),
                (Fate::Unsent(_), _) => return None,
                _ => return Some(UNAVAILABLE),
            };
            let request = json!(RetractRequest::new(submission));
            self.asked_back(session, id, true).await;
            let answer = target.call(ops::SESSION_RETRACT, request).await;
            if !matches!(&answer, Err(RunnerError::Unreachable(_)))
                && !matches!(&answer, Ok(reply) if reply == "retracted")
            {
                self.asked_back(session, id, false).await;
            }
            let reply = match answer {
                Ok(reply) => serde_json::from_value::<RetractReply>(reply).ok(),
                Err(RunnerError::Refused { code, .. })
                    if matches!(
                        code.as_str(),
                        errors::SCOPE_OWNER_MISMATCH | errors::UNSUPPORTED
                    ) =>
                {
                    return Some(UNSUPPORTED)
                }
                Err(RunnerError::Unreachable(_)) => return Some(UNKNOWN),
                Err(_) => return Some(UNAVAILABLE),
            };
            match reply {
                Some(RetractReply::Retracted) => return None,
                Some(RetractReply::AlreadyStarted) => return Some(DELIVERED),
                Some(RetractReply::NotPending) => {}
                _ => return Some(UNAVAILABLE),
            }
        }
        Some(UNAVAILABLE)
    }

    /// See [`Receipts::taking_back`]. Without the note, the list says that a
    /// message withdrawn unseen wasn't delivered, which is true as well.
    async fn asked_back(&self, session: &str, id: &str, asked: bool) {
        let Some(receipts) = self.receipts.clone() else {
            return;
        };
        let (session, id) = (session.to_owned(), id.to_owned());
        let noted =
            tokio::task::spawn_blocking(move || receipts.taking_back(&session, &id, asked)).await;
        if !matches!(noted, Ok(Ok(()))) {
            tracing::warn!(target: "app_send", "taking a message back couldn't be noted");
        }
    }
}

fn unreadable() -> ReadError {
    ReadError::new(
        "provider_unavailable",
        "the list of sent messages can't be changed",
    )
    .with_detail(json!({ "retryable": true }))
}
