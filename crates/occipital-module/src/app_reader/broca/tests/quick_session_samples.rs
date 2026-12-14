//! The sample set `phone-reader-quick-session-v1`: a quick session, a chat no
//! agent owns, as the apps get it through Chat Views. Entorhinal has no record
//! of it, so Chat Views opens it on its runner, whose plan names Chat Views a
//! reader and a sender. Its README says what each file shows.
//!
//! Each runner's recording is its own real replies to that chat, copied
//! unchanged with their checksums: Model Runner's
//! (`tests/data/broca-quick-session-direct-v1/`, each request beside its
//! reply) and Thalamus's on OpenCode 2
//! (`tests/data/thalamus-quick-session-direct-v1.1/`, numbered replies). They
//! stand in for the runner, so every reply byte is what the module's handlers
//! serve.

use super::ordered_samples::store;
use super::served_samples::{decoded, Served};
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;
use crate::app_reader::{DETAILS, SEND, STOP, TRANSCRIPT_PAGE};
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-quick-session-v1";
const NOW: i64 = 1_797_282_400_000;
const SESSION: &str = "quick-session";

/// One runner's recording: the name its files take in the set, its folder,
/// the first digits of its checksum file's own digest, the harness the app
/// names, and the file each recorded answer is in.
struct Recording {
    name: &'static str,
    folder: &'static str,
    sums: &'static str,
    harness: &'static str,
    runner: &'static str,
    describe: &'static str,
    head: &'static str,
    read: &'static str,
    send: &'static str,
    refused_send: &'static str,
    cancel: &'static str,
    never_head: &'static str,
    never_read: &'static str,
    /// Model Runner's: a chat deleted, and a name found under two projects.
    deleted: Option<&'static str>,
    ambiguous: Option<&'static str>,
    /// Thalamus's: the head and page once the owner released the chat.
    released: Option<(&'static str, &'static str)>,
}

const RECORDINGS: &[Recording] = &[
    Recording {
        name: "model-runner",
        folder: "broca-quick-session-direct-v1",
        sums: "f3f03a4e6299400e",
        harness: "broca",
        runner: "broca",
        describe: "role.describe.reply.json",
        head: "session.head.reply.json",
        read: "session.read.picture.reply.json",
        send: "session.send.follow-up.reply.json",
        refused_send: "session.send.not-granted.reply.json",
        cancel: "run.cancel.reply.json",
        never_head: "session.head.never-created.reply.json",
        never_read: "session.read.never-created.reply.json",
        deleted: Some("session.read.deleted.reply.json"),
        ambiguous: Some("route.open.ambiguous.reply.json"),
        released: None,
    },
    Recording {
        name: "opencode2",
        folder: "thalamus-quick-session-direct-v1.1",
        sums: "e29dea1101b69734",
        harness: "opencode2",
        runner: "thalamus-harness",
        describe: "01-role-describe.json",
        head: "02-session-head.json",
        read: "21-read-picture.json",
        send: "07-session-send.json",
        refused_send: "24-send-unlisted-chat.json",
        cancel: "12-run-cancel.json",
        never_head: "25-head-never-held.json",
        never_read: "26-read-never-held.json",
        deleted: None,
        ambiguous: None,
        released: Some(("28-head-after-release.json", "29-read-after-release.json")),
    },
];

fn folder(recording: &Recording) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(recording.folder)
}

/// A recorded reply: `{"result": …}`, or a refusal `{code, message, detail?}`.
fn recorded(recording: &Recording, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(folder(recording).join(name)).unwrap()).unwrap()
}

fn answer(reply: Value) -> Result<Value, RunnerError> {
    match reply.get("result") {
        Some(result) => Ok(result.clone()),
        None => Err(RunnerError::Refused {
            code: reply["code"].as_str().unwrap().into(),
            message: reply["message"].as_str().unwrap_or_default().into(),
            detail: reply.get("detail").cloned(),
        }),
    }
}

