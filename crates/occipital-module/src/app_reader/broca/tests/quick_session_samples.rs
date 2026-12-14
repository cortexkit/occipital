//! The sample sets `phone-reader-quick-session-v1` and `-v2`: a quick session,
//! a chat no agent owns, as the apps get it through Chat Views. Entorhinal has
//! no record of it, so Chat Views opens it on its runner, whose plan names
//! Chat Views a reader and a sender. Each set's README says what each file
//! shows; v1 stays frozen.
//!
//! Each runner's recording is its own real replies to that chat, copied
//! unchanged with their checksums: Model Runner's
//! (`tests/data/broca-quick-session-direct-v1/`, each request beside its
//! reply) and Thalamus's on OpenCode 2
//! (`tests/data/thalamus-quick-session-direct-v1.1/`, numbered replies). They
//! stand in for the runner, so every reply byte is what the module's handlers
//! serve. Two answers are the fake runner's own: an upload piece's
//! `received` count, which is the bytes taken so far, and, for Model Runner,
//! which recorded no head after the picture send, the newest ordinal of the
//! chat after it, taken from its recorded read.

use super::ordered_samples::store;
use super::served_samples::{decoded, Served};
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;
use crate::app_reader::uploads::{BEGIN, CHUNK, FINISH};
use crate::app_reader::{DETAILS, DISPLAY_WATCH, SEND, STOP, TRANSCRIPT_PAGE, TRANSCRIPT_WATCH};
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-quick-session-v1";
const SET_V2: &str = "phone-reader-quick-session-v2";

/// A paired phone's route, as Callosum stamps it, which may open uploads.
fn paired_phone() -> super::super::super::RouteBinding {
    (
        Some(subc_protocol::Principal::Reserved {
            module_id: "callosum".into(),
        }),
        RouteTarget::ManagementSurface {
            module_id: crate::MODULE_ID.into(),
        },
        None,
        Some(subc_protocol::BindIdentity::new(
            "fed-phone:0123456789abcdef0123456789abcdef",
            "caller",
        )),
        None,
    )
}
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
    /// The chat before the picture: its page.
    before: &'static str,
    /// The picture send's answer, the runner's answers to the copy, the
    /// picture's bytes (its media read), and the live frames of the run.
    picture_send: &'static str,
    upload_begin: &'static str,
    upload_commit: &'static str,
    media: &'static str,
    live: Live,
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
        before: "session.read.reply.json",
        picture_send: "session.send.picture.reply.json",
        upload_begin: "session.upload_begin.reply.json",
        upload_commit: "session.upload_commit.reply.json",
        media: "session.media_read.reply.json",
        live: Live::Lines("session.subscribe.live.frames.jsonl"),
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
        before: "03-session-read.json",
        picture_send: "20-send-picture.json",
        upload_begin: "15-upload-begin.json",
        upload_commit: "19-upload-commit.json",
        media: "22-media-read.json",
        live: Live::List("09-display-watch.json"),
        deleted: None,
        ambiguous: None,
        released: Some(("28-head-after-release.json", "29-read-after-release.json")),
    },
];

