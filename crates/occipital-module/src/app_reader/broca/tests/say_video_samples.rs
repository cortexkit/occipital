//! Videos an agent sends with `say`, and prefrontal's reads they rest on.
//!
//! Prefrontal stores a file `say` sends as a sealed artifact and its record
//! names it in the message's `media` as `{kind: "file", artifact, mime,
//! byteCount, name}`. A video there gets the facts the person's videos get
//! (`video`), read from the start of its header through prefrontal's
//! `artifact.stat` and `artifact.read_range`, and its still comes from
//! `session.media` naming the artifact and the message that sends it.
//!
//! `phone-reader-say-video-v1` is the sample set the apps pin; its README says
//! what each file shows. `tests/data/prefrontal-artifact-occipital-read-v1/`
//! holds prefrontal's own recorded replies to this module's reads, copied
//! unchanged from its set of that name.

use super::served_samples::{decoded, Served};
use super::tool_display_samples::{pin, reserved};
use super::*;
use crate::display::store::DisplayStore;
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_test_support::ScratchDir;

pub(super) const SESSION: &str = "alfonso:head";

/// A file an agent sends: (artifact, name, type, bytes).
pub(super) type SentFile = (&'static str, &'static str, &'static str, Vec<u8>);

fn prefrontal_sample(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/prefrontal-artifact-occipital-read-v1")
            .join(name),
    )
    .unwrap()
}

#[test]
fn prefrontal_s_artifact_samples_keep_their_checksums() {
    let sums = prefrontal_sample("SHA256SUMS");
    assert_eq!(
        format!("{:x}", Sha256::digest(&sums)),
        "3eb230ef5b38aa63c22bd1e670747e3ebc061fde7fdfad19f190d8be13b049cb"
    );
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 7);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = prefrontal_sample(name);
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Prefrontal's replies, read as this module reads them: a sealed file's size
/// and type from `artifact.stat`; a range as the raw bytes asked for; and each
/// refusal as the code the apps get.
#[test]
fn prefrontal_s_artifact_replies_read_as_this_module_reads_them() {
    let sample =
        |name: &str| -> Value { serde_json::from_slice(&prefrontal_sample(name)).unwrap() };
    let stat = sample("stat-sealed.json");
    let (size, mime) = super::super::artifact_size_of(&stat["reply"]["result"]).unwrap();
    assert_eq!((size, mime.as_str()), (24, "video/mp4"));
    // The same answer for a file not sealed yet is never read.
    let mut unsealed = stat["reply"]["result"].clone();
    unsealed["sealed"] = json!(false);
    assert_eq!(
        super::super::artifact_size_of(&unsealed).unwrap_err().code,
        "provider_unavailable"
    );

    let range = sample("read-range.json");
    assert_eq!(range["frame"]["binary"], true);
    let bytes = prefrontal_sample("read-range.bin");
    assert_eq!(
        bytes.len() as u64,
        range["request"]["params"]["length"].as_u64().unwrap()
    );
    assert_eq!(bytes, b"ftypisom");

    for (name, expected) in [
        ("not-sealed.json", "provider_unavailable"),
        ("not-byte-backed.json", "unknown_media"),
        ("unknown.json", "unknown_media"),
        ("range-too-large.json", "provider_unavailable"),
    ] {
        let refused = sample(name);
        assert_eq!(refused["frame"]["type"], "error", "{name}");
        let code = refused["reply"]["code"].as_str().unwrap();
        assert_eq!(super::super::artifact_refusal(code), expected, "{name}");
    }
    // This module never asks for more than prefrontal serves in one range.
    assert_eq!(
        sample("range-too-large.json")["reply"]["detail"]["maxLength"],
        super::super::ARTIFACT_RANGE_MAX
    );
}

/// Entorhinal's record of the one chat.
struct OneChat;

