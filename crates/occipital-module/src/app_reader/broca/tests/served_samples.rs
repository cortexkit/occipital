//! Serving and checking the sample sets the apps pin, in
//! `occipital-app-reader/test-vectors/`.
//!
//! A sample test sends each request through the app reader's own serving path,
//! as a phone's route would, and keeps the reply bytes the app receives. It then
//! compares every file with the committed set, so the reader can't drift from
//! what the apps pinned. With `OCCIPITAL_WRITE_SAMPLES` set to a folder, it
//! writes the set into `<folder>/<set name>/` instead. A published set never
//! changes: a reader change that alters its bytes needs a new set under a new
//! name.
//!
//! The sets named in [`EVENTS`] are also written as event lists, one line for
//! each request the app sends and each frame it receives, in order, into the
//! set `phone-reader-events-v1`. The apps' shared chat rules replay those.

use super::*;
use std::collections::HashMap;
use std::path::PathBuf;
use subc_protocol::{BindIdentity, Flags, Frame, FrameType, Principal, Priority};

/// The set of event lists, and the sample sets it is written from: each one's
/// name and the name of its list. Those from the first pair of equal names on have no sample set; the
/// `event_cases` tests write only their lists. Its README says what a line
/// holds.
const EVENTS_SET: &str = "phone-reader-events-v1";
const EVENTS: [(&str, &str); 16] = [
    (
        "phone-reader-say-pending-v1",
        "message-before-its-tools-end",
    ),
    ("phone-reader-call-outcomes-v1", "each-tool-ends-by-itself"),
    ("phone-reader-live-ids-v3", "pi-renames-a-live-step"),
    ("phone-reader-live-reattach-v2", "live-feed-reopened"),
    (
        "phone-reader-claim-retry-v3",
        "history-rewritten-during-a-claim",
    ),
    ("phone-reader-send-held-v1", "messages-wait-for-the-runner"),
    ("late-piece-of-an-old-watch", "late-piece-of-an-old-watch"),
    (
        "runner-restarts-during-a-reply",
        "runner-restarts-during-a-reply",
    ),
    (
        "harness-writes-on-through-a-restart",
        "harness-writes-on-through-a-restart",
    ),
    ("fonso-switches-its-harness", "fonso-switches-its-harness"),
    ("chat-left-and-opened-again", "chat-left-and-opened-again"),
    ("older-page-during-a-reply", "older-page-during-a-reply"),
    (
        "older-page-crosses-a-rewrite",
        "older-page-crosses-a-rewrite",
    ),
    ("older-page-overtaken", "older-page-overtaken"),
    ("newest-page-of-hidden-work", "newest-page-of-hidden-work"),
    ("call-id-used-again", "call-id-used-again"),
];

fn sample_sets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../occipital-app-reader/test-vectors")
}

/// A phone's route, as Callosum binds it.
fn phone() -> super::super::super::RouteBinding {
    (
        Some(Principal::Reserved {
            module_id: "callosum".into(),
        }),
        RouteTarget::ManagementSurface {
            module_id: crate::MODULE_ID.into(),
        },
        None,
        Some(BindIdentity::new("fed-phone:test", "caller")),
        None,
    )
}

