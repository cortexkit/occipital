//! An app with a chat open on a runner that can go away, move the chat or
//! refuse a send, for the cases in which an app's streams, its sends and its
//! chat's place change at once.

use super::served_samples::{decoded, Served};
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;
use crate::app_reader::switches::{self as chats, Switch};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use subc_protocol::FrameType;

pub(super) const NOW: i64 = 1_797_940_800_000;
/// The chat's session on Model Runner, and the one it gets on OpenCode 2.
pub(super) const HERE: &str = "alfonso:head";
pub(super) const THERE: &str = "ses_after_switch";

pub(super) fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

pub(super) fn words(mid: &str, text: &str) -> Value {
    json!({"kind": "display", "event": {"type": "text_delta", "mid": mid, "message_id": "",
        "part": "0", "delta": text}})
}

/// A stored message of one text, in Model Runner's shape.
pub(super) fn message(ordinal: u64, role: &str, text: &str) -> Value {
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
        "message": {"role": role, "content": [{"type": "text", "text": text}]}})
}

pub(super) fn before() -> Vec<Value> {
    vec![
        message(1, "user", "Are the logs clean?"),
        message(2, "assistant", "I'll look."),
        message(3, "user", "Please check the last hour, too."),
    ]
}

/// The chat's places: Model Runner's session until the switch, and OpenCode 2's
/// after it.
pub(super) struct Places {
    pub(super) here: Arc<Place>,
    there: Arc<Place>,
    /// Whether prefrontal can be asked for the switch between the two.
    pub(super) tells_the_switch: AtomicBool,
    /// Whether prefrontal deletes kept parts, what it was asked to delete, and
    /// what it answers.
    pub(super) drops: AtomicBool,
    pub(super) dropped: Mutex<Vec<Value>>,
    pub(super) drop_answer: Mutex<Value>,
}

pub(super) struct Place {
    reference: SessionRef,
    pub(super) route: Arc<FakeRoute>,
    /// The runner is restarting: no call reaches it.
    down: AtomicBool,
    /// The daemon says that the runner isn't running.
    is_off: AtomicBool,
    /// Whether this module has a way to send here.
    pub(super) sends_here: AtomicBool,
    /// The refusal every send gets now, as during a switch.
    pub(super) refuses: Mutex<Option<RunnerError>>,
    sends: Mutex<Vec<Value>>,
    /// What prefrontal says of the agent's Sleep.
    pub(super) sleep: Mutex<Option<crate::app_reader::sleep::Sleep>>,
    /// What the runner says of any send, and what it answers when one is to be
    /// withdrawn.
    pub(super) status: Mutex<Value>,
    pub(super) accepted: Mutex<Option<Value>>,
    pub(super) run_status: Mutex<Option<Value>>,
    pub(super) withdraws: Mutex<Result<Value, RunnerError>>,
    /// Holds back the answer of the next read from the chat's first message.
    slow_first_page: Mutex<Option<Arc<tokio::sync::Notify>>>,
}

impl Place {
    pub(super) fn new(runner: &str, session: &str) -> Arc<Self> {
        let route = FakeRoute::new();
        *route.entries.lock().unwrap() = before();
        *route.run_state.lock().unwrap() = json!({"run_id": "r0", "state": "completed"});
        *route.describe.lock().unwrap() = Some(describe_with(&[
            "transcript_reads",
            "read_display_facts",
            "live_events",
        ]));
        Arc::new(Self {
            reference: SessionRef {
                runner: runner.into(),
                session: session.into(),
            },
            route,
            down: AtomicBool::new(false),
            is_off: AtomicBool::new(false),
            sends_here: AtomicBool::new(false),
            refuses: Mutex::default(),
            sends: Mutex::default(),
            sleep: Mutex::default(),
            status: Mutex::new(json!({"state": "pending", "submission_id": "sub-1"})),
            accepted: Mutex::default(),
            run_status: Mutex::default(),
            withdraws: Mutex::new(Ok(json!("retracted"))),
            slow_first_page: Mutex::default(),
        })
    }

    /// The runner is stopped or started, and the daemon refuses its routes.
    pub(super) fn off(&self, off: bool) {
        self.away(off);
        self.is_off.store(off, Ordering::SeqCst);
    }

    fn refusal(&self, error: ReadError) -> ReadError {
        match self.is_off.load(Ordering::SeqCst) {
            true => super::super::away(&self.reference.runner, error.message),
            false => error,
        }
    }

    pub(super) fn got(&self) -> usize {
        self.sends.lock().unwrap().len()
    }

