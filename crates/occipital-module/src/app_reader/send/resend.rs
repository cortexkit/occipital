//! Sends kept for a runner that couldn't take them, and resent until it does
//! (`super::super::send_retry` says what is kept and for how long).
//!
//! A send is kept when a call to the session's runner fails before the send
//! goes out, such as while the runner restarts for an update, or when the
//! send's own call gets no answer. The app is answered at once, with the usual
//! accepted receipt plus `held: true`, and the apps list the send with `held`
//! until the runner takes it. One resender per session sends its kept sends
//! again in the order the app sent them, under the same send id, so a send the
//! runner did get is answered with that send and never runs twice. A later
//! send to the same session is kept behind them rather than sent past them.
//! The resender gives a send up, listed unsent, when the runner refuses it for
//! good or when it has been kept for [`RESEND_LIMIT_MS`]. Then its entry says what
//! the last try met: the runner's refusal, a move, or nobody there. One that the runner
//! may have got after all, and can't be asked about, is listed as unknown.
//!
//! While the person has the agent asleep, what they sent before stays here, however
//! long, and goes out once it wakes: a sleeping agent starts no turn. So does one
//! refused for something that the person, an account or the backup ends
//! ([`waits_for`]).

use super::super::send_queue::{End, EndedRun, Hold};
use super::super::send_retry::{Kept, RESEND_LIMIT_MS, RUNNER_UNAVAILABLE};
use super::super::sleep::ASLEEP;
use super::*;

/// The resender's first wait after a resend the runner couldn't take, doubled
/// after each one up to [`RESEND_MAX_WAIT`]. A runner's restart takes seconds.
pub const RESEND_FIRST_WAIT: Duration = Duration::from_secs(1);
pub const RESEND_MAX_WAIT: Duration = Duration::from_secs(10);

/// How long after its limit a kept send must be looked at again for this process
/// to have stood still meanwhile, as in a computer that slept: the resender
/// looks at least every [`RESEND_MAX_WAIT`].
const STOOD_STILL_MS: i64 = 60 * 1000;

/// How long such a send is still tried. Waking up, the other modules need some
/// seconds, too.
const AFTER_SLEEP: Duration = Duration::from_secs(30);

/// How long a kept send waits when nobody can say whether its agent sleeps. It goes
/// out then, since a message mustn't depend on one more module running.
const SLEEP_UNKNOWN: Duration = Duration::from_secs(30);

/// How long a message waits between two tries while it waits for the person or an
/// account, which can take days.
const HOLD_WAIT: Duration = Duration::from_secs(30);

/// What one resend did.
enum Resent {
    /// The session has no kept send left.
    Nothing,
    /// The first kept send is settled: taken, refused for good or given up.
    Settled,
    /// The runner still can't take it; try again later, and no sooner than the
    /// wait it named, if it did.
    Later(Option<Duration>),
}

#[derive(PartialEq)]
enum Receipt {
    Present,
    Missing,
    OnlyAcceptance,
}

/// What became of sending a kept send again.
enum Tried {
    Answered,
    /// Its runner isn't there, or didn't answer.
    Away,
    /// Its chat moves to another computer or harness, and takes no sends.
    Moving,
}

/// Why a kept send wasn't taken though its runner was there.
pub(super) enum HeldUp {
    Moving,
    /// The runner's refusal, which may pass, and when it came.
    Refused(EndedRun, i64),
}

impl HeldUp {
    /// The reason its entry has when its time is up, and the run that ended it.
    fn told(self, now: i64) -> (&'static str, Option<EndedRun>) {
        match self {
            Self::Moving => (crate::moves::SESSION_MOVING, None),
            Self::Refused(mut run, at) => {
                let waited = now.saturating_sub(at).max(0);
                run.retry_after_ms = run.retry_after_ms.map(|wait| (wait - waited).max(0));
                ("runner_refused", Some(run))
            }
        }
    }
}

impl Sender {
    /// Whether `session` has sends kept for its runner, which a new send to it
    /// must wait behind. A store that can't be read answers no: the new send
    /// then goes to the runner, as it would without this module keeping any.
    pub(super) async fn keeps(&self, session: &str) -> bool {
        let Some(receipts) = self.receipts.clone() else {
            return false;
        };
        let session = session.to_owned();
        tokio::task::spawn_blocking(move || receipts.queue().first_kept(&session))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .is_some()
    }