pub(super) fn decoded(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

/// One sample set being served: the requests sent so far and the reply bytes
/// kept for each.
pub(crate) struct Served {
    set: &'static str,
    /// The route requests arrive on: a phone's, unless [`Self::on_route`] names another.
    route: super::super::super::RouteBinding,
    connection: super::super::super::tests::Connection,
    tx: mpsc::Sender<Frame>,
    rx: mpsc::Receiver<Frame>,
    files: Vec<(String, Vec<u8>)>,
    /// The event list so far, when it began, and which stream each request
    /// id names now.
    events: String,
    began: tokio::time::Instant,
    streams: HashMap<u64, usize>,
    sent: usize,
}

impl Served {
    pub(crate) fn new(set: &'static str, app: Arc<super::super::super::AppReader>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        Self {
            set,
            route: phone(),
            connection: super::super::super::tests::Connection::new(app),
            tx,
            rx,
            files: Vec::new(),
            events: String::new(),
            began: tokio::time::Instant::now(),
            streams: HashMap::new(),
            sent: 0,
        }
    }

    /// Add one line to the event list: when, on which stream, and what.
    fn event(&mut self, at: Duration, stream: usize, what: &str, body: Value) {
        let at = at.as_millis() as u64;
        let line = json!({"at": at, "stream": stream, what: body});
        self.events.push_str(&line.to_string());
        self.events.push('\n');
    }

    /// Move the reply to request `corr` to the end of the event list, as if it
    /// had been overtaken on its way to a phone. Chat Views itself answers in
    /// the order it is asked, so no recording has it there.
    pub(super) fn overtaken(&mut self, corr: u64) {
        let stream = self.streams[&corr];
        let mut lines: Vec<Value> = self
            .events
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let at = lines
            .iter()
            .position(|line| line["stream"] == stream && line.get("reply").is_some())
            .unwrap();
        let reply = lines.remove(at)["reply"].clone();
        self.events = lines.iter().map(|line| format!("{line}\n")).collect();
        self.event(self.began.elapsed(), stream, "reply", reply);
    }

    /// Add a frame the app received to the event list.
    fn received(&mut self, at: Duration, frame: &Frame) {
        let stream = self.streams[&frame.header.corr];
        let what = match frame.header.ty {
            FrameType::Response => "reply",
            FrameType::StreamData => "notice",
            FrameType::StreamEnd => "end",
            FrameType::Error => "error",
            other => panic!("the app got a frame of type {other:?}"),
        };
        let body = if frame.body.is_empty() {
            Value::Null
        } else {
            decoded(&super::claude_code_samples::fixed_clock(frame.body.clone()))
        };
        self.event(at, stream, what, body);
    }

    /// Serve the requests that follow through `app`, keeping the files kept so
    /// far: for a set whose cases each need a runner of their own.
    pub(crate) fn serve_with(&mut self, app: Arc<super::super::super::AppReader>) {
        self.connection = super::super::super::tests::Connection::new(app);
    }

    /// Serve every request on `route` instead of the phone's default one.
    pub(crate) fn on_route(mut self, route: super::super::super::RouteBinding) -> Self {
        self.route = route;
        self
    }

    /// Send `request` (`{method, params}`) as request `corr` on the set's route.
    pub(crate) async fn send(&mut self, corr: u64, request: &Value) {
        self.send_with(corr, request, None).await;
    }

    /// Send `request` with `payload` after it, as an upload's piece travels
    /// beside its request.
    pub(crate) async fn send_with(&mut self, corr: u64, request: &Value, payload: Option<Vec<u8>>) {
        self.sent += 1;
        self.streams.insert(corr, self.sent);
        self.event(self.began.elapsed(), self.sent, "request", request.clone());
        let frame = Frame::build(
            FrameType::Request,
            Flags::new(false, Priority::Interactive, false),
            1,
            1,
            corr,
            request.to_string().into_bytes(),
        )
        .unwrap();
        self.connection
            .dispatch(
                frame,
                Some(self.route.clone()),
                request["method"].as_str().unwrap().into(),
                request["params"].clone(),
                payload,
                &self.tx,
            )
            .await
            .unwrap();
    }

    /// The next frame for request `corr`, as the app receives it, or `None` if
    /// none comes within `wait`.
    pub(crate) async fn next(&mut self, corr: u64, wait: Duration) -> Option<(FrameType, Vec<u8>)> {
        tokio::time::timeout(wait, async {
            loop {
                let frame = self.rx.recv().await.unwrap();
                self.received(self.began.elapsed(), &frame);
                if frame.header.corr == corr {
                    return (frame.header.ty, frame.body);
                }
            }
        })
        .await
        .ok()
    }

    /// Every frame for any request, in the order the app receives them, until
    /// none has come for `quiet`: for watches whose frames interleave, which
    /// [`Served::next`] would drop for every request but one.
    pub(crate) async fn drain(&mut self, quiet: Duration) -> Vec<(u64, FrameType, Vec<u8>)> {
        let mut frames = Vec::new();
        while let Ok(Some(frame)) = tokio::time::timeout(quiet, self.rx.recv()).await {
            frames.push((self.began.elapsed(), frame));
        }
        // Two watches told of one thing at once are told by tasks of their
        // own, in either order; a list keeps the order of their requests.
        let mut listed: Vec<_> = frames.iter().collect();
        listed.sort_by_key(|(at, frame)| (at.as_millis(), self.streams[&frame.header.corr]));
        for (at, frame) in listed {
            self.received(*at, frame);
        }
        frames
            .into_iter()
            .map(|(_, frame)| (frame.header.corr, frame.header.ty, frame.body))
            .collect()
    }

    /// The app's Cancel for request `corr`.
    pub(super) fn cancel(&mut self, corr: u64) {
        let stream = self.streams[&corr];
        self.event(self.began.elapsed(), stream, "cancel", Value::Null);
        self.connection.cancel((1, 1, corr));
    }

    /// Send `request` and return its one reply, which must be a response.
    pub(super) async fn read(&mut self, corr: u64, request: &Value) -> Vec<u8> {
        self.send(corr, request).await;
        let (ty, reply) = self.next(corr, Duration::from_secs(5)).await.unwrap();
        assert_eq!(
            ty,
            FrameType::Response,
            "{}",
            String::from_utf8_lossy(&reply)
        );
        reply
    }

    /// Keep `bytes` as the file `name`, for a set whose files aren't each one
    /// request beside its reply.
    pub(crate) fn keep_file(&mut self, name: &str, bytes: Vec<u8>) {
        self.files.push((name.into(), bytes));
    }

    /// Keep `reply` as the sample `name`, beside the request that produced it.
    pub(crate) fn keep(&mut self, name: &str, request: &Value, reply: Vec<u8>) {
        self.files.push((
            format!("{name}.request.json"),
            request.to_string().into_bytes(),
        ));
        self.files.push((format!("{name}.json"), reply));
    }

    /// Compare every kept file and the checksums with the committed set, or
    /// write the set when `OCCIPITAL_WRITE_SAMPLES` names a folder.
    pub(crate) fn check(mut self) {
        self.check_events();
        self.files.sort();
        let sums: String = self
            .files
            .iter()
            .map(|(name, bytes)| format!("{:x}  {name}\n", Sha256::digest(bytes)))
            .collect();
        if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
            let folder = PathBuf::from(folder).join(self.set);
            std::fs::create_dir_all(&folder).unwrap();
            for (name, bytes) in &self.files {
                std::fs::write(folder.join(name), bytes).unwrap();
            }
            std::fs::write(folder.join("SHA256SUMS"), &sums).unwrap();
            return;
        }
        let root = sample_sets().join(self.set);
        for (name, bytes) in &self.files {
            assert_eq!(
                &std::fs::read(root.join(name)).unwrap(),
                bytes,
                "{name} is no longer what the reader serves"
            );
        }
        assert_eq!(
            std::fs::read_to_string(root.join("SHA256SUMS")).unwrap(),
            sums
        );
    }

    /// Compare the event list with the committed one, or write it, when this
    /// set has one.
    pub(super) fn check_events(&self) {
        let Some((_, case)) = EVENTS.iter().find(|(set, _)| *set == self.set) else {
            return;
        };
        let name = format!("{case}.jsonl");
        if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
            let folder = PathBuf::from(folder).join(EVENTS_SET);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name), &self.events).unwrap();
            return;
        }
        assert_eq!(
            std::fs::read_to_string(sample_sets().join(EVENTS_SET).join(&name)).unwrap(),
            self.events,
            "{name} is no longer what the app sends and receives"
        );
    }
}

/// Every event list belongs to a set, and the checksums cover each of them.
#[test]
fn the_event_lists_keep_their_checksums() {
    let root = sample_sets().join(EVENTS_SET);
    let mut names: Vec<String> = EVENTS
        .iter()
        .map(|(_, case)| format!("{case}.jsonl"))
        .collect();
    names.sort();
    let sums: String = names
        .iter()
        .map(|name| {
            let bytes = std::fs::read(root.join(name)).unwrap();
            format!("{:x}  {name}\n", Sha256::digest(bytes))
        })
        .collect();
    assert_eq!(
        std::fs::read_to_string(root.join("SHA256SUMS")).unwrap(),
        sums
    );
}