    /// The runner goes away or comes back, for reads and sends alike.
    pub(super) fn away(&self, away: bool) {
        self.down.store(away, Ordering::SeqCst);
        self.route.unavailable.store(away, Ordering::Relaxed);
    }
}

#[async_trait]
impl SendTarget for Place {
    async fn account_wait(&self) -> bool {
        self.accepted.lock().unwrap().is_some()
    }

    fn reference(&self) -> &SessionRef {
        &self.reference
    }

    async fn sleep(&self) -> Result<Option<crate::app_reader::sleep::Sleep>, ReadError> {
        Ok(*self.sleep.lock().unwrap())
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value, RunnerError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(RunnerError::Unreachable(
                "route.open refused: module_reloading".into(),
            ));
        }
        match method {
            "session.head" => Ok(json!({"incarnation": "inc-a", "first_ordinal": 1,
                "history_version": 1, "updated_at": 1,
                "last_run_state": {"run_id": "r1", "state": "active"},
                "sender": {"modes": ["steer", "idle_start"], "interrupt": true}})),
            "role.describe" => Ok(json!({"capabilities": ["send_status"]})),
            "session.send" => {
                if let Some(refusal) = self.refuses.lock().unwrap().clone() {
                    return Err(refusal);
                }
                self.sends.lock().unwrap().push(params.clone());
                if let Some(reply) = self.accepted.lock().unwrap().clone() {
                    assert_eq!(params["wait_for_account"], true);
                    return Ok(reply);
                }
                Ok(json!({"state": "pending", "submission_id": "sub-1"}))
            }
            "session.send_status" => Ok(self.status.lock().unwrap().clone()),
            "run.status" => Ok(self
                .run_status
                .lock()
                .unwrap()
                .clone()
                .expect("recorded run")),
            "session.retract" => self.withdraws.lock().unwrap().clone(),
            other => panic!("not in these cases: {other}"),
        }
    }
}

#[async_trait]
impl SendTargets for Places {
    async fn open(&self, session: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        Ok(self.at(session).clone())
    }
}

impl Places {
    pub(super) fn at(&self, session: &str) -> &Arc<Place> {
        if session == THERE {
            &self.there
        } else {
            &self.here
        }
    }
}

#[async_trait]
impl BrocaRoutes for Places {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        let place = self.at(&resolved.reference.session);
        Ok(Arc::new(Runner {
            place: place.clone(),
            closed: Arc::ptr_eq(place, &self.there),
        }))
    }

    fn sender(&self, resolved: &Resolved) -> Option<Arc<dyn SendTarget>> {
        let place = self.at(&resolved.reference.session);
        let sends = place.sends_here.load(Ordering::SeqCst);
        sends.then(|| place.clone() as Arc<dyn SendTarget>)
    }

    async fn drops_kept_parts(&self) -> bool {
        self.drops.load(Ordering::SeqCst)
    }

    async fn drop_kept_part(&self, request: &Value) -> Result<Value, ReadError> {
        self.dropped.lock().unwrap().push(request.clone());
        let answer = self.drop_answer.lock().unwrap().to_string().into_bytes();
        super::super::kept_parts::dropped(Ok(answer))
    }

    async fn switches(&self, agent: &str) -> Result<Vec<Switch>, ReadError> {
        assert_eq!(agent, "agent-test");
        if !self.tells_the_switch.load(Ordering::SeqCst) {
            return Err(ReadError::new("provider_unavailable", "restarting"));
        }
        let place = |harness: &str, session: &str| chats::Place {
            harness: harness.into(),
            session: session.into(),
        };
        Ok(vec![Switch {
            from: place("broca", HERE),
            to: place("opencode2", THERE),
        }])
    }
}

/// A place's runner. The one after the switch serves the messages that another
/// runner wrote as closed rows, in Model Runner's shape.
struct Runner {
    place: Arc<Place>,
    closed: bool,
}

#[async_trait]
impl BrocaRoute for Runner {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let page = matches!(op, ReadOp::Read | ReadOp::History);
        let slow = matches!(op, ReadOp::Read) && params["from_ordinal"] == 1;
        let read = self.place.route.read(op, params).await;
        let mut reply = read.map_err(|error| self.place.refusal(error))?;
        if page && self.closed {
            reply["row_shape"] = json!("broca");
        }
        // The answer stands, but is long on its way.
        if slow {
            let gate = self.place.slow_first_page.lock().unwrap().take();
            if let Some(gate) = gate {
                gate.notified().await;
            }
        }
        Ok(reply)
    }

    async fn subscribe(&self, opt_ins: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        let events = self.place.route.subscribe(opt_ins).await;
        events.map_err(|error| self.place.refusal(error))
    }
}