    /// Whether this message is kept to be resent, so "Send now" can't move it:
    /// the runner hasn't got it.
    pub(super) async fn is_kept(&self, session: &str, id: &str) -> bool {
        let Some(receipts) = self.receipts.clone() else {
            return false;
        };
        let (session, id) = (session.to_owned(), id.to_owned());
        tokio::task::spawn_blocking(move || receipts.queue().is_kept(&session, &id))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false)
    }

    /// Keep `request` to be resent, and answer the app with an accepted receipt
    /// marked `held`. `why` says what the runner call answered, for the log.
    /// Without receipts there is nowhere to keep it, and it is answered
    /// `not_sent`, which the app may resend under the same id.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn keep(
        &self,
        request: &SendRequest,
        device: Option<&str>,
        params: &Value,
        digest: &str,
        send_id: &str,
        admitted: Option<crate::moves::state::Admitted>,
        why: &str,
    ) -> Result<Value, SendRefusal> {
        let (Some(id), Some(receipts)) = (request.client_message_id.clone(), self.receipts.clone())
        else {
            return Ok(not_sent(Some(send_id), request, why));
        };
        let now = (self.clock)();
        let kept = Kept {
            session: request.session.clone(),
            client_message_id: id,
            device: device.map(str::to_owned),
            params: params.clone(),
            kept_at: now,
            give_up_at: now.saturating_add(RESEND_LIMIT_MS),
        };
        let mut receipt = accepted(send_id, request);
        receipt["held"] = json!(true);
        let (row, digest, sid) = (receipt.clone(), digest.to_owned(), send_id.to_owned());
        let mode = request.mode.unwrap_or(Mode::Queue).as_str();
        let harness = request.harness.clone();
        let stored = kept.clone();
        tokio::task::spawn_blocking(move || {
            // Hold the move admission until the rows are written, as a send does.
            let _admitted = admitted;
            receipts.keep(&stored, &digest, mode, &sid, &row, harness.as_deref())
        })
        .await
        .map_err(|error| store_error(error.to_string()))?
        .map_err(|error| store_error(error.to_string()))?;
        crate::app_reader::observe::answer(format!("mode={mode} kept"));
        tracing::info!(target: "app_send", session = %kept.session,
            client_message_id = %kept.client_message_id, reason = why,
            "send kept to resend");
        let _ = self.queue_changed.send(kept.session.clone());
        self.resume(kept.session);
        Ok(receipt)
    }

    /// Start a resender for every session with kept sends, as a restart finds
    /// them. Called again and again, since the store can be busy at the start.
    pub(super) fn resume_kept(&self) {
        let Some(receipts) = self.receipts.clone() else {
            return;
        };
        let Some(me) = self.me.get().cloned() else {
            return;
        };
        self.tasks.guard().spawn(async move {
            let sessions = tokio::task::spawn_blocking(move || receipts.queue().kept_sessions())
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            if let Some(sender) = me.upgrade() {
                for session in sessions {
                    sender.resume(session);
                }
            }
        });
    }

    /// Start `session`'s resender unless one is running. It holds the sender
    /// weakly, so it ends with it.
    pub(super) fn resume(&self, session: String) {
        let Some(me) = self.me.get().cloned() else {
            return;
        };
        if !self.resending.guard().insert(session.clone()) {
            return;
        }
        self.tasks.guard().spawn(resend(me, session));
    }

    /// Resend the session's first kept send, or give it up.
    async fn resend_first(&self, session: &str) -> Resent {
        let Some(receipts) = self.receipts.clone() else {
            return Resent::Nothing;
        };
        let read = session.to_owned();
        let first = tokio::task::spawn_blocking(move || receipts.queue().first_kept(&read)).await;
        let kept = match first {
            Ok(Ok(Some(kept))) => kept,
            Ok(Ok(None)) => return Resent::Nothing,
            _ => return Resent::Later(None),
        };
        let key = (kept.session.clone(), kept.client_message_id.clone());
        let late = (self.clock)().saturating_sub(kept.give_up_at);
        // One whose time was up before this process began wasn't waiting for the
        // agent then ([`super::super::send_retry::HOLD_LIMIT_MS`]), so a Sleep now doesn't bring it back.
        let is_over = late >= 0 && kept.kept_at < self.began;
        if !is_over {
            if let Some(result) = self.sleep_decision(&kept).await {
                return result;
            }
        }
        if late >= 0 && !self.woke_up(&kept, late) {
            let has = self.runner_has(&kept).await;
            let held_up = self.held_up.guard().remove(&key);
            // It may have reached the runner once, and nobody can be asked. What an
            // earlier process did with it isn't known.
            let went_out =
                kept.kept_at < self.began || self.unanswered.guard().last(&key.0, &key.1).is_some();
            let (end, ended) = match held_up {
                _ if has == Some(Receipt::OnlyAcceptance) => (Some(End::Unconfirmed), None),
                _ if has == Some(Receipt::Present) => (None, None),
                None if has.is_none() && went_out => (Some(End::Unconfirmed), None),
                Some(held_up) => {
                    let (reason, ended) = held_up.told((self.clock)());
                    (Some(End::Unsent(reason.into())), ended)
                }
                None => (Some(End::Unsent(RUNNER_UNAVAILABLE.into())), None),
            };
            if let Some(end) = end {
                return self.give_up(&kept, end, ended).await;
            }
        }
        let tried = self.send_kept(&kept).await;
        // Only what the last try met counts.
        self.held_up.guard().remove(&key);
        let hold = tried.as_ref().err().and_then(waits_for);
        let still = hold.as_ref().map(|hold| hold.reason);
        self.end_hold(session, move |reason| Some(reason) != still)
            .await;
        if let Some(hold) = hold {
            self.hold(session, hold).await;
            return Resent::Later(Some(HOLD_WAIT));
        }
        let now = (self.clock)();
        if kept.give_up_at > now.saturating_add(RESEND_LIMIT_MS) {
            self.on_queue(session, move |queue, session| {
                queue.limit_again(session, now)
            })
            .await;
        }
        match tried {
            Ok(Tried::Answered) => Resent::Settled,
            Ok(Tried::Away) => Resent::Later(None),
            Err(refusal)
                if refusal.code == "retry_unproven"
                    || (refusal.code == "runner_refused"
                        && refusal
                            .detail
                            .as_ref()
                            .and_then(|v| v["runnerCode"].as_str())
                            == Some(OUTCOME_UNKNOWN)) =>
            {
                self.give_up(&kept, End::Unconfirmed, None).await
            }
            Ok(Tried::Moving) => {
                self.held_up.guard().insert(key, HeldUp::Moving);
                Resent::Later(None)
            }
            Err(refusal) if may_pass(&refusal) => {
                let now = (self.clock)();
                let run = refused_run(refusal.detail.as_ref());
                let named = run.as_ref().and_then(|run| run.retry_after_ms);
                if let Some(run) = run {
                    self.held_up.guard().insert(key, HeldUp::Refused(run, now));
                }
                let left = kept.give_up_at.saturating_sub(now).max(0);
                Resent::Later(
                    named.map(|wait| Duration::from_millis(wait.clamp(0, left).unsigned_abs())),
                )
            }
            Err(refusal) => {
                let ended = refused_run(refusal.detail.as_ref());
                self.give_up(&kept, End::Unsent(refusal.code.into()), ended)
                    .await
            }
        }
    }

    /// Sleep delays only older messages. A later message wakes the agent,
    /// and a runner that already took the message can settle it during sleep.
    async fn sleep_decision(&self, kept: &Kept) -> Option<Resent> {
        let request = SendRequest::parse(kept.request()).ok()?;
        let harness = request.harness.as_deref();
        // A chat that can't be found says nothing of its agent; sending meets the same.
        let target = self.targets.open(&kept.session, harness).await.ok()?;
        let written_at = written_at(kept, &request);
        let since = match target.sleep().await {
            Ok(sleep) => {
                self.sleep_unknown.guard().remove(&kept.session);
                let asleep = sleep.filter(|sleep| sleep.asleep);
                let since = asleep.map(|sleep| sleep.since_ms.unwrap_or(written_at));
                since.filter(|since| written_at <= *since)
            }
            Err(_) => {
                let mut unknown = self.sleep_unknown.guard();
                let first = unknown
                    .entry(kept.session.clone())
                    .or_insert_with(tokio::time::Instant::now);
                return (first.elapsed() < SLEEP_UNKNOWN).then_some(Resent::Later(None));
            }
        };
        let key = (kept.session.as_str(), kept.client_message_id.as_str());
        let went_out =
            kept.kept_at < self.began || self.unanswered.guard().last(key.0, key.1).is_some();
        let since = match since {
            Some(_) if went_out => match self.runner_has(kept).await {
                Some(Receipt::Present) => None,
                Some(Receipt::OnlyAcceptance) => {
                    return Some(self.give_up(kept, End::Unconfirmed, None).await)
                }
                _ => since,
            },
            since => since,
        };
        match since {
            Some(since) => {
                let hold = Hold {
                    party: "person",
                    reason: ASLEEP,
                    cause: None,
                    path: None,
                    since: Some(since),
                };
                self.hold(&kept.session, hold).await;
            }
            None => {
                self.end_hold(&kept.session, |reason| reason == ASLEEP)
                    .await
            }
        }
        since.map(|_| Resent::Later(None))
    }

    /// Note that the session's kept sends wait for what `hold` says, as long as it
    /// takes ([`super::super::send_queue::SendQueue::note_hold`]).
    async fn hold(&self, session: &str, hold: Hold) {
        let now = (self.clock)();
        let uploads = self.uploads.clone();
        self.on_queue(session, move |queue, session| {
            if let Some(uploads) = uploads {
                uploads.hold(&queue.kept_files(session)?)?;
            }
            queue.note_hold(session, &hold, now)
        })
        .await;
    }

    async fn end_hold(&self, session: &str, over: impl Fn(&str) -> bool + Send + 'static) {
        self.on_queue(session, move |queue, session| queue.end_hold(session, over))
            .await;
    }

    /// Change what is noted of the session's kept sends, and tell the apps when their
    /// list changed.
    async fn on_queue(
        &self,
        session: &str,
        change: impl FnOnce(&super::super::send_queue::SendQueue, &str) -> Result<bool, crate::Error>
            + Send
            + 'static,
    ) {
        let Some(receipts) = self.receipts.clone() else {
            return;
        };
        let of = session.to_owned();
        let changed = tokio::task::spawn_blocking(move || change(receipts.queue(), &of)).await;
        if matches!(changed, Ok(Ok(true))) {
            let _ = self.queue_changed.send(session.to_owned());
        }
    }

    /// Whether the computer slept past the limit of `kept`, which this process
    /// kept, and woke up only just now. One from an earlier process may come from
    /// a store that was put back, and an old message must not go out then.
    fn woke_up(&self, kept: &Kept, late: i64) -> bool {
        if kept.kept_at < self.began || late < STOOD_STILL_MS {
            return false;
        }
        let key = (kept.session.clone(), kept.client_message_id.clone());
        let mut woken = self.woken.guard();
        woken.retain(|_, at| at.elapsed() < AFTER_SLEEP * 2);
        let seen = woken.entry(key).or_insert_with(tokio::time::Instant::now);
        seen.elapsed() < AFTER_SLEEP
    }

    /// Whether the runner knows `kept` after all: it took the send, and its
    /// answer was lost. Sent again, it is answered with what became of it. `None`
    /// while nobody can say.
    async fn runner_has(&self, kept: &Kept) -> Option<Receipt> {
        let request = SendRequest::parse(kept.request()).ok()?;
        let key = send_key(&request).ok()?;
        let target = self
            .targets
            .open(&request.session, request.harness.as_deref())
            .await
            .ok()?;
        let send_id = match kept.selection().ok()? {
            Some(selected) => selected.send_id(),
            None => runner_send_id(target.reference(), key, Role::Head),
        };
        let status = target.call(SESSION_SEND_STATUS, json!({ "send_id": send_id }));
        match status.await {
            Ok(_) => Some(Receipt::Present),
            Err(RunnerError::Refused { code, .. }) if code == OUTCOME_UNKNOWN => {
                Some(Receipt::OnlyAcceptance)
            }
            Err(RunnerError::Refused { code, .. })
                if code == cortexkit_role_llm_runner::errors::UNKNOWN_SEND =>
            {
                Some(Receipt::Missing)
            }
            Err(_) => None,
        }
    }

    /// Send `kept` again as the app first sent it.
    async fn send_kept(&self, kept: &Kept) -> Result<Tried, SendRefusal> {
        let selected = kept.selection()?;
        let request = SendRequest::parse(kept.request())?;
        let key = send_key(&request)?;
        let digest = if let Some(selected) = &selected {
            selected.digest.clone()
        } else {
            let files = self.files(kept.device.as_deref(), &request).await?;
            super::content_digest(&request, &files)
        };
        let requested = request.mode.unwrap_or(Mode::Queue);
        let lock = self.lock(&request.session, &kept.client_message_id);
        let _guard = lock.lock().await;
        // The person may have taken it back meanwhile.
        if !self.is_kept(&kept.session, &kept.client_message_id).await {
            return Ok(Tried::Answered);
        }
        if let Some(cuts) = self.moves.get() {
            cuts.check_readable()?;
        }
        let admitted = match self
            .moves
            .get()
            .map(|cuts| cuts.admit(&request.session))
            .transpose()
        {
            Ok(admitted) => admitted,
            // The app was told that this message is accepted, so it waits until
            // the move is over, or broken off.
            Err(refusal) if refusal.code == crate::moves::SESSION_MOVING => {
                return Ok(Tried::Moving)
            }
            Err(refusal) => return Err(refusal),
        };
        let target = match self
            .targets
            .open(&request.session, request.harness.as_deref())
            .await
        {
            Ok(target) => target,
            Err(error) if error.code == "session_unknown" => {
                return Err(SendRefusal::new(codes::NOT_FOUND, error.message))
            }
            Err(error) if error.code == "session_on_other_machine" => {
                return Err(SendRefusal::new(error.code, error.message))
            }
            Err(_) => return Ok(Tried::Away),
        };
        let head_id = match &selected {
            Some(selected) => selected.send_id(),
            None => runner_send_id(target.reference(), key, Role::Head),
        };
        // An earlier process may have stopped before anybody heard of this one.
        if kept.kept_at < self.began {
            let written_at = written_at(kept, &request);
            self.tell_person_wrote(target.clone(), request.session.clone(), written_at);
        }
        let delivered = self
            .deliver(
                target,
                &request,
                kept.device.as_deref(),
                &digest,
                requested,
                head_id,
                admitted,
                true,
                selected.as_ref(),
            )
            .await?;
        Ok(match delivered {
            Delivered::Answered(_) => Tried::Answered,
            Delivered::Unreachable {
                is_moving: true, ..
            } => Tried::Moving,
            Delivered::Unreachable { .. } => Tried::Away,
        })
    }

    /// Resend the session's first kept send once, as its resender would, and
    /// say whether it settled.
    #[cfg(test)]
    pub(crate) async fn resend_kept_now(&self, session: &str) -> bool {
        matches!(self.resend_first(session).await, Resent::Settled)
    }

    /// List `kept` as ended by `end`, with the runner's code and cause when a refusal
    /// ended it, and stop keeping it.
    async fn give_up(&self, kept: &Kept, end: End, ended: Option<EndedRun>) -> Resent {
        let Some(receipts) = self.receipts.clone() else {
            return Resent::Nothing;
        };
        let (session, id, now) = (
            kept.session.clone(),
            kept.client_message_id.clone(),
            (self.clock)(),
        );
        let reason = match &end {
            End::Unsent(reason) => reason.clone(),
            _ => "unknown".to_owned(),
        };
        let written = tokio::task::spawn_blocking(move || {
            receipts.give_up(&session, &id, &end, ended.as_ref(), now)
        })
        .await;
        if !matches!(written, Ok(Ok(()))) {
            return Resent::Later(None);
        }
        tracing::info!(target: "app_send", session = %kept.session,
            client_message_id = %kept.client_message_id, reason,
            "kept send given up");
        let _ = self.queue_changed.send(kept.session.clone());
        Resent::Settled
    }
}

