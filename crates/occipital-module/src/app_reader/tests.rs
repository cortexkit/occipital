use super::*;
use occipital_app_reader::source::{Anchor, Head, HistoryPage, Positioned, ReadError, Row};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use subc_protocol::{
    scope::{ScopeKind, ScopeStamp},
    BindIdentity, Flags, Frame, FrameType, Principal, Priority,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct FakeSource {
    reads: AtomicUsize,
    /// A head read waits for `head_release`.
    stalled: AtomicBool,
    head_started: tokio::sync::Notify,
    head_release: tokio::sync::Notify,
}

impl FakeSource {
    fn page(&self) -> HistoryPage {
        self.reads.fetch_add(1, Ordering::SeqCst);
        HistoryPage {
            rows: vec![Row {
                mid: "m1".into(),
                ordinal: Some(1),
                written_at: Some(42),
                display: json!({"role":"user", "text":"hello", "clientMessageId":"phone-1", "blockSummaries":[], "parts":[]}),
                results: Vec::new(),
                run: None,
            }],
            ..Default::default()
        }
    }
}

#[async_trait]
impl TranscriptSource for FakeSource {
    fn harness(&self) -> &'static str {
        "opencode2"
    }
    async fn head(&self) -> Result<Head, ReadError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.stalled.load(Ordering::SeqCst) {
            self.head_started.notify_one();
            self.head_release.notified().await;
        }
        Ok(Head {
            first_ordinal: Some(1),
            history_version: Some(1),
            ..Default::default()
        })
    }
    async fn after(&self, _: u64, _: u32) -> Result<Positioned, ReadError> {
        Ok(Positioned {
            page: self.page(),
            anchor: None,
            newest: Some(1),
        })
    }
    async fn exact(&self, _: &Anchor) -> Result<Option<Row>, ReadError> {
        Ok(self.page().rows.pop())
    }
}

const CHAT_WATCH: &str = chat_list::WATCH;

/// An app reader with one chat, session `s`, of one message.
pub(crate) fn one_chat_reader() -> Arc<AppReader> {
    Arc::new(AppReader::new(broca::tests::one_message_chat()))
}

struct FakeResolver {
    source: Arc<FakeSource>,
    resolutions: AtomicUsize,
    /// What the chat list of session `s` is read from.
    chats: Arc<broca::BrocaSources>,
}

impl Default for FakeResolver {
    fn default() -> Self {
        Self {
            source: Arc::default(),
            resolutions: AtomicUsize::default(),
            chats: broca::tests::one_message_chat(),
        }
    }
}

#[async_trait]
impl SourceResolver for FakeResolver {
    async fn resolve(
        &self,
        session: &str,
        _: Option<&str>,
    ) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        Ok((session == "s").then(|| self.source.clone() as Arc<dyn TranscriptSource>))
    }

    async fn list_source(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<broca::BrocaSource>, ReadError> {
        self.chats.list_source(session, harness).await
    }

    async fn reference(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<resolve::SessionRef, ReadError> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        self.chats.reference(session, harness).await
    }

    /// Session `s` references one three-byte image.
    async fn media_read(
        &self,
        session: &str,
        _: Option<&str>,
        _: &str,
        offset: u64,
        length: u64,
    ) -> Result<Value, ReadError> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        if session != "s" {
            return Err(ReadError::new("unknown_media", "not in this session"));
        }
        let bytes = &b"png"[offset.min(3) as usize..(offset + length).min(3) as usize];
        Ok(json!({"size": 3, "mime": "image/png", "data": crate::base64::encode(bytes)}))
    }

    /// Session `s` has a one-line plan with no tools.
    async fn kept_parts(
        &self,
        _ask: super::Kept,
        _session: &str,
        _harness: Option<&str>,
        _params: &Value,
    ) -> Result<Value, ReadError> {
        Ok(json!({"parts": [], "can_drop": false}))
    }

    async fn plan_view(
        &self,
        session: &str,
        _: Option<&str>,
    ) -> Result<cortexkit_role_llm_runner::plan_view::PlanView, ReadError> {
        use cortexkit_role_llm_runner::plan_view::{PlanView, System};
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        if session != "s" {
            return Err(ReadError::new("session_unknown", "no such session"));
        }
        Ok(PlanView::new(1, System::new("Be brief."), Vec::new()))
    }
}

/// Serve one request on `method` through the module's own handler, as the device
/// route does, and return the body of the handler's first frame: a read's
/// `{"result":…}` reply or a watch's first notice.
pub(crate) async fn serve(app: &Arc<AppReader>, method: &str, params: &Value) -> Vec<u8> {
    serve_on_channel(app, method, params, 1).await
}

pub(crate) async fn serve_on_channel(
    app: &Arc<AppReader>,
    method: &str,
    params: &Value,
    channel: u16,
) -> Vec<u8> {
    let frame = serve_frame(app, method, params, channel, Duration::from_secs(5)).await;
    let expected = if method == CHAT_WATCH {
        FrameType::StreamData
    } else {
        FrameType::Response
    };
    assert_eq!(
        frame.header.ty,
        expected,
        "{method}: {}",
        String::from_utf8_lossy(&frame.body)
    );
    frame.body
}

pub(crate) async fn serve_frame(
    app: &Arc<AppReader>,
    method: &str,
    params: &Value,
    channel: u16,
    response_timeout: Duration,
) -> Frame {
    let request = Frame::build(
        FrameType::Request,
        Flags::new(false, Priority::Interactive, false),
        channel,
        1,
        1,
        json!({"method":method, "params":params})
            .to_string()
            .into_bytes(),
    )
    .unwrap();
    let binding = (
        Some(Principal::Reserved {
            module_id: "callosum".into(),
        }),
        RouteTarget::ManagementSurface {
            module_id: crate::MODULE_ID.into(),
        },
        None,
        Some(BindIdentity::new("fed-phone:test", "caller")),
        None,
    );
    let (tx, mut rx) = mpsc::channel(16);
    let mut connection = Connection::new(app.clone());
    connection
        .dispatch(
            request,
            Some(binding),
            method.into(),
            params.clone(),
            None,
            &tx,
        )
        .await
        .unwrap();
    let frame = tokio::time::timeout(response_timeout, rx.recv())
        .await
        .unwrap()
        .unwrap();
    connection.end_route(channel, 1);
    connection.join().await;
    frame
}