/// Agents and Projects' records of both sessions.
struct Records;

#[async_trait]
impl Entorhinal for Records {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        let (runner, harness) = if params["session"] == THERE {
            (THALAMUS_RUNNER_MODULE_ID, "opencode2")
        } else {
            (BROCA_RUNNER_MODULE_ID, "broca")
        };
        Ok(
            json!({"result": {"agent_id": "agent-test", "ref_kind": "alfonso", "ref": "test-ref",
            "incarnation": "entorhinal-test", "ended_at_ms": null, "runner": runner,
            "session": params["session"], "harness": harness,
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network": "unknown", "network_history": []}}),
        )
    }
}

/// An app with the chat open.
pub(super) struct App {
    pub(super) places: Arc<Places>,
    pub(super) receipts: Arc<Receipts>,
    pub(super) reader: Arc<super::super::super::AppReader>,
    pub(super) sender: Arc<Sender>,
    pub(super) served: Served,
    /// The clock of the sends, which stands still by itself.
    pub(super) now: Arc<AtomicI64>,
    /// The last request id; each request gets a new one.
    corr: u64,
    session: &'static str,
    harness: &'static str,
    _store: tempfile::TempDir,
}

impl App {
    pub(super) fn new(case: &'static str) -> Self {
        let store = tempfile::tempdir().unwrap();
        let receipts =
            Receipts::open(crate::store::tests::shared(&store.path().join("store.db"))).unwrap();
        let places = Arc::new(Places {
            here: Place::new(BROCA_RUNNER_MODULE_ID, HERE),
            there: Place::new(THALAMUS_RUNNER_MODULE_ID, THERE),
            tells_the_switch: AtomicBool::new(true),
            drops: AtomicBool::new(true),
            dropped: Mutex::default(),
            drop_answer: Mutex::new(json!({"result": {"dropped": true}})),
        });
        let now = Arc::new(AtomicI64::new(NOW));
        let sender = Arc::new(Sender::with_clock(
            places.clone(),
            Some(receipts.clone()),
            Arc::new({
                let now = now.clone();
                move || now.load(Ordering::SeqCst)
            }),
        ));
        let app = Arc::new(super::super::super::AppReader::with_sender(
            Arc::new(BrocaSources::new(
                Arc::new(Resolver::new(Arc::new(Records))),
                places.clone(),
            )),
            sender.clone(),
        ));
        Self {
            places,
            sender,
            receipts,
            served: Served::new(case, app.clone()),
            reader: app,
            now,
            corr: 0,
            session: HERE,
            harness: "broca",
            _store: store,
        }
    }

    /// The agent changed its harness: its chat goes on in the other session.
    pub(super) fn switches(&mut self) -> Arc<Place> {
        (self.session, self.harness) = (THERE, "opencode2");
        self.places.there.clone()
    }

    pub(super) fn request(&self, method: &str, extra: Value) -> Value {
        let mut params = json!({"session": self.session, "harness": self.harness});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    }

    pub(super) async fn send(&mut self, request: Value) -> u64 {
        self.corr += 1;
        self.served.send(self.corr, &request).await;
        self.corr
    }

    /// Send `request` and wait for its one answer, a reply or an error.
    pub(super) async fn ask(&mut self, request: Value) -> (FrameType, Value) {
        let corr = self.send(request).await;
        let (ty, body) = self
            .served
            .next(corr, Duration::from_secs(60))
            .await
            .expect("an answer");
        (ty, decoded(&body))
    }

    pub(super) async fn write(&mut self, id: &str, text: &str) -> (FrameType, Value) {
        let send = self.request(
            super::super::super::SEND,
            json!({"clientMessageId": id, "text": text, "mode": "queue"}),
        );
        self.ask(send).await
    }

    /// Everything that arrives until it has been quiet for a second, longer
    /// than live words wait to be sent together.
    pub(super) async fn settle(&mut self) -> Vec<(u64, FrameType, Value)> {
        self.quiet(Duration::from_secs(1)).await
    }

    pub(super) async fn quiet(&mut self, quiet: Duration) -> Vec<(u64, FrameType, Value)> {
        self.served
            .drain(quiet)
            .await
            .into_iter()
            .map(|(corr, ty, body)| {
                let body = if body.is_empty() {
                    Value::Null
                } else {
                    decoded(&body)
                };
                (corr, ty, body)
            })
            .collect()
    }
}
