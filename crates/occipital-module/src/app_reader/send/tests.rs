//! The send's routing, receipts and follow-up against a runner that keeps Broca's
//! rules: a plan names this module as a sender, a head's entry grants `idle_start`
//! and `interrupt`, a worker's grants neither, and a list without `idle_start`
//! waits for a running turn until it expires.

use super::*;
use occipital_app_reader::source::ReadError;

mod account_waits_v2;
mod antigravity_steer_1223;
mod capacity_refusal_1125b;
mod capacity_wait;
mod delivered_broca_1225;
mod delivery_wave3;
mod host_refused_0858;
mod host_unavailable_1116;
mod immediate_turn_receipt_1217;
mod mode_samples;
mod promote_1116;
mod promote_broca_1224;
mod promote_queued_1116;
mod promote_samples;
pub(crate) mod prompt;
mod queued_turn_receipt_1216;
mod restart_resume_1201;
mod resume_reply_thalamus;
mod run_media_limit_thalamus;
mod run_stopped_1127;
mod runner_restart;
mod send_awaits_1213;
mod step_liveness_1126;
mod stop_all_samples;
mod structured_output_pi_1120;
mod take_back;
use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Head,
    Worker,
}

struct FakeRunner {
    kind: Kind,
    /// Whether the session's frozen plan names this module at all.
    named: AtomicBool,
    sender: Mutex<Option<Value>>,
    head_sender: AtomicBool,
    /// Broca validates a new run's model before checking sender permissions.
    require_model: AtomicBool,
    running: AtomicBool,
    run_id: Mutex<String>,
    retractable: AtomicBool,
    /// A retract racing with a boundary: reply and resulting durable send state.
    retract_race: Mutex<Option<(Result<Value, RunnerError>, String)>>,
    /// Whether a steer joins the running turn at once, instead of waiting.
    lands: AtomicBool,
    unreachable: AtomicBool,
    /// What is known of the agent's Sleep; `Err` while nobody can be asked.
    sleep: Mutex<Result<Option<crate::app_reader::sleep::Sleep>, ()>>,
    /// When the person wrote, as the runner's owner was told, and how many of the
    /// next calls that say so get no answer.
    wrote: Mutex<Vec<i64>>,
    deaf: std::sync::atomic::AtomicUsize,
    lose_next_send_reply: AtomicBool,
    /// How many more calls of each method never answer.
    stalls: Mutex<HashMap<&'static str, usize>>,
    calls: Mutex<Vec<(String, Value)>>,
    sends: Mutex<HashMap<String, (Value, String)>>,
    scripted: Mutex<VecDeque<Result<Value, RunnerError>>>,
    captured: Mutex<HashMap<&'static str, Value>>,
}

impl FakeRunner {
    fn new(kind: Kind) -> Arc<Self> {
        Arc::new(Self {
            kind,
            named: AtomicBool::new(true),
            sender: Mutex::default(),
            head_sender: AtomicBool::new(false),
            require_model: AtomicBool::new(false),
            running: AtomicBool::new(true),
            run_id: Mutex::new("r1".into()),
            retractable: AtomicBool::new(true),
            retract_race: Mutex::default(),
            lands: AtomicBool::new(false),
            unreachable: AtomicBool::new(false),
            sleep: Mutex::new(Ok(None)),
            wrote: Mutex::default(),
            deaf: Default::default(),
            lose_next_send_reply: AtomicBool::new(false),
            stalls: Mutex::default(),
            calls: Mutex::default(),
            sends: Mutex::default(),
            scripted: Mutex::default(),
            captured: Mutex::default(),
        })
    }

    fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().unwrap().clone()
    }

    /// Bodies the runner recorded: sends it accepted, not ones it refused.
    fn written(&self) -> Vec<Value> {
        self.sends
            .lock()
            .unwrap()
            .values()
            .map(|(body, _)| body.clone())
            .collect()
    }

    /// The run ended before any step took the held steers: each expires.
    fn end_run(&self) {
        self.running.store(false, Ordering::SeqCst);
        for (_, state) in self.sends.lock().unwrap().values_mut() {
            if state == "pending" {
                *state = "expired".into();
            }
        }
    }

    fn refuse(code: &str, field: Option<&str>) -> Result<Value, RunnerError> {
        Err(RunnerError::Refused {
            code: code.into(),
            message: format!("refused {code}"),
            detail: field.map(|field| json!({"field": field})),
        })
    }

    /// `session.send_status`: the send's durable fate, read without acting.
    fn status(&self, params: &Value) -> Result<Value, RunnerError> {
        let sends = self.sends.lock().unwrap();
        let Some((_, state)) = sends.get(params["send_id"].as_str().unwrap()) else {
            return Self::refuse("unknown_send", None);
        };
        // As a re-send of a withdrawn send would be answered.
        if state == "retracted" {
            return Self::refuse("send_retracted", None);
        }
        Ok(match state.as_str() {
            "delivered" => {
                json!({"state": "active", "run_id": "r1", "delivered": {"as": "step", "ref": "row-1"}})
            }
            // Handed on, but the runner can't confirm it ran.
            "unconfirmed" => json!({"state": "finished", "delivered": {"as": "unknown"}}),
            state => json!({"state": state, "submission_id": "sub-1"}),
        })
    }

    fn set_state(&self, send_id: &Value, state: &str) {
        self.sends
            .lock()
            .unwrap()
            .get_mut(send_id.as_str().unwrap())
            .unwrap()
            .1 = state.into();
    }

    fn retract(&self, params: &Value) -> Result<Value, RunnerError> {
        assert_eq!(params, &json!({"submission_id": "sub-1"}));
        let (reply, state) = self
            .retract_race
            .lock()
            .unwrap()
            .take()
            .unwrap_or((Ok(json!("retracted")), "retracted".into()));
        for (_, pending) in self.sends.lock().unwrap().values_mut() {
            if pending == "pending" {
                *pending = state.clone();
            }
        }
        reply
    }

    fn send(&self, body: &Value) -> Result<Value, RunnerError> {
        let delivery = &body["delivery"];
        let starts = delivery
            .as_array()
            .is_some_and(|modes| modes.iter().any(|mode| mode == "idle_start"));
        if self.require_model.load(Ordering::SeqCst) && starts && body.get("model").is_none() {
            return Err(RunnerError::Refused {
                code: "invalid_params".into(),
                message: "model is required unless a joining delivery can inherit it from an existing episode".into(),
                detail: Some(json!({"field": "model"})),
            });
        }
        if !self.named.load(Ordering::SeqCst) {
            return Self::refuse("scope_owner_mismatch", None);
        }
        if self.kind == Kind::Worker && (starts || delivery == "interrupt") {
            return Self::refuse("invalid_params", Some("delivery"));
        }
        let send_id = body["send_id"].as_str().unwrap().to_owned();
        let mut sends = self.sends.lock().unwrap();
        if let Some((recorded, state)) = sends.get(&send_id) {
            // A retry can carry a later deadline; the runner keeps the first deadline.
            let identity = |body: &Value| {
                let mut fields = body.as_object().unwrap().clone();
                fields.remove("expires_at_ms");
                fields
            };
            if identity(recorded) != identity(body) {
                return Self::refuse("send_id_reuse", Some("delivery"));
            }
            return Ok(match state.as_str() {
                "delivered" => {
                    json!({"state": "active", "run_id": "r1", "delivered": {"as": "step", "ref": "row-1"}})
                }
                state => json!({"state": state, "submission_id": "sub-1"}),
            });
        }
        let steer_only = delivery
            .as_array()
            .is_some_and(|modes| modes == &[json!("steer")]);
        let (state, reply) = if steer_only && !self.lands.load(Ordering::SeqCst) {
            (
                "pending",
                json!({"state": "pending", "submission_id": "sub-1"}),
            )
        } else if steer_only {
            (
                "delivered",
                json!({"state": "active", "run_id": "r1", "delivered": {"as": "step", "ref": "row-1"}}),
            )
        } else {
            ("active", json!({"state": "active", "run_id": "r1"}))
        };
        sends.insert(send_id, (body.clone(), state.into()));
        Ok(reply)
    }
}

struct Target(Arc<FakeRunner>, SessionRef);

#[async_trait]
impl SendTarget for Target {
    async fn account_wait(&self) -> bool {
        self.0
            .captured
            .lock()
            .unwrap()
            .get("role.describe")
            .is_some_and(|reply| {
                reply["result"]["capabilities"]
                    .as_array()
                    .is_some_and(|groups| groups.iter().any(|g| g == "wait_for_account"))
            })
    }

    fn reference(&self) -> &SessionRef {
        &self.1
    }
    async fn sleep(
        &self,
    ) -> Result<Option<crate::app_reader::sleep::Sleep>, occipital_app_reader::source::ReadError>
    {
        let sleep = *self.0.sleep.lock().unwrap();
        sleep.map_err(|()| {
            occipital_app_reader::source::ReadError::new("provider_unavailable", "no answer")
        })
    }
    async fn person_wrote(
        &self,
        written_at: i64,
    ) -> Result<(), occipital_app_reader::source::ReadError> {
        let left = |left: usize| left.checked_sub(1);
        let deaf = &self.0.deaf;
        if deaf
            .try_update(Ordering::SeqCst, Ordering::SeqCst, left)
            .is_ok()
        {
            let code = "provider_unavailable";
            return Err(occipital_app_reader::source::ReadError::new(code, "away"));
        }
        self.0.wrote.lock().unwrap().push(written_at);
        Ok(())
    }
    async fn call(&self, method: &'static str, params: Value) -> Result<Value, RunnerError> {
        self.0
            .calls
            .lock()
            .unwrap()
            .push((method.into(), params.clone()));
        let stall = match self.0.stalls.lock().unwrap().get_mut(method) {
            Some(left) if *left > 0 => {
                *left -= 1;
                true
            }
            _ => false,
        };
        if stall {
            std::future::pending::<()>().await;
        }
        if method == "session.send" {
            if let Some(scripted) = self.0.scripted.lock().unwrap().pop_front() {
                return scripted;
            }
        }
        if self.0.unreachable.load(Ordering::SeqCst) {
            return Err(RunnerError::Unreachable("route lost".into()));
        }
        if let Some(reply) = self.0.captured.lock().unwrap().get(method) {
            return crate::app_reader::broca::runner_result(reply.clone());
        }
        match method {
            "session.head" => {
                let mut head = json!({
                "incarnation": "inc-a", "first_ordinal": 1, "history_version": 1, "updated_at": 1,
                "last_run_state": {"run_id": *self.0.run_id.lock().unwrap(), "state": if self.0.running.load(Ordering::SeqCst) { "active" } else { "completed" }},
                });
                if let Some(sender) = self.0.sender.lock().unwrap().as_ref() {
                    head["sender"] = sender.clone();
                }
                Ok(head)
            }
            "role.describe" => {
                let mut groups = Vec::new();
                if self.0.head_sender.load(Ordering::SeqCst) {
                    groups.push("head_sender".into());
                }
                if self.0.retractable.load(Ordering::SeqCst) {
                    groups.push("retract".into());
                }
                Ok(
                    serde_json::to_value(RoleDescribe::default().with_capabilities(groups))
                        .unwrap(),
                )
            }
            "session.send" => {
                let reply = self.0.send(&params)?;
                if self.0.lose_next_send_reply.swap(false, Ordering::SeqCst) {
                    return Err(RunnerError::Unreachable(
                        "reply lost after acceptance".into(),
                    ));
                }
                Ok(reply)
            }
            "session.send_status" => self.0.status(&params),
            "session.retract" => self.0.retract(&params),
            // A run that nobody recorded.
            "run.status" => FakeRunner::refuse("run_unknown", None),
            other => panic!("the sender called {other}"),
        }
    }
}

struct Targets {
    runner: Arc<FakeRunner>,
    opened: AtomicI64,
}

#[async_trait]
impl SendTargets for Targets {
    async fn open(&self, session: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        match session {
            "missing" => Err(ReadError::new(
                "session_unknown",
                "no session missing on runner broca",
            )),
            "pi-session" => Err(ReadError::new(
                "invalid_provider_reply",
                "session pi-session is not a Broca session",
            )),
            "offline" => Err(ReadError::new(
                "provider_unavailable",
                "entorhinal: connection refused",
            )),
            _ => Ok(Arc::new(Target(
                self.runner.clone(),
                SessionRef {
                    runner: "broca".into(),
                    session: session.into(),
                },
            ))),
        }
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    runner: Arc<FakeRunner>,
    targets: Arc<Targets>,
    receipts: Arc<Receipts>,
    now: Arc<AtomicI64>,
    sender: Arc<Sender>,
}

impl Fixture {
    /// The module restarting: a new sender over the same store and runner. The old
    /// one is dropped, and its follow-up tasks with it.
    fn restart(&mut self) {
        let clock = self.now.clone();
        let restarted = Arc::new(Sender::with_clock(
            self.targets.clone(),
            Some(self.receipts.clone()),
            Arc::new(move || clock.load(Ordering::SeqCst)),
        ));
        drop(std::mem::replace(&mut self.sender, restarted));
    }
}

// Without clientMessageId or send_id, the runner cannot recognize a retry after a lost reply.
#[tokio::test]
async fn an_unkeyed_send_is_refused_before_the_runner() {
    let f = granted_fixture(Kind::Head);
    for _ in 0..2 {
        let reply = f
            .sender
            .send(json!({"session":"s", "text":"hello"}))
            .await
            .unwrap_err();
        assert_eq!(reply.code, "invalid_request");
    }
    assert_eq!(f.targets.opened.load(Ordering::SeqCst), 0);
    assert!(f.runner.calls().is_empty());
}

#[tokio::test]
async fn a_worker_retry_with_a_later_deadline_replays_the_first_send() {
    let f = granted_fixture(Kind::Worker);
    f.runner.lose_next_send_reply.store(true, Ordering::SeqCst);
    let message = message("one", "hello");
    assert_eq!(f.sender.send(message.clone()).await.unwrap()["ok"], false);
    let recorded = f.runner.written();
    assert_eq!(recorded.len(), 1);
    f.now.fetch_add(1000, Ordering::SeqCst);
    let reply = f.sender.send(message).await.unwrap();
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["effectId"], recorded[0]["send_id"]);
    assert_eq!(f.runner.written(), recorded);
}

mod retry_unsent;

const START: i64 = 1_767_225_600_000;

fn fixture(kind: Kind) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::store::tests::shared(&dir.path().join("store.db"));
    let receipts = Receipts::open(store).unwrap();
    let runner = FakeRunner::new(kind);
    let targets = Arc::new(Targets {
        runner: runner.clone(),
        opened: AtomicI64::new(0),
    });
    let now = Arc::new(AtomicI64::new(START));
    let clock = now.clone();
    let sender = Arc::new(Sender::with_clock(
        targets.clone(),
        Some(receipts.clone()),
        Arc::new(move || clock.load(Ordering::SeqCst)),
    ));
    Fixture {
        _dir: dir,
        runner,
        targets,
        receipts,
        now,
        sender,
    }
}

fn message(id: &str, text: &str) -> Value {
    json!({"session": "s", "text": text, "clientMessageId": id})
}

fn granted_fixture(kind: Kind) -> Fixture {
    let f = fixture(kind);
    *f.runner.sender.lock().unwrap() = Some(match kind {
        Kind::Head => json!({"modes": ["steer", "idle_start"], "interrupt": true}),
        Kind::Worker => json!({"modes": ["tool_result", "steer"], "interrupt": false}),
    });
    // Head fixtures have a default model; workers must inherit one by joining.
    f.runner
        .require_model
        .store(kind == Kind::Worker, Ordering::SeqCst);
    f
}

fn call_counts(runner: &FakeRunner) -> (usize, usize, usize) {
    let calls = runner.calls();
    let count = |name| calls.iter().filter(|(method, _)| method == name).count();
    (
        count("session.head"),
        count("session.send"),
        count("role.describe"),
    )
}

/// The runner contract's `session_held_elsewhere` samples (llm-runner 0.8.63,
/// `session-held-elsewhere.json`): a send the runner refuses because the
/// chat's agent moved to another computer reaches the app as Occipital's own
/// `session_held_elsewhere`, naming the new computer when the runner does,
/// and nothing is written. A `holder` that isn't a box id is left out. The
/// sample for an archived agent (llm-runner 0.10.6) names the archive instead.
#[tokio::test]
async fn a_runner_s_held_elsewhere_refusal_names_the_new_computer() {
    let (_, file) = cortexkit_role_llm_runner::vectors::FILES
        .iter()
        .find(|(name, _)| *name == "session-held-elsewhere.json")
        .unwrap();
    let file: Value = serde_json::from_str(file).unwrap();
    let mut cases: Vec<(Value, Option<Value>)> = file["samples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sample| {
            assert_eq!(sample["retryable_here"], false);
            let detail = &sample["error"]["detail"];
            let expected = ["archive", "holder"]
                .into_iter()
                .find(|key| detail[key].is_string())
                .map(|key| {
                    Value::Object(serde_json::Map::from_iter([(
                        key.to_string(),
                        detail[key].clone(),
                    )]))
                });
            (sample["error"].clone(), expected)
        })
        .collect();
    assert_eq!(cases.len(), 3);
    cases.push((
        json!({"code": "session_held_elsewhere", "message": "moved",
            "detail": {"holder": "not a box id"}}),
        None,
    ));
    let f = granted_fixture(Kind::Head);
    for (n, (error, expected)) in cases.into_iter().enumerate() {
        f.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Err(RunnerError::Refused {
                code: error["code"].as_str().unwrap().into(),
                message: error["message"].as_str().unwrap().into(),
                detail: error.get("detail").cloned(),
            }));
        let refused = f
            .sender
            .send(message(&format!("moved-{n}"), "hello"))
            .await
            .unwrap_err();
        assert_eq!(
            refused.code,
            crate::moves::SESSION_HELD_ELSEWHERE,
            "{error}"
        );
        assert_eq!(refused.detail, expected, "{error}");
    }
    assert!(f.runner.written().is_empty());
}

