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
//! A request for a page of messages, or for the records and notices beside them,
//! which no app sends, is answered with what the chat list reads its entries
//! from ([`super::RECORDS`]), and never kept as a file: it lets a test look at
//! the rows and cards a runner's or a provider's recording becomes.

use super::*;
use std::path::PathBuf;
use subc_protocol::{BindIdentity, Flags, Frame, FrameType, Principal, Priority};

/// Whether only a test can send `request`: one for a page of messages, not for
/// one whole message, or for the records and notices beside them.
fn is_ours(request: &Value) -> bool {
    let method = request["method"].as_str().unwrap_or_default();
    [super::RECORDS, super::NOTICES, super::WAKES].contains(&method)
        || method == super::super::super::TRANSCRIPT_PAGE
            && request["params"].get("messageOrdinal").is_none()
}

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
    app: Arc<super::super::super::AppReader>,
    connection: super::super::super::tests::Connection,
    tx: mpsc::Sender<Frame>,
    rx: mpsc::Receiver<Frame>,
    files: Vec<(String, Vec<u8>)>,
}

impl Served {
    pub(crate) fn new(set: &'static str, app: Arc<super::super::super::AppReader>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        Self {
            set,
            route: phone(),
            connection: super::super::super::tests::Connection::new(app.clone()),
            app,
            tx,
            rx,
            files: Vec::new(),
        }
    }

    /// Serve the requests that follow through `app`, keeping the files kept so
    /// far: for a set whose cases each need a runner of their own.
    pub(crate) fn serve_with(&mut self, app: Arc<super::super::super::AppReader>) {
        self.connection = super::super::super::tests::Connection::new(app.clone());
        self.app = app;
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
        if is_ours(request) {
            let method = request["method"].as_str().unwrap();
            let outcome = match self.app.read(method, request["params"].clone()).await {
                Ok(page) => super::super::super::route::result_outcome(page),
                Err(error) => super::super::super::route::error_outcome(&error),
            };
            let frame = super::super::super::tests::terminal((1, 1, corr), outcome);
            self.tx.send(frame).await.unwrap();
            return;
        }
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
            frames.push(frame);
        }
        frames
            .into_iter()
            .map(|frame| (frame.header.corr, frame.header.ty, frame.body))
            .collect()
    }

    /// The app's Cancel for request `corr`.
    pub(super) fn cancel(&mut self, corr: u64) {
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

    /// Keep `reply` as the sample `name`, beside the request that produced it,
    /// unless no app sends such a request.
    pub(crate) fn keep(&mut self, name: &str, request: &Value, reply: Vec<u8>) {
        if is_ours(request) {
            return;
        }
        self.files.push((
            format!("{name}.request.json"),
            request.to_string().into_bytes(),
        ));
        self.files.push((format!("{name}.json"), reply));
    }

    /// Compare every kept file and the checksums with the committed set, or
    /// write the set when `OCCIPITAL_WRITE_SAMPLES` names a folder.
    pub(crate) fn check(mut self) {
        if self.files.is_empty() {
            // The case only asks what no app asks for. What it asserts itself
            // counts, and there is no set of it for the apps.
            let stale = sample_sets().join(self.set).exists();
            assert!(!stale, "{}: no test compares this set", self.set);
            return;
        }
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
            let published = std::fs::read(root.join(name)).unwrap();
            assert_eq!(
                String::from_utf8_lossy(&published),
                String::from_utf8_lossy(bytes),
                "{name} is no longer what the reader serves"
            );
        }
        // A set published while apps still asked for pages holds those, too.
        let published = std::fs::read_to_string(root.join("SHA256SUMS")).unwrap();
        for line in sums.lines() {
            assert!(published.lines().any(|kept| kept == line), "{line}");
        }
    }
}