/// One request's exchange in these tests: its notices and its terminal frame go
/// to `frames`, as the SDK writes them to the daemon.
struct TestExchange {
    key: (u16, u32, u64),
    frames: mpsc::Sender<Frame>,
    cancelled: CancellationToken,
}

fn reply_frame(key: (u16, u32, u64), ty: FrameType, body: Vec<u8>) -> Frame {
    Frame::build(
        ty,
        Flags::new(false, Priority::Passive, false),
        key.0,
        key.1,
        key.2,
        body,
    )
    .unwrap()
}

#[async_trait]
impl route::Exchange for TestExchange {
    fn key(&self) -> (u16, u32, u64) {
        self.key
    }
    async fn emit(&self, body: Vec<u8>) -> Result<(), ()> {
        // The SDK drops a notice emitted after its request was cancelled.
        if self.cancelled.is_cancelled() {
            return Ok(());
        }
        self.frames
            .send(reply_frame(self.key, FrameType::StreamData, body))
            .await
            .map_err(|_| ())
    }
    fn cancellation(&self) -> CancellationToken {
        self.cancelled.clone()
    }
}

/// The future that serves an app request stays small, whatever the operations
/// it dispatches to hold, because each kind of request is served by a boxed
/// future (see `serve_request`), and a read boxes its dispatch too (see
/// `route::serve_read`). Unboxed, the request's future carried the largest
/// operation's whole state, about 111 KB in a debug build, and so did every
/// future awaiting it up to the SDK's handler; each level's poll reserved more
/// than that again on the stack, and together they overflowed a test thread's
/// 2 MiB stack. Boxed, the request's future is about 2 KB.
#[test]
fn the_request_future_holds_no_operation_state_inline() {
    let app = Arc::new(AppReader::default());
    let (frames, _) = mpsc::channel(1);
    let exchange = Box::new(TestExchange {
        key: (1, 1, 1),
        frames,
        cancelled: CancellationToken::new(),
    });
    let future = app.serve_body(None, Vec::new(), false, exchange);
    let size = std::mem::size_of_val(&future);
    assert!(
        size <= 4096,
        "serving an app request takes a {size}-byte future"
    );
    let read = route::serve_read(
        app.clone(),
        Caller::Operator,
        "session.details".into(),
        json!({}),
        String::new(),
    );
    let size = std::mem::size_of_val(&read);
    assert!(size <= 8192, "serving a read takes a {size}-byte future");
}

/// The frame the SDK writes for a handler's outcome.
pub(crate) fn terminal(key: (u16, u32, u64), outcome: HandlerOutcome) -> Frame {
    match outcome {
        HandlerOutcome::Response(body) => reply_frame(key, FrameType::Response, body),
        HandlerOutcome::Error { code, message } => reply_frame(
            key,
            FrameType::Error,
            serde_json::to_vec(&json!({"code": code, "message": message})).unwrap(),
        ),
        HandlerOutcome::ErrorWithDetail {
            code,
            message,
            detail,
        } => reply_frame(
            key,
            FrameType::Error,
            serde_json::to_vec(&json!({"code": code, "message": message, "detail": detail}))
                .unwrap(),
        ),
        HandlerOutcome::Streamed => reply_frame(key, FrameType::StreamEnd, Vec::new()),
    }
}

/// Serves requests the way the module SDK does, without a daemon: each request
/// in its own task through [`AppReader::serve_request`], a Cancel through the
/// request's token, and every frame written to the sender the request names.
pub(crate) struct Connection {
    app: Arc<AppReader>,
    tasks: tokio::task::JoinSet<()>,
    cancels: std::collections::BTreeMap<(u16, u32, u64), CancellationToken>,
}

impl Connection {
    pub(crate) fn new(app: Arc<AppReader>) -> Self {
        Self {
            app,
            tasks: tokio::task::JoinSet::new(),
            cancels: std::collections::BTreeMap::new(),
        }
    }

    /// Serve one request, as the SDK hands it to the handler.
    pub(crate) async fn dispatch(
        &mut self,
        frame: Frame,
        binding: Option<RouteBinding>,
        method: String,
        params: Value,
        payload: Option<Vec<u8>>,
        tx: &mpsc::Sender<Frame>,
    ) -> Result<(), crate::Error> {
        let key = (frame.header.channel, frame.header.epoch, frame.header.corr);
        let cancelled = CancellationToken::new();
        self.cancels.insert(key, cancelled.clone());
        let exchange = TestExchange {
            key,
            frames: tx.clone(),
            cancelled,
        };
        let request = AppRequest {
            method,
            params,
            body_len: frame.body.len() + payload.as_ref().map_or(0, Vec::len),
            payload,
        };
        let app = self.app.clone();
        let tx = tx.clone();
        self.tasks.spawn(async move {
            let outcome = app
                .serve_request(binding, request, Box::new(exchange))
                .await;
            let _ = tx.send(terminal(key, outcome)).await;
        });
        Ok(())
    }

    /// Serve one request from its raw body, framed when `binary`, as the handler
    /// receives it from the SDK.
    pub(crate) fn dispatch_body(
        &mut self,
        key: (u16, u32, u64),
        binding: Option<RouteBinding>,
        body: Vec<u8>,
        binary: bool,
        tx: &mpsc::Sender<Frame>,
    ) {
        let cancelled = CancellationToken::new();
        self.cancels.insert(key, cancelled.clone());
        let exchange = TestExchange {
            key,
            frames: tx.clone(),
            cancelled,
        };
        let app = self.app.clone();
        let tx = tx.clone();
        self.tasks.spawn(async move {
            let outcome = app
                .serve_body(binding, body, binary, Box::new(exchange))
                .await;
            let _ = tx.send(terminal(key, outcome)).await;
        });
    }

    /// The app's Cancel for one request.
    pub(crate) fn cancel(&mut self, key: (u16, u32, u64)) {
        if let Some(cancelled) = self.cancels.get(&key) {
            cancelled.cancel();
        }
    }

    /// The route went: what the handler's `on_route_gone` does.
    pub(crate) fn end_route(&self, channel: u16, epoch: u32) {
        self.app.end_route(channel, epoch);
    }

    /// Wait for every request to send its terminal frame.
    pub(crate) async fn join(&mut self) {
        while self.tasks.join_next().await.is_some() {}
    }