/// Whether a kept send refused this way is tried again until its limit: a store
/// or placement that can't be read now may be readable on the next try, a file the
/// runner lost is copied again, and the runner may say that its refusal can pass.
/// Any other refusal is final for the send.
fn may_pass(refusal: &SendRefusal) -> bool {
    let class = refusal.detail.as_ref().map(|detail| &detail["class"]);
    refusal.code == "provider_unavailable"
        || refusal.code == UPLOAD_GONE
        || class.is_some_and(|class| class == "transient")
}

/// When the person wrote `kept`: an app can have had it a while already.
fn written_at(kept: &Kept, request: &SendRequest) -> i64 {
    kept.kept_at.saturating_sub(request.age_ms.unwrap_or(0))
}

/// What a kept send refused this way waits for without an end, because the person,
/// an account or the backup ends it: a chat that comes back from the backup, a last
/// reply that is paused, or a locked vault. The person was told that the message goes
/// out by itself, and an app can't take it up again safely. `None` for any other
/// refusal, which counts against the limit.
fn waits_for(refusal: &SendRefusal) -> Option<Hold> {
    use cortexkit_role_llm_runner::errors::RUN_PAUSED;
    let detail = refusal.detail.as_ref()?;
    let cause = detail["cause"].as_str();
    let (party, reason, named) = match (detail["runnerCode"].as_str()?, cause) {
        (super::super::broca::SESSION_RESTORING, _) if detail["class"] == "transient" => {
            let party = if cause == Some("needs_folder") {
                "person"
            } else {
                "runner"
            };
            (party, super::super::broca::SESSION_RESTORING, true)
        }
        (RUN_PAUSED, Some("account_limit")) => ("runner", RUN_PAUSED, true),
        (RUN_PAUSED, Some("auth_required" | "spend_limit" | "tool_held")) => {
            ("person", RUN_PAUSED, true)
        }
        (_, Some(KEY_UNAVAILABLE)) => ("person", KEY_UNAVAILABLE, false),
        _ => return None,
    };
    Some(Hold {
        party,
        reason,
        cause: cause.filter(|_| named).map(str::to_owned),
        path: detail["path"].as_str().map(str::to_owned),
        since: None,
    })
}