/// A send to a chat whose agent is moving to another computer, or has moved,
/// never reaches the runner here, and one that has moved names its new
/// computer. A send answered before the move keeps its receipt.
#[tokio::test]
async fn a_moving_or_moved_chat_holds_its_sends() {
    use crate::moves::state::{Cut, Cuts, Side, Step};
    let f = granted_fixture(Kind::Head);
    f.sender.send(message("before", "hello")).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let cuts = Arc::new(Cuts::open(dir.path()).unwrap());
    f.sender.set_moves(cuts.clone());
    let mut cut = Cut {
        agent: "agent_0000000000000101".into(),
        side: Some(Side::Source),
        step: Step::Prepared,
        item: None,
        sessions: vec![crate::moves::payload::Session {
            runner: "broca".into(),
            harness: "broca".into(),
            session: "s".into(),
        }],
        holder: None,
        holder_box: None,
        archive: None,
        pending: false,
        at_ms: 1,
    };
    let cut_id = "0".repeat(32);
    cuts.save(&cut_id, &cut).unwrap();
    let sent = call_counts(&f.runner).1;

    let refused = f.sender.send(message("during", "hi")).await.unwrap_err();
    assert_eq!(refused.code, crate::moves::SESSION_MOVING);
    let again = f.sender.send(message("before", "hello")).await.unwrap();
    assert_eq!(again["duplicate"], true);

    // Released without a box id: the refusal names no computer, never the
    // `holder` pseudonym.
    cut.step = Step::Released;
    cut.holder = Some("author-b".into());
    cut.at_ms = 2;
    cuts.save(&cut_id, &cut).unwrap();
    let refused = f.sender.send(message("after", "hi")).await.unwrap_err();
    assert_eq!(refused.code, crate::moves::SESSION_HELD_ELSEWHERE);
    assert_eq!(refused.detail, None);

    // Released with one: the refusal names the new computer by it.
    let holder_box = "0123456789abcdef0123456789abcdef";
    cut.holder_box = Some(holder_box.into());
    cut.at_ms = 3;
    cuts.save(&cut_id, &cut).unwrap();
    let refused = f.sender.send(message("later", "hi")).await.unwrap_err();
    assert_eq!(refused.detail, Some(json!({"holder": holder_box})));
    assert_eq!(call_counts(&f.runner).1, sent, "nothing reached the runner");
}

#[tokio::test]
async fn a_granted_worker_steers_even_when_model_validation_precedes_the_grant() {
    let f = granted_fixture(Kind::Worker);
    f.runner.lands.store(true, Ordering::SeqCst);
    let receipt = f
        .sender
        .send(json!({
            "session": "s", "harness": "broca", "clientMessageId": "phone-1", "text": "hello",
            "ambient": {"page": "phone"}
        }))
        .await
        .unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(sends(&f.runner)[0]["delivery"], json!(["steer"]));
    assert_eq!(call_counts(&f.runner), (1, 1, 0));
}

