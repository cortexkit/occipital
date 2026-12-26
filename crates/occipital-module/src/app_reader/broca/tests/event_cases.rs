//! Event lists of `phone-reader-events-v2` with no sample set of their own:
//! moments in which an app's two streams, its sends and its chat's place all
//! change at once. The README of that set says what each list shows, and
//! `served_samples` how a list is written and checked.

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
                self.sends.lock().unwrap().push(params);
                Ok(json!({"state": "pending", "submission_id": "sub-1"}))
            }
            "session.send_status" => Ok(self.status.lock().unwrap().clone()),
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
    pub(super) sender: Arc<Sender>,
    pub(super) receipts: Arc<Receipts>,
    pub(super) reader: Arc<super::super::super::AppReader>,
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

    /// The newest page.
    pub(super) async fn page(&mut self) -> (FrameType, Value) {
        let page = self.page_request(json!({}));
        self.ask(page).await
    }

    pub(super) fn page_request(&self, extra: Value) -> Value {
        let mut request = self.request(
            super::super::super::TRANSCRIPT_PAGE,
            json!({"limit": 20, "acceptHeldCopy": true, "acceptTurnEnds": true}),
        );
        for (name, value) in extra.as_object().unwrap() {
            request["params"][name] = value.clone();
        }
        request
    }

    /// Watch the chat's rows from the copy that `page` served.
    pub(super) async fn watch_rows(&mut self, page: &Value) -> u64 {
        let held = &page["result"];
        let rows = held["messages"].as_array().unwrap();
        let claim = json!({"heldVersion": held["version"], "heldCopy": held["heldCopy"],
            "heldFloorMessageId": rows[0]["messageId"],
            "sinceMessageId": rows.last().unwrap()["messageId"]});
        let watch = self.request(
            super::super::super::TRANSCRIPT_WATCH,
            json!({"limit": 20, "acceptHeldCopy": true, "acceptTurnEnds": true, "claim": claim}),
        );
        self.send(watch).await
    }

    pub(super) async fn watch_words(&mut self) -> u64 {
        let watch = self.request(
            super::super::super::DISPLAY_WATCH,
            json!({"acceptToolFrames": true, "acceptMessageFrames": true}),
        );
        self.send(watch).await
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

    /// As [`App::settle`], past the slowest check of a chat's rows. Never with
    /// a chat list open: it says every 20 seconds that it's alive, so this would
    /// wait for ever.
    pub(super) async fn settle_rows(&mut self) -> Vec<(u64, FrameType, Value)> {
        let sweep = occipital_app_reader::transcript_watch::TRANSCRIPT_SWEEP;
        self.quiet(sweep + Duration::from_secs(1)).await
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

/// The live words a notice adds, or, as a watch's first notice, holds so far.
fn text(notice: &Value) -> String {
    let single = notice.get("frame").map(|_| notice);
    let added = single
        .into_iter()
        .chain(notice["frames"].as_array().into_iter().flatten());
    let held = notice["parts"].as_array().into_iter().flatten();
    added
        .filter_map(|frame| frame["frame"]["chunk"].as_str())
        .chain(held.filter_map(|part| part["text"].as_str()))
        .collect()
}

/// An app opens a new live watch while words of the old one are still on their
/// way. They arrive after the new request, and the new watch's first notice
/// holds them, too: added to it, they would stand there twice.
#[tokio::test(start_paused = true)]
async fn a_late_piece_of_an_old_watch() {
    let mut app = App::new("late-piece-of-an-old-watch");
    let route = app.places.here.route.clone();
    app.page().await;
    let old = app.watch_words().await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m4", "The logs of the "),
    ] {
        route.emit(event).await;
    }
    app.settle().await;
    // These words are sent before the app closes the watch, and read after it.
    route.emit(words("m4", "last hour ")).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let new = app.watch_words().await;
    app.served.cancel(old);
    let arrived = app.settle().await;
    let late: Vec<_> = arrived.iter().filter(|(corr, ..)| *corr == old).collect();
    assert_eq!(text(&late[0].2), "last hour ", "{arrived:?}");
    let first = arrived.iter().find(|(corr, ..)| *corr == new).unwrap();
    assert_eq!(text(&first.2), "The logs of the last hour ", "{arrived:?}");
    route.emit(words("m4", "are clean.")).await;
    let rest = app.settle().await;
    assert!(rest.iter().all(|(corr, ..)| *corr == new), "{rest:?}");
    assert_eq!(text(&rest[0].2), "are clean.");
    app.served.cancel(new);
    app.served.check_events();
}

/// Model Runner goes away in the middle of a reply. Both watches end, a page is
/// refused, and a message the person sends meanwhile is kept. Once the runner
/// is back, it writes the reply again under a new id, and takes the message.
#[tokio::test(start_paused = true)]
async fn a_runner_that_restarts_during_a_reply() {
    let mut app = App::new("runner-restarts-during-a-reply");
    let place = app.places.here.clone();
    let route = place.route.clone();
    let (_, page) = app.page().await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m4", "The logs are "),
    ] {
        route.emit(event).await;
    }
    app.settle().await;

    // The runner stops: its feed ends, and nothing answers.
    place.away(true);
    let feed = route.senders.lock().unwrap().last().unwrap().clone();
    let gone = ReadError::new("provider_unavailable", "Broca route lost");
    feed.send(Err(gone)).await.unwrap();
    let ended = app.settle_rows().await;
    for watch in [rows, live] {
        assert!(
            ended
                .iter()
                .any(|(corr, ty, _)| *corr == watch && *ty != FrameType::StreamData),
            "{watch}: {ended:?}"
        );
    }
    let (ty, refused) = app.page().await;
    assert_eq!(ty, FrameType::Error, "{refused}");
    let (_, sent) = app
        .write("c-during-restart", "And the hour before that?")
        .await;
    assert_eq!(sent["result"]["held"], true, "{sent}");

    // It is back. The words it lost were never stored; the reply starts over.
    place.away(false);
    let (_, page) = app.page().await;
    assert_eq!(
        page["result"]["queuedSends"][0]["clientMessageId"], "c-during-restart",
        "{page}"
    );
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m5", "All clean, "),
    ] {
        route.emit(event).await;
    }
    app.settle().await;
    assert!(app.sender.resend_kept_now(HERE).await);
    assert_eq!(place.sends.lock().unwrap().len(), 1);
    route.emit(words("m5", "both hours.")).await;
    app.settle().await;
    let mut reply = message(4, "assistant", "All clean, both hours.");
    reply["mid"] = json!("m5");
    route.entries.lock().unwrap().push(reply);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m5"})))
        .await;
    let stored = app.settle_rows().await;
    assert!(
        stored
            .iter()
            .any(|(corr, _, body)| *corr == rows && body["newTurns"][0]["messageId"] == "m5"),
        "{stored:?}"
    );
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// The module that hosts OpenCode 2 restarts in the middle of a reply, while
/// OpenCode itself writes on. Both watches end; the next live watch gets the
/// reply from its first word again, under the same id.
#[tokio::test(start_paused = true)]
async fn a_harness_that_writes_on_through_a_restart() {
    let mut app = App::new("harness-writes-on-through-a-restart");
    app.session = THERE;
    app.harness = "opencode2";
    let place = app.places.there.clone();
    let route = place.route.clone();
    let (_, page) = app.page().await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m4", "The logs are "),
    ] {
        route.emit(event).await;
    }
    app.settle().await;

    place.away(true);
    let feed = route.senders.lock().unwrap().last().unwrap().clone();
    let gone = ReadError::new("provider_unavailable", "the module restarts");
    feed.send(Err(gone)).await.unwrap();
    let ended = app.settle_rows().await;
    for watch in [rows, live] {
        assert!(
            ended
                .iter()
                .any(|(corr, ty, _)| *corr == watch && *ty != FrameType::StreamData),
            "{watch}: {ended:?}"
        );
    }

    // It is back, and first sends the reply so far.
    place.away(false);
    let (_, page) = app.page().await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m4", "The logs are clean, "),
    ] {
        route.emit(event).await;
    }
    let again = app.settle().await;
    let caught_up = again.iter().find(|(corr, ..)| *corr == live).unwrap();
    assert_eq!(text(&caught_up.2), "The logs are clean, ", "{again:?}");
    route.emit(words("m4", "both hours.")).await;
    app.settle().await;
    let reply = message(4, "assistant", "The logs are clean, both hours.");
    route.entries.lock().unwrap().push(reply);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m4"})))
        .await;
    let stored = app.settle_rows().await;
    assert!(
        stored
            .iter()
            .any(|(corr, _, body)| *corr == rows && body["newTurns"][0]["messageId"] == "m4"),
        "{stored:?}"
    );
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// A Fonso switches from Model Runner to OpenCode 2 while its chat is open. A
/// message sent during the switch is refused for now, the old session then
/// answers nothing any more, and the app goes on under the new one: the same
/// messages with the same ids and numbers, a new version, and the message sent
/// again under its own id.
#[tokio::test(start_paused = true)]
async fn a_fonso_that_switches_its_harness() {
    let mut app = App::new("fonso-switches-its-harness");
    let here = app.places.here.clone();
    let (_, old) = app.page().await;
    let rows = app.watch_rows(&old).await;
    let live = app.watch_words().await;
    app.settle().await;

    *here.refuses.lock().unwrap() = Some(RunnerError::Refused {
        code: "session_moving".into(),
        message: "the session is moving".into(),
        detail: None,
    });
    let (_, refused) = app.write("c-during-switch", "Thanks. Clean them up.").await;
    let answer = &refused["result"]["error"];
    let answer = if answer.is_null() { &refused } else { answer };
    assert_eq!(answer["code"], "session_moving", "{refused}");

    // The switch is done: the old session was left for good.
    *here.route.refusal.lock().unwrap() = Some(subc_protocol::ErrorBody {
        code: "session_left".into(),
        message: "the chat left this session".into(),
        detail: None,
    });
    let feed = here.route.senders.lock().unwrap().last().unwrap().clone();
    let gone = ReadError::new("provider_unavailable", "the session was left");
    feed.send(Err(gone)).await.unwrap();
    let ended = app.settle_rows().await;
    for watch in [rows, live] {
        assert!(
            ended
                .iter()
                .any(|(corr, ty, _)| *corr == watch && *ty != FrameType::StreamData),
            "{watch}: {ended:?}"
        );
    }
    let (_, unknown) = app.page().await;
    assert!(unknown.to_string().contains("session_unknown"), "{unknown}");

    // The app reads the Fonso's record again and finds its new session.
    app.session = THERE;
    app.harness = "opencode2";
    let there = app.places.there.route.clone();
    *there.incarnation.lock().unwrap() = "inc-b".into();
    there.history.store(1, Ordering::Relaxed);
    let (_, new) = app.page().await;
    let ids = |page: &Value| -> Vec<(Value, Value)> {
        page["result"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["messageId"].clone(), row["ordinal"].clone()))
            .collect()
    };
    assert_eq!(ids(&new), ids(&old));
    assert_ne!(new["result"]["version"], old["result"]["version"]);
    let rows = app.watch_rows(&new).await;
    let live = app.watch_words().await;
    app.settle().await;
    let (_, sent) = app.write("c-during-switch", "Thanks. Clean them up.").await;
    assert_eq!(sent["result"]["ok"], true, "{sent}");

    // Its first turn there.
    *there.run_state.lock().unwrap() = json!({"run_id": "r2", "state": "active"});
    let mut question = message(4, "user", "Thanks. Clean them up.");
    question["client_message_id"] = json!("c-during-switch");
    there.entries.lock().unwrap().push(question);
    there.updated_at.fetch_add(10, Ordering::Relaxed);
    for event in [
        control(json!({"type": "run_started", "run_id": "r2"})),
        control(json!({"type": "message_finished", "mid": "m4"})),
        words("m5", "Done."),
    ] {
        there.emit(event).await;
    }
    let turn = app.settle_rows().await;
    assert!(
        turn.iter().any(|(corr, _, body)| *corr == rows
            && body["newTurns"][0]["clientMessageId"] == "c-during-switch"),
        "{turn:?}"
    );
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// The person leaves the chat in the middle of a reply and comes back while it
/// still runs. The app holds the beginning; the new watch's first notice holds
/// everything so far, and replaces it.
#[tokio::test(start_paused = true)]
async fn a_chat_left_and_opened_again() {
    let mut app = App::new("chat-left-and-opened-again");
    let route = app.places.here.route.clone();
    let (_, page) = app.page().await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m4", "The logs "),
    ] {
        route.emit(event).await;
    }
    app.settle().await;
    app.served.cancel(rows);
    app.served.cancel(live);
    app.settle().await;
    route.emit(words("m4", "of the last hour ")).await;
    tokio::time::sleep(Duration::from_secs(20)).await;

    let (_, page) = app.page().await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    let opened = app.settle().await;
    let first = opened.iter().find(|(corr, ..)| *corr == live).unwrap();
    assert_eq!(text(&first.2), "The logs of the last hour ", "{opened:?}");
    route.emit(words("m4", "are clean.")).await;
    app.settle().await;
    let reply = message(4, "assistant", "The logs of the last hour are clean.");
    route.entries.lock().unwrap().push(reply);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m4"})))
        .await;
    let stored = app.settle_rows().await;
    assert!(
        stored
            .iter()
            .any(|(corr, _, body)| *corr == rows && body["newTurns"][0]["messageId"] == "m4"),
        "{stored:?}"
    );
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// Give the chat twelve messages, so that a page of six leaves older ones.
fn twelve(route: &FakeRoute) {
    *route.entries.lock().unwrap() = (1..=12)
        .map(|ordinal| {
            let role = if ordinal % 2 == 1 {
                "user"
            } else {
                "assistant"
            };
            message(ordinal, role, &format!("Message {ordinal}."))
        })
        .collect();
}

