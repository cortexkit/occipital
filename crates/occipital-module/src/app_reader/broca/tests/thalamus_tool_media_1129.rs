//! Thalamus's samples for a picture a tool returned (runner contract
//! `tool_media_refs`), recorded from real OpenCode 2.4.2, Pi 1.7.0 and Claude
//! Code 2.1.332 and copied unchanged: `tests/data/thalamus-tool-media-refs-v1/`
//! at Thalamus `10d76579`, and `-v2/` at `7400efbc9`.
//!
//! In each host's `session-read.json`, asked for `media: "media_refs"` and
//! `tool_media: "refs"`, a `read` call returned a 69-byte PNG, which each host
//! keeps in its own place, and the runner serves a reference in place of its
//! bytes. A second `read` returned text only. Served through Occipital's real
//! reader by a runner declaring `tool_media_refs`, the picture is listed under
//! its own call's `media` on an exact read, as for Broca, and its bytes come
//! through `session.media`.
//!
//! v2 adds `session-read-plain.json`, the same chat read with `media_refs`
//! alone, as Occipital reads a runner that doesn't declare `tool_media_refs`.
//! There the tool's answer holds the contract's marker text in place of the
//! picture, and the call lists no `media`.

use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

const PNG: &str = "fce481932ea5d07a91c7991c09fdadb4bf78f9b4cc8f927188384231f9d12679";

/// Each sample set, the start of its `SHA256SUMS` file's digest, and how many
/// files that file lists.
const SETS: [(&str, &str, usize); 2] = [
    ("thalamus-tool-media-refs-v1", "522dd6b9c3d90699", 7),
    ("thalamus-tool-media-refs-v2", "c4824ddb984fb597", 10),
];

const HOSTS: [(&str, &str); 3] = [
    ("opencode2", "opencode2"),
    ("pi", "pi"),
    ("claude-code", "claude-code"),
];

/// The folder holding `set`, after checking every file against its sums.
fn samples(set: &str) -> PathBuf {
    let (_, digest, files) = SETS.iter().find(|(name, ..)| *name == set).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set);
    let sums = std::fs::read(data.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with(digest));
    let sums = String::from_utf8(sums).unwrap();
    // The bodies and the README.
    assert_eq!(sums.lines().count(), *files, "{set}");
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    data
}

fn sample(set: &str, host: &str, name: &str) -> Value {
    let path = samples(set).join(host).join(name);
    let body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    runner_result(body).unwrap()
}

/// Entorhinal's record of one Thalamus chat in `harness`.
struct OneChat(&'static str);

#[async_trait]
impl Entorhinal for OneChat {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":crate::app_reader::resolve::THALAMUS_RUNNER_MODULE_ID,
            "session":params["session"], "harness":self.0,
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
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

/// The tool parts of one reply's rows, with each part's row ordinal.
fn tools(reply: &[u8]) -> Vec<(u64, Value)> {
    decoded(reply)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| {
            let ordinal = row["ordinal"].as_u64().unwrap();
            row["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|part| part["type"] == "tool")
                .map(move |part| (ordinal, part.clone()))
        })
        .collect()
}

/// The chat in `read`, served by a runner declaring `groups`, with the
/// picture's bytes behind `session.media_read`; and each call's part as an
/// exact read of its message gives it.
async fn exact_calls(
    set: &str,
    host: &str,
    harness: &'static str,
    read: &str,
    groups: &[&str],
) -> (Served, Arc<FakeRoute>, Vec<Value>) {
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = sample(set, host, read)["messages"]
        .as_array()
        .unwrap()
        .clone();
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(describe_with(groups));
    let media = sample(set, host, "session-media-read.json");
    let bytes = crate::base64::decode(media["data"].as_str().unwrap()).unwrap();
    assert_eq!(route.hold_media("image/png", &bytes), PNG, "{host}");
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat(harness)))),
            Arc::new(OneRoute(route.clone())),
        ),
    )));
    // Served only to read the replies; these tests keep no sample set.
    let mut served = Served::new("thalamus-tool-media-refs", app);
    let session = format!("ses_{host}");

    // The newest page: both calls, neither carrying its answer.
    let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": session, "harness": harness}});
    let newest = tools(&served.read(1, &request).await);
    assert_eq!(newest.len(), 2, "{host}: {newest:?}");
    let mut calls = Vec::new();
    for (corr, (ordinal, call)) in (2..).zip(&newest) {
        assert!(call.get("media").is_none(), "{host}: {call}");
        let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
            "params": {"session": session, "harness": harness, "messageOrdinal": ordinal}});
        let exact = tools(&served.read(corr, &request).await);
        assert_eq!(exact.len(), 1, "{host}: {exact:?}");
        calls.push(exact[0].1.clone());
    }
    (served, route, calls)
}