#[async_trait]
impl Entorhinal for OneChat {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        assert_eq!(params["session"], SESSION, "{method}");
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null, "runner":"broca", "session":SESSION,
            "harness":"broca", "project_root": crate::test_paths::absolute("/workspace/head"), "network":"unknown", "network_history":[]}}),
        )
    }
}

struct OneRoute(Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for OneRoute {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// The files the agent sends.
fn files() -> Vec<SentFile> {
    let clip = |name: &str| {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../occipital-video/tests/data")
                .join(name),
        )
        .unwrap()
    };
    vec![
        (
            "art_00000000000000a1",
            "clip.mp4",
            "video/mp4",
            clip("h264.mp4"),
        ),
        (
            "art_00000000000000a2",
            "clip-av1.mp4",
            "video/mp4",
            clip("av1.mp4"),
        ),
        (
            "art_00000000000000a3",
            "clip.webm",
            "video/webm",
            clip("vp9.webm"),
        ),
        (
            "art_00000000000000a4",
            "notes.pdf",
            "application/pdf",
            b"%PDF-1.7\n".to_vec(),
        ),
    ]
}

/// A `say` call in message `ordinal`, with the key and pin a runner serving
/// call identity stores.
pub(super) fn say(ordinal: u64, id: &str, key: &str, text: &str) -> Value {
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
        "tool_times": [{"tool_call_id": id, "started_at": 1_000 * ordinal,
            "finished_at": 1_000 * ordinal + 100, "call_key": key,
            "schema_pin": pin("say", 's')}],
        "message": {"role": "assistant", "content": [{"type": "tool_call",
            "tool_call_id": id, "tool_name": "say", "input": {"text": text}}]}})
}

/// The answer to that call.
pub(super) fn sent(ordinal: u64, id: &str) -> Value {
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
        "message": {"role": "tool", "content": [{"type": "tool_result",
            "tool_call_id": id, "output": {"kind": "text", "text": "sent"}, "is_error": false}]}})
}

/// The chat: the person's question, and two `say` messages, each answered.
fn entries() -> Vec<Value> {
    vec![
        json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
            "message": {"role": "user", "content": [{"type": "text", "text": "Send me the clips."}]}}),
        say(2, "call_clips", "ck_clips", "Here are the two clips."),
        sent(3, "call_clips"),
        say(
            4,
            "call_more",
            "ck_more",
            "And the web version, with my notes.",
        ),
        sent(5, "call_more"),
    ]
}

/// Prefrontal's message record for `call_key`, sending `artifacts`.
fn record(call_key: &str, artifacts: &[usize]) -> DisplayWrite {
    let files = files();
    let media: Vec<Value> = artifacts
        .iter()
        .map(|at| {
            let (artifact, name, mime, bytes) = &files[*at];
            json!({"kind": "file", "artifact": artifact, "mime": mime,
                "byteCount": bytes.len(), "name": name})
        })
        .collect();
    message_record(call_key, media)
}

/// Prefrontal's message record for `call_key`, naming `media`.
pub(super) fn message_record(call_key: &str, media: Vec<Value>) -> DisplayWrite {
    DisplayWrite::new(
        reserved("broca"),
        call_key,
        DisplayKind::Message,
        pin("say", 's'),
        json!({"v": 1, "media": media, "level": "chat"})
            .as_object()
            .unwrap()
            .clone(),
    )
}