#[tokio::test]
async fn a_granted_worker_reuses_the_head_read_and_a_repeat_calls_nothing() {
    let f = granted_fixture(Kind::Worker);
    f.runner.lands.store(true, Ordering::SeqCst);
    let first = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(first["ok"], true);
    assert_eq!(sends(&f.runner)[0]["delivery"], json!(["steer"]));
    assert_eq!(call_counts(&f.runner), (1, 1, 0));
    let before = f.runner.calls();
    let repeat = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(repeat["effectId"], first["effectId"]);
    assert_eq!(repeat["duplicate"], true);
    assert_eq!(f.runner.calls(), before);
    assert_eq!(f.targets.opened.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_granted_idle_worker_is_paused_without_a_send() {
    let f = granted_fixture(Kind::Worker);
    f.runner.running.store(false, Ordering::SeqCst);
    assert_eq!(
        f.sender
            .send(message("w1", "hello"))
            .await
            .unwrap_err()
            .code,
        "task_paused"
    );
    assert_eq!(call_counts(&f.runner), (1, 0, 0));
}

/// A held worker steer is followed across restarts from a row that names no harness,
/// so a worker on another harness is refused before anything is sent or recorded.
#[tokio::test]
async fn a_worker_on_another_harness_is_refused_before_a_send() {
    let f = granted_fixture(Kind::Worker);
    let mut request = message("w1", "hello");
    request["harness"] = json!("opencode2");
    let refusal = f.sender.send(request).await.unwrap_err();
    assert_eq!(refusal.code, "unsupported");
    assert_eq!(call_counts(&f.runner).1, 0, "nothing was sent");
    assert!(f.receipts.get("worker", "w1", START).unwrap().is_none());
}

/// The runner took the message and knows nothing of it afterwards, as Model
/// Runner up to 0.4.285 answered for a message that interrupts a turn. It may
/// have run, so it's listed as unknown and never as undelivered.
#[tokio::test]
async fn a_message_the_runner_took_and_forgot_is_unknown() {
    let f = granted_fixture(Kind::Head);
    let pending = Ok(json!({"state": "pending", "submission_id": "sub-1"}));
    f.runner.scripted.lock().unwrap().push_back(pending);
    let refused = json!({"code": "unknown_send",
        "message": "send_id is not recorded for this caller"});
    let captured = &f.runner.captured;
    captured
        .lock()
        .unwrap()
        .insert("session.send_status", refused);
    let sent = json!({"session": "s", "text": "Stop, do this.", "mode": "interrupt",
        "clientMessageId": "c-1"});
    let sent = f.sender.send(sent).await.unwrap();
    assert_eq!(sent["ok"], true, "{sent}");
    assert!(f.sender.nudge(sent["effectId"].as_str().unwrap()));
    let state = || {
        let (list, _) = f.receipts.queue().list("s").unwrap().unwrap();
        list[0]["state"].clone()
    };
    eventually(|| state() != "queued").await;
    assert_eq!(state(), "unknown");
}

/// The runner never says that it delivered the message, but the message stands
/// in the chat. The read that brings it takes it off the waiting list, and its
/// follower asks no more. One that isn't in the chat goes on waiting.
#[tokio::test(start_paused = true)]
async fn a_message_that_can_be_read_waits_no_more() {
    let f = granted_fixture(Kind::Head);
    let pending = json!({"state": "pending", "submission_id": "sub-1"});
    let status = json!({"result": pending.clone()});
    let captured = &f.runner.captured;
    captured
        .lock()
        .unwrap()
        .insert("session.send_status", status);
    for id in ["c-1", "c-2"] {
        let scripted = Ok(pending.clone());
        f.runner.scripted.lock().unwrap().push_back(scripted);
        f.sender.send(message(id, id)).await.unwrap();
    }
    let listed = async || -> Vec<Value> {
        let mut reply = json!({});
        f.sender.attach_queued(&mut reply, "s").await;
        let sends = reply["queuedSends"].as_array().into_iter().flatten();
        sends.map(|send| send["clientMessageId"].clone()).collect()
    };
    assert_eq!(listed().await, ["c-1", "c-2"]);
    f.sender.can_be_read("s", vec!["c-1".into()]).await;
    assert_eq!(listed().await, ["c-2"]);

    let asked = || -> Vec<Value> {
        let calls = f.runner.calls().into_iter();
        let calls = calls.filter(|(method, _)| method == "session.send_status");
        calls.map(|(_, params)| params["send_id"].clone()).collect()
    };
    tokio::time::sleep(Duration::from_secs(90)).await;
    let some = asked().len();
    tokio::time::sleep(Duration::from_secs(90)).await;
    let last: std::collections::HashSet<String> =
        asked()[some..].iter().map(ToString::to_string).collect();
    assert_eq!(last.len(), 1, "{last:?}");
}

#[tokio::test]
async fn granted_interrupts_require_a_head_and_its_interrupt_permission() {
    for kind in [Kind::Head, Kind::Worker] {
        let f = granted_fixture(kind);
        f.runner.sender.lock().unwrap().as_mut().unwrap()["interrupt"] =
            json!(kind == Kind::Worker);
        assert_eq!(
            f.sender
                .send(json!({
                    "session": "s", "text": "stop", "mode": "interrupt", "clientMessageId": "interrupt-1"
                }))
                .await
                .unwrap_err()
                .code,
            "enqueue_not_authorized"
        );
        assert_eq!(call_counts(&f.runner), (1, 0, 0));
    }
}

#[tokio::test]
async fn a_declared_missing_sender_grant_refuses_without_a_send() {
    let f = fixture(Kind::Worker);
    f.runner.head_sender.store(true, Ordering::SeqCst);
    f.runner.require_model.store(true, Ordering::SeqCst);
    assert_eq!(
        f.sender
            .send(message("w1", "hello"))
            .await
            .unwrap_err()
            .code,
        "enqueue_not_authorized"
    );
    assert_eq!(call_counts(&f.runner), (1, 0, 1));
}

#[tokio::test]
async fn an_unknown_grant_keeps_the_trial_path_including_model_first_refusals() {
    let f = fixture(Kind::Worker);
    f.runner.lands.store(true, Ordering::SeqCst);
    f.runner.require_model.store(true, Ordering::SeqCst);
    let refusal = f.sender.send(message("w1", "hello")).await.unwrap_err();
    assert_eq!(refusal.code, "runner_refused");
    assert!(refusal.message.contains("model is required"));
    assert_eq!(call_counts(&f.runner), (1, 1, 1));
    f.runner.require_model.store(false, Ordering::SeqCst);
    let sent = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(sent["ok"], true);
    assert_eq!(
        sends(&f.runner).last().unwrap()["delivery"],
        json!(["steer"])
    );
    assert_eq!(call_counts(&f.runner), (2, 3, 2));
}

fn sends(runner: &FakeRunner) -> Vec<Value> {
    runner
        .calls()
        .into_iter()
        .filter(|(method, _)| method == "session.send")
        .map(|(_, body)| body)
        .collect()
}

/// Wait for a follow-up task, whose store writes run on the blocking pool.
async fn eventually(mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the follow-up never settled");
}

#[tokio::test]
async fn malformed_and_attachment_sends_are_refused_before_anything_is_resolved() {
    let f = fixture(Kind::Head);
    for (params, code) in [
        (json!({"session": "s"}), "invalid_request"),
        (
            json!({"session": "s", "text": "t", "clientMessageId": "bad id"}),
            "invalid_client_message_id",
        ),
        (
            json!({"session": "s", "text": "t", "send_id": "a/b"}),
            "invalid_send_id",
        ),
        (
            json!({"session": "s", "text": "t", "mode": "now"}),
            "invalid_request",
        ),
        // This sender has no upload storage, so no file can be sent.
        (
            json!({"session": "s", "text": "look", "clientMessageId": "m1",
                "parts": [{"type": "file", "mime": "image/png", "filename": "a.png", "attachment_id": "up-1"}]}),
            "provider_unavailable",
        ),
    ] {
        assert_eq!(
            f.sender.send(params.clone()).await.unwrap_err().code,
            code,
            "{params}"
        );
    }
    assert_eq!(f.targets.opened.load(Ordering::SeqCst), 0);
    assert!(f.runner.calls().is_empty());
}

#[tokio::test]
async fn unknown_and_unserved_sessions_are_refused_and_an_unreachable_lookup_is_safe_to_resend() {
    let f = fixture(Kind::Head);
    let missing = f
        .sender
        .send(json!({"session": "missing", "text": "t", "clientMessageId": "m1"}))
        .await
        .unwrap_err();
    assert_eq!(missing.code, "not_found");
    let other = f
        .sender
        .send(json!({"session": "pi-session", "text": "t", "clientMessageId": "m2"}))
        .await
        .unwrap_err();
    assert_eq!(other.code, "provider_unavailable");
    let offline = f
        .sender
        .send(json!({"session": "offline", "text": "t", "clientMessageId": "m3"}))
        .await
        .unwrap();
    assert_eq!(
        (
            offline["ok"].clone(),
            offline["code"].clone(),
            offline["terminal"].clone()
        ),
        (json!(false), json!("not_sent"), json!(false))
    );
    assert!(f.runner.calls().is_empty());
    // Nothing was recorded, so the same id may be sent again once the lookup works.
    assert!(f.receipts.get("offline", "m3", START).unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn account_wait_is_opted_in_only_for_declared_head_sends() {
    for granted in [false, true] {
        for declared in [false, true] {
            let f = if granted {
                granted_fixture(Kind::Head)
            } else {
                fixture(Kind::Head)
            };
            if declared {
                let description =
                    RoleDescribe::default().with_capabilities(vec!["wait_for_account".into()]);
                f.runner
                    .captured
                    .lock()
                    .unwrap()
                    .insert("role.describe", json!({"result":description}));
            }
            for mode in ["queue", "steer", "interrupt"] {
                let mut params = message(mode, "hello");
                params["mode"] = json!(mode);
                let reply = f.sender.send(params).await.unwrap();
                let body = sends(&f.runner).pop().unwrap();
                assert_eq!(body["send_id"], reply["effectId"]);
                assert_eq!(
                    body.get("wait_for_account"),
                    declared.then_some(&Value::Bool(true))
                );
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn account_wait_reaches_a_retry_and_the_queue_shows_the_reset() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    let receipt = f.sender.send(message("q1", "hello")).await.unwrap();
    assert_eq!(receipt["held"], true);
    let pending = json!({"result":{"state":"pending","submission_id":"sub-1","send_awaits":{
        "party":"runner","reason":"account_limit","since_ms":START,"next_ms":START+3600000}}});
    let description = RoleDescribe::default().with_capabilities(vec!["wait_for_account".into()]);
    f.runner.captured.lock().unwrap().extend([
        ("role.describe", json!({"result":description})),
        ("session.send", pending.clone()),
        ("session.send_status", pending),
    ]);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    let body = sends(&f.runner).pop().unwrap();
    assert_eq!(body["wait_for_account"], true);
    assert_eq!(body["send_id"], receipt["effectId"]);
    let (rows, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(rows[0]["state"], "queued");
    assert_eq!(rows[0]["awaits"]["nextMs"], START + 3600000, "{rows}");
    assert!(rows[0].get("held").is_none());
}

#[tokio::test]
async fn head_modes_map_onto_the_plan_granted_deliveries() {
    let f = granted_fixture(Kind::Head);
    for (id, mode, delivery) in [
        ("q", None, json!(["idle_start"])),
        ("q2", Some("queue"), json!(["idle_start"])),
        ("st", Some("steer"), json!(["steer", "idle_start"])),
        ("int", Some("interrupt"), json!("interrupt")),
    ] {
        let mut params = message(id, "hello");
        if let Some(mode) = mode {
            params["mode"] = json!(mode);
        }
        let receipt = f.sender.send(params).await.unwrap();
        assert_eq!(receipt["ok"], true, "{id}");
        assert_eq!(receipt["duplicate"], false);
        let body = sends(&f.runner).pop().unwrap();
        assert_eq!(body["delivery"], delivery, "{id}");
        assert_eq!(body["prompt"], "hello");
        assert_eq!(body["client_message_id"], id);
        assert_eq!(body["send_id"], receipt["effectId"]);
        assert!(
            body.get("expires_at_ms").is_none(),
            "a head send never expires"
        );
    }
    assert_eq!(call_counts(&f.runner), (4, 4, 0));
    assert_eq!(f.runner.written().len(), 4);
}

#[tokio::test]
async fn a_worker_takes_only_a_steer_into_its_running_turn_with_a_backstop_expiry() {
    let f = fixture(Kind::Worker);
    let receipt = f
        .sender
        .send(message("w1", "also check the logs"))
        .await
        .unwrap();
    assert_eq!(receipt["ok"], true);
    let calls = f.runner.calls();
    let methods: Vec<_> = calls.iter().map(|(method, _)| method.as_str()).collect();
    assert_eq!(
        methods,
        [
            "session.head",
            "role.describe",
            "session.send",
            "session.send"
        ]
    );
    // The head delivery is refused for a worker and writes nothing.
    assert_eq!(calls[2].1["delivery"], json!(["idle_start"]));
    let steer = &calls[3].1;
    assert_eq!(steer["delivery"], json!(["steer"]));
    assert_eq!(steer["expires_at_ms"], START + 30 * 60_000);
    assert_eq!(steer["send_id"], receipt["effectId"]);
    assert_ne!(steer["send_id"], calls[2].1["send_id"]);
    assert_eq!(f.runner.written(), vec![steer.clone()]);
    // An explicit steer is the same delivery; an interrupt stays prefrontal's.
    let steered = f
        .sender
        .send(json!({"session": "s", "text": "t", "clientMessageId": "w2", "mode": "steer"}))
        .await
        .unwrap();
    assert_eq!(steered["ok"], true);
    assert_eq!(
        sends(&f.runner).pop().unwrap()["delivery"],
        json!(["steer"])
    );
    let before = f.runner.written().len();
    let interrupt = f
        .sender
        .send(json!({"session": "s", "text": "t", "clientMessageId": "w3", "mode": "interrupt"}))
        .await
        .unwrap_err();
    assert_eq!(interrupt.code, "enqueue_not_authorized");
    assert!(interrupt.message.contains("invalid_params"));
    assert_eq!(f.runner.written().len(), before);
}

#[tokio::test]
async fn a_worker_without_a_running_turn_is_refused_at_once_and_nothing_is_written() {
    let f = fixture(Kind::Worker);
    f.runner.running.store(false, Ordering::SeqCst);
    let refusal = f.sender.send(message("w1", "hello")).await.unwrap_err();
    assert_eq!(refusal.code, "task_paused");
    assert!(f.runner.written().is_empty());
    let methods: Vec<_> = f
        .runner
        .calls()
        .into_iter()
        .map(|(method, _)| method)
        .collect();
    assert_eq!(methods, ["session.head", "role.describe", "session.send"]);
    // A refusal is not a receipt: the same id may be sent once the worker runs.
    assert!(f.receipts.get("s", "w1", START).unwrap().is_none());
}

/// The messages listed as never delivered because no run took them in time.
fn expired(f: &Fixture) -> Vec<String> {
    let listed = f.receipts.queue().list("s").unwrap();
    let rows = listed.map_or(json!([]), |(rows, _)| rows);
    let rows = rows.as_array().unwrap().iter();
    rows.filter(|row| row["reason"] == "steer_expired")
        .map(|row| row["clientMessageId"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_steer_the_run_never_takes_expires_and_is_listed_unsent() {
    let f = fixture(Kind::Worker);
    let receipt = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(
        f.receipts
            .get("s", "w1", START)
            .unwrap()
            .unwrap()
            .follow_until,
        Some(START + 30 * 60_000)
    );
    // No run step takes the steer before the run ends.
    f.runner.end_run();
    f.now.store(START + 61_000, Ordering::SeqCst);
    eventually(|| expired(&f) == ["w1"]).await;
    let (unsent, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(unsent[0]["state"], "unsent");
    assert_eq!(unsent[0]["effectId"], receipt["effectId"]);
    // The follow-up only asked: no send went out after the steer itself.
    assert_eq!(sends(&f.runner).len(), 2);
    assert!(f
        .runner
        .calls()
        .iter()
        .any(|(method, _)| method == "session.send_status"));
    assert_eq!(f.runner.written().len(), 1);
    // A repeat now answers the final outcome, marked as a duplicate, sending nothing.
    let calls = f.runner.calls().len();
    let repeat = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(repeat["code"], "steer_expired");
    assert_eq!(repeat["duplicate"], true);
    assert_eq!(f.runner.calls().len(), calls);
    assert_eq!(
        f.receipts
            .get("s", "w1", START + 61_000)
            .unwrap()
            .unwrap()
            .follow_until,
        None
    );
}

/// A head send the runner accepted is listed as queued until its message is stored,
/// and one the runner ended undelivered stays listed as unsent, with the reason,
/// so the phone never shows an undelivered message as delivered. Each change is
/// broadcast for the session, so an open chat list shows it. Each listing and each settling is logged.
#[tokio::test(start_paused = true)]
async fn a_head_send_is_listed_until_delivered_or_listed_unsent() {
    let log = crate::test_tracing::Lines::default();
    let _guard = crate::test_tracing::enter(log.clone());
    let f = fixture(Kind::Head);
    let mut changes = f.sender.queue_changes();
    let list = || f.receipts.queue().list("s").unwrap();
    let first = f.sender.send(message("h1", "first")).await.unwrap();
    assert_eq!(first["ok"], true);
    let (queued, truncated) = list().expect("the accepted send is listed");
    assert!(!truncated);
    assert_eq!(
        queued,
        json!([{"clientMessageId":"h1", "effectId": first["effectId"],
            "acceptedAtMs": START, "state":"queued"}])
    );
    assert_eq!(changes.recv().await.unwrap(), "s");
    // Its message is stored: it leaves the list.
    f.runner.set_state(&first["effectId"], "delivered");
    eventually(|| list().is_none()).await;
    assert_eq!(changes.recv().await.unwrap(), "s");
    // The run that would have carried the next one ends without it.
    let second = f.sender.send(message("h2", "second")).await.unwrap();
    assert_eq!(changes.recv().await.unwrap(), "s");
    f.runner.set_state(&second["effectId"], "finished");
    eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
    let (unsent, _) = list().unwrap();
    assert_eq!(unsent[0]["clientMessageId"], "h2");
    assert_eq!(unsent[0]["reason"], "not_sent");
    assert!(unsent[0]["endedAtMs"].is_i64());
    assert_eq!(changes.recv().await.unwrap(), "s");
    // A page reply carries the list.
    let mut reply = json!({"messages": []});
    f.sender.attach_queued(&mut reply, "s").await;
    assert_eq!(reply["queuedSends"], unsent);
    for (message, id, outcome) in [
        ("queued send listed", "h1", ""),
        ("queued send settled", "h1", "outcome=delivered"),
        ("queued send listed", "h2", ""),
        ("queued send settled", "h2", "outcome=unsent:not_sent"),
    ] {
        let line = log
            .find(message, &format!("client_message_id={id:?}"))
            .or_else(|| log.find(message, &format!("client_message_id={id} ")))
            .unwrap_or_else(|| panic!("no {message} line for {id}"));
        assert!(
            line.contains("level=INFO") && line.contains(outcome),
            "{line}"
        );
    }
}

/// A runner's notice that one of this module's sends changed state (its
/// `send_state.v1` event on the message bus) makes that send's follower ask the
/// runner at once instead of at its next timed check. A send nothing here
/// follows is not nudged.
#[tokio::test(start_paused = true)]
async fn a_nudged_send_is_asked_about_at_once() {
    let f = fixture(Kind::Head);
    let receipt = f.sender.send(message("u1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true);
    let statuses = || {
        f.runner
            .calls()
            .iter()
            .filter(|(method, _)| method == "session.send_status")
            .count()
    };
    let settle = || async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    };
    settle().await;
    let before = statuses();
    // Well inside the timed interval, so only the nudge can bring a check.
    tokio::time::advance(FOLLOW_INTERVAL / 5).await;
    settle().await;
    assert_eq!(statuses(), before, "no timed check yet");
    assert!(f.sender.nudge(receipt["effectId"].as_str().unwrap()));
    settle().await;
    assert_eq!(statuses(), before + 1, "asked at once");
    assert!(!f.sender.nudge("app-not-followed-here"));
}

/// While runners' state notices reach this module, a held send's timed checks
/// are only a backstop: the first still comes after `FOLLOW_INTERVAL`, in case a
/// notice arrived before the send was followed, and the rest only every
/// `BACKSTOP_INTERVAL`. Once the notices stop, the check is every
/// `FOLLOW_INTERVAL` again.
#[tokio::test(start_paused = true)]
async fn with_state_notices_live_the_timed_check_is_a_backstop() {
    let f = fixture(Kind::Head);
    f.sender.set_state_notices(true);
    let receipt = f.sender.send(message("b1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true);
    let statuses = || {
        f.runner
            .calls()
            .iter()
            .filter(|(method, _)| method == "session.send_status")
            .count()
    };
    let settle = || async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    };
    settle().await;
    let start = statuses();
    tokio::time::advance(FOLLOW_INTERVAL).await;
    settle().await;
    assert_eq!(
        statuses(),
        start + 1,
        "the first check keeps its short interval"
    );
    tokio::time::advance(FOLLOW_INTERVAL * 3).await;
    settle().await;
    assert_eq!(statuses(), start + 1, "no check before the backstop");
    tokio::time::advance(BACKSTOP_INTERVAL - FOLLOW_INTERVAL * 3).await;
    settle().await;
    assert_eq!(statuses(), start + 2, "the backstop check");
    // The reader is lost: the check after the pending backstop is short again.
    f.sender.set_state_notices(false);
    tokio::time::advance(BACKSTOP_INTERVAL).await;
    settle().await;
    assert_eq!(statuses(), start + 3);
    tokio::time::advance(FOLLOW_INTERVAL).await;
    settle().await;
    assert_eq!(statuses(), start + 4, "every FOLLOW_INTERVAL again");
}

/// A head send the session's owner withdrew before it ran, which
/// `session.send_status` answers by refusing `send_retracted`, is listed unsent
/// as `withdrawn` and no longer followed: its words never reached the agent, so
/// the app may send them again as a new message.
#[tokio::test(start_paused = true)]
async fn a_withdrawn_head_send_is_listed_unsent() {
    let f = fixture(Kind::Head);
    let list = || f.receipts.queue().list("s").unwrap();
    let receipt = f.sender.send(message("r1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true);
    f.now.store(START + 5_000, Ordering::SeqCst);
    f.runner.set_state(&receipt["effectId"], "retracted");
    eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
    let (entries, _) = list().unwrap();
    assert_eq!(entries[0]["reason"], "withdrawn", "{entries:?}");
    let polls = f.runner.calls().len();
    tokio::time::sleep(FOLLOW_INTERVAL * 3).await;
    assert_eq!(f.runner.calls().len(), polls, "the follower stopped");
}

/// A head send the runner handed on but can't confirm (`delivered.as: unknown`)
/// is listed `unknown`, never dropped as delivered: the apps say it may not have
/// arrived. The runner never sends it again, so neither does this module, and
/// its run isn't asked about.
#[tokio::test(start_paused = true)]
async fn a_head_send_the_runner_cant_confirm_is_listed_unknown() {
    let f = fixture(Kind::Head);
    let mut changes = f.sender.queue_changes();
    let list = || f.receipts.queue().list("s").unwrap();
    let receipt = f.sender.send(message("u1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(changes.recv().await.unwrap(), "s");
    f.now.store(START + 5_000, Ordering::SeqCst);
    f.runner.set_state(&receipt["effectId"], "unconfirmed");
    eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unknown")).await;
    assert_eq!(changes.recv().await.unwrap(), "s");
    let (entries, _) = list().unwrap();
    assert_eq!(
        entries,
        json!([{"clientMessageId": "u1", "effectId": receipt["effectId"],
            "acceptedAtMs": START, "state": "unknown", "endedAtMs": START + 5_000}])
    );
    let polls = f.runner.calls().len();
    tokio::time::sleep(FOLLOW_INTERVAL * 3).await;
    let calls = f.runner.calls();
    assert_eq!(calls.len(), polls, "the follower stopped");
    assert_eq!(
        calls
            .iter()
            .filter(|(method, _)| method == "session.send" || method == "run.status")
            .count(),
        1,
        "{calls:?}"
    );
    // Still listed, with the unsent ones.
    assert!(f.receipts.queue().list("s").unwrap().is_some());
}

/// Damage at the end of the chat log left delivery uncertain. Neither the
/// repeated send nor its status is permission to send those words again.
#[tokio::test(start_paused = true)]
async fn repaired_chat_keeps_delivery_unknown() {
    let read = |method: &str| -> Value {
        let path = format!("tests/data/broca-unknown-delivery-v1/{method}.reply.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    for repeated in [false, true] {
        let f = fixture(Kind::Head);
        if repeated {
            f.runner
                .scripted
                .lock()
                .unwrap()
                .push_back(Ok(read("session.send")["result"].clone()));
        }
        {
            let mut replies = f.runner.captured.lock().unwrap();
            for method in ["session.send_status", "run.status"] {
                replies.insert(method, read(method));
            }
        }
        let request = message("u3", "words");
        let mut receipt = f.sender.send(request.clone()).await.unwrap();
        assert_eq!(receipt["duplicate"], false);
        f.now.store(START + 5_000, Ordering::SeqCst);
        let unknown = || {
            f.receipts
                .queue()
                .list("s")
                .unwrap()
                .is_some_and(|(rows, _)| rows[0]["state"] == "unknown")
        };
        eventually(unknown).await;
        receipt["duplicate"] = json!(true);
        assert_eq!(f.sender.send(request.clone()).await.unwrap(), receipt);
        // Even after the runner has forgotten what ran before a restore,
        // the unresolved entry here must prevent another submission.
        f.now.store(START + 31 * 86_400_000, Ordering::SeqCst);
        f.receipts.prune(f.now.load(Ordering::SeqCst)).unwrap();
        let refusal = f.sender.send(request).await.unwrap_err();
        assert_eq!(refusal.code, "runner_refused");
        assert_eq!(
            refusal.detail,
            Some(json!({"class":"final","runnerCode":"outcome_unknown"}))
        );
        tokio::time::sleep(FOLLOW_INTERVAL * 3).await;
        assert!(unknown());
        assert!(f.receipts.followed(10).unwrap().is_empty());
        let calls = f.runner.calls();
        assert_eq!(
            calls
                .iter()
                .filter(|(method, _)| method == "session.send")
                .count(),
            1
        );
        assert!(!calls.iter().any(|(method, _)| method == "run.status"));
    }
}

#[test]
fn thalamus_spending_placement_recordings() {
    for case in ["first-question", "after-a-pause"] {
        let read = |file: &str| -> Value {
            let path = format!("tests/data/thalamus-spending-placement-v1/{case}.{file}.json");
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        // The message arrived. The turn failed, so it is the head, not an
        // undelivered message or the live end frame, that explains why.
        let send: SendReply = serde_json::from_value(read("session-send_status.reply")).unwrap();
        assert!(matches!(head_reply_fate(&send), Fate::Delivered));
        let head: cortexkit_role_llm_runner::read::HeadMeta =
            serde_json::from_value(read("session-head.reply")).unwrap();
        assert!(head.snapshot_consistent());
        let details =
            occipital_app_reader::details::described(&occipital_app_reader::source::Head {
                last_run: head.last_run_state,
                rejected_effort: None,
                last_run_error: head.last_run_error,
                ..Default::default()
            });
        let run = &details["lastRun"];
        assert_eq!(run["state"], "error");
        assert_eq!(run["runId"], read("run-finished.frame")["event"]["run_id"]);
        assert_eq!(run["error"]["providerCode"], "account_selection_final");
        assert_eq!(run["error"]["cause"], "spending_placement_changed");
        for file in ["run-status.reply", "run-result.reply"] {
            let body = read(file);
            assert_eq!(
                refusal_cause(&body["error"]).as_deref(),
                run["error"]["cause"].as_str()
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn broca_spending_placement_recordings() {
    use crate::app_reader::{
        broca::tests::served_samples::Served, chat_list, AppReader, UnwiredResolver,
    };
    let read = |file: &str| -> Value {
        let path = format!("tests/data/broca-spending-placement-v1/{file}.reply.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let f = fixture(Kind::Head);
    let app = Arc::new(AppReader::with_sender(
        Arc::new(UnwiredResolver),
        f.sender.clone(),
    ));
    let mut samples = Served::new("chat-list-spending-placement-v1", app.clone());
    let cause = "spending_placement_changed";
    let code = "account_selection_final";
    let direct = read("placement.session.send");
    let refusal = refused(
        direct["code"].as_str().unwrap(),
        direct["message"].as_str().unwrap(),
        direct.get("detail"),
    );
    let wire = json!({"kind":"moduleError","code":refusal.code,"detail":refusal.detail,"message":refusal.message});
    assert_eq!(
        wire["detail"],
        json!({"class":"final","runnerCode":code,"cause":cause})
    );
    samples.keep_file("direct.json", serde_json::to_vec(&wire).unwrap());
    // The head still describes the preceding successful turn. The queued
    // message's own status names the run whose error explains this refusal.
    {
        let mut replies = f.runner.captured.lock().unwrap();
        replies.insert("session.send_status", read("placement.session.send_status"));
        replies.insert("run.status", read("placement.run.status"));
    }
    f.sender.send(message("q1", "hello")).await.unwrap();
    f.now.store(START + 5_000, Ordering::SeqCst);
    eventually(|| {
        f.receipts
            .queue()
            .list("s")
            .unwrap()
            .is_some_and(|(rows, _)| rows[0]["state"] == "unsent")
    })
    .await;
    let entries = chat_list::waiting(&app, "s").await.unwrap();
    let entry = serde_json::to_value(entries.first().unwrap()).unwrap();
    assert_eq!(entry["state"], "refused");
    assert_eq!(entry["content"]["runnerCode"], code);
    assert_eq!(entry["content"]["cause"], cause);
    assert!(entry["content"].get("retryAfterMs").is_none());
    samples.keep_file("queued.json", serde_json::to_vec(&entry).unwrap());
    let head: cortexkit_role_llm_runner::read::HeadMeta =
        serde_json::from_value(read("resumed.session.head")["result"].clone()).unwrap();
    assert!(head.snapshot_consistent());
    let details = occipital_app_reader::details::described(&occipital_app_reader::source::Head {
        last_run: head.last_run_state,
        rejected_effort: None,
        last_run_error: head.last_run_error,
        ..Default::default()
    });
    let run = &details["lastRun"];
    assert_eq!(run["error"]["providerCode"], code);
    assert_eq!(run["error"]["cause"], cause);
    assert_eq!(run["state"], "error");
    samples.keep_file(
        "resumed.json",
        serde_json::to_vec(&json!({"lastRun":run})).unwrap(),
    );
    samples.check();
}

#[test]
fn spending_placement_changed_is_specific_to_a_final_selection_error() {
    let changed = "spending_placement_changed";
    let detail = json!({"cause":changed,"class":"permanent","routing_code":"account_unservable"});
    assert_eq!(
        runner_refused_detail("account_selection_final", Some(&detail), START),
        json!({"class":"final","runnerCode":"account_selection_final","cause":changed})
    );
    let cause = |code: &str| {
        refusal_cause(&json!({"provider_code":code, "class":"permanent", "cause":changed}))
    };
    assert_eq!(cause("account_selection_final").as_deref(), Some(changed));
    assert_eq!(cause("provider_error"), None);
}

#[tokio::test(start_paused = true)]
async fn missing_workdir_matches_direct_and_queued_sends() {
    let data: Value = serde_json::from_str(
        cortexkit_role_llm_runner::vectors::file("follows-folder.json").unwrap(),
    )
    .unwrap();
    let direct = runner_refused_detail(
        "invalid_params",
        Some(&data["refused_send"]["detail"]),
        START,
    );
    assert_eq!(direct["cause"], "workdir_missing");
    assert_eq!(direct["path"], "/example/orchard-2027");
    for (field, expected) in [("scope", true), ("other", false)] {
        let f = fixture(Kind::Head);
        let mut run = data["run_result"].clone();
        run["error"]["detail"]["field"] = json!(field);
        {
            let mut replies = f.runner.captured.lock().unwrap();
            replies.insert("session.send_status", json!({"result":data["send_status"]}));
            replies.insert("run.status", json!({"result":run}));
        }
        f.sender.send(message("q1", "hello")).await.unwrap();
        f.now.store(START + 5000, Ordering::SeqCst);
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(rows, _)| rows[0]["state"] == "unsent")).await;
        let row = &list().unwrap().0[0];
        assert_eq!(row["reason"], "start_refused");
        assert_eq!(row["runnerCode"], "invalid_params");
        for key in ["cause", "path"] {
            if expected {
                assert_eq!(row[key], direct[key]);
            } else {
                assert!(row.get(key).is_none());
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn queued_harness_refusals() {
    use crate::app_reader::broca::tests::served_samples::Served;
    use crate::app_reader::{chat_list, AppReader, UnwiredResolver};
    let mut samples = None;
    for (name, code) in [
        ("model-unknown", "model_unknown"),
        ("provider-not-signed-in", "provider_not_signed_in"),
        ("off", "provider_error"),
    ] {
        let f = fixture(Kind::Head);
        let off = name == "off";
        let read = |file: String| -> Value {
            serde_json::from_slice(&std::fs::read(format!("tests/data/{file}.json")).unwrap())
                .unwrap()
        };
        let (status, run) = if off {
            let set = "thalamus-message-ends-switched-off-v1/waited";
            (
                read(format!("{set}.session.send_status.reply")),
                read(format!("{set}.run.status.reply")),
            )
        } else {
            let set = "thalamus-model-unavailable-v1.1";
            (
                read(format!("{set}/send-status-{name}")),
                read(format!("{set}/run-status-{name}")),
            )
        };
        {
            let mut replies = f.runner.captured.lock().unwrap();
            replies.insert("session.send_status", json!({"result":status}));
            replies.insert("run.status", json!({"result":run}));
        }
        f.sender.send(message("q1", "hello")).await.unwrap();
        f.now.store(START + 5_000, Ordering::SeqCst);
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(rows, _)| rows[0]["state"] == "unsent")).await;
        let row = &list().unwrap().0[0];
        assert_eq!(row["reason"], status["reason"]);
        assert_eq!(row["runnerCode"], code);
        assert_eq!(row["cause"].as_str(), off.then_some("switched_off"));
        let app = AppReader::with_sender(Arc::new(UnwiredResolver), f.sender.clone());
        let entries = chat_list::waiting(&app, "s").await.unwrap();
        let entry = serde_json::to_value(entries.first().unwrap()).unwrap();
        assert_eq!(entry["state"], "refused");
        assert_eq!(entry["content"]["runnerCode"], code);
        assert_eq!(entry["content"]["reason"], status["reason"]);
        assert_eq!(entry["content"]["cause"], row["cause"]);
        samples
            .get_or_insert_with(|| Served::new("chat-list-queued-refusals-v1", Arc::new(app)))
            .keep_file(&format!("{name}.json"), serde_json::to_vec(&entry).unwrap());
    }
    samples.unwrap().check();
}

/// The person answered the spending card of a waiting message with "Don't allow".
/// It is listed as not delivered with that reason, whether the runner's receipt
/// says it or only the run's error does, also after a restart, and nothing sends
/// it again. A send refused at once for it is final.
#[tokio::test(start_paused = true)]
async fn a_message_whose_cost_was_declined_says_so_and_stays_unsent() {
    use crate::app_reader::broca::tests::chat_list_samples::keep_in;
    use crate::app_reader::{chat_list, AppReader, UnwiredResolver};
    let file = cortexkit_role_llm_runner::vectors::file("on-spend-limit.json").unwrap();
    let recorded: Value = serde_json::from_str(file).unwrap();
    let declined = &recorded["declined_before_a_step"];
    let no = json!({"limit": {"reason": "declined"}});
    for says in ["receipt", "run"] {
        let f = fixture(Kind::Head);
        let mut status = declined["send_status"].clone();
        if says == "run" {
            status.as_object_mut().unwrap().remove("detail");
        }
        {
            let mut replies = f.runner.captured.lock().unwrap();
            replies.insert("session.send_status", json!({ "result": status }));
            replies.insert("run.status", json!({"result": declined["run_result"]}));
        }
        f.sender.send(message("q1", "hello")).await.unwrap();
        f.now.store(START + 5_000, Ordering::SeqCst);
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(rows, _)| rows[0]["state"] == "unsent")).await;
        let app = AppReader::with_sender(Arc::new(UnwiredResolver), f.sender.clone());
        let entries = chat_list::waiting(&app, "s").await.unwrap();
        let entry = serde_json::to_value(entries.first().unwrap()).unwrap();
        assert_eq!(entry["state"], "refused", "{says}");
        assert_eq!(entry["content"]["runnerCode"], "spend_limit_reached");
        assert_eq!(entry["content"]["detail"], no, "{says}");
        assert_eq!(entry["content"].get("retryAfterMs"), None, "{says}");
        keep_in("chat-list-declined-v1", "unsent", &entry);
        let sends = || {
            let calls = f.runner.calls();
            calls.iter().filter(|(op, _)| op == "session.send").count()
        };
        let before = sends();
        tokio::time::sleep(Duration::from_secs(1_200)).await;
        assert_eq!(sends(), before, "{says}");
    }

    // Model Runner's own answer for one that a full limit ended while it waited:
    // nobody said no, so the entry doesn't either.
    let full: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/broca-declined-v1/ended-at-the-limit-while-waiting.reopened.run_result.json"
    )))
    .unwrap();
    let f = fixture(Kind::Head);
    {
        let mut status = declined["send_status"].clone();
        status.as_object_mut().unwrap().remove("detail");
        let mut replies = f.runner.captured.lock().unwrap();
        replies.insert("session.send_status", json!({ "result": status }));
        replies.insert("run.status", json!({ "result": full }));
    }
    f.sender.send(message("q2", "hello")).await.unwrap();
    f.now.store(START + 5_000, Ordering::SeqCst);
    let list = || f.receipts.queue().list("s").unwrap();
    eventually(|| list().is_some_and(|(rows, _)| rows[0]["state"] == "unsent")).await;
    let (rows, _) = list().unwrap();
    assert_eq!(rows[0]["runnerCode"], "spend_limit_reached", "{}", rows[0]);
    assert_ne!(
        rows[0]["detail"]["limit"]["reason"], "declined",
        "{}",
        rows[0]
    );

    let mut detail = recorded["refusal"]["detail"].clone();
    let refusal = refused("spend_limit_reached", "a limit", Some(&detail));
    assert_eq!(refusal.detail.unwrap().get("limit"), None);
    detail["limit"]["reason"] = json!("declined");
    let refusal = refused("spend_limit_reached", "a no", Some(&detail));
    assert_eq!(
        refusal.detail.clone(),
        Some(
            json!({"class": "final", "runnerCode": "spend_limit_reached",
            "limit": {"reason": "declined"}})
        )
    );
    keep_in("chat-list-declined-v1", "refused", &refusal.detail.unwrap());
}

/// Model Runner names a chat's first plan in the answer about the message that
/// created it, in an older and a newer form (`tests/data/broca-send-status-baseline-v1/`).
/// What became of the message reads the same with both.
#[test]
fn the_plan_in_a_first_messages_status_changes_nothing() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/broca-send-status-baseline-v1"
    );
    for name in [
        "planned-before",
        "planned-after",
        "planless-before",
        "planless-after",
    ] {
        let file = std::fs::read(format!("{folder}/{name}.json")).unwrap();
        let answer: Value = serde_json::from_slice(&file).unwrap();
        assert_eq!(head_fate(Ok(&answer)), Fate::Delivered, "{name}");
        assert_eq!(
            steer_fate(Ok(answer.clone()), true),
            Fate::Delivered,
            "{name}"
        );
        assert_eq!(told_of(&Ok(answer)), (true, "active:turn".into()), "{name}");
    }
}

/// A send whose first answer already says the runner can't confirm it is listed
/// `unknown` at once, and not followed.
#[tokio::test(start_paused = true)]
async fn a_send_first_answered_unconfirmed_is_listed_unknown_at_once() {
    for kind in [Kind::Head, Kind::Worker] {
        let f = fixture(kind);
        f.runner.scripted.lock().unwrap().push_back(Ok(
            json!({"state": "finished", "delivered": {"as": "unknown"}}),
        ));
        let receipt = f.sender.send(message("u2", "words")).await.unwrap();
        assert_eq!(receipt["ok"], true, "{kind:?}");
        let (entries, _) = f.receipts.queue().list("s").unwrap().unwrap();
        assert_eq!(entries[0]["state"], "unknown", "{kind:?}");
        assert_eq!(entries[0]["endedAtMs"], START, "{kind:?}");
        tokio::time::sleep(FOLLOW_INTERVAL * 2).await;
        assert!(
            !f.runner
                .calls()
                .iter()
                .any(|(method, _)| method == "session.send_status"),
            "{kind:?}"
        );
        assert!(f.receipts.followed(10).unwrap().is_empty(), "{kind:?}");
    }
}

/// A message sent again after its chat changed the harness or the computer is
/// new to this module. The runner knows it by the app's message id and answers
/// with the first one's delivery. So it has arrived: the app isn't told to wait
/// for it, and this module doesn't ask the runner about it again.
#[tokio::test(start_paused = true)]
async fn a_send_the_runner_already_delivered_has_arrived() {
    for run in ["active", "finished"] {
        let f = fixture(Kind::Head);
        f.runner.scripted.lock().unwrap().push_back(Ok(
            json!({"state": run, "delivered": {"as": "step", "ref": "row-1"}}),
        ));
        let receipt = f.sender.send(message("u2", "words")).await.unwrap();
        assert_eq!(receipt["ok"], true, "{run}: {receipt}");
        assert!(receipt.get("held").is_none(), "{run}: {receipt}");
        assert!(f.receipts.queue().list("s").unwrap().is_none());
        assert!(f.receipts.followed(10).unwrap().is_empty(), "{run}");
    }
}

/// Thalamus's recorded `session.send` and `session.send_status` bodies from Agent
/// Runner, copied unchanged, for a head send in queue mode and one in steer mode.
/// Thalamus's `state` is the run's state, so only `delivered.as` says where the
/// send stands: a first answer with no `delivered` is followed, `unknown` lists the
/// send `unknown` whether the run is `finished` or still `active`, a repeat of the
/// same send answered `unknown` is listed so at once, `pending` stays queued and
/// `turn` leaves the list. The second set's first head answer is `pending` and
/// already names its run, which still says nothing of delivery.
#[tokio::test(start_paused = true)]
async fn thalamus_recorded_send_outcomes_are_listed_by_delivery() {
    for set in [
        "thalamus-send-unknown-1115",
        "thalamus-send-unknown-v2-1116",
    ] {
        send_outcomes_are_listed_by_delivery(set).await;
    }
}

async fn send_outcomes_are_listed_by_delivery(set: &str) {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set);
    let sums = std::fs::read_to_string(data.join("SHA256SUMS")).unwrap();
    // Eight bodies and the README.
    assert_eq!(sums.lines().count(), 9);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let body = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(data.join(name)).unwrap()).unwrap()
    };
    // (first `session.send` reply, later `session.send_status` reply, mode,
    // the list's state once the follower has read the status: none = left it)
    let cases = [
        (
            "01-head-send-reply.json",
            Some("02-head-send-status-unknown.json"),
            "queue",
            Some("unknown"),
        ),
        (
            "03-head-send-resend-same-id.json",
            None,
            "queue",
            Some("unknown"),
        ),
        (
            "04-steer-send-reply.json",
            Some("05-steer-send-status-unknown.json"),
            "steer",
            Some("unknown"),
        ),
        (
            "06-steer-send-resend-same-id.json",
            None,
            "steer",
            Some("unknown"),
        ),
        (
            "01-head-send-reply.json",
            Some("07-head-send-status-pending.json"),
            "queue",
            Some("queued"),
        ),
        (
            "01-head-send-reply.json",
            Some("08-head-send-status-delivered.json"),
            "queue",
            None,
        ),
    ];
    for (first, status, mode, listed) in cases {
        let f = fixture(Kind::Head);
        f.runner.scripted.lock().unwrap().push_back(Ok(body(first)));
        if let Some(status) = status {
            f.runner
                .captured
                .lock()
                .unwrap()
                .insert("session.send_status", json!({"result": body(status)}));
        }
        let mut request = message("t1", "words");
        request["mode"] = json!(mode);
        let receipt = f.sender.send(request).await.unwrap();
        assert_eq!(receipt["ok"], true, "{set}: {first}");
        let state = || {
            f.receipts
                .queue()
                .list("s")
                .unwrap()
                .map(|(entries, _)| entries[0]["state"].as_str().unwrap().to_owned())
        };
        if status.is_some() {
            // The first answer names no delivery, so the send is followed.
            assert_eq!(state().as_deref(), Some("queued"), "{set}: {first}");
            tokio::time::sleep(FOLLOW_INTERVAL * 3).await;
        }
        assert_eq!(state().as_deref(), listed, "{set}: {first} then {status:?}");
    }
}

/// Thalamus's first answers to a send that starts a run, recorded on its
/// OpenCode 2, Pi and Claude Code hosts (`tests/data/thalamus-send-answers-early-1116/`,
/// copied unchanged). It now answers `pending` right after its durable write,
/// already naming the run it committed, and hands the prompt to the host after.
/// That records acceptance only: the send is accepted, listed `queued` and
/// followed, never taken for delivered or for a run already running. The second
/// set's Pi answer names no `submission_id`, as Pi can't retract a send; the send
/// is followed by its own id all the same. The third is a send to an idle agent
/// that the runner hands over only through a delivery list (`idle_start`), which
/// creates the run at hand-over (`thalamus-send-ordered-early-v1-1117/`). Its
/// answer comes before that run exists, so `{"state":"pending"}` names no run at
/// all: it is accepted and followed the same way.
#[tokio::test(start_paused = true)]
async fn an_early_pending_answer_naming_its_run_is_only_accepted() {
    for (set, bodies, names_run) in [
        (
            "thalamus-send-answers-early-1116",
            &[
                "01-opencode2-send-reply.json",
                "02-pi-send-reply.json",
                "03-claude-code-send-reply.json",
            ][..],
            true,
        ),
        (
            "thalamus-send-answers-early-v2-1116",
            &["02-pi-send-reply.json"][..],
            true,
        ),
        (
            "thalamus-send-ordered-early-v1-1117",
            &["pi-after-send-reply.json"][..],
            false,
        ),
    ] {
        early_answers_are_only_accepted(set, bodies, names_run).await;
    }
}

async fn early_answers_are_only_accepted(set: &str, bodies: &[&str], names_run: bool) {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set);
    let sums = std::fs::read_to_string(data.join("SHA256SUMS")).unwrap();
    // The bodies and the README.
    assert_eq!(sums.lines().count(), bodies.len() + 1, "{set}");
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    for name in bodies {
        let first: Value =
            serde_json::from_slice(&std::fs::read(data.join(name)).unwrap()).unwrap();
        assert_eq!(first["state"], "pending", "{name}");
        assert_eq!(first["run_id"].is_string(), names_run, "{name}");
        let f = fixture(Kind::Head);
        f.runner.scripted.lock().unwrap().push_back(Ok(first));
        let receipt = f.sender.send(message("t1", "words")).await.unwrap();
        assert_eq!(receipt["ok"], true, "{name}: {receipt}");
        assert!(receipt.get("code").is_none(), "{name}: {receipt}");
        let entries = f.receipts.queue().list("s").unwrap().unwrap().0;
        assert_eq!(entries[0]["state"], "queued", "{name}: {entries:?}");
        assert_eq!(
            f.receipts.queue().queued_heads(10).unwrap().len(),
            1,
            "{name}"
        );
    }
}

/// Thalamus's recorded bodies for a send Thalamus proved never reached its
/// host, copied unchanged. The first reply is `pending` (in the second set already
/// naming its run), so the send is followed; once the runner reads `not_delivered`
/// the send is listed `unsent` with the runner's reason and the code of the run it
/// was given (`provider_error`, from `run.status`), so the app may send the words
/// again as a new message. A reason no runner writes yet (`withdrawn`) is kept as
/// said. A repeat of the same send, which the runner answers `not_delivered` at
/// once, is refused with that reason as final, so the app sends the words again as
/// a new message.
#[tokio::test(start_paused = true)]
async fn thalamus_recorded_undelivered_sends_are_listed_unsent() {
    for set in [
        "thalamus-send-not-delivered-1116",
        "thalamus-send-not-delivered-v2-1116",
    ] {
        undelivered_sends_are_listed_unsent(set).await;
    }
}

async fn undelivered_sends_are_listed_unsent(set: &str) {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set);
    let sums = std::fs::read_to_string(data.join("SHA256SUMS")).unwrap();
    // Seven bodies and the README.
    assert_eq!(sums.lines().count(), 8);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let body = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(data.join(name)).unwrap()).unwrap()
    };

    let f = fixture(Kind::Head);
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Ok(body("03-send-resend-same-id-not-delivered.json")));
    let receipt = f.sender.send(message("t1", "words")).await.unwrap();
    assert_eq!(
        receipt,
        json!({"ok": false, "effectId": receipt["effectId"], "code": "not_delivered",
            "reason": "handover_failed", "terminal": true}),
    );
    assert!(f.receipts.followed(10).unwrap().is_empty());

    // (later `session.send_status` reply, the reason the list names)
    let cases = [
        (
            "02-send-status-not-delivered-handover-failed.json",
            "handover_failed",
        ),
        ("07-send-status-not-delivered-withdrawn.json", "withdrawn"),
    ];
    for (status, reason) in cases {
        let f = fixture(Kind::Head);
        f.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Ok(body("01-send-reply-pending.json")));
        f.runner.captured.lock().unwrap().insert(
            "run.status",
            json!({"result": body("04-run-status-handover-failed.json")}),
        );
        f.runner
            .captured
            .lock()
            .unwrap()
            .insert("session.send_status", json!({"result": body(status)}));
        let receipt = f.sender.send(message("t1", "words")).await.unwrap();
        assert_eq!(receipt["ok"], true, "{status}");
        let entry = || {
            f.receipts
                .queue()
                .list("s")
                .unwrap()
                .map(|(entries, _)| entries[0].clone())
        };
        // `pending` names no delivery, so the send is followed.
        assert_eq!(entry().unwrap()["state"], "queued", "{status}");
        tokio::time::sleep(FOLLOW_INTERVAL * 3).await;
        let entry = entry().unwrap();
        assert_eq!(entry["state"], "unsent", "{status}: {entry}");
        assert_eq!(entry["reason"], reason, "{entry}");
        assert_eq!(entry["runnerCode"], "provider_error", "{entry}");
        assert!(entry.get("retryAfterMs").is_none(), "{entry}");
        assert!(f.receipts.followed(10).unwrap().is_empty(), "{status}");
    }
}
/// A held worker steer that the runner then can't confirm is listed `unknown`
/// and no longer followed, never taken for delivered.
#[tokio::test(start_paused = true)]
async fn a_held_steer_the_runner_cant_confirm_is_listed_unknown() {
    let f = fixture(Kind::Worker);
    let receipt = f
        .sender
        .send(message("st", "check the logs"))
        .await
        .unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(f.receipts.followed(1).unwrap().len(), 1);
    f.runner.set_state(&receipt["effectId"], "unconfirmed");
    let list = || f.receipts.queue().list("s").unwrap();
    eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unknown")).await;
    assert!(list().unwrap().0[0].get("reason").is_none());
    assert!(f.receipts.followed(1).unwrap().is_empty());
}

/// Broca's recorded bodies for a send queued behind a running turn and refused at
/// its own admission when its turn came (`tests/data/broca-account-wait-1112/`,
/// case 5, copied unchanged): the send reads `finished` with reason `error`, and
/// the run's error carries the contract code. The unsent entry names that code,
/// and for an account wait how long after `endedAtMs` the words may go again as
/// a new send. A final code names no wait. With `OCCIPITAL_WRITE_SAMPLES` set to
/// a folder, the entries are written to the sample set there instead of compared.
#[tokio::test(start_paused = true)]
async fn a_queued_send_refused_for_its_account_lists_the_runs_code() {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-account-wait-1112");
    let recorded = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(data.join(name)).unwrap()).unwrap()
    };
    for (code, sample, wait_ms) in [
        ("account_limit_exhausted", "05-queued-limit", Some(120_000)),
        (
            "account_selection_refused",
            "06-queued-selection",
            Some(30_000),
        ),
        ("account_selection_final", "07-queued-final", None),
    ] {
        let f = fixture(Kind::Head);
        let status = recorded(&format!("5_queued_{code}.new.session_send_status.json"));
        let run_id = status["result"]["run_id"].clone();
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert("session.send_status", status);
            captured.insert(
                "run.status",
                recorded(&format!("5_queued_{code}.new.run_status.json")),
            );
        }
        f.sender.send(message("q1", "queued words")).await.unwrap();
        // Its turn comes five seconds later, so `endedAtMs` reads apart from
        // `acceptedAtMs`.
        f.now.store(START + 5_000, Ordering::SeqCst);
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
        let (entries, _) = list().unwrap();
        let entry = &entries[0];
        assert_eq!(entry["reason"], "error", "{code}");
        assert_eq!(entry["runnerCode"], code, "{code}");
        assert_eq!(entry["retryAfterMs"].as_i64(), wait_ms, "{code}");
        // It asked about the run that ended, once.
        let asked: Vec<Value> = f
            .runner
            .calls()
            .into_iter()
            .filter(|(method, _)| method == "run.status")
            .map(|(_, params)| params)
            .collect();
        assert_eq!(asked, [json!({"run_id": run_id})], "{code}");
        let mut reply = json!({});
        f.sender.attach_queued(&mut reply, "s").await;
        let app = json!({"queuedSends": reply["queuedSends"]});
        let file = format!("{sample}.json");
        if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
            let folder = std::path::PathBuf::from(folder).join("phone-reader-account-wait-v2");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(file), serde_json::to_vec(&app).unwrap()).unwrap();
            continue;
        }
        let published: Value = serde_json::from_slice(
            &std::fs::read(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../occipital-app-reader/test-vectors/phone-reader-account-wait-v2")
                    .join(&file),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(app, published, "{file}");
    }
}

/// Thalamus's recorded `run.status` for a run the model provider refused as
/// too long (`tests/data/thalamus-length-refusal-1116/03-…`, copied unchanged):
/// `error` with `provider_code: context_overflow`, the provider's own code in
/// `provider_detail_code`. A queued send whose turn ended so is listed unsent
/// with `runnerCode: context_overflow` and no wait, since waiting can't make
/// the conversation fit.
#[tokio::test(start_paused = true)]
async fn a_send_whose_turn_the_provider_refused_as_too_long_names_context_overflow() {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-length-refusal-1116");
    let sums = std::fs::read_to_string(data.join("SHA256SUMS")).unwrap();
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let status: Value = serde_json::from_slice(
        &std::fs::read(data.join("03-context-overflow-run-status.json")).unwrap(),
    )
    .unwrap();
    let f = fixture(Kind::Head);
    {
        let mut captured = f.runner.captured.lock().unwrap();
        captured.insert(
            "session.send_status",
            json!({"result": {"state": "finished", "reason": "error",
                "run_id": "run-long", "submission_id": "sub-long"}}),
        );
        captured.insert("run.status", json!({"result": status}));
    }
    f.sender.send(message("long", "words")).await.unwrap();
    let list = || f.receipts.queue().list("s").unwrap();
    eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
    let (entries, _) = list().unwrap();
    let entry = &entries[0];
    assert_eq!(entry["reason"], "error", "{entry}");
    assert_eq!(entry["runnerCode"], "context_overflow", "{entry}");
    assert!(entry.get("retryAfterMs").is_none(), "{entry}");
}

/// A head send the runner held, then couldn't hand to its host or get past
/// routing, reads `not_delivered` (runner contract 0.8.53). That's final for its
/// send id, so the entry is listed unsent with the runner's reason as soon as
/// the follower sees it, not left queued until the 8-day hold runs out. The run
/// the runner allocated for it ended in an error with no model step, so that
/// run's contract code is listed too, with the wait a capacity hold names. A
/// reason added later (`host_unavailable`, 0.8.57, after five minutes with its
/// host down) is final the same way and passes through as named.
#[tokio::test(start_paused = true)]
async fn a_send_the_runner_never_delivers_is_listed_unsent_with_its_reason() {
    for (reason, provider_code, wait_ms) in [
        ("handover_failed", None, None),
        ("routing_refused", Some("concurrency_full"), Some(60_000)),
        ("host_unavailable", None, None),
    ] {
        let f = fixture(Kind::Head);
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert(
                "session.send_status",
                json!({"result": {"state": "not_delivered", "reason": reason,
                    "run_id": "run-nd", "submission_id": "sub-nd"}}),
            );
            let mut error = json!({"class": "transient", "message": "not delivered"});
            if let Some(code) = provider_code {
                error["provider_code"] = json!(code);
                error["resets_at_ms"] = json!(START + 65_000);
            }
            captured.insert(
                "run.status",
                json!({"result": {"run_id": "run-nd", "state": "error", "error": error}}),
            );
        }
        f.sender.send(message("nd", "words")).await.unwrap();
        f.now.store(START + 5_000, Ordering::SeqCst);
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
        let (entries, _) = list().unwrap();
        let entry = &entries[0];
        assert_eq!(entry["reason"], reason, "{entry}");
        assert_eq!(entry["runnerCode"].as_str(), provider_code, "{entry}");
        assert_eq!(entry["retryAfterMs"].as_i64(), wait_ms, "{entry}");
        let asked: Vec<Value> = f
            .runner
            .calls()
            .into_iter()
            .filter(|(method, _)| method == "run.status")
            .map(|(_, params)| params)
            .collect();
        assert_eq!(asked, [json!({"run_id": "run-nd"})], "{reason}");
    }
}

/// A refusal before the first step leaves the words unsent whether the receipt
/// says `finished` with an error or `not_delivered`.
/// Only the run's explicit reset time counts, not a time inside routing detail.
#[tokio::test(start_paused = true)]
async fn refused_before_start_is_unsent_with_either_receipt() {
    for (version, reason) in [("old", "error"), ("new", "routing_refused")] {
        for case in ["busy", "cooldown", "empty", "held"] {
            let f = fixture(Kind::Head);
            f.now.store(1_000_000, Ordering::SeqCst);
            for method in ["session.send_status", "run.status"] {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                    "tests/data/broca-refused-start-v1/{version}/{case}.{method}.json"
                ));
                let answer = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                f.runner.captured.lock().unwrap().insert(method, answer);
            }
            f.sender.send(message("m1", "hello")).await.unwrap();
            let list = || f.receipts.queue().list("s").unwrap();
            eventually(|| list().is_some_and(|(rows, _)| rows[0]["state"] == "unsent")).await;
            let (rows, _) = list().unwrap();
            let row = &rows[0];
            let code = match case {
                "busy" | "cooldown" => "account_selection_refused",
                _ => "account_limit_exhausted",
            };
            assert_eq!(row["reason"], reason, "{version}/{case}: {row}");
            assert_eq!(row["runnerCode"], code, "{version}/{case}: {row}");
            assert_eq!(
                row["retryAfterMs"].as_i64(),
                (case == "busy").then_some(5000),
                "{version}/{case}: {row}"
            );
        }
    }
}

#[test]
fn pool_reset_is_not_a_retry_hint() {
    for (snapshot, shown) in [
        (
            json!({"accounts":7,"resets_at_ms":1798480800000_i64,"limit_window":"seven_day"}),
            json!({"accounts":7,"resetsAtMs":1798480800000_i64,"limitWindow":"seven_day"}),
        ),
        (json!({"accounts":2}), json!({"accounts":2})),
        (json!({"accounts":0}), Value::Null),
        (json!({"accounts":2,"resets_at_ms":500}), Value::Null),
        (json!({"accounts":2,"limit_window":"credit"}), Value::Null),
    ] {
        let details = json!({"pool_reset":snapshot,"retry_after_ms":12,"resets_at_ms":123456});
        let out = runner_refused_detail("account_limit_exhausted", Some(&details), 0);
        assert_eq!(out["poolReset"], shown);
        assert_eq!(out["retryAfterMs"], 12);
    }
}

#[test]
fn spending_unsettled_is_retryable_without_routing_details() {
    let code = "spending_unsettled";
    let detail = json!({"choice":"private-example"});
    assert_eq!(
        runner_refused_detail(code, Some(&detail), 0),
        json!({"class":"transient","runnerCode":code})
    );
}

#[test]
fn spend_check_unavailable_is_retryable() {
    let code = "spend_check_unavailable";
    assert_eq!(
        runner_refused_detail(code, None, 0),
        json!({"class":"transient","runnerCode":code})
    );
}

/// A held worker steer that ends `not_delivered` is unsent, never taken for
/// delivered just because it no longer reads `pending`.
#[tokio::test(start_paused = true)]
async fn a_steer_the_runner_never_delivers_is_listed_unsent() {
    let f = fixture(Kind::Worker);
    let receipt = f
        .sender
        .send(message("st", "check the logs"))
        .await
        .unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(f.receipts.followed(1).unwrap().len(), 1);
    f.runner.captured.lock().unwrap().insert(
        "session.send_status",
        json!({"result": {"state": "not_delivered", "reason": "handover_failed"}}),
    );
    let list = || f.receipts.queue().list("s").unwrap();
    eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
    assert_eq!(list().unwrap().0[0]["reason"], "handover_failed");
    assert!(f.receipts.followed(1).unwrap().is_empty());
}

/// A runner answers `not_delivered` first only to a repeat of a send that
/// already ended undelivered, as when this module's receipts were restored from
/// an older copy. The id stays refused, so the app gets a final receipt naming
/// the reason and sends the words again as a new message; nothing is followed or
/// listed, and its files aren't marked sent.
#[tokio::test(start_paused = true)]
async fn a_send_first_answered_not_delivered_is_final_for_its_id() {
    let f = fixture(Kind::Head);
    f.runner.scripted.lock().unwrap().push_back(Ok(
        json!({"state": "not_delivered", "reason": "routing_refused"}),
    ));
    let receipt = f.sender.send(message("nd", "words")).await.unwrap();
    assert_eq!(receipt["ok"], false, "{receipt}");
    assert_eq!(receipt["code"], "not_delivered");
    assert_eq!(receipt["reason"], "routing_refused");
    assert_eq!(receipt["terminal"], true);
    assert!(f.receipts.queue().list("s").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn pool_reset_survives_a_terminal_send_receipt() {
    let f = fixture(Kind::Head);
    f.runner.scripted.lock().unwrap().push_back(Ok(
        json!({"state":"not_delivered","reason":"routing_refused","run_id":"r1"}),
    ));
    f.runner.captured.lock().unwrap().insert("run.status",json!({"result":{"state":"error","error":{"provider_code":"account_selection_refused","retry_after_secs":120,"pool_reset":{"accounts":3,"resets_at_ms":1900000300000_i64,"limit_window":"seven_day"}}}}));
    let receipt = f.sender.send(message("nd", "words")).await.unwrap();
    assert_eq!(receipt["terminal"], true);
    assert_eq!(receipt["retryAfterMs"], 120000);
    assert_eq!(
        receipt["poolReset"],
        json!({"accounts":3,"resetsAtMs":1900000300000_i64,"limitWindow":"seven_day"})
    );
}

/// Thalamus's not-delivered step 2, every ending's recorded send replies
/// and `run.status`, from `tests/data/thalamus-not-delivered-step2-1116/`:
/// - a prompt proven never forwarded (five endings) is first held (`pending`),
///   then reads `not_delivered`, `handover_failed`: listed unsent with that
///   reason and its run's code, `provider_error`; a repeat of its id is refused
///   as final;
/// - a permanent refusal (five endings) answers `finished` with `delivered.as:
///   unknown` at once and on repeat: listed unknown, never followed or sent
///   again. Its run's error reaches the chat through the head instead.
#[tokio::test(start_paused = true)]
async fn the_step2_endings_list_each_send_as_the_runner_ends_it() {
    use crate::app_reader::broca::tests::not_delivered_step2_1116::{body, ENDINGS};
    let mut never_forwarded = 0;
    for (ending, _) in ENDINGS {
        let file = |surface: &str| body(&format!("{ending}--{surface}.json"));
        let f = fixture(Kind::Head);
        f.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Ok(file("send-first")));
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert(
                "session.send_status",
                json!({"result": file("send-status")}),
            );
            captured.insert("run.status", json!({"result": file("run.status")}));
        }
        let receipt = f.sender.send(message("held", "words")).await.unwrap();
        assert_eq!(receipt["ok"], true, "{ending}: {receipt}");
        let list = || f.receipts.queue().list("s").unwrap();
        let repeat = file("send-repeat");
        if file("send-first")["state"] == "pending" {
            never_forwarded += 1;
            f.now.store(START + 5_000, Ordering::SeqCst);
            eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
            let entry = list().unwrap().0[0].clone();
            assert_eq!(entry["reason"], "handover_failed", "{ending}: {entry}");
            assert_eq!(entry["runnerCode"], "provider_error", "{ending}: {entry}");
            assert!(entry.get("retryAfterMs").is_none(), "{ending}: {entry}");
            assert_eq!(repeat["state"], "not_delivered", "{ending}");
            let f = fixture(Kind::Head);
            f.runner.scripted.lock().unwrap().push_back(Ok(repeat));
            let receipt = f.sender.send(message("again", "words")).await.unwrap();
            assert_eq!(receipt["code"], "not_delivered", "{ending}: {receipt}");
            assert_eq!(receipt["reason"], "handover_failed", "{ending}");
            assert_eq!(receipt["terminal"], true, "{ending}");
        } else {
            let entry = list().unwrap().0[0].clone();
            assert_eq!(entry["state"], "unknown", "{ending}: {entry}");
            assert!(f.receipts.followed(10).unwrap().is_empty(), "{ending}");
            assert_eq!(repeat, file("send-first"), "{ending}");
            assert_eq!(file("send-status"), repeat, "{ending}");
        }
    }
    assert_eq!(never_forwarded, 5);
}

/// Broca's `run.status` bodies before and after a run's error gains
/// `account_continue` (routing's answer when it wouldn't move the run to another
/// account), from `tests/data/broca-account-move-1112-r2/`, copied unchanged. The
/// queued-send follower is the one path that reads a run's error, and it reads
/// only the contract's members. Each lists the same code. The wait is the time
/// until the account's reset, except where routing named a hold time: there
/// Broca also sets `retry_after_secs` to it, and that comes first. `run.result`
/// is never read.
#[tokio::test(start_paused = true)]
async fn a_run_error_with_account_continue_lists_as_before() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let moved = manifest.join("tests/data/broca-account-move-1112-r2");
    let sums = std::fs::read_to_string(moved.join("SHA256SUMS")).unwrap();
    // The eight bodies and the README.
    assert_eq!(sums.lines().count(), 9);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(moved.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let status: Value = serde_json::from_slice(
        &std::fs::read(manifest.join(
            "tests/data/broca-account-wait-1112/5_queued_account_limit_exhausted.new.session_send_status.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let until_reset = 1_900_000_000_000_i64 - START;
    for (side, wait) in [
        ("before", until_reset),
        ("after-hold-with-until", 3_600_000),
        ("after-hold-without-until", until_reset),
        ("after-refusal", until_reset),
    ] {
        let body: Value = serde_json::from_slice(
            &std::fs::read(moved.join(format!("{side}.run.status.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(
            body["error"].get("account_continue").is_some(),
            side != "before",
            "{side}"
        );
        let f = fixture(Kind::Head);
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert("session.send_status", status.clone());
            captured.insert("run.status", json!({"result": body}));
        }
        f.sender.send(message("q1", "queued words")).await.unwrap();
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
        let entry = list().unwrap().0[0].clone();
        assert_eq!(entry["runnerCode"], "account_limit_exhausted", "{side}");
        assert_eq!(entry["retryAfterMs"], wait, "{side}");
    }
}

/// Broca's `run.status` body for a ChatGPT usage-limit refusal, before and after
/// its error gains `limit_window: "seven_day"` read from the response's quota
/// headers, from `tests/data/broca-chatgpt-limit-window-1112/`, copied
/// unchanged. The queued-send follower, the one path that reads a run's error,
/// never reads the window: both list the same code and wait until the
/// account's reset. `run.result` and the account report Broca sends routing
/// (`route.account_observe`) are never read here.
#[tokio::test(start_paused = true)]
async fn a_run_error_with_a_chatgpt_limit_window_lists_as_before() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let samples = manifest.join("tests/data/broca-chatgpt-limit-window-1112");
    let sums = std::fs::read_to_string(samples.join("SHA256SUMS")).unwrap();
    // The six bodies and the README.
    assert_eq!(sums.lines().count(), 7);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(samples.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let status: Value = serde_json::from_slice(
        &std::fs::read(manifest.join(
            "tests/data/broca-account-wait-1112/5_queued_account_limit_exhausted.new.session_send_status.json",
        ))
        .unwrap(),
    )
    .unwrap();
    for side in ["before", "after"] {
        let body: Value = serde_json::from_slice(
            &std::fs::read(samples.join(format!("{side}.run.status.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(
            body["error"].get("limit_window").is_some(),
            side == "after",
            "{side}"
        );
        let f = fixture(Kind::Head);
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert("session.send_status", status.clone());
            captured.insert("run.status", json!({"result": body}));
        }
        f.sender.send(message("q1", "queued words")).await.unwrap();
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
        let entry = list().unwrap().0[0].clone();
        assert_eq!(entry["runnerCode"], "account_limit_exhausted", "{side}");
        assert_eq!(
            entry["retryAfterMs"],
            1_790_021_043_000_i64 - START,
            "{side}"
        );
    }
}

/// Broca's `run.status` body for a run Anthropic refused because signed
/// thinking was changed, before and after its error gains
/// `cause: "signed_reasoning_rejected"`, from
/// `tests/data/broca-signed-reasoning-cause-1112/`, copied unchanged. The
/// queued-send follower never reads the member: both list the same unsent
/// entry. The follower passes on only the provider codes the llm-runner crate
/// lists (`errors::provider_codes::CODES`), and `request_invalid` isn't one, so
/// neither entry carries a `runnerCode`, and neither a wait.
#[tokio::test(start_paused = true)]
async fn a_run_error_with_a_signed_reasoning_cause_lists_as_before() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let samples = manifest.join("tests/data/broca-signed-reasoning-cause-1112");
    let status: Value = serde_json::from_slice(
        &std::fs::read(manifest.join(
            "tests/data/broca-account-wait-1112/5_queued_account_limit_exhausted.new.session_send_status.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let mut listed = Vec::new();
    for side in ["before", "after"] {
        let body: Value = serde_json::from_slice(
            &std::fs::read(samples.join(format!("{side}.run.status.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(
            body["result"]["error"].get("cause").is_some(),
            side == "after",
            "{side}"
        );
        let f = fixture(Kind::Head);
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert("session.send_status", status.clone());
            captured.insert("run.status", body);
        }
        f.sender.send(message("q1", "queued words")).await.unwrap();
        let list = || f.receipts.queue().list("s").unwrap();
        eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
        let entry = list().unwrap().0[0].clone();
        assert_eq!(entry["reason"], "error", "{side}: {entry}");
        assert!(entry.get("runnerCode").is_none(), "{side}: {entry}");
        assert!(entry.get("retryAfterMs").is_none(), "{side}: {entry}");
        listed.push(entry);
    }
    assert_eq!(listed[0], listed[1]);
}

#[tokio::test(start_paused = true)]
async fn a_steer_a_step_takes_is_settled() {
    let f = fixture(Kind::Worker);
    f.sender.send(message("w1", "hello")).await.unwrap();
    // The next step boundary renders it.
    for (_, state) in f.runner.sends.lock().unwrap().values_mut() {
        *state = "delivered".into();
    }
    eventually(|| {
        f.receipts
            .get("s", "w1", START)
            .unwrap()
            .unwrap()
            .follow_until
            .is_none()
    })
    .await;
    let repeat = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(
        (repeat["ok"].clone(), repeat["duplicate"].clone()),
        (json!(true), json!(true))
    );
    // A steer that lands at once is never followed.
    f.runner.lands.store(true, Ordering::SeqCst);
    f.sender.send(message("w2", "now")).await.unwrap();
    assert_eq!(
        f.receipts
            .get("s", "w2", START)
            .unwrap()
            .unwrap()
            .follow_until,
        None
    );
}

#[tokio::test]
async fn a_repeat_within_48_hours_answers_the_first_receipt_and_never_reaches_the_runner() {
    let f = fixture(Kind::Head);
    let first = f.sender.send(message("m1", "hello")).await.unwrap();
    let calls = f.runner.calls().len();
    f.now.store(
        START + super::super::send_store::RETENTION_MS,
        Ordering::SeqCst,
    );
    let repeat = f.sender.send(message("m1", "hello")).await.unwrap();
    let mut expected = first.clone();
    expected["duplicate"] = json!(true);
    assert_eq!(repeat, expected);
    // The same id for other text, or in another mode, is a conflict.
    let changed = f.sender.send(message("m1", "changed")).await.unwrap_err();
    assert_eq!(
        (changed.code, changed.message.as_str()),
        (
            "client_message_id_conflict",
            "clientMessageId was already used for different text or attachments"
        )
    );
    let mut steer = message("m1", "hello");
    steer["mode"] = json!("steer");
    assert_eq!(
        f.sender.send(steer).await.unwrap_err().code,
        "client_message_id_conflict"
    );
    // The same id in another session is another message.
    let elsewhere = f
        .sender
        .send(json!({"session": "s2", "text": "hello", "clientMessageId": "m1"}))
        .await
        .unwrap();
    assert_eq!(elsewhere["duplicate"], false);
    assert_ne!(elsewhere["effectId"], first["effectId"]);
    assert_eq!(f.runner.calls().len(), calls + 3);
    assert_eq!(f.targets.opened.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn after_48_hours_the_id_is_sent_again_under_the_same_runner_key() {
    let f = fixture(Kind::Head);
    let first = f.sender.send(message("m1", "hello")).await.unwrap();
    f.now.store(
        START + super::super::send_store::RETENTION_MS + 1,
        Ordering::SeqCst,
    );
    let again = f.sender.send(message("m1", "hello")).await.unwrap();
    // A new send as far as the receipts know, but the runner key is the same, so
    // the runner answers its existing state instead of delivering twice.
    assert_eq!(again["duplicate"], false);
    assert_eq!(again["effectId"], first["effectId"]);
    assert_eq!(sends(&f.runner).len(), 2);
    assert_eq!(f.runner.written().len(), 1);
    // Different text past retention reaches the runner, which refuses the reused key.
    f.now.store(
        START + 2 * super::super::send_store::RETENTION_MS + 2,
        Ordering::SeqCst,
    );
    let changed = f.sender.send(message("m1", "changed")).await.unwrap_err();
    assert_eq!(changed.code, "client_message_id_conflict");
    assert_eq!(f.runner.written().len(), 1);
}

#[tokio::test]
async fn pruning_removes_only_receipts_past_retention_in_bounded_chunks() {
    let f = fixture(Kind::Head);
    for index in 0..(super::super::send_store::PRUNE_CHUNK + 2) {
        f.receipts
            .record(
                "s",
                &format!("old-{index}"),
                "d",
                "queue",
                "k",
                &json!({"ok": true}),
                None,
                START,
            )
            .unwrap();
    }
    f.receipts
        .record(
            "s",
            "fresh",
            "d",
            "queue",
            "k",
            &json!({"ok": true}),
            None,
            START + 10,
        )
        .unwrap();
    let now = START + super::super::send_store::RETENTION_MS + 5;
    assert_eq!(
        f.receipts.prune(now).unwrap(),
        super::super::send_store::PRUNE_CHUNK
    );
    assert_eq!(f.receipts.prune(now).unwrap(), 2);
    assert_eq!(f.receipts.prune(now).unwrap(), 0);
    assert!(f.receipts.get("s", "fresh", now).unwrap().is_some());
}

#[tokio::test]
async fn runner_refusals_reach_the_app_by_code_and_nothing_is_recorded() {
    let f = fixture(Kind::Head);
    // A session whose frozen plan predates prefrontal naming this module as a sender.
    f.runner.named.store(false, Ordering::SeqCst);
    let refusal = f.sender.send(message("m1", "hello")).await.unwrap_err();
    assert_eq!(refusal.code, "enqueue_not_authorized");
    assert_eq!(
        refusal.message,
        "the runner answered scope_owner_mismatch: refused scope_owner_mismatch"
    );
    f.runner.named.store(true, Ordering::SeqCst);
    for (scripted, code) in [
        (FakeRunner::refuse("session_unknown", None), "not_found"),
        (
            FakeRunner::refuse("delivery_unsupported", Some("delivery")),
            "unsupported",
        ),
        (
            FakeRunner::refuse("context_ceiling", None),
            "context_ceiling",
        ),
        (
            FakeRunner::refuse("pre_user_unavailable", None),
            "runner_refused",
        ),
    ] {
        f.runner.scripted.lock().unwrap().push_back(scripted);
        assert_eq!(
            f.sender
                .send(message("m1", "hello"))
                .await
                .unwrap_err()
                .code,
            code
        );
    }
    assert!(f.receipts.get("s", "m1", START).unwrap().is_none());
    assert!(f.runner.written().is_empty());
    // `runner_refused` says whether the same send may succeed later, with the runner's
    // own code and any wait it named, so the app resends only a transient refusal.
    for (scripted, detail) in [
        (
            FakeRunner::refuse("pre_user_unavailable", None),
            json!({"class": "final", "runnerCode": "pre_user_unavailable"}),
        ),
        (
            FakeRunner::refuse("transient", None),
            json!({"class": "transient", "runnerCode": "transient"}),
        ),
        // Model Runner's detail for a turn that waits for a sign-in.
        (
            Err(RunnerError::Refused {
                code: "run_paused".into(),
                message: "refused".into(),
                detail: Some(json!({"kind": "run_paused", "run_id": "run-6",
                    "reason": "auth_required"})),
            }),
            json!({"class": "transient", "runnerCode": "run_paused", "cause": "auth_required"}),
        ),
        (
            Err(RunnerError::Refused {
                code: "fetch_unavailable".into(),
                message: "refused".into(),
                detail: Some(json!({"provider": "aft", "retry_after_secs": 1.5})),
            }),
            json!({"class": "transient", "runnerCode": "fetch_unavailable", "retryAfterMs": 1500}),
        ),
    ] {
        f.runner.scripted.lock().unwrap().push_back(scripted);
        let refusal = f.sender.send(message("m1", "hello")).await.unwrap_err();
        assert_eq!(
            (refusal.code, refusal.detail),
            ("runner_refused", Some(detail))
        );
    }
    // A lost route keeps the send to resend, under the key derived from the
    // app's id; a repeat meanwhile is answered from its receipt.
    f.runner.unreachable.store(true, Ordering::SeqCst);
    let lost = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!((&lost["ok"], &lost["held"]), (&json!(true), &json!(true)));
    let repeat = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(repeat["duplicate"], true);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    let written = f.runner.written();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["send_id"], lost["effectId"]);
}

/// Prefrontal's vectors, replayed through the send: the first send's receipt, the
/// repeat's, and the conflict's refusal, byte for byte except the opaque effect id.
#[tokio::test]
async fn cores_idempotency_vectors_replay_through_the_send() {
    let f = fixture(Kind::Head);
    let vector = |name: &str| -> Value {
        serde_json::from_str(match name {
            "first" => include_str!("../../../../occipital-app-reader/test-vectors/phone-message-idempotency-v1/first-enqueue.json"),
            "repeat" => include_str!("../../../../occipital-app-reader/test-vectors/phone-message-idempotency-v1/repeat.json"),
            _ => include_str!("../../../../occipital-app-reader/test-vectors/phone-message-idempotency-v1/conflict.json"),
        })
        .unwrap()
    };
    let normalized = |mut reply: Value| {
        assert!(reply["effectId"].as_str().unwrap().starts_with("app-"));
        reply["effectId"] = json!("<effectId>");
        reply
    };
    for (name, session) in [("first", "phone-target"), ("repeat", "phone-target")] {
        let record = vector(name);
        assert_eq!(record["request"]["session"], session);
        let reply = f.sender.send(record["request"].clone()).await.unwrap();
        assert_eq!(normalized(reply), record["reply"], "{name}");
    }
    let record = vector("conflict");
    let refusal = f.sender.send(record["request"].clone()).await.unwrap_err();
    assert_eq!(
        json!({"code": refusal.code, "message": refusal.message}),
        record["refusal"]
    );
    assert_eq!(sends(&f.runner).len(), 1);
}

#[tokio::test]
async fn concurrent_attempts_for_one_message_send_once() {
    let f = Arc::new(fixture(Kind::Head));
    let attempts: Vec<_> = (0..4)
        .map(|_| {
            let f = f.clone();
            tokio::spawn(async move { f.sender.send(message("m1", "hello")).await.unwrap() })
        })
        .collect();
    let mut duplicates = 0;
    for attempt in attempts {
        duplicates += usize::from(attempt.await.unwrap()["duplicate"] == true);
    }
    assert_eq!(duplicates, 3);
    assert_eq!(sends(&f.runner).len(), 1);
}

fn statuses(runner: &FakeRunner) -> usize {
    runner
        .calls()
        .iter()
        .filter(|(method, _)| method == "session.send_status")
        .count()
}

#[tokio::test(start_paused = true)]
async fn a_worker_steer_survives_sixty_seconds_in_the_same_run_then_lands() {
    let f = fixture(Kind::Worker);
    let receipt = f
        .sender
        .send(message("long-tool", "check the logs"))
        .await
        .unwrap();
    assert_eq!(
        f.receipts.followed(1).unwrap()[0].run_id.as_deref(),
        Some("r1")
    );
    // The tool call lasts ninety seconds with no step boundary to take the steer.
    f.now.store(START + 90_000, Ordering::SeqCst);
    eventually(|| {
        statuses(&f.runner) > 0
            && (f.receipts.followed(1).unwrap().is_empty() || call_counts(&f.runner).0 >= 2)
    })
    .await;
    assert_eq!(
        f.receipts.followed(1).unwrap().len(),
        1,
        "an active run's steer must not expire during a long tool call"
    );
    let (queued, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(queued[0]["state"], "queued");
    f.runner.set_state(&receipt["effectId"], "delivered");
    eventually(|| f.receipts.queue().list("s").unwrap().is_none()).await;
    assert!(f.receipts.followed(1).unwrap().is_empty());
    let repeat = f
        .sender
        .send(message("long-tool", "check the logs"))
        .await
        .unwrap();
    assert_eq!(repeat["ok"], true);
}

#[tokio::test(start_paused = true)]
async fn a_pending_steer_is_retracted_when_its_run_ends_or_is_replaced() {
    for replaced in [false, true] {
        let f = fixture(Kind::Worker);
        let receipt = f.sender.send(message("w1", "hello")).await.unwrap();
        if replaced {
            *f.runner.run_id.lock().unwrap() = "r2".into();
        } else {
            // Broca keeps a steer pending after its run ends, until retracted.
            f.runner.running.store(false, Ordering::SeqCst);
        }
        eventually(|| {
            f.receipts
                .queue()
                .list("s")
                .unwrap()
                .is_some_and(|(rows, _)| rows[0]["reason"] == "run_ended")
        })
        .await;
        let (unsent, _) = f.sender.queued("s").await.unwrap();
        assert_eq!(
            unsent,
            json!([{
                "clientMessageId": "w1", "effectId": receipt["effectId"],
                "acceptedAtMs": START, "state": "unsent", "reason": "run_ended",
                "endedAtMs": START,
            }])
        );
        assert!(f.receipts.followed(1).unwrap().is_empty());
        assert_eq!(
            f.runner
                .calls()
                .iter()
                .filter(|(method, _)| method == "session.retract")
                .count(),
            1
        );
        assert_eq!(f.runner.written().len(), 1);
        let repeat = f.sender.send(message("w1", "hello")).await.unwrap();
        assert_eq!(
            repeat["ok"], true,
            "the accepted receipt's shape is unchanged"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_restart_retracts_a_steer_whose_run_ended_while_the_module_was_down() {
    let mut f = fixture(Kind::Worker);
    let receipt = f.sender.send(message("w1", "hello")).await.unwrap();
    f.restart();
    f.runner.running.store(false, Ordering::SeqCst);
    f.now.store(START + 90_000, Ordering::SeqCst);
    let _background = f.sender.start();
    eventually(|| {
        f.receipts
            .queue()
            .list("s")
            .unwrap()
            .is_some_and(|(rows, _)| rows[0]["reason"] == "run_ended")
    })
    .await;
    let (unsent, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(unsent[0]["state"], "unsent");
    assert_eq!(unsent[0]["effectId"], receipt["effectId"]);
    assert!(f.receipts.followed(1).unwrap().is_empty());
    assert!(f
        .runner
        .calls()
        .iter()
        .any(|(method, _)| method == "session.retract"));
    assert_eq!(f.runner.written().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_retract_that_loses_to_delivery_uses_the_durable_send_status() {
    for reply in ["not_pending", "already_started", "refused"] {
        let f = fixture(Kind::Worker);
        let receipt = f.sender.send(message("w1", "hello")).await.unwrap();
        f.runner.running.store(false, Ordering::SeqCst);
        let answer = if reply == "refused" {
            Err(RunnerError::Refused {
                code: "not_pending".into(),
                message: "already landed".into(),
                detail: None,
            })
        } else {
            Ok(json!(reply))
        };
        *f.runner.retract_race.lock().unwrap() = Some((answer, "delivered".into()));
        eventually(|| f.receipts.queue().list("s").unwrap().is_none()).await;
        assert!(
            statuses(&f.runner) >= 2,
            "retract alone does not prove delivery"
        );
        assert_eq!(
            f.receipts.get("s", "w1", START).unwrap().unwrap().receipt,
            receipt
        );
        assert!(f.receipts.followed(1).unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_not_pending_retract_is_not_delivery_when_status_says_expired() {
    let f = fixture(Kind::Worker);
    f.sender.send(message("w1", "hello")).await.unwrap();
    f.runner.running.store(false, Ordering::SeqCst);
    *f.runner.retract_race.lock().unwrap() = Some((Ok(json!("not_pending")), "expired".into()));
    eventually(|| {
        f.receipts
            .queue()
            .list("s")
            .unwrap()
            .is_some_and(|(rows, _)| rows[0]["reason"] == "steer_expired")
    })
    .await;
    assert_eq!(expired(&f), ["w1"]);
}

#[tokio::test(start_paused = true)]
async fn a_not_pending_retract_preserves_an_undelivered_terminal_status() {
    let f = fixture(Kind::Worker);
    f.sender.send(message("w1", "hello")).await.unwrap();
    f.runner.running.store(false, Ordering::SeqCst);
    *f.runner.retract_race.lock().unwrap() = Some((Ok(json!("not_pending")), "superseded".into()));
    eventually(|| {
        f.receipts
            .queue()
            .list("s")
            .unwrap()
            .is_some_and(|(rows, _)| rows[0]["reason"] == "superseded")
    })
    .await;
    assert!(f.receipts.followed(1).unwrap().is_empty());
}

/// Retract is owner-only, and a worker's owner is prefrontal, not the phone's sender. A
/// runner that refuses the sender's withdraw once refuses it every time, so the
/// follower stops asking and the steer settles at its deadline.
#[tokio::test(start_paused = true)]
async fn an_owner_only_retract_refusal_leaves_the_steer_for_its_deadline() {
    let f = fixture(Kind::Worker);
    f.sender.send(message("w1", "hello")).await.unwrap();
    f.runner.running.store(false, Ordering::SeqCst);
    let refused = Err(RunnerError::Refused {
        code: "scope_owner_mismatch".into(),
        message: "not the owner".into(),
        detail: None,
    });
    // Only the first retract is refused: a follower that asked again would see
    // `retracted` and report `run_ended`, which a real owner-only runner never says.
    *f.runner.retract_race.lock().unwrap() = Some((refused, "pending".into()));
    let count = |name: &str| {
        f.runner
            .calls()
            .iter()
            .filter(|(method, _)| method == name)
            .count()
    };
    let retracts = || count("session.retract");
    // Several follow rounds after the refusal, all before the deadline.
    eventually(|| retracts() == 1 && count("session.send_status") >= 6).await;
    assert_eq!(retracts(), 1);
    let (queued, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(queued[0]["state"], "queued");
    f.now.store(START + 31 * 60_000, Ordering::SeqCst);
    eventually(|| f.receipts.followed(1).unwrap().is_empty()).await;
    assert_eq!(retracts(), 1);
    assert_eq!(expired(&f), ["w1"]);
}

#[tokio::test(start_paused = true)]
async fn a_runner_without_retract_leaves_the_steer_for_backstop_expiry() {
    let f = fixture(Kind::Worker);
    f.runner.retractable.store(false, Ordering::SeqCst);
    f.sender.send(message("w1", "hello")).await.unwrap();
    f.runner.running.store(false, Ordering::SeqCst);
    eventually(|| call_counts(&f.runner).2 >= 2).await;
    assert_eq!(f.receipts.followed(1).unwrap().len(), 1);
    let (queued, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(queued[0]["state"], "queued");
    assert!(!f
        .runner
        .calls()
        .iter()
        .any(|(method, _)| method == "session.retract"));
    f.now.store(START + 31 * 60_000, Ordering::SeqCst);
    eventually(|| f.receipts.followed(1).unwrap().is_empty()).await;
    assert_eq!(expired(&f), ["w1"]);
}

#[tokio::test(start_paused = true)]
async fn a_restart_during_the_follow_still_reports_the_expiry() {
    let mut f = fixture(Kind::Worker);
    let receipt = f.sender.send(message("w1", "hello")).await.unwrap();
    assert_eq!(
        f.receipts
            .get("s", "w1", START)
            .unwrap()
            .unwrap()
            .follow_until,
        Some(START + 30 * 60_000)
    );
    // The module stops ten seconds in, before its follow-up settled the steer.
    f.now.store(START + 10_000, Ordering::SeqCst);
    f.restart();
    let _background = f.sender.start();
    // The run then ends without taking the steer.
    f.runner.end_run();
    f.now.store(START + 61_000, Ordering::SeqCst);
    eventually(|| expired(&f) == ["w1"]).await;
    let (unsent, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(unsent[0]["effectId"], receipt["effectId"]);
    let stored = f.receipts.get("s", "w1", START + 61_000).unwrap().unwrap();
    assert_eq!(stored.follow_until, None);
    assert_eq!(stored.receipt["code"], "steer_expired");
    // Recovery only asked the runner; it never sent again.
    assert_eq!(sends(&f.runner).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_restart_after_the_deadline_settles_each_held_steer_from_send_status() {
    let mut f = fixture(Kind::Worker);
    let mut ids = HashMap::new();
    for id in ["landed", "expired", "never-landed", "unknown"] {
        let receipt = f.sender.send(message(id, id)).await.unwrap();
        ids.insert(id, receipt["effectId"].clone());
    }
    let sent = sends(&f.runner).len();
    f.restart();
    // While the module was down: one steer landed, one expired, one is still
    // listed as pending past its deadline, and one the runner has no record of.
    f.runner.set_state(&ids["landed"], "delivered");
    f.runner.set_state(&ids["expired"], "expired");
    f.runner
        .sends
        .lock()
        .unwrap()
        .remove(ids["unknown"].as_str().unwrap());
    f.now.store(START + 31 * 60_000, Ordering::SeqCst);
    // The runner is unreachable at first: nothing is settled and nothing invented.
    f.runner.unreachable.store(true, Ordering::SeqCst);
    let _background = f.sender.start();
    eventually(|| statuses(&f.runner) >= 4).await;
    assert_eq!(f.receipts.followed(10).unwrap().len(), 4);
    for id in ids.keys() {
        let stored = f.receipts.get("s", id, START).unwrap().unwrap();
        assert_eq!(stored.receipt["ok"], true, "{id}");
    }
    // The next sweep reaches it and settles each one from a single answer.
    f.runner.unreachable.store(false, Ordering::SeqCst);
    eventually(|| f.receipts.followed(10).unwrap().is_empty()).await;
    let receipt = |id: &str| f.receipts.get("s", id, START).unwrap().unwrap().receipt;
    assert_eq!(receipt("landed")["ok"], true);
    assert_eq!(receipt("landed")["effectId"], ids["landed"]);
    for id in ["expired", "never-landed", "unknown"] {
        assert_eq!(receipt(id)["code"], "steer_expired", "{id}");
        assert_eq!(receipt(id)["terminal"], true, "{id}");
    }
    let mut reported = expired(&f);
    reported.sort();
    assert_eq!(reported, ["expired", "never-landed", "unknown"]);
    // Recovery asked with session.send_status only.
    assert_eq!(sends(&f.runner).len(), sent);
    // A repeat answers the settled outcome without reaching the runner.
    let calls = f.runner.calls().len();
    let repeat = f
        .sender
        .send(message("never-landed", "never-landed"))
        .await
        .unwrap();
    assert_eq!(
        (repeat["code"].clone(), repeat["duplicate"].clone()),
        (json!("steer_expired"), json!(true))
    );
    assert_eq!(f.runner.calls().len(), calls);
}

mod samples_0_7 {
    include!("../../../../occipital-app-reader/tests/fixtures/broca_0_7.rs");
}

#[tokio::test]
async fn broca_0_7_heads_and_describes_keep_enqueue_permissions() {
    use crate::app_reader::broca::tests::current_contract;
    use crate::app_reader::{AppReader, UnwiredResolver, SEND};
    for head_file in [
        "session.head.completed.json",
        "session.head.error.fractional.json",
        "session.head.error.missing-delay.json",
    ] {
        for (name, head) in samples_0_7::samples(head_file) {
            let f = fixture(Kind::Head);
            f.runner
                .captured
                .lock()
                .unwrap()
                .insert("session.head", current_contract(head));
            let app = AppReader::with_sender(Arc::new(UnwiredResolver), f.sender.clone());
            let reply = app
                .read(SEND, message("phone-granted", "hello"))
                .await
                .unwrap();
            assert_eq!(reply["ok"], true, "{name}: {reply}");
            assert_eq!(f.runner.written().len(), 1, "{name}");
            assert_eq!(call_counts(&f.runner), (1, 1, 0), "{name}");
        }
    }
    for file in ["role.describe.before.json", "role.describe.after.json"] {
        for (name, describe) in samples_0_7::samples(file) {
            let f = fixture(Kind::Head);
            f.runner
                .captured
                .lock()
                .unwrap()
                .insert("role.describe", current_contract(describe));
            let app = AppReader::with_sender(Arc::new(UnwiredResolver), f.sender.clone());
            let error = app
                .read(SEND, message("phone-refused", "hello"))
                .await
                .unwrap_err();
            assert_eq!(error.code, "enqueue_not_authorized", "{name}");
            assert_eq!(call_counts(&f.runner), (1, 0, 1), "{name}");
            assert!(f.runner.written().is_empty(), "{name}");
        }
    }
}

/// Stop cancels the named run through `run.cancel`, as a sender the plan grants
/// `interrupt`, once the runner declares `run_cancel_by_interrupt`. A repeat gets the first
/// answer without calling the runner again; a run that already ended another way is
/// `not_active`; a runner refusal keeps the send's mapping.
#[tokio::test]
async fn stop_cancels_the_named_run_and_answers_repeats_the_same() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "role.describe",
        json!({"result": {"capabilities": ["run_cancel", "delivery_order", "run_cancel_by_interrupt"]}}),
    );
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.cancel", json!({"result": "ack"}));
    let stop = json!({"session": "s", "runId": "r1", "clientRequestId": "stop-1"});
    let answer = f.sender.stop(stop.clone()).await.unwrap();
    assert_eq!(answer, json!({"state": "stopped", "runId": "r1"}));
    let cancels = |runner: &FakeRunner| {
        runner
            .calls()
            .into_iter()
            .filter(|(method, _)| method == "run.cancel")
            .collect::<Vec<_>>()
    };
    assert_eq!(
        cancels(&f.runner),
        [(
            "run.cancel".to_string(),
            json!({"run_id": "r1", "at": "now", "reason": "person_stopped"})
        )]
    );
    assert_eq!(f.sender.stop(stop).await.unwrap(), answer);
    assert_eq!(cancels(&f.runner).len(), 1, "a repeat calls nothing");

    // Already ended, and not by a cancel.
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.cancel", json!({"result": "not_active"}));
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.status", json!({"result": {"state": "completed"}}));
    let ended = json!({"session": "s", "runId": "r0", "clientRequestId": "stop-2"});
    assert_eq!(
        f.sender.stop(ended).await.unwrap(),
        json!({"state": "not_active", "runId": "r0"})
    );
    // Ended cancelled (a first stop this module no longer remembers): stopped.
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.status", json!({"result": {"state": "cancelled"}}));
    let forgotten = json!({"session": "s", "runId": "r1", "clientRequestId": "stop-3"});
    assert_eq!(f.sender.stop(forgotten).await.unwrap()["state"], "stopped");

    // A grant without `interrupt`: the runner refuses, as it would a send.
    f.runner.captured.lock().unwrap().insert(
        "run.cancel",
        json!({"code": "scope_owner_mismatch", "message": "not the owner"}),
    );
    let refused = json!({"session": "s", "runId": "r2", "clientRequestId": "stop-4"});
    assert_eq!(
        f.sender.stop(refused).await.unwrap_err().code,
        codes::NOT_AUTHORIZED
    );
}

/// A Stop's log line names the runner calls it made and what it answered, so the
/// log alone shows whether `run.cancel` went out, for which run, and how it came
/// back. A repeat answered from the kept first answer is marked `(repeat)`.
#[tokio::test]
async fn stop_logs_its_runner_calls_and_answer() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "role.describe",
        json!({"result": {"capabilities": ["run_cancel", "delivery_order", "run_cancel_by_interrupt"]}}),
    );
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.cancel", json!({"result": "not_active"}));
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.status", json!({"result": {"state": "completed"}}));
    let stop = json!({"session": "s", "runId": "run_old", "clientRequestId": "stop-1"});
    for (correlation, answer) in [
        ("1:1:1", "answer=\"not_active run=run_old\""),
        ("1:1:2", "answer=\"not_active run=run_old (repeat)\""),
    ] {
        let (log, _guard) = crate::app_reader::observe::tests::capture();
        crate::app_reader::observe::request("session.stop", "s", correlation.into(), async {
            f.sender.stop(stop.clone()).await.unwrap();
        })
        .await;
        let text = log.text();
        assert!(text.contains(answer), "{text}");
        if correlation == "1:1:1" {
            assert!(
                text.contains(
                    "remote_calls={\"broca.role.describe\": 1, \"broca.run.cancel\": 1, \"broca.run.status\": 1}"
                ),
                "{text}"
            );
        }
    }
}

/// A send's log line names the mode the app asked for, how it went out and the
/// runner's state, so a trace can tell a steer from a queue from the log alone.
/// A repeat answered from the kept receipt is marked `duplicate`.
#[tokio::test]
async fn a_send_logs_its_mode_route_and_runner_state() {
    let head = fixture(Kind::Head);
    let worker = fixture(Kind::Worker);
    let mut steer = message("m1", "hello");
    steer["mode"] = json!("steer");
    for (correlation, f, answer) in [
        ("1:1:1", &head, "answer=\"mode=steer as=head state=active\""),
        ("1:1:2", &head, "answer=\"mode=steer duplicate\""),
        (
            "1:1:3",
            &worker,
            "answer=\"mode=steer as=worker_steer state=pending\"",
        ),
    ] {
        let (log, _guard) = crate::app_reader::observe::tests::capture();
        crate::app_reader::observe::request(super::super::SEND, "s", correlation.into(), async {
            f.sender.send(steer.clone()).await.unwrap();
        })
        .await;
        let text = log.text();
        assert!(text.contains(answer), "{text}");
    }
}

/// A runner that doesn't declare `run_cancel_by_interrupt` can't be stopped by a sender,
/// so Stop is refused `unsupported` without calling `run.cancel`; a malformed request is
/// refused naming its field.
#[tokio::test]
async fn stop_is_unsupported_without_the_runner_group_and_checks_its_request() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "role.describe",
        json!({"result": {"capabilities": ["run_cancel", "delivery_order"]}}),
    );
    let refusal = f
        .sender
        .stop(json!({"session": "s", "runId": "r1", "clientRequestId": "stop-1"}))
        .await
        .unwrap_err();
    assert_eq!(refusal.code, codes::UNSUPPORTED);
    assert_eq!(refusal.detail, Some(json!({"field": "session.stop"})));
    assert!(f
        .runner
        .calls()
        .iter()
        .all(|(method, _)| method != "run.cancel"));
    for (params, field) in [
        (json!({"session": "s", "clientRequestId": "c"}), "runId"),
        (json!({"session": "s", "runId": "r1"}), "clientRequestId"),
        (
            json!({"session": "s", "runId": "r1", "clientRequestId": "c", "at": "now"}),
            "at",
        ),
    ] {
        let refusal = f.sender.stop(params).await.unwrap_err();
        assert_eq!(refusal.code, "invalid_request");
        assert_eq!(refusal.detail, Some(json!({"field": field})));
    }
}

/// Stop everything calls the runner's `session.stop_all` under the app's request id,
/// naming the run when the app does, and passes the runner's reply on unchanged, item
/// members it doesn't know included. A repeat goes to the runner under the same id,
/// which answers it with its first reply.
#[tokio::test]
async fn stop_all_asks_the_runner_under_the_apps_id_and_passes_its_reply_on() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "role.describe",
        json!({"result": {"capabilities": ["run_cancel", "delivery_order",
            "run_cancel_by_interrupt", "stop_all"]}}),
    );
    let reply = json!({"providers": [
        {"provider": "aft", "outcome": "answered", "items": [
            {"kind": "shell", "id": "bash-1", "label": "cargo test", "outcome": "stopped",
                "future_member": 1}]},
        {"provider": "basal", "outcome": "no_answer"}],
        "runner": {"items": []}});
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("session.stop_all", json!({"result": reply.clone()}));
    let stop = json!({"session": "s", "runId": "r1", "clientRequestId": "stop-all-1"});
    assert_eq!(f.sender.stop_all(stop.clone()).await.unwrap(), reply);
    assert_eq!(f.sender.stop_all(stop).await.unwrap(), reply);
    let anyway = json!({"session": "s", "clientRequestId": "stop-all-2"});
    f.sender.stop_all(anyway).await.unwrap();
    let asked: Vec<_> = f
        .runner
        .calls()
        .into_iter()
        .filter(|(method, _)| method == "session.stop_all")
        .map(|(_, params)| params)
        .collect();
    assert_eq!(
        asked,
        [
            json!({"request_id": "stop-all-1", "run_id": "r1"}),
            json!({"request_id": "stop-all-1", "run_id": "r1"}),
            json!({"request_id": "stop-all-2"}),
        ]
    );

    // A sender without `interrupt`: the runner refuses, as it does Stop.
    f.runner.captured.lock().unwrap().insert(
        "session.stop_all",
        json!({"code": "scope_owner_mismatch", "message": "not the owner"}),
    );
    let refused = json!({"session": "s", "clientRequestId": "stop-all-3"});
    assert_eq!(
        f.sender.stop_all(refused).await.unwrap_err().code,
        codes::NOT_AUTHORIZED
    );
}

/// A runner that doesn't declare `stop_all` is never sent it, which it would refuse;
/// the app is told `unsupported` and can fall back to Stop. A malformed request,
/// including an id the runner couldn't take, is refused naming its field.
#[tokio::test]
async fn stop_all_is_unsupported_without_the_runner_group_and_checks_its_request() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "role.describe",
        json!({"result": {"capabilities": ["run_cancel", "delivery_order",
            "run_cancel_by_interrupt"]}}),
    );
    let refusal = f
        .sender
        .stop_all(json!({"session": "s", "clientRequestId": "stop-all-1"}))
        .await
        .unwrap_err();
    assert_eq!(refusal.code, codes::UNSUPPORTED);
    assert_eq!(refusal.detail, Some(json!({"field": "session.stop_all"})));
    assert!(f
        .runner
        .calls()
        .iter()
        .all(|(method, _)| method != "session.stop_all"));
    for (params, field) in [
        (json!({"session": "s"}), "clientRequestId"),
        (
            json!({"session": "s", "clientRequestId": "x".repeat(129)}),
            "clientRequestId",
        ),
        (
            json!({"session": "s", "clientRequestId": "tab\tin"}),
            "clientRequestId",
        ),
        (
            json!({"session": "s", "clientRequestId": "c", "runId": ""}),
            "runId",
        ),
        (
            json!({"session": "s", "clientRequestId": "c", "at": "now"}),
            "at",
        ),
        (json!({"clientRequestId": "c"}), "session"),
    ] {
        let refusal = f.sender.stop_all(params).await.unwrap_err();
        assert_eq!(refusal.code, "invalid_request");
        assert_eq!(refusal.detail, Some(json!({"field": field})));
    }
}

/// An account wait (the runner contract's `account_selection_refused` and
/// `account_limit_exhausted`) is transient, never final, so the app holds the message
/// rather than showing it failed. Its wait is the relative hint when the runner gives
/// one, whole seconds before the float, else the time left until `resets_at_ms`, never
/// below zero; with neither, no wait is named.
#[test]
fn an_account_wait_is_transient_with_the_wait_the_runner_named() {
    let now = 1_794_400_000_000_i64;
    for (code, detail, expected) in [
        (
            "account_limit_exhausted",
            json!({"routing_code": "limit", "class": "permanent", "retry_after_s": 600,
                "retry_after_secs": 600.0, "provider_code": "account_limit_exhausted",
                "resets_at_ms": now + 3_600_000}),
            json!({"class": "transient", "runnerCode": "account_limit_exhausted", "retryAfterMs": 600_000}),
        ),
        (
            "account_selection_refused",
            json!({"routing_code": "no_account", "class": "transient", "resets_at_ms": now + 90_500}),
            json!({"class": "transient", "runnerCode": "account_selection_refused", "retryAfterMs": 90_500}),
        ),
        (
            "account_selection_refused",
            json!({"routing_code": "no_account", "class": "transient", "resets_at_ms": now - 5_000}),
            json!({"class": "transient", "runnerCode": "account_selection_refused", "retryAfterMs": 0}),
        ),
        (
            "account_limit_exhausted",
            json!({"routing_code": "limit", "class": "transient"}),
            json!({"class": "transient", "runnerCode": "account_limit_exhausted"}),
        ),
        // Routing's capacity hold is a wait too (runner contract 0.8.51).
        (
            "concurrency_full",
            json!({"resets_at_ms": now + 60_000}),
            json!({"class": "transient", "runnerCode": "concurrency_full", "retryAfterMs": 60_000}),
        ),
        // Model Runner's refusal while a chat has no room for another file
        // (`session.upload_begin`, 0.4.244): retryable, with its cause and
        // when the oldest live upload frees room.
        (
            "transient",
            json!({"class": "transient", "cause": "upload_session_full", "retry_after_ms": 2000}),
            json!({"class": "transient", "runnerCode": "transient", "retryAfterMs": 2000,
                "cause": "upload_session_full"}),
        ),
        // A cause that isn't a short code is left out.
        (
            "transient",
            json!({"cause": "Not enough room"}),
            json!({"class": "transient", "runnerCode": "transient"}),
        ),
    ] {
        assert_eq!(
            super::runner_refused_detail(code, Some(&detail), now),
            expected,
            "{detail}"
        );
    }
    // Through the app's mapping: the same refusal reaches the app as `runner_refused`.
    let refusal = super::refused(
        "account_limit_exhausted",
        "the account is at its limit",
        Some(&json!({"routing_code": "limit", "class": "permanent", "retry_after_s": 60})),
    );
    assert_eq!(refusal.code, "runner_refused");
    assert_eq!(refusal.detail.unwrap()["class"], "transient");
}

/// Model Runner's refusals while AI Model Routing doesn't answer
/// (`tests/data/broca-silent-routing-v1/`). They pass in seconds. A version that
/// still gives them a code of its own, which the contract doesn't name, can't
/// say so to the app.
#[test]
fn a_silent_routing_refuses_for_seconds() {
    for reason in ["unreachable", "no_decision_within_budget", "invalid_pick"] {
        for (version, expected) in [
            (
                "before",
                json!({"class": "final", "runnerCode": "routing_unavailable"}),
            ),
            (
                "after",
                json!({"class": "transient", "runnerCode": "account_selection_refused",
                "retryAfterMs": 5_000}),
            ),
        ] {
            let file = format!(
                "tests/data/broca-silent-routing-v1/{version}/routing_unavailable.{reason}.json"
            );
            let body: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            let code = body["code"].as_str().unwrap();
            let told = super::runner_refused_detail(code, Some(&body["detail"]), START);
            assert_eq!(told, expected, "{reason}");
        }
    }
}

/// `phone-reader-account-wait-v1`: each `NN-*.runner.json` is a `session.send` refusal
/// Broca recorded from its real serve path, copied unchanged, and the `NN-*.json` beside
/// it is the refusal the app receives for it. With `OCCIPITAL_WRITE_SAMPLES` set to a
/// folder, the app files are written there instead of compared.
#[test]
fn the_account_wait_samples_are_what_the_send_answers() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors/phone-reader-account-wait-v1");
    for (name, wait_ms) in [
        ("01-limit-retry-and-reset", 120_000),
        ("02-limit-reset-only", 90_000),
        ("03-selection-retry", 30_000),
    ] {
        let runner: Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("{name}.runner.json"))).unwrap(),
        )
        .unwrap();
        let code = runner["code"].as_str().unwrap();
        let refusal = super::refused(
            code,
            runner["message"].as_str().unwrap(),
            runner.get("detail"),
        );
        let wire = json!({"kind": "moduleError", "code": refusal.code,
            "message": refusal.message, "detail": refusal.detail});
        assert_eq!(
            wire["detail"],
            json!({"class": "transient", "runnerCode": code, "retryAfterMs": wait_ms}),
            "{name}"
        );
        let file = format!("{name}.json");
        if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
            let folder = std::path::PathBuf::from(folder).join("phone-reader-account-wait-v1");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(file), serde_json::to_vec(&wire).unwrap()).unwrap();
            continue;
        }
        let published: Value =
            serde_json::from_slice(&std::fs::read(root.join(&file)).unwrap()).unwrap();
        assert_eq!(wire, published, "{file}");
    }
}

/// `phone-reader-account-wait-v2`, the direct refusals: each `NN-*.runner.json` is a
/// `session.send` refusal Broca recorded on runner contract 0.8.41, byte for byte the
/// file in `tests/data/broca-account-wait-1112/`, and the `NN-*.json` beside it is
/// the refusal the app receives. The two account waits are transient with their
/// wait; `account_selection_final` and a routing code Broca doesn't know are final
/// and name no wait, even where the detail carries a hint. With
/// `OCCIPITAL_WRITE_SAMPLES` set to a folder, both files are written there instead.
#[test]
fn the_account_wait_v2_refusals_are_what_the_send_answers() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../occipital-app-reader/test-vectors/phone-reader-account-wait-v2");
    let data = manifest.join("tests/data/broca-account-wait-1112");
    for (name, recorded, detail) in [
        (
            "01-limit-retry-and-reset",
            "1_account_limit_exhausted_retry_and_reset",
            json!({"class": "transient", "runnerCode": "account_limit_exhausted", "retryAfterMs": 120_000}),
        ),
        (
            "02-limit-reset-only",
            "2_account_limit_exhausted_reset_only",
            json!({"class": "transient", "runnerCode": "account_limit_exhausted", "retryAfterMs": 90_000}),
        ),
        (
            "03-selection-retry",
            "3_account_selection_refused_retry",
            json!({"class": "transient", "runnerCode": "account_selection_refused", "retryAfterMs": 30_000}),
        ),
        (
            "04-selection-final",
            "4_account_selection_final_no_hint",
            json!({"class": "final", "runnerCode": "account_selection_final"}),
        ),
        (
            "08-unknown-routing-code-final",
            "7_unknown_code_final",
            json!({"class": "final", "runnerCode": "account_selection_final"}),
        ),
    ] {
        let bytes = std::fs::read(data.join(format!("{recorded}.new.plan.json"))).unwrap();
        let runner: Value = serde_json::from_slice(&bytes).unwrap();
        let refusal = super::refused(
            runner["code"].as_str().unwrap(),
            runner["message"].as_str().unwrap(),
            runner.get("detail"),
        );
        let wire = json!({"kind": "moduleError", "code": refusal.code,
            "message": refusal.message, "detail": refusal.detail});
        assert_eq!(wire["detail"], detail, "{name}");
        let (runner_file, app_file) = (format!("{name}.runner.json"), format!("{name}.json"));
        if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
            let folder = std::path::PathBuf::from(folder).join("phone-reader-account-wait-v2");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(&runner_file), &bytes).unwrap();
            std::fs::write(folder.join(app_file), serde_json::to_vec(&wire).unwrap()).unwrap();
            continue;
        }
        assert_eq!(
            std::fs::read(root.join(&runner_file)).unwrap(),
            bytes,
            "{runner_file}"
        );
        let published: Value =
            serde_json::from_slice(&std::fs::read(root.join(&app_file)).unwrap()).unwrap();
        assert_eq!(wire, published, "{app_file}");
    }
}

/// The refusals in `synthetic-send-answers` are exactly what this mapping answers for
/// those runner refusals.
#[test]
fn runner_refusals_are_mapped_as_written_down() {
    let published = |name: &str| -> Value {
        let path = format!(
            "{}/tests/data/synthetic-send-answers/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let unavailable = "a required plan item could not be fetched";
    for (name, code, message, detail) in [
        (
            "runner-refused-transient.json",
            "fetch_unavailable",
            unavailable,
            json!({"provider": "aft", "reason": "timeout"}),
        ),
        (
            "runner-refused-transient-wait.json",
            "fetch_unavailable",
            unavailable,
            json!({"provider": "aft", "reason": "timeout", "retry_after_secs": 1.5}),
        ),
        (
            "runner-refused-final.json",
            "session_ended",
            "plan_stale",
            Value::Null,
        ),
    ] {
        let detail = (!detail.is_null()).then_some(detail);
        let refusal = super::refused(code, message, detail.as_ref());
        let wire = json!({"kind": "moduleError", "code": refusal.code,
            "message": refusal.message, "detail": refusal.detail});
        assert_eq!(wire, published(name), "{name}");
    }
}

/// The runner has the message, and only the note of it here failed. The app hears
/// what the runner answered, and a repeat reaches the same send.
#[tokio::test]
async fn receipt_and_queue_insert_roll_back_together() {
    let f = granted_fixture(Kind::Head);
    let db = rusqlite::Connection::open(f._dir.path().join("store.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_queue BEFORE INSERT ON harness_app_send_queue BEGIN SELECT RAISE(ABORT,'queue unavailable'); END").unwrap();
    let msg = message("one", "later");
    assert_eq!(f.sender.send(msg.clone()).await.unwrap()["ok"], true);
    assert!(f.receipts.get("s", "one", START).unwrap().is_none());
    db.execute_batch("DROP TRIGGER fail_queue").unwrap();
    assert_eq!(f.sender.send(msg).await.unwrap()["ok"], true);
    assert!(f.receipts.queue().list("s").unwrap().is_some());
    assert_eq!(f.runner.written().len(), 1);
}

#[tokio::test]
async fn worker_settlement_rolls_back_when_dequeue_fails() {
    let f = granted_fixture(Kind::Worker);
    let db = rusqlite::Connection::open(f._dir.path().join("store.db")).unwrap();
    let reply = f.sender.send(message("one", "later")).await.unwrap();
    let id = reply["effectId"].as_str().unwrap();
    db.execute_batch("CREATE TRIGGER fail_dequeue BEFORE DELETE ON harness_app_send_queue BEGIN SELECT RAISE(ABORT,'queue unavailable'); END").unwrap();
    f.runner.set_state(&reply["effectId"], "delivered");
    assert!(f.sender.nudge(id));
    eventually(|| {
        !f.sender
            .following
            .guard()
            .contains_key(&("s".into(), id.into()))
    })
    .await;
    assert!(f
        .receipts
        .get("s", "one", START)
        .unwrap()
        .unwrap()
        .follow_until
        .is_some());
    db.execute_batch("DROP TRIGGER fail_dequeue").unwrap();
    f.sender.recover().await;
    assert!(f.sender.nudge(id));
    eventually(|| f.receipts.queue().list("s").unwrap().is_none()).await;
}

#[tokio::test]
async fn a_finished_head_without_delivery_returns_terminal_failure() {
    let f = granted_fixture(Kind::Head);
    f.runner.scripted.guard().push_back(Ok(
        json!({"state":"finished","reason":"error","run_id":"r1"}),
    ));
    let reply = f.sender.send(message("one", "later")).await.unwrap();
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["terminal"], true);
    assert_eq!(reply["reason"], "error");
}

#[tokio::test]
async fn recovery_reaches_later_head_and_worker_batches() {
    let f = fixture(Kind::Head);
    for i in 0..=RECOVERY_BATCH {
        let id = format!("msg-{i:03}");
        f.receipts
            .queue()
            .queue(&super::super::send_queue::Queued {
                session: "head".into(),
                client_message_id: id.clone(),
                harness: None,
                send_id: format!("head-{id}"),
                accepted_at: START,
                steer_until: None,
            })
            .unwrap();
        f.receipts
            .record(
                "worker",
                &id,
                "digest",
                "queue",
                &format!("worker-{id}"),
                &json!({"ok":true}),
                Some((START + 1000, "run")),
                START,
            )
            .unwrap();
    }
    f.sender.recover().await;
    f.sender.recover().await;
    for role in ["head", "worker"] {
        assert!(
            f.sender.nudge(&format!("{role}-msg-{RECOVERY_BATCH:03}")),
            "{role}"
        );
    }
}

#[tokio::test]
async fn a_moved_worker_without_a_receipt_resumes_from_its_queue_row() {
    let f = fixture(Kind::Worker);
    f.receipts
        .queue()
        .queue(&super::super::send_queue::Queued {
            session: "s".into(),
            client_message_id: "one".into(),
            harness: Some("broca".into()),
            send_id: "worker-send".into(),
            accepted_at: START,
            steer_until: Some(START + 10),
        })
        .unwrap();
    f.runner
        .captured
        .guard()
        .insert("session.send_status", json!({"result":{"state":"expired"}}));
    f.sender.recover().await;
    assert!(f.sender.nudge("worker-send"));
    eventually(|| {
        f.receipts.queue().list("s").unwrap().unwrap().0[0]["reason"] == codes::STEER_EXPIRED
    })
    .await;
    assert!(f.runner.written().is_empty());
}

#[tokio::test]
async fn a_queued_message_can_be_promoted_after_receipt_expiry() {
    let f = granted_fixture(Kind::Head);
    let first = f.sender.send(message("one", "later")).await.unwrap();
    f.now
        .fetch_add(super::super::send_store::RETENTION_MS + 1, Ordering::SeqCst);
    f.runner.captured.guard().extend([
        (
            "role.describe",
            json!({"result":{"capabilities":["send_promote"]}}),
        ),
        ("session.promote", json!({"result":{"outcome":"promoted"}})),
    ]);
    let reply = f
        .sender
        .promote(json!({"session":"s","clientMessageId":"one","clientRequestId":"press"}))
        .await
        .unwrap();
    assert_eq!(reply["outcome"], "promoted");
    assert_eq!(
        f.runner.calls().last().unwrap().1["send_id"],
        first["effectId"]
    );
}

#[tokio::test]
async fn an_unreadable_stop_status_is_not_remembered() {
    let f = fixture(Kind::Head);
    f.runner.captured.guard().extend([
        (
            "role.describe",
            json!({"result":{"capabilities":["run_cancel_by_interrupt"]}}),
        ),
        ("run.cancel", json!({"result":"not_active"})),
        ("run.status", json!({"code":"transient","message":"retry"})),
    ]);
    let press = json!({"session":"s","runId":"r1","clientRequestId":"stop"});
    assert_eq!(
        f.sender.stop(press.clone()).await.unwrap_err().code,
        "provider_unavailable"
    );
    f.runner
        .captured
        .guard()
        .insert("run.status", json!({"result":{"state":"cancelled"}}));
    assert_eq!(f.sender.stop(press).await.unwrap()["state"], "stopped");
}

/// The log has each of the runner's answers for a queued send, since they
/// decide what the person sees of their message.
#[test]
fn each_answer_for_a_queued_send_has_words_for_the_log() {
    let refused = |code: &str| {
        Err(RunnerError::Refused {
            code: code.into(),
            message: "no".into(),
            detail: None,
        })
    };
    let turn = json!({"state": "active", "run_id": "r", "delivered": {"as": "turn", "ref": "r"}});
    for (answer, is_read, words) in [
        (Ok(json!({"state": "pending"})), true, "pending"),
        (Ok(turn), true, "active:turn"),
        (Ok(json!({"words": 1})), false, "undecodable"),
        (refused("send_retracted"), true, "send_retracted"),
        (refused("unknown_send"), false, "unknown_send"),
        (
            refused("scope_owner_mismatch"),
            false,
            "scope_owner_mismatch",
        ),
        (
            Err(RunnerError::Unreachable("away".into())),
            true,
            "unreachable",
        ),
    ] {
        assert_eq!(told_of(&answer), (is_read, words.to_owned()));
    }
}