/// A recording's live frames: one JSON frame per line, or a JSON list.
enum Live {
    Lines(&'static str),
    List(&'static str),
}

fn live_frames(recording: &Recording) -> Vec<Value> {
    match recording.live {
        Live::Lines(name) => std::fs::read_to_string(folder(recording).join(name))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        Live::List(name) => recorded(recording, name).as_array().unwrap().clone(),
    }
}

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
    upload_begin: Value,
    upload_commit: Value,
}

#[async_trait]
impl SendTarget for Recorded {
    fn reference(&self) -> &SessionRef {
        &self.reference
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value, RunnerError> {
        match method {
            "session.head" => Ok(self.head.clone()),
            "role.describe" => Ok(self.describe.clone()),
            "session.send" => self.sends.lock().unwrap().pop_front().unwrap(),
            "run.cancel" => Ok(self.cancel.clone()),
            "session.upload_begin" => Ok(self.upload_begin.clone()),
            "session.upload_append" => {
                let taken = crate::base64::decode(params["data"].as_str().unwrap()).unwrap();
                Ok(json!({"received": params["offset"].as_u64().unwrap() + taken.len() as u64}))
            }
            "session.upload_commit" => Ok(self.upload_commit.clone()),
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
/// names this module a sender, and whether Entorhinal records the session.
struct QuickRoutes(Arc<FakeRoute>, Arc<Recorded>, bool);

#[async_trait]
impl BrocaRoutes for QuickRoutes {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        assert_eq!(
            resolved.is_unrecorded(),
            !self.2,
            "{:?}",
            resolved.reference
        );
        Ok(self.0.clone())
    }

    fn sender(&self, _: &Resolved) -> Option<Arc<dyn SendTarget>> {
        Some(self.1.clone())
    }
}

/// Who answers Chat Views' lookup of the session.
#[derive(Clone, Copy)]
enum Lookup {
    /// Entorhinal has no record of it: a quick session.
    NoRecord,
    /// Entorhinal can't be reached.
    Fails,
    /// Entorhinal records it, as an agent's chat.
    Recorded,
}

/// An Entorhinal that records the chat for the runner that hosts it.
struct Records(&'static str, &'static str);

#[async_trait]
impl Entorhinal for Records {
    async fn request(&self, _: &str, _: Value) -> Result<Value, ReadError> {
        let Self(runner, harness) = *self;
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
                "incarnation":"entorhinal-test", "ended_at_ms":null, "runner":runner, "session":SESSION,
                "harness":harness, "project_root": crate::test_paths::absolute("/workspace/head"),
                "network":"unknown", "network_history":[]}}),
        )
    }
}

/// The chat of `recording` as `read` shows it: reads from its recorded head
/// and that page, and `sends` and Stop answered by its recorded replies.
fn chat(
    recording: &Recording,
    read: &str,
    sends: &[&str],
    lookup: Lookup,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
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
            sends
                .iter()
                .map(|name| answer(recorded(recording, name)))
                .collect(),
        ),
        cancel: recorded(recording, recording.cancel)["result"].clone(),
        upload_begin: recorded(recording, recording.upload_begin)["result"].clone(),
        upload_commit: recorded(recording, recording.upload_commit)["result"].clone(),
    });
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe);
    *route.run_state.lock().unwrap() = Value::Null;
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    store(&route, &recorded(recording, read)["result"]);
    let dir = tempfile::tempdir().unwrap();
    let store_db = crate::store::tests::shared(&dir.path().join("store.db"));
    let receipts = Receipts::open(store_db.clone()).unwrap();
    let next_id = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let uploads = super::super::super::uploads::Uploads::with(
        store_db,
        dir.path(),
        Arc::new(|| NOW),
        Arc::new(|_: &Path| Ok(500 << 30)),
        // Ids are counted so the samples are the same on every run.
        Arc::new(move || format!("{:032x}", next_id.fetch_add(1, Ordering::SeqCst))),
    )
    .unwrap();
    // The stores stay open for the test's life: the sender and uploads hold them.
    std::mem::forget(dir);
    let sender = Arc::new(
        Sender::with_clock(
            Arc::new(OneChat(runner.clone())),
            Some(receipts),
            Arc::new(|| NOW),
        )
        .with_uploads(Some(uploads.clone())),
    );
    let entorhinal: Arc<dyn Entorhinal> = match lookup {
        Lookup::NoRecord => Arc::new(NoRecords { fails: false }),
        Lookup::Fails => Arc::new(NoRecords { fails: true }),
        Lookup::Recorded => Arc::new(Records(recording.runner, recording.harness)),
    };
    let app = Arc::new(
        super::super::super::AppReader::with_sender(
            Arc::new(BrocaSources::new(
                Arc::new(Resolver::new(entorhinal)),
                Arc::new(QuickRoutes(
                    route.clone(),
                    runner,
                    matches!(lookup, Lookup::Recorded),
                )),
            )),
            sender,
        )
        .with_uploads(Some(uploads)),
    );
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
        let (app, route) = chat(
            recording,
            recording.read,
            &[recording.send, recording.refused_send],
            Lookup::NoRecord,
        );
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