/// The cause of a refusal while the key of the runner's store can't be read, as with
/// a locked vault.
const KEY_UNAVAILABLE: &str = "key_unavailable";

/// The runner's code and cause of a refusal passed on as `runner_refused`, and the
/// wait it named, for the entry of a kept send that it ended. The app says the same
/// then as for a send that was refused at once.
fn refused_run(detail: Option<&Value>) -> Option<EndedRun> {
    let detail = detail?;
    Some(EndedRun {
        pool_reset: detail.get("poolReset").cloned(),
        runner_code: detail["runnerCode"].as_str()?.to_owned(),
        retry_after_ms: detail["retryAfterMs"].as_i64(),
        cause: detail["limit"]["reason"]
            .as_str()
            .or_else(|| detail["cause"].as_str())
            .map(str::to_owned),
        path: detail["path"]
            .as_str()
            .filter(|_| detail["cause"] == "workdir_missing")
            .map(str::to_owned),
    })
}

/// One session's resender: each kept send in turn, waiting between tries
/// while the runner can't take one, until none is left.
async fn resend(me: Weak<Sender>, session: String) {
    let mut wait = RESEND_FIRST_WAIT;
    loop {
        let Some(sender) = me.upgrade() else {
            return;
        };
        match sender.resend_first(&session).await {
            Resent::Settled => wait = RESEND_FIRST_WAIT,
            Resent::Later(named) => {
                drop(sender);
                tokio::time::sleep(wait.max(named.unwrap_or_default())).await;
                wait = (wait * 2).min(RESEND_MAX_WAIT);
            }
            Resent::Nothing => {
                // A send kept between the read and this point found the
                // resender still marked running, so look once more after
                // clearing the mark: it either goes on here or has its own.
                sender.resending.guard().remove(&session);
                if !sender.keeps(&session).await
                    || !sender.resending.guard().insert(session.clone())
                {
                    return;
                }
            }
        }
    }
}