    /// The module is stopping: end every watch, then wait for every request.
    pub(crate) async fn shutdown(&mut self) {
        self.app.shutdown();
        self.join().await;
    }
}

#[tokio::test(start_paused = true)]
async fn reader_capture_survives_reads_started_before_collector_installation() {
    // Other tests may install logging before this request starts. A separate
    // process preserves the order: start without logging, then install capture.
    const CHILD: &str = "THALAMUS_READER_CAPTURE_STARTUP_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "app_reader::tests::reader_capture_survives_reads_started_before_collector_installation",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated reader capture failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let resolver = Arc::new(FakeResolver::default());
    resolver.source.stalled.store(true, Ordering::SeqCst);
    let app = Arc::new(AppReader::new(resolver.clone()));
    let old_app = app.clone();
    let started_before_capture =
        tokio::spawn(async move { serve(&old_app, DETAILS, &json!({"session":"s"})).await });
    tokio::time::timeout(
        Duration::from_secs(1),
        resolver.source.head_started.notified(),
    )
    .await
    .unwrap();

    let (log, _capture) = super::observe::tests::capture();
    resolver.source.stalled.store(false, Ordering::SeqCst);
    resolver.source.head_release.notify_one();
    started_before_capture.await.unwrap();
    serve(&app, DETAILS, &json!({"session":"s"})).await;
    let text = log.text();
    assert_eq!(
        text.matches("app reader request finished").count(),
        2,
        "{text}"
    );
}

/// A runner session behind the app send: a worker's (when `worker` is set), whose
/// plan grants only steers, or a head's. A held steer expires once `expired` is set.
#[derive(Default)]
struct FakeSends {
    opened: AtomicUsize,
    calls: AtomicUsize,
    worker: AtomicBool,
    expired: AtomicBool,
}

struct FakeSendTarget(Arc<FakeSends>, resolve::SessionRef);

#[async_trait]
impl send::SendTarget for FakeSendTarget {
    fn reference(&self) -> &resolve::SessionRef {
        &self.1
    }
    async fn call(&self, method: &'static str, params: Value) -> Result<Value, send::RunnerError> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        if method == "session.head" {
            return Ok(
                json!({"history_version": 1, "incarnation": "inc-a", "first_ordinal": 1,
                "updated_at": 1, "last_run_state": {"run_id": "r1", "state": "active"}}),
            );
        }
        if method == "role.describe" {
            return Ok(serde_json::to_value(
                cortexkit_role_llm_runner::describe::RoleDescribe::default(),
            )
            .unwrap());
        }
        let starts = params["delivery"]
            .as_array()
            .is_some_and(|modes| modes.contains(&json!("idle_start")));
        if self.0.worker.load(Ordering::SeqCst) && starts {
            return Err(send::RunnerError::Refused {
                code: "invalid_params".into(),
                message: "the session's plan does not let module occipital start runs".into(),
                detail: Some(json!({"field": "delivery"})),
            });
        }
        if self.0.expired.load(Ordering::SeqCst) {
            return Ok(json!({"state": "expired"}));
        }
        Ok(if starts {
            json!({"state": "active", "run_id": "r1"})
        } else {
            json!({"state": "pending", "submission_id": "sub-1"})
        })
    }
}

struct SharedSends(Arc<FakeSends>);

#[async_trait]
impl send::SendTargets for SharedSends {
    async fn open(
        &self,
        session: &str,
        _: Option<&str>,
    ) -> Result<Arc<dyn send::SendTarget>, ReadError> {
        self.0.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(FakeSendTarget(
            self.0.clone(),
            resolve::SessionRef {
                runner: "broca".into(),
                session: session.into(),
            },
        )))
    }
}

fn binding(harness: &str) -> RouteBinding {
    (
        Some(Principal::Reserved {
            module_id: "callosum".into(),
        }),
        RouteTarget::ManagementSurface {
            module_id: crate::MODULE_ID.into(),
        },
        None,
        Some(BindIdentity::new(harness, "caller")),
        None,
    )
}

fn frame(ty: FrameType, channel: u16, epoch: u32, corr: u64, body: Value) -> Frame {
    Frame::build_with_version(
        subc_protocol::PROTOCOL_VERSION,
        ty,
        Flags::new(false, Priority::Passive, false),
        channel,
        epoch,
        corr,
        serde_json::to_vec(&body).unwrap(),
    )
    .unwrap()
}

/// A reader served as the handler serves it, with fake runners behind it, and
/// the routes these tests bind.
struct Harness {
    connection: Connection,
    tx: mpsc::Sender<Frame>,
    output: mpsc::Receiver<Frame>,
    routes: std::collections::HashMap<(u16, u32), RouteBinding>,
    app: Arc<AppReader>,
    resolver: Arc<FakeResolver>,
    sends: Arc<FakeSends>,
}

impl Harness {
    fn new() -> Self {
        let resolver = Arc::new(FakeResolver::default());
        let sends = Arc::new(FakeSends::default());
        let sender = send::Sender::new(Arc::new(SharedSends(sends.clone())), None);
        let app = Arc::new(AppReader::with_sender(resolver.clone(), Arc::new(sender)));
        let (tx, output) = mpsc::channel(256);
        Self {
            connection: Connection::new(app.clone()),
            tx,
            output,
            routes: std::collections::HashMap::new(),
            app,
            resolver,
            sends,
        }
    }

    async fn next(&mut self) -> Frame {
        self.next_within(3).await
    }
    async fn next_within(&mut self, seconds: u64) -> Frame {
        tokio::time::timeout(std::time::Duration::from_secs(seconds), self.output.recv())
            .await
            .expect("the reader must reply or end the stream")
            .expect("egress remains open")
    }
    async fn bind(&mut self, channel: u16, epoch: u32, binding: RouteBinding) {
        self.routes.insert((channel, epoch), binding);
    }
    async fn request(&mut self, method: &str, corr: u64, params: Value) {
        self.request_on(7, 1, method, corr, params).await;
    }
    async fn request_on(
        &mut self,
        channel: u16,
        epoch: u32,
        method: &str,
        corr: u64,
        params: Value,
    ) {
        let request = frame(
            FrameType::Request,
            channel,
            epoch,
            corr,
            json!({"method": method, "params": params}),
        );
        let binding = self.routes.get(&(channel, epoch)).cloned();
        self.connection
            .dispatch(request, binding, method.into(), params, None, &self.tx)
            .await
            .unwrap();
    }
    fn cancel(&mut self, channel: u16, epoch: u32, corr: u64) {
        self.connection.cancel((channel, epoch, corr));
    }
    /// Let every request task run until it waits on something these tests drive.
    async fn barrier(&mut self) {
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
    }
    async fn finish(mut self) {
        self.connection.shutdown().await;
        assert_eq!(self.app.watches.open_count(), 0);
    }
}