/// The recorded head with its newest ordinal moved to the newest message of
/// `read`: the chat once those messages are stored.
fn head_through(recording: &Recording, read: &Value) -> serde_json::Map<String, Value> {
    let mut head = recorded(recording, recording.head)["result"]
        .as_object()
        .unwrap()
        .clone();
    let newest = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["ordinal"].as_u64())
        .max()
        .unwrap();
    head.insert("last_ordinal".into(), json!(newest));
    head
}

#[tokio::test(start_paused = true)]
async fn the_quick_session_v2_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    let wait = Duration::from_secs(5);
    let sweep = occipital_app_reader::transcript_watch::TRANSCRIPT_SWEEP;
    for recording in RECORDINGS {
        let (app, route) = chat(
            recording,
            recording.before,
            &[recording.picture_send],
            Lookup::NoRecord,
        );
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            // A paired phone, which may open uploads.
            None => served.insert(Served::new(SET_V2, app).on_route(paired_phone())),
        };
        let params = |extra: Value| {
            let mut params = json!({"session": SESSION, "harness": recording.harness});
            for (name, value) in extra.as_object().unwrap() {
                params[name] = value.clone();
            }
            params
        };
        let name = |file: &str| format!("{}-{file}", recording.name);

        // 01: the newest page, before the picture.
        corr += 1;
        let request = json!({"method": TRANSCRIPT_PAGE, "params": params(json!({"limit": 20}))});
        let reply = served.read(corr, &request).await;
        let first = decoded(&reply)["result"].clone();
        served.keep(&name("01-page"), &request, reply);

        // 02: the session facts with the files a message may carry.
        corr += 1;
        let request = json!({"method": DETAILS,
            "params": params(json!({"commandSubject": true, "attachmentLimits": true}))});
        let reply = served.read(corr, &request).await;
        let facts = &decoded(&reply)["result"];
        assert_eq!(facts["sender"]["interrupt"], true, "{facts}");
        assert!(facts.get("attachments").is_some(), "{facts}");
        assert!(facts.get("subject").is_none(), "{facts}");
        served.keep(&name("02-details"), &request, reply);

        // 03: a transcript watch holding the first page. Once the picture's
        // turn is stored, its notice brings the new rows.
        let rows = first["messages"].as_array().unwrap();
        let claim = json!({"heldFloorMessageId": rows[0]["messageId"],
            "sinceMessageId": rows[rows.len() - 1]["messageId"],
            "heldVersion": first["version"]});
        corr += 1;
        let watch_corr = corr;
        let request = json!({"method": TRANSCRIPT_WATCH,
            "params": params(json!({"limit": 20, "claim": claim}))});
        served.send(watch_corr, &request).await;
        // It answers the claim at once: nothing new.
        let (ty, opened) = served.next(watch_corr, wait).await.unwrap();
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&opened)
        );
        assert_eq!(decoded(&opened)["newTurns"], json!([]));
        served.keep(&name("03-watch-transcript-00"), &request, opened);
        let after = recorded(recording, recording.read)["result"].clone();
        *route.head_extra.lock().unwrap() = head_through(recording, &after);
        store(&route, &after);
        let (ty, notice) = served.next(watch_corr, sweep * 4).await.unwrap();
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&notice)
        );
        let changed = decoded(&notice);
        assert_eq!(changed["claim"], "matched", "{changed}");
        assert!(
            !changed["newTurns"].as_array().unwrap().is_empty(),
            "{changed}"
        );
        served.keep(&name("03-watch-transcript-01"), &request, notice);
        served.cancel(watch_corr);

        // 04: the same claim read again, as an app does on reconnecting.
        corr += 1;
        let request = json!({"method": TRANSCRIPT_PAGE,
            "params": params(json!({"limit": 20, "claim": claim}))});
        let reply = served.read(corr, &request).await;
        assert_eq!(decoded(&reply)["result"]["claim"], "matched");
        served.keep(&name("04-claim"), &request, reply);

        // 05: a display watch, fed the run's recorded live frames.
        corr += 1;
        let display = corr;
        let request = json!({"method": DISPLAY_WATCH, "params": params(json!({}))});
        served.send(display, &request).await;
        let (ty, baseline) = served.next(display, wait).await.unwrap();
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&baseline)
        );
        served.keep(&name("05-watch-display-00"), &request, baseline);
        let feed = route.senders.lock().unwrap().last().unwrap().clone();
        for frame in live_frames(recording) {
            feed.send(Ok(frame)).await.unwrap();
        }
        let mut frames = 0;
        while let Some((ty, frame)) = served.next(display, Duration::from_secs(2)).await {
            assert_eq!(
                ty,
                FrameType::StreamData,
                "{}",
                String::from_utf8_lossy(&frame)
            );
            frames += 1;
            served.keep(
                &name(&format!("05-watch-display-{frames:02}")),
                &request,
                frame,
            );
        }
        assert!(frames > 0, "the live frames reached no watch");
        served.cancel(display);

        // 06 to 09: a picture uploaded for the prompt, the only place a chat
        // with no project folder takes a file, and the send carrying it.
        let media = &recorded(recording, recording.media)["result"];
        let picture = crate::base64::decode(media["data"].as_str().unwrap()).unwrap();
        let sha = format!("{:x}", Sha256::digest(&picture));
        corr += 1;
        let request = json!({"method": BEGIN, "params": params(json!({"name": "picture.png",
            "mime": "image/png", "size": picture.len(), "sha256": sha, "prompt": true}))});
        let reply = served.read(corr, &request).await;
        let begun = decoded(&reply)["result"].clone();
        assert_eq!(begun["destination"], "prompt", "{begun}");
        let upload_id = begun["upload_id"].as_str().unwrap().to_owned();
        served.keep(&name("06-upload-begin"), &request, reply);
        corr += 1;
        let request = json!({"method": CHUNK, "params": {"upload_id": upload_id, "offset": 0}});
        served
            .send_with(corr, &request, Some(picture.clone()))
            .await;
        let (ty, reply) = served.next(corr, wait).await.unwrap();
        assert_eq!(
            ty,
            FrameType::Response,
            "{}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(&name("07-upload-chunk"), &request, reply);
        corr += 1;
        let request = json!({"method": FINISH, "params": {"upload_id": upload_id}});
        let reply = served.read(corr, &request).await;
        let finished = decoded(&reply)["result"].clone();
        let attachment = finished["attachment_id"].as_str().unwrap().to_owned();
        served.keep(&name("08-upload-finish"), &request, reply);
        corr += 1;
        let request = json!({"method": SEND, "params": params(json!({
            "text": "What's on this picture?", "clientMessageId": "quick-picture",
            "parts": [{"type": "file", "attachment_id": attachment,
                "filename": "picture.png", "mime": "image/png"}]}))});
        let (ty, reply) = exchange(served, corr, &request).await;
        assert_eq!(
            ty,
            FrameType::Response,
            "{}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(&name("09-send-picture"), &request, reply);

        // 10: Agents and Projects can't be reached: a retry, never the direct
        // path.
        served.serve_with(chat(recording, recording.before, &[], Lookup::Fails).0);
        corr += 1;
        let request = json!({"method": TRANSCRIPT_PAGE, "params": params(json!({"limit": 20}))});
        served.send(corr, &request).await;
        let (ty, reply) = served.next(corr, wait).await.unwrap();
        assert_eq!(ty, FrameType::Error, "{}", String::from_utf8_lossy(&reply));
        assert_eq!(decoded(&reply)["code"], "provider_unavailable");
        served.keep(&name("10-page-lookup-failed"), &request, reply);

        // 11: the control, a chat Agents and Projects records, as an agent's:
        // read through its record, with its command subject.
        served.serve_with(chat(recording, recording.before, &[], Lookup::Recorded).0);
        corr += 1;
        let request = json!({"method": DETAILS, "params": params(json!({"commandSubject": true}))});
        let reply = served.read(corr, &request).await;
        assert!(decoded(&reply)["result"].get("subject").is_some());
        served.keep(&name("11-details-recorded"), &request, reply);
    }
    served.unwrap().check();
}