#[test]
fn the_quick_session_recordings_keep_their_checksums() {
    for recording in RECORDINGS {
        let sums = std::fs::read(folder(recording).join("SHA256SUMS")).unwrap();
        assert!(
            format!("{:x}", Sha256::digest(&sums)).starts_with(recording.sums),
            "{}",
            recording.name
        );
        for line in String::from_utf8(sums).unwrap().lines() {
            let (expected, file) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(folder(recording).join(file)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{file}");
        }
    }
}

/// The runner as the send path and Stop reach it: its recorded head and
/// description, and its answers to the sends, in order, and to the Stop.
struct Recorded {
    reference: SessionRef,
    head: Value,
    describe: Value,
    sends: Mutex<std::collections::VecDeque<Result<Value, RunnerError>>>,
    cancel: Value,
}

#[async_trait]
impl SendTarget for Recorded {
    fn reference(&self) -> &SessionRef {
        &self.reference
    }

    async fn call(&self, method: &'static str, _: Value) -> Result<Value, RunnerError> {
        match method {
            "session.head" => Ok(self.head.clone()),
            "role.describe" => Ok(self.describe.clone()),
            "session.send" => self.sends.lock().unwrap().pop_front().unwrap(),
            "run.cancel" => Ok(self.cancel.clone()),
            other => panic!("the sender called {other}"),
        }
    }
}

struct OneChat(Arc<Recorded>);

#[async_trait]
impl SendTargets for OneChat {
    async fn open(&self, _: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        Ok(self.0.clone())
    }
}

/// The runner as reads reach it, with a send path, as a session whose plan
/// names this module a sender.
struct QuickRoutes(Arc<FakeRoute>, Arc<Recorded>);

#[async_trait]
impl BrocaRoutes for QuickRoutes {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        assert!(resolved.is_unrecorded(), "{:?}", resolved.reference);
        Ok(self.0.clone())
    }

    fn sender(&self, _: &Resolved) -> Option<Arc<dyn SendTarget>> {
        Some(self.1.clone())
    }
}

/// The chat of `recording`: reads from its recorded head and page, and sends
/// and Stop answered by its recorded replies, with Entorhinal holding no
/// record of it.
fn chat(recording: &Recording) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let describe = recorded(recording, recording.describe)["result"].clone();
    let head = recorded(recording, recording.head)["result"].clone();
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: recording.runner.into(),
            session: SESSION.into(),
        },
        head: head.clone(),
        describe: describe.clone(),
        sends: Mutex::new(
            [
                answer(recorded(recording, recording.send)),
                answer(recorded(recording, recording.refused_send)),
            ]
            .into(),
        ),
        cancel: recorded(recording, recording.cancel)["result"].clone(),
    });
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe);
    *route.run_state.lock().unwrap() = Value::Null;
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    store(&route, &recorded(recording, recording.read)["result"]);
    let dir = tempfile::tempdir().unwrap();
    let receipts =
        Receipts::open(crate::store::tests::shared(&dir.path().join("store.db"))).unwrap();
    // The store stays open for the test's life: the sender holds it.
    std::mem::forget(dir);
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(runner.clone())),
        Some(receipts),
        Arc::new(|| NOW),
    ));
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(NoRecords { fails: false }))),
            Arc::new(QuickRoutes(route.clone(), runner)),
        )),
        sender,
    ));
    (app, route)
}

/// Send `request` and take its one reply frame: its type and bytes.
async fn exchange(served: &mut Served, corr: u64, request: &Value) -> (FrameType, Vec<u8>) {
    served.send(corr, request).await;
    served.next(corr, Duration::from_secs(5)).await.unwrap()
}