/// The ordinals of a page's rows.
fn ordinals(page: &Value) -> Vec<u64> {
    page["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["ordinal"].as_u64().unwrap())
        .collect()
}

/// The person scrolls up during a reply: an older page is asked for between two
/// pieces of live words and arrives among them.
#[tokio::test(start_paused = true)]
async fn an_older_page_during_a_reply() {
    let mut app = App::new("older-page-during-a-reply");
    let route = app.places.here.route.clone();
    twelve(&route);
    let newest = app.page_request(json!({"limit": 6}));
    let (_, page) = app.ask(newest).await;
    assert_eq!(ordinals(&page), [7, 8, 9, 10, 11, 12]);
    let live = app.watch_words().await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        words("m13", "One moment, "),
    ] {
        route.emit(event).await;
    }
    app.settle().await;
    let gate = Arc::new(tokio::sync::Notify::new());
    *app.places.here.slow_first_page.lock().unwrap() = Some(gate.clone());
    let older = app.page_request(json!({"limit": 6, "beforeOrdinal": 7}));
    let older = app.send(older).await;
    route.emit(words("m13", "I'm looking ")).await;
    app.settle().await;
    gate.notify_one();
    let arrived = app.settle().await;
    let page = arrived.iter().find(|(corr, ..)| *corr == older).unwrap();
    assert_eq!(ordinals(&page.2), [1, 2, 3, 4, 5, 6]);
    route.emit(words("m13", "at it.")).await;
    app.settle().await;
    app.served.cancel(live);
    app.served.check_events();
}