fn params(method: &str, session: &str) -> Value {
    if method == SEND {
        json!({"session":session, "text":"hello", "clientMessageId":"m1"})
    } else if method == CHAT_WATCH {
        json!({"session":session, "count":10})
    } else if method == TRANSCRIPT_PAGE {
        json!({"session":session, "messageOrdinal":1})
    } else if method == MEDIA {
        json!({"session":session, "sha256":"ab".repeat(32), "size":"full"})
    } else {
        json!({"session":session})
    }
}

fn body(frame: &Frame) -> Value {
    serde_json::from_slice(&frame.body).unwrap()
}

#[derive(Default)]
struct FailingConsumerConnect(AtomicUsize);

#[async_trait]
impl broca::SourceConnector for FailingConsumerConnect {
    async fn connect(&self) -> Result<Arc<broca::BrocaSources>, ReadError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(ReadError::new(
            "provider_unavailable",
            "injected daemon consumer connect failure",
        ))
    }
}

/// A daemon connection for reads that cannot be opened refuses each read, which
/// tries it again, and never touches the handler's health answer.
#[tokio::test]
async fn reads_retry_a_failed_consumer_connect_and_health_never_connects() {
    let connector = Arc::new(FailingConsumerConnect::default());
    let resolver = Arc::new(broca::LazyBrocaSources::new(connector.clone()));
    let app = Arc::new(AppReader::new(resolver));
    let handler =
        crate::serve::OccipitalHandler::new(None, Box::new(|_| {})).with_app_reader(app.clone());
    use subc_client_rs::ModuleHandler;
    let initial = handler.health().await;
    assert_eq!(connector.0.load(Ordering::SeqCst), 0);
    let (tx, mut output) = mpsc::channel(16);
    let mut connection = Connection::new(app);
    for corr in [3, 4] {
        let params = json!({"session":"alfonso:s1", "harness":"broca", "messageOrdinal":1});
        let request = frame(
            FrameType::Request,
            7,
            1,
            corr,
            json!({"method":TRANSCRIPT_PAGE, "params":params}),
        );
        connection
            .dispatch(
                request,
                Some(binding("fed-phone:test")),
                TRANSCRIPT_PAGE.into(),
                params,
                None,
                &tx,
            )
            .await
            .unwrap();
        let refused = output.recv().await.unwrap();
        assert_eq!(refused.header.ty, FrameType::Error);
        assert_eq!(refused.header.corr, corr);
        assert_eq!(body(&refused)["code"], "provider_unavailable");
    }
    assert_eq!(connector.0.load(Ordering::SeqCst), 2);
    let after = handler.health().await;
    assert_eq!(after.status, initial.status);
    assert_eq!(connector.0.load(Ordering::SeqCst), 2);
    connection.shutdown().await;
}

/// Through Callosum, only the person's own app is admitted: the phone, the phone
/// simulator and a paired app. A paired computer, or a class Callosum couldn't name, is
/// refused before the request is read, even where Callosum's profile would
/// expose these operations to it, so nothing on another computer can send in
/// the person's name.
#[tokio::test]
async fn only_the_persons_own_app_is_admitted_through_callosum() {
    for (harness, admitted) in [
        ("fed-phone:0123abcd", true),
        ("fed-sim:0123abcd", true),
        ("fed-app:0123abcd", true),
        ("fed-computer:0123abcd", false),
        ("fed-unknown:0123abcd", false),
    ] {
        let mut h = Harness::new();
        h.bind(7, 1, binding(harness)).await;
        h.request(SEND, 1, params(SEND, "s")).await;
        let reply = h.next().await;
        if admitted {
            assert_eq!(reply.header.ty, FrameType::Response, "{harness}");
        } else {
            assert_eq!(reply.header.ty, FrameType::Error, "{harness}");
            assert_eq!(
                body(&reply)["code"],
                "carrier_op_not_permitted",
                "{harness}"
            );
            assert_eq!(
                h.sends.calls.load(Ordering::SeqCst),
                0,
                "{harness}: nothing reached the runner"
            );
        }
        h.finish().await;
    }
}