#[tokio::test]
async fn the_quick_session_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    for recording in RECORDINGS {
        let (app, route) = chat(recording);
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        let params = |session: &str, extra: Value| {
            let mut params = json!({"session": session, "harness": recording.harness});
            for (name, value) in extra.as_object().unwrap() {
                params[name] = value.clone();
            }
            params
        };
        let page = |session: &str| json!({"method": TRANSCRIPT_PAGE, "params": params(session, json!({"limit": 20}))});
        let details = |session: &str| {
            json!({"method": DETAILS,
                "params": params(session, json!({"commandSubject": true}))})
        };
        let name = |file: &str| format!("{}-{file}", recording.name);

        // 01: the newest page, read straight from the runner.
        corr += 1;
        let request = page(SESSION);
        let reply = served.read(corr, &request).await;
        let rows = decoded(&reply)["result"]["messages"]
            .as_array()
            .unwrap()
            .len();
        assert!(rows > 0, "{}", String::from_utf8_lossy(&reply));
        served.keep(&name("01-page"), &request, reply);

        // 02: the session facts: the plan's grant as `sender`, no command
        // subject.
        corr += 1;
        let request = details(SESSION);
        let reply = served.read(corr, &request).await;
        let facts = &decoded(&reply)["result"];
        assert_eq!(facts["sender"]["interrupt"], true, "{facts}");
        assert!(facts.get("subject").is_none(), "{facts}");
        served.keep(&name("02-details"), &request, reply);

        // 03: a message the person sends, accepted by the runner.
        corr += 1;
        let request = json!({"method": SEND, "params": params(SESSION,
            json!({"text": "And the second shelf?", "clientMessageId": "quick-second"}))});
        let (ty, reply) = exchange(served, corr, &request).await;
        assert_eq!(
            ty,
            FrameType::Response,
            "{}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(&name("03-send"), &request, reply);

        // 04: Stop, which the plan's `interrupt` lets this module make.
        corr += 1;
        let request = json!({"method": STOP, "params": params(SESSION,
            json!({"runId": "run-quick", "clientRequestId": "quick-stop"}))});
        let (ty, reply) = exchange(served, corr, &request).await;
        assert_eq!(
            ty,
            FrameType::Response,
            "{}",
            String::from_utf8_lossy(&reply)
        );
        assert_eq!(decoded(&reply)["result"]["state"], "stopped");
        served.keep(&name("04-stop"), &request, reply);

        // 05: a send on a chat whose plan doesn't name this module a sender.
        corr += 1;
        let request = json!({"method": SEND, "params": params(SESSION,
            json!({"text": "Is anyone there?", "clientMessageId": "quick-unlisted"}))});
        let (ty, reply) = exchange(served, corr, &request).await;
        assert_eq!(ty, FrameType::Error, "{}", String::from_utf8_lossy(&reply));
        assert_eq!(decoded(&reply)["code"], "enqueue_not_authorized");
        served.keep(&name("05-send-not-granted"), &request, reply);

        // 06: once its owner released it, the chat still reads until the
        // runner erases it (Thalamus's recording).
        if let Some((head, read)) = recording.released {
            *route.head_extra.lock().unwrap() = recorded(recording, head)["result"]
                .as_object()
                .unwrap()
                .clone();
            store(&route, &recorded(recording, read)["result"]);
            corr += 1;
            let request = page("quick-session-released");
            let reply = served.read(corr, &request).await;
            assert!(!decoded(&reply)["result"]["messages"]
                .as_array()
                .unwrap()
                .is_empty());
            served.keep(&name("06-page-released"), &request, reply);
        }

        // 07: a name the runner never held. Model Runner answers `unwritten`,
        // which is no session at all here; Thalamus answers an empty chat
        // whose plan grants nothing, which reads as one.
        *route.head_extra.lock().unwrap() = recorded(recording, recording.never_head)["result"]
            .as_object()
            .unwrap()
            .clone();
        store(&route, &recorded(recording, recording.never_read)["result"]);
        corr += 1;
        let request = page("quick-session-never");
        served.send(corr, &request).await;
        let (ty, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
        if recording.harness == "broca" {
            assert_eq!(ty, FrameType::Error, "{}", String::from_utf8_lossy(&reply));
            assert_eq!(decoded(&reply)["code"], "session_unknown");
        } else {
            assert_eq!(
                ty,
                FrameType::Response,
                "{}",
                String::from_utf8_lossy(&reply)
            );
            assert!(decoded(&reply)["result"]["messages"]
                .as_array()
                .unwrap()
                .is_empty());
        }
        served.keep(&name("07-page-never-held"), &request, reply);

        // 08 and 09: a chat the runner deleted, and a name it finds under two
        // projects (Model Runner's). Both are no chat to the app. The runner
        // refuses the ambiguous name as the route opens; it reaches the app
        // as a read refusal under the same code.
        for (file, refusal, session) in [
            (
                "08-page-deleted",
                recording.deleted,
                "quick-session-deleted",
            ),
            (
                "09-page-ambiguous",
                recording.ambiguous,
                "quick-session-ambiguous",
            ),
        ] {
            let Some(refusal) = refusal else { continue };
            *route.refusal.lock().unwrap() =
                Some(serde_json::from_value(recorded(recording, refusal)).unwrap());
            corr += 1;
            let request = page(session);
            served.send(corr, &request).await;
            let (ty, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
            assert_eq!(ty, FrameType::Error, "{}", String::from_utf8_lossy(&reply));
            assert_eq!(decoded(&reply)["code"], "session_unknown");
            served.keep(&name(file), &request, reply);
        }
        *route.refusal.lock().unwrap() = None;
    }
    served.unwrap().check();
}