/// An app reader of one chat holding `entries`, whose agent talks through
/// `say`, with prefrontal's `records` stored and its `files` to read.
pub(super) fn app(
    dir: &ScratchDir,
    entries: Vec<Value>,
    records: Vec<DisplayWrite>,
    files: Vec<SentFile>,
) -> Arc<super::super::super::AppReader> {
    let descriptor = crate::store::tests::descriptor(dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    for write in records {
        store.write(&reserved("prefrontal"), &write, 1).unwrap();
    }
    let (call_pins, _task) = crate::display::call_pins::start(store.clone(), None);
    let slot = crate::display::call_pins::CallPinSlot::default();
    let _ = slot.set(call_pins);
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries;
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
    ]));
    *route.plan_view.lock().unwrap() = Some(Ok(json!({"generation": 9,
        "applied_at_ms": 1_794_400_000_000_u64, "system": {"text": "Be brief."},
        "tools": [{"name": "say", "description": "Send the person a message.",
            "input_schema": {"type": "object"}, "provider": "prefrontal"}],
        "as_planned": true})));
    for (artifact, _, mime, bytes) in files {
        route
            .artifacts
            .lock()
            .unwrap()
            .insert(artifact.into(), (mime.into(), bytes));
    }
    Arc::new(
        super::super::super::AppReader::new(Arc::new(
            BrocaSources::new(
                Arc::new(Resolver::new(Arc::new(OneChat))),
                Arc::new(OneRoute(route)),
            )
            .with_call_pins(slot),
        ))
        .with_thumbs(crate::media::Thumbs::with_frames(
            crate::media::Frames::Pattern,
        )),
    )
}

#[tokio::test]
async fn the_say_video_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-say-video");
    let app = app(
        &dir,
        entries(),
        vec![record("ck_clips", &[0, 1]), record("ck_more", &[2, 3])],
        files(),
    );
    let mut served = Served::new("phone-reader-say-video-v1", app);
    for (_, name, _, bytes) in files() {
        served.keep_file(name, bytes);
    }

    let newest = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "limit": 50}});
    let reply = served.read(1, &newest).await;
    let page = decoded(&reply);
    let media = |mid: &str| -> Vec<Value> {
        let message = page["result"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|message| message["messageId"] == mid)
            .unwrap_or_else(|| panic!("{mid} in {page}"));
        let part = message["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["type"] == "message")
            .unwrap_or_else(|| panic!("a message part in {message}"));
        part["media"].as_array().unwrap().clone()
    };
    let clips = media("m2");
    let more = media("m4");
    // The webm and the PDF carry no facts: neither is a video this module reads.
    assert!(
        more.iter().all(|item| item.get("video").is_none()),
        "{more:?}"
    );
    served.keep("01-newest-page", &newest, reply);

    let thumb = |artifact: &str, mid: &str| {
        json!({"method": super::super::super::MEDIA, "params": {"session": SESSION,
            "artifact": artifact, "messageId": mid, "size": "thumb"}})
    };
    // (sample, request, whether a still comes); each still's facts are the page's.
    let mut corr = 2;
    for (name, item, still) in [
        ("02-thumb-h264", &clips[0], true),
        ("03-thumb-no-decoder", &clips[1], false),
    ] {
        let request = thumb(item["artifact"].as_str().unwrap(), "m2");
        let reply = served.read(corr, &request).await;
        let result = decoded(&reply)["result"].clone();
        assert_eq!(result["video"], item["video"], "{name}");
        assert!(item["video"].is_object(), "{name}");
        assert_eq!(result.get("data").is_some(), still, "{name}");
        served.keep(name, &request, reply);
        corr += 1;
    }
    for (name, artifact, mid, code) in [
        (
            "04-thumb-webm-refused",
            "art_00000000000000a3",
            "m4",
            "media_not_image",
        ),
        (
            "05-thumb-pdf-refused",
            "art_00000000000000a4",
            "m4",
            "media_not_image",
        ),
        // A file the named message doesn't send, though another one does.
        (
            "06-thumb-other-message-refused",
            "art_00000000000000a1",
            "m4",
            "unknown_media",
        ),
    ] {
        let request = thumb(artifact, mid);
        served.send(corr, &request).await;
        let (_, refused) = served.next(corr, Duration::from_secs(5)).await.unwrap();
        assert_eq!(decoded(&refused)["code"], code, "{name}");
        served.keep(name, &request, refused);
        corr += 1;
    }
    served.check();
}