/// The `session.read` calls the reader made, by their params.
fn reads(route: &FakeRoute) -> Vec<Value> {
    route
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call["method"] == "session.read")
        .map(|call| call["params"].clone())
        .collect()
}

const TOOL_MEDIA: [&str; 4] = [
    "attachments",
    "transcript_reads",
    "media_refs",
    "tool_media_refs",
];

#[tokio::test]
async fn a_picture_a_tool_returned_is_listed_on_its_call_on_every_host() {
    for (set, ..) in SETS {
        for (host, harness) in HOSTS {
            let (mut served, route, calls) =
                exact_calls(set, host, harness, "session-read.json", &TOOL_MEDIA).await;
            // The picture is on the PNG call only, by digest, beside the text
            // the model read.
            for call in &calls {
                let text = call["content"].as_str().unwrap_or_default();
                if text.starts_with("Read image attachment") {
                    assert_eq!(
                        call["media"],
                        json!([{"type": "file", "mime": "image/png", "sha256": PNG,
                            "byteCount": 69, "width": 1, "height": 1}]),
                        "{set} {host}: {call}"
                    );
                } else {
                    assert!(text.contains("pub struct SearchRequest"), "{host}: {call}");
                    assert!(call.get("media").is_none(), "{set} {host}: {call}");
                }
                assert!(!call.to_string().contains("iVBORw0K"), "{host}: {call}");
            }

            // The picture's bytes through `session.media`.
            let request = json!({"method": crate::media::OPERATION,
                "params": {"session": format!("ses_{host}"), "harness": harness,
                    "sha256": PNG, "size": "full"}});
            let read = decoded(&served.read(9, &request).await)["result"].clone();
            let media = sample(set, host, "session-media-read.json");
            assert_eq!(read["mime"], "image/png", "{set} {host}: {read}");
            assert_eq!(read["data"], media["data"], "{set} {host}: {read}");

            // Every page read asked for tool media as references.
            let asked = reads(&route);
            assert!(!asked.is_empty(), "{host}");
            for params in &asked {
                assert_eq!(params["tool_media"], "refs", "{set} {host}: {params}");
            }
        }
    }
}

/// A runner that doesn't declare `tool_media_refs` is read with `media_refs`
/// alone, and Thalamus's v2 answers that read with the marker text in the
/// tool's answer. The PNG call then shows that text and lists no `media`.
#[tokio::test]
async fn a_plain_read_shows_the_tool_s_picture_as_its_marker() {
    for (host, harness) in HOSTS {
        let (_, route, calls) = exact_calls(
            "thalamus-tool-media-refs-v2",
            host,
            harness,
            "session-read-plain.json",
            &TOOL_MEDIA[..3],
        )
        .await;
        let picture = calls
            .iter()
            .find(|call| {
                call["content"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("Read image attachment"))
            })
            .unwrap_or_else(|| panic!("{host}: {calls:?}"));
        assert_eq!(
            picture["content"],
            "Read image attachment (image/png, 1\u{d7}1, 69 B).\n[media not shown: kind=image \
             mime=image/png bytes=69 sha256=fce481932ea5 reason=not_requested]",
            "{host}: {picture}"
        );
        for call in &calls {
            assert!(call.get("media").is_none(), "{host}: {call}");
        }
        let asked = reads(&route);
        assert!(!asked.is_empty(), "{host}");
        for params in &asked {
            assert_eq!(params["media"], "media_refs", "{host}: {params}");
            assert!(params.get("tool_media").is_none(), "{host}: {params}");
        }
    }
}