#[test]
fn the_manifest_declares_every_watch_as_a_subscribable_stream() {
    let manifest = serde_json::to_value(crate::manifest::manifest().unwrap()).unwrap();
    let surface = manifest["provides"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["role"] == "management_surface")
        .expect("management surface");
    assert_eq!(
        surface["concurrency"],
        serde_json::to_value(Concurrency::ModuleManaged).unwrap()
    );
    for name in METHODS {
        let op = surface["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["name"] == name)
            .unwrap();
        assert_eq!(op["kind"], "query");
    }
    assert_eq!(manifest["operation_delivery"][CHAT_WATCH], "watch");
    assert!(manifest["operation_delivery"][TRANSCRIPT_PAGE].is_null());
    assert!(manifest["operation_delivery"][DETAILS].is_null());
}

/// The daemon sends the operator-app stamp only to a module whose manifest
/// asks for it.
#[test]
fn the_manifest_asks_for_operator_app_stamps() {
    let manifest = serde_json::to_value(crate::manifest::manifest().unwrap()).unwrap();
    assert!(manifest["capabilities"]["provides"]
        .as_array()
        .unwrap()
        .contains(&json!("operator-app/v1")));
}

pub(super) fn desktop_binding() -> RouteBinding {
    let mut b = binding("desktop");
    b.0 = Some(Principal::Unverified);
    b.4 = Some(subc_protocol::peer::OperatorApp::new(
        "alfonso-desktop",
        123,
    ));
    b
}

#[test]
fn verified_desktop_admits_each_read_as_operator() {
    let b = desktop_binding();
    for method in METHODS.into_iter().chain(chat_list::METHODS) {
        assert_eq!(
            admit(Some(&b), method).unwrap(),
            Caller::Operator,
            "{method}"
        );
    }
}

/// The stamp admits what a paired phone may do (reads, sends, Stop, Stop everything,
/// Send now, uploads and commands) and nothing else: a stamped route whose principal
/// earns no admission of its own is refused any other operation.
fn assert_desktop_refuses(method: &str) {
    let b = desktop_binding();
    let refusal = admit(Some(&b), method).unwrap_err();
    assert_eq!(refusal.code, "carrier_op_not_permitted", "{method}");
    assert_eq!(
        refusal.message,
        format!(
            "principal {:?} is not permitted to call {method}",
            b.0.as_ref()
        )
    );
}

/// A desktop that connects as a plain local caller, as every desktop does, is
/// admitted by its stamp: its reads as the operator, its sends, Stop and uploads as
/// the desktop.
#[test]
fn a_direct_desktop_is_admitted_by_its_stamp() {
    let mut b = desktop_binding();
    b.0 = Some(Principal::Direct);
    assert_eq!(admit(Some(&b), TRANSCRIPT_PAGE).unwrap(), Caller::Operator);
    for method in [SEND, STOP].into_iter().chain(uploads::METHODS) {
        assert_eq!(
            admit(Some(&b), method).unwrap(),
            Caller::Device {
                class: "desktop".into(),
                fingerprint: DESKTOP_FINGERPRINT.into(),
            },
            "{method}"
        );
    }
}

/// The stamped desktop sends, stops and uploads as the desktop, its sends and uploads
/// bound to one fixed key, so an upload it began resumes after the app restarts.
#[test]
fn verified_desktop_sends_stops_and_uploads_as_the_desktop() {
    let b = desktop_binding();
    for method in [
        "session.enqueue_user_message",
        "session.stop",
        "session.stop_all",
        "session.promote_send",
        "upload.begin",
        "upload.chunk",
        "upload.finish",
        "upload.abort",
        "upload.status",
        "upload.place",
    ] {
        assert_eq!(
            admit(Some(&b), method).unwrap(),
            Caller::Device {
                class: "desktop".into(),
                fingerprint: DESKTOP_FINGERPRINT.into(),
            },
            "{method}"
        );
    }
}

#[test]
fn verified_desktop_refuses_unknown_operations() {
    assert_desktop_refuses("session.future_read");
}

/// Only Agent Coordination may have a chat forgotten, on a route of its own: no
/// app, not even the person's, and no other module.
#[test]
fn only_agent_coordination_may_forget_a_chat() {
    let forget = crate::removal::FORGET;
    let reserved = |module: &str| {
        let mut binding = desktop_binding();
        binding.0 = Some(Principal::Reserved {
            module_id: module.into(),
        });
        binding.4 = None;
        binding
    };
    assert!(admit(Some(&reserved("prefrontal")), forget).is_ok());
    assert_desktop_refuses(forget);
    let phone = binding("fed-phone:test");
    assert!(admit(Some(&phone), TRANSCRIPT_PAGE).is_ok());
    for binding in [phone, reserved("callosum"), reserved("magic-context")] {
        let refused = admit(Some(&binding), forget).unwrap_err();
        assert_eq!(refused.code, "carrier_op_not_permitted", "{binding:?}");
    }
    assert!(admit(None, forget).is_err());
}

/// Another app's stamp, or none, admits nothing, a plain local caller included: the
/// daemon can't tell such a caller from any other program on this computer. A plain
/// local caller is told it needs the trusted desktop's stamp, by prefrontal's code
/// for the same case.
#[test]
fn another_operator_app_or_none_is_refused_everything() {
    for app in [
        Some(subc_protocol::peer::OperatorApp::new("another-app", 123)),
        None,
    ] {
        let mut b = desktop_binding();
        b.4 = app;
        for principal in [Principal::Unverified, Principal::Direct] {
            b.0 = Some(principal);
            for method in METHODS
                .into_iter()
                .chain([SEND, STOP, STOP_ALL, PROMOTE, TAKE_BACK])
                .chain(uploads::METHODS)
                .chain(crate::commands::METHODS)
            {
                let code = if b.0 == Some(Principal::Direct) {
                    "operator_carrier_required"
                } else {
                    "carrier_op_not_permitted"
                };
                assert_eq!(
                    admit(Some(&b), method).unwrap_err().code,
                    code,
                    "{method} {:?}",
                    b.0
                );
            }
        }
    }
}

#[test]
fn restore_preview_only_accepts_direct_unscoped_requests() {
    let mut b = binding("fed-phone:fp");
    assert!(!restore_preview::local(None));
    assert!(!restore_preview::local(Some(&b)));
    b.0 = Some(Principal::Direct);
    assert!(restore_preview::local(Some(&b)));
    b.2 = Some(ScopeStamp::new(
        Principal::Reserved {
            module_id: "prefrontal".into(),
        },
        "scope",
        1,
        ScopeKind::Worker,
    ));
    assert!(!restore_preview::local(Some(&b)));
    b.2 = None;
    b.1 = RouteTarget::ManagementSurface {
        module_id: "other".into(),
    };
    assert!(!restore_preview::local(Some(&b)));
}

#[test]
fn verified_desktop_is_admitted_only_on_our_management_surface() {
    let mut b = desktop_binding();
    for target in [
        RouteTarget::ManagementSurface {
            module_id: "other".into(),
        },
        RouteTarget::InternalService {
            module_id: crate::MODULE_ID.into(),
            service_id: "other".into(),
        },
    ] {
        b.1 = target;
        for method in METHODS {
            assert_eq!(
                admit(Some(&b), method).unwrap_err().code,
                "carrier_op_not_permitted"
            );
        }
    }
}

/// The stamp admits the desktop to the reads, sends, Stop and uploads this test
/// serves (Stop everything, Send now and commands too, as `admit` checks): whatever a
/// send, Stop or upload answers here, it is never the admission refusal.
#[tokio::test]
async fn an_operator_app_stamp_admits_the_desktop_to_every_app_operation() {
    for method in METHODS
        .into_iter()
        .chain([SEND, STOP])
        .chain(uploads::METHODS)
    {
        let mut h = Harness::new();
        h.bind(7, 1, desktop_binding()).await;
        h.request(method, 1, params(method, "s")).await;
        let reply = h.next().await;
        if METHODS.contains(&method) {
            assert_eq!(
                reply.header.ty,
                if method.ends_with("watch") {
                    FrameType::StreamData
                } else {
                    FrameType::Response
                },
                "{method}: {}",
                body(&reply)
            );
        } else {
            assert_ne!(
                body(&reply)["code"],
                "carrier_op_not_permitted",
                "{method}: {}",
                body(&reply)
            );
        }
        h.finish().await;
    }
}

#[tokio::test]
async fn rebind_without_operator_app_does_not_retain_desktop_admission() {
    let mut h = Harness::new();
    h.bind(7, 1, desktop_binding()).await;
    let mut unstamped = desktop_binding();
    unstamped.4 = None;
    h.bind(7, 2, unstamped).await;
    h.request_on(7, 2, TRANSCRIPT_PAGE, 1, params(TRANSCRIPT_PAGE, "s"))
        .await;
    let reply = h.next().await;
    assert_eq!(reply.header.ty, FrameType::Error);
    assert_eq!(body(&reply)["code"], "carrier_op_not_permitted");
    assert_eq!(h.resolver.resolutions.load(Ordering::SeqCst), 0);
    h.finish().await;
}

// Callosum opens app routes only with a classified device, never for a local operator.
#[test]
fn a_carrier_without_device_facts_does_not_earn_app_admission() {
    let mut route = binding("operator");
    route.3 = None;
    assert!(admit_principal(Some(&route)).is_none());
}

#[tokio::test]
async fn app_reads_admit_unscoped_callosum_app_routes_only() {
    let mut cases = vec![];
    for label in ["fed-phone:fp", "fed-sim:fp", "fed-app:fp"] {
        cases.push((label, binding(label), true));
    }
    // Callosum's other device classes aren't the person's app: a paired
    // computer, a class it couldn't name, and any class added later until it is
    // named here.
    for label in [
        "operator", // Callosum does not attest local operators.
        "fed-:fp",
        "fed-phone:",
        "fed-computer:fp",
        "fed-unknown:fp",
        "fed-desktop:fp",
        "fed-future-device:fp",
    ] {
        cases.push((label, binding(label), false));
    }
    // A plain local caller without the desktop's stamp is any program on this
    // computer.
    let mut direct = binding("fed-phone:spoofed");
    direct.0 = Some(Principal::Direct);
    cases.push(("direct", direct, false));
    let mut unverified = binding("fed-phone:spoofed");
    unverified.0 = Some(Principal::Unverified);
    cases.push(("unverified", unverified, false));
    let mut absent = binding("fed-sim:spoofed");
    absent.0 = None;
    cases.push(("unattested", absent, false));
    for module in ["prefrontal-core", "thalamus-harness", "other"] {
        let mut b = binding("fed-phone:spoofed");
        b.0 = Some(Principal::Reserved {
            module_id: module.into(),
        });
        cases.push((module, b, false));
    }
    let mut scoped = binding("fed-phone:fp");
    scoped.2 = Some(ScopeStamp::new(
        Principal::Reserved {
            module_id: "prefrontal-core".into(),
        },
        "scope",
        1,
        ScopeKind::Worker,
    ));
    cases.push(("scoped", scoped, false));
    let mut wrong = binding("operator");
    wrong.1 = RouteTarget::ManagementSurface {
        module_id: "other".into(),
    };
    cases.push(("wrong module", wrong, false));
    let mut service = binding("operator");
    service.1 = RouteTarget::InternalService {
        module_id: crate::MODULE_ID.into(),
        service_id: "other".into(),
    };
    cases.push(("wrong surface", service, false));
    for (label, b, allowed) in cases {
        for method in METHODS.into_iter().chain([CHAT_WATCH, SEND]) {
            let mut h = Harness::new();
            h.bind(7, 1, b.clone()).await;
            h.request(method, 1, params(method, "s")).await;
            let reply = h.next().await;
            if allowed {
                assert_eq!(
                    reply.header.ty,
                    if method.ends_with("watch") {
                        FrameType::StreamData
                    } else {
                        FrameType::Response
                    },
                    "{label} {method}: {}",
                    body(&reply)
                );
                if method == TRANSCRIPT_PAGE || method == DETAILS {
                    assert!(h.resolver.source.reads.load(Ordering::SeqCst) > 0);
                }
                if method == SEND {
                    assert_eq!(body(&reply)["result"]["ok"], true, "{label}");
                    assert_eq!(h.sends.calls.load(Ordering::SeqCst), 3, "{label}");
                }
            } else {
                assert_eq!(reply.header.ty, FrameType::Error, "{label} {method}");
                let code = if label == "direct" {
                    "operator_carrier_required"
                } else {
                    "carrier_op_not_permitted"
                };
                assert_eq!(body(&reply)["code"], code, "{label} {method}");
                assert_eq!(h.resolver.resolutions.load(Ordering::SeqCst), 0);
                assert_eq!(h.resolver.source.reads.load(Ordering::SeqCst), 0);
                // A refused send reaches neither the session lookup nor a runner.
                assert_eq!(h.sends.opened.load(Ordering::SeqCst), 0, "{label}");
                assert_eq!(h.sends.calls.load(Ordering::SeqCst), 0, "{label}");
            }
            h.finish().await;
        }
    }
}

#[tokio::test]
async fn refused_callers_cannot_probe_session_existence_or_request_validity() {
    for method in METHODS.into_iter().chain([SEND]) {
        let mut h = Harness::new();
        let mut b = binding("fed-phone:spoofed");
        b.0 = Some(Principal::Unverified);
        h.bind(7, 1, b).await;
        let mut refusals = vec![];
        for params in [
            params(method, "s"),
            params(method, "missing"),
            json!({"session":42,"principal":"callosum"}),
            Value::Null,
        ] {
            h.request(method, 1, params).await;
            let reply = h.next().await;
            assert_eq!(reply.header.ty, FrameType::Error);
            refusals.push(body(&reply));
        }
        assert!(refusals.iter().all(|reply| reply == &refusals[0]));
        assert_eq!(refusals[0]["code"], "carrier_op_not_permitted");
        assert_eq!(h.resolver.resolutions.load(Ordering::SeqCst), 0);
        assert_eq!(h.resolver.source.reads.load(Ordering::SeqCst), 0);
        assert_eq!(h.app.watches.open_count(), 0);
        assert_eq!(h.sends.opened.load(Ordering::SeqCst), 0);
        assert_eq!(h.sends.calls.load(Ordering::SeqCst), 0);
        h.finish().await;
    }
}

/// A pasted log is an ordinary message, so a send may be far longer than a read.
/// What is too long is refused with the numbers an app needs to say so.
#[tokio::test(start_paused = true)]
async fn a_send_takes_a_long_text_and_a_refusal_names_the_limit() {
    let mut h = Harness::new();
    h.bind(7, 1, binding("fed-phone:fp")).await;
    let long = |method: &str, bytes: usize| {
        let mut params = params(method, "s");
        params["text"] = json!("\"".repeat(bytes));
        params
    };
    // Each quote takes two bytes on the wire, and those count.
    h.request(SEND, 1, long(SEND, 500_000)).await;
    let receipt = h.next().await;
    assert_eq!(
        receipt.header.ty,
        FrameType::Response,
        "{:?}",
        body(&receipt)
    );
    assert_eq!(body(&receipt)["result"]["ok"], true);
    for (method, most) in [
        (SEND, 1024 * 1024),
        (crate::removal::PREVIEW, 1024 * 1024),
        (TRANSCRIPT_PAGE, 64 * 1024),
    ] {
        h.request(method, 2, long(method, most / 2)).await;
        let refused = body(&h.next().await);
        assert_eq!(refused["code"], "invalid_request");
        assert_eq!(refused["detail"]["reason"], "request_too_large");
        assert_eq!(refused["detail"]["maxBytes"], most);
        assert!(refused["detail"]["bytes"].as_u64().unwrap() > most as u64);
    }
    h.finish().await;
}

#[test]
fn the_send_is_advertised_as_a_mutation_beside_the_reads() {
    let manifest = serde_json::to_value(crate::manifest::manifest().unwrap()).unwrap();
    let surface = manifest["provides"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["role"] == "management_surface")
        .unwrap();
    let send = surface["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["name"] == SEND)
        .expect("the send is advertised");
    assert_eq!(send["kind"], "mutate");
    assert!(manifest["operation_delivery"][SEND].is_null());
}

/// A chat watch's end is logged at INFO with how it ended, which view it read
/// and how many notices reached the app. It tells a phone that missed a change
/// from one that was never told.
#[tokio::test(start_paused = true)]
async fn a_watch_logs_its_end_with_the_notices_it_sent() {
    let log = crate::test_tracing::Lines::default();
    let _guard = crate::test_tracing::enter(log.clone());
    let mut h = Harness::new();
    h.bind(7, 1, binding("fed-phone:fp")).await;
    h.request(CHAT_WATCH, 1, params(CHAT_WATCH, "s")).await;
    assert_eq!(h.next().await.header.ty, FrameType::StreamData);
    h.cancel(7, 1, 1);
    let ended = h.next().await;
    assert_eq!(
        (ended.header.corr, ended.header.ty),
        (1, FrameType::StreamEnd)
    );
    h.barrier().await;
    let end = log
        .find("app watch ended", "method=session.chat_watch")
        .expect("the watch's end is logged");
    for field in [
        "level=INFO",
        "session=s",
        "caller=phone:fp",
        "end=\"cancelled\"",
        "notices=1",
        "view=\"full\"",
    ] {
        assert!(end.contains(field), "missing {field}: {end}");
    }
    h.finish().await;
}

#[tokio::test]
async fn a_watch_past_either_limit_is_refused_and_slots_free_when_watches_end() {
    use occipital_app_reader::watches::{MAX_OPEN_WATCHES, MAX_ROUTE_WATCHES};
    let mut h = Harness::new();
    h.bind(7, 1, binding("fed-phone:fp")).await;
    // One route holds at most 24, so the daemon always has requests in flight
    // left for its reads and sends.
    let mut corr = 0;
    for _ in 0..MAX_ROUTE_WATCHES {
        corr += 1;
        h.request(CHAT_WATCH, corr, params(CHAT_WATCH, "s")).await;
        assert_eq!(h.next().await.header.ty, FrameType::StreamData);
    }
    corr += 1;
    h.request(CHAT_WATCH, corr, params(CHAT_WATCH, "s")).await;
    let refusal = h.next().await;
    assert_eq!(refusal.header.ty, FrameType::Error);
    assert_eq!(refusal.header.corr, corr);
    assert_eq!(body(&refusal)["code"], "watch_capacity");
    // Other routes fill the module, each within its own limit.
    let mut channel = 7;
    let mut on_channel = MAX_ROUTE_WATCHES;
    for _ in MAX_ROUTE_WATCHES..MAX_OPEN_WATCHES {
        if on_channel == MAX_ROUTE_WATCHES {
            channel += 1;
            on_channel = 0;
            h.bind(channel, 1, binding("fed-phone:fp")).await;
        }
        corr += 1;
        on_channel += 1;
        h.request_on(channel, 1, CHAT_WATCH, corr, params(CHAT_WATCH, "s"))
            .await;
        assert_eq!(h.next().await.header.ty, FrameType::StreamData);
    }
    assert_eq!(h.app.watches.open_count(), MAX_OPEN_WATCHES);
    // A route holding none is refused once the module holds its limit.
    channel += 1;
    h.bind(channel, 1, binding("fed-phone:fp")).await;
    corr += 1;
    h.request_on(channel, 1, CHAT_WATCH, corr, params(CHAT_WATCH, "s"))
        .await;
    let refusal = h.next().await;
    assert_eq!(refusal.header.ty, FrameType::Error);
    assert_eq!(refusal.header.corr, corr);
    assert_eq!(body(&refusal)["code"], "watch_capacity");
    h.cancel(7, 1, 1);
    let ended = h.next().await;
    assert_eq!(ended.header.ty, FrameType::StreamEnd);
    assert_eq!(ended.header.corr, 1);
    corr += 1;
    h.request(CHAT_WATCH, corr, params(CHAT_WATCH, "s")).await;
    h.barrier().await;
    assert_eq!(h.app.watches.open_count(), MAX_OPEN_WATCHES);
    h.finish().await;
}

async fn open_two(h: &mut Harness) {
    h.bind(7, 1, binding("fed-sim:fp")).await;
    for corr in [1, 2] {
        h.request(CHAT_WATCH, corr, params(CHAT_WATCH, "s")).await;
        assert_eq!(h.next().await.header.ty, FrameType::StreamData);
    }
    assert_eq!(h.app.watches.open_count(), 2);
}

/// A watch's log lines name the device it served by class and the start of its
/// pairing fingerprint, and the signed desktop as `desktop`.
#[test]
fn a_watch_names_its_caller() {
    assert_eq!(
        super::watch_caller(Some(&binding("fed-phone:baa6a4f7c0ffee11"))),
        "phone:baa6a4f7"
    );
    assert_eq!(
        super::watch_caller(Some(&binding("fed-sim:ac2a"))),
        "sim:ac2a"
    );
    assert_eq!(
        super::watch_caller(Some(&binding("fed-computer:ab"))),
        "unknown"
    );
    assert_eq!(super::watch_caller(None), "unknown");
}

async fn ends(h: &mut Harness) {
    let mut corrs = vec![];
    for _ in 0..2 {
        let reply = h.next().await;
        assert_eq!(reply.header.ty, FrameType::StreamEnd);
        assert!(reply.body.is_empty());
        corrs.push(reply.header.corr);
    }
    corrs.sort();
    assert_eq!(corrs, [1, 2]);
}

#[tokio::test]
async fn cancel_ends_only_the_matching_watch() {
    let mut h = Harness::new();
    open_two(&mut h).await;
    h.cancel(7, 9, 1);
    h.barrier().await;
    assert_eq!(h.app.watches.open_count(), 2);
    for corr in [1, 2] {
        h.cancel(7, 1, corr);
        let ended = h.next().await;
        assert_eq!(ended.header.ty, FrameType::StreamEnd);
        assert_eq!(ended.header.corr, corr);
    }
    h.finish().await;
}

/// A route going ends its watches, and only its own.
#[tokio::test]
async fn a_gone_route_ends_its_watches() {
    let mut h = Harness::new();
    open_two(&mut h).await;
    h.bind(8, 1, binding("fed-sim:fp")).await;
    h.request_on(8, 1, CHAT_WATCH, 3, params(CHAT_WATCH, "s"))
        .await;
    assert_eq!(h.next().await.header.ty, FrameType::StreamData);
    assert_eq!(h.app.watches.open_count(), 3);
    h.connection.end_route(7, 2);
    h.barrier().await;
    assert_eq!(h.app.watches.open_count(), 3);
    h.connection.end_route(7, 1);
    ends(&mut h).await;
    h.barrier().await;
    assert_eq!(h.app.watches.open_count(), 1);
    h.finish().await;
}

#[tokio::test]
async fn module_shutdown_ends_every_open_watch_with_stream_end() {
    let mut h = Harness::new();
    open_two(&mut h).await;
    h.app.shutdown();
    ends(&mut h).await;
    h.connection.join().await;
    assert_eq!(h.app.watches.open_count(), 0);
    h.request(CHAT_WATCH, 3, params(CHAT_WATCH, "s")).await;
    assert_eq!(body(&h.next().await)["code"], "module_stopping");
}

/// A resolver that knows no session: every lookup is refused `session_unknown`, as for
/// a session no runner this reader serves hosts.
struct Unknown;

#[async_trait]
impl SourceResolver for Unknown {
    async fn resolve(
        &self,
        _: &str,
        _: Option<&str>,
    ) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError> {
        panic!("the chat list asks by reference");
    }

    async fn reference(&self, _: &str, _: Option<&str>) -> Result<resolve::SessionRef, ReadError> {
        Err(
            ReadError::new("session_unknown", "no runner this reader serves hosts it")
                .with_detail(json!({"runner": null})),
        )
    }
}

/// A request refused at admission leaves one WARN line naming what the daemon
/// attested on its route, and a caller that keeps retrying the same way leaves
/// no more within the minute.
#[tokio::test]
async fn an_admission_refusal_is_logged_once_a_minute() {
    let (log, _capture) = super::observe::tests::capture();
    let mut route = desktop_binding();
    // A principal no other test uses, so the minute's throttle is this test's own.
    route.0 = Some(Principal::Reserved {
        module_id: "admission-log-test".into(),
    });
    route.4 = None;
    let mut h = Harness::new();
    h.bind(7, 1, route).await;
    for corr in 1..=3 {
        h.request(TRANSCRIPT_PAGE, corr, params(TRANSCRIPT_PAGE, "s"))
            .await;
        let reply = h.next().await;
        assert_eq!(body(&reply)["code"], "carrier_op_not_permitted");
    }
    h.finish().await;
    let text = log.text();
    assert_eq!(
        text.matches("app request refused at admission").count(),
        1,
        "{text}"
    );
    assert!(
        text.contains("level=WARN")
            && text.contains("code=\"carrier_op_not_permitted\"")
            && text.contains("principal=\"reserved:admission-log-test\"")
            && text.contains("operator_app=\"none\""),
        "{text}"
    );
}

/// A watch on a session the reader refuses ends at once with that refusal, and
/// the opening is logged like a read, with its outcome.
#[tokio::test]
async fn a_watch_on_a_refused_session_ends_at_once_and_is_logged() {
    let app = Arc::new(AppReader::new(Arc::new(Unknown)));
    {
        let method = CHAT_WATCH;
        let (log, _capture) = super::observe::tests::capture();
        let mut request = params(method, "ses_gone");
        request["harness"] = json!("opencode2");
        let frame = serve_frame(&app, method, &request, 1, Duration::from_secs(5)).await;
        assert_eq!(
            frame.header.ty,
            FrameType::Error,
            "{method}: {}",
            String::from_utf8_lossy(&frame.body)
        );
        let error = String::from_utf8_lossy(&frame.body).into_owned();
        assert!(error.contains("session_unknown"), "{method}: {error}");
        let text = log.text();
        assert!(
            text.contains(&format!("method={method}"))
                && text.contains("outcome=\"session_unknown\"")
                && text.contains("level=WARN"),
            "{method}: {text}"
        );
    }
}

/// An operation the module declares is one it answers: a request naming it is
/// parsed, never refused as unknown.
#[test]
fn every_declared_operation_is_served() {
    for operation in operations().into_iter().chain(module_operations()) {
        let body = json!({"method": operation.name, "params": {}});
        let taken = request(serde_json::to_vec(&body).unwrap(), false);
        assert!(taken.is_ok(), "{} is declared, not served", operation.name);
    }
}