/// An older page is asked for, then the chat's history is rewritten. The watch
/// says so first, with the new rows; the older page then fails, because its
/// messages changed while they were read. The rows on screen must stay.
#[tokio::test(start_paused = true)]
async fn an_older_page_that_crosses_a_rewrite() {
    let mut app = App::new("older-page-crosses-a-rewrite");
    let route = app.places.here.route.clone();
    twelve(&route);
    let newest = app.page_request(json!({"limit": 6}));
    let (_, page) = app.ask(newest).await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    let gate = Arc::new(tokio::sync::Notify::new());
    *app.places.here.slow_first_page.lock().unwrap() = Some(gate.clone());
    let older = app.page_request(json!({"limit": 6, "beforeOrdinal": 7}));
    let older = app.send(older).await;
    app.settle().await;

    // The runner rewrites an old message and a new one.
    for (at, text) in [(3, "Message 4, corrected."), (9, "Message 10, corrected.")] {
        route.entries.lock().unwrap()[at]["message"]["content"][0]["text"] = json!(text);
    }
    route.history.fetch_add(1, Ordering::Relaxed);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m10"})))
        .await;
    let told = app.settle().await;
    assert!(
        told.iter()
            .any(|(corr, _, body)| *corr == rows && body["claim"] == "cursor_expired"),
        "{told:?}"
    );
    gate.notify_one();
    let arrived = app.settle().await;
    let late = arrived
        .iter()
        .find(|(corr, ..)| *corr == older)
        .unwrap_or_else(|| panic!("{told:?} {arrived:?}"));
    assert_eq!(late.2["code"], "observation_unstable", "{arrived:?}");
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// An older page answered before the history was rewritten, but overtaken on its
/// way by the watch's notice of the rewrite. It belongs to the version the app
/// no longer holds.
#[tokio::test(start_paused = true)]
async fn an_older_page_overtaken_by_a_rewrite() {
    let mut app = App::new("older-page-overtaken");
    let route = app.places.here.route.clone();
    twelve(&route);
    let newest = app.page_request(json!({"limit": 6}));
    let (_, page) = app.ask(newest).await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    let older = app.page_request(json!({"limit": 6, "beforeOrdinal": 7}));
    let (_, late) = app.ask(older).await;
    let older = app.corr;
    route.entries.lock().unwrap()[3]["message"]["content"][0]["text"] =
        json!("Message 4, corrected.");
    route.history.fetch_add(1, Ordering::Relaxed);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m4"})))
        .await;
    let told = app.settle().await;
    let notice = told
        .iter()
        .find(|(corr, _, body)| *corr == rows && body["claim"] == "cursor_expired")
        .unwrap_or_else(|| panic!("{told:?}"));
    assert_eq!(late["result"]["version"], "history:7:incarnation:inc-a");
    assert_eq!(notice.2["version"], "history:8:incarnation:inc-a");
    app.served.overtaken(older);
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// The newest page holds only tool calls, which the simplest level hides. The
/// app must go on to older pages by itself until something shows, and a notice
/// that arrives meanwhile doesn't end that search.
#[tokio::test(start_paused = true)]
async fn a_newest_page_of_hidden_work() {
    let mut app = App::new("newest-page-of-hidden-work");
    let route = app.places.here.route.clone();
    let work = |ordinal: u64| {
        let id = format!("call_{}", ordinal.div_ceil(2));
        let mut entry = message(ordinal, "assistant", "");
        entry["message"] = if ordinal % 2 == 1 {
            json!({"role": "assistant", "content": [{"type": "tool_call", "tool_call_id": id,
                "tool_name": "read", "input": {"path": "logs/today.txt"}}]})
        } else {
            json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": id,
                "output": {"kind": "text", "text": "ok"}, "is_error": false}]})
        };
        entry
    };
    {
        let mut entries = route.entries.lock().unwrap();
        *entries = vec![
            message(1, "user", "Are the logs clean?"),
            message(2, "assistant", "I'll look."),
        ];
        entries.extend((3..=14).map(work));
    }
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    let newest = app.page_request(json!({"limit": 6}));
    let (_, page) = app.ask(newest).await;
    assert_eq!(ordinals(&page), [9, 10, 11, 12, 13, 14]);
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    let older = app.page_request(json!({"limit": 6, "beforeOrdinal": 9}));
    let (_, page) = app.ask(older).await;
    assert_eq!(ordinals(&page), [3, 4, 5, 6, 7, 8]);
    let gate = Arc::new(tokio::sync::Notify::new());
    *app.places.here.slow_first_page.lock().unwrap() = Some(gate.clone());
    let first = app.page_request(json!({"limit": 6, "beforeOrdinal": 3}));
    let first = app.send(first).await;
    route.entries.lock().unwrap().extend((15..=16).map(work));
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m15"})))
        .await;
    let told = app.settle().await;
    assert!(
        told.iter().any(|(corr, _, body)| *corr == rows
            && body["newTurns"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())),
        "{told:?}"
    );
    gate.notify_one();
    let arrived = app.settle().await;
    let page = arrived.iter().find(|(corr, ..)| *corr == first).unwrap();
    assert_eq!(ordinals(&page.2), [1, 2]);
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}

/// A model that numbers its calls afresh in every reply: two replies, each with
/// a call `call_0` of the same tool. Only the message and the call together
/// name a call.
#[tokio::test(start_paused = true)]
async fn a_call_id_used_again() {
    let mut app = App::new("call-id-used-again");
    let route = app.places.here.route.clone();
    let (_, page) = app.page().await;
    let rows = app.watch_rows(&page).await;
    let live = app.watch_words().await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    route
        .emit(control(json!({"type": "run_started", "run_id": "r1"})))
        .await;
    for (ordinal, path, key) in [(4, "logs/17.txt", "k1"), (6, "logs/18.txt", "k2")] {
        let mid = format!("m{ordinal}");
        let mut step = message(ordinal, "assistant", "");
        step["message"]["content"] = json!([
            {"type": "text", "text": format!("Reading {path}.")},
            {"type": "tool_call", "tool_call_id": "call_0", "tool_name": "read",
                "input": {"path": path}}]);
        step["tool_times"] = json!([{"tool_call_id": "call_0", "call_key": key,
            "started_at": 1_000 * ordinal}]);
        route.emit(words(&mid, &format!("Reading {path}."))).await;
        route.entries.lock().unwrap().push(step);
        route.updated_at.fetch_add(10, Ordering::Relaxed);
        for event in [
            control(json!({"type": "message_finished", "mid": mid})),
            control(
                json!({"type": "tool_started", "mid": mid, "tool_call_id": "call_0",
                "name": "read", "arguments": json!({"path": path}).to_string(),
                "call_key": key, "started_at": 1_000 * ordinal}),
            ),
        ] {
            route.emit(event).await;
        }
        app.settle_rows().await;
        let mut result = message(ordinal + 1, "tool", "");
        result["message"]["content"] = json!([{"type": "tool_result", "tool_call_id": "call_0",
            "output": {"kind": "text", "text": "clean"}, "is_error": false}]);
        {
            let mut entries = route.entries.lock().unwrap();
            entries.last_mut().unwrap()["tool_times"][0]["finished_at"] =
                json!(1_000 * ordinal + 200);
            entries.push(result);
        }
        route.updated_at.fetch_add(10, Ordering::Relaxed);
        route
            .emit(control(json!({"type": "tool_finished", "mid": mid,
                "tool_call_id": "call_0", "call_key": key, "outcome": "ok", "output_bytes": 5,
                "finished_at": 1_000 * ordinal + 200})))
            .await;
        app.settle_rows().await;
    }
    let (_, page) = app.page().await;
    let calls: Vec<_> = page["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().unwrap())
        .filter(|part| part["type"] == "tool")
        .map(|part| (part["callId"].clone(), part["callKey"].clone()))
        .collect();
    assert_eq!(
        calls,
        [
            (json!("call_0"), json!("k1")),
            (json!("call_0"), json!("k2"))
        ]
    );
    app.served.cancel(rows);
    app.served.cancel(live);
    app.served.check_events();
}
