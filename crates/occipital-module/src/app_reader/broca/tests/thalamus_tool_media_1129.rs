//! Thalamus's samples for a picture a tool returned (runner contract
//! `tool_media_refs`), recorded from real OpenCode 2.4.2, Pi 1.7.0 and Claude
//! Code 2.1.332 at Thalamus `10d76579` and copied unchanged into
//! `tests/data/thalamus-tool-media-refs-v1/`.
//!
//! Each host's page is a `session.read` asked for `media: "media_refs"` and
//! `tool_media: "refs"`. A `read` call returned a 69-byte PNG, which each host
//! keeps in its own place, and the runner serves a reference in place of its
//! bytes. A second `read` returned text only. Served through Occipital's real
//! reader by a runner declaring `tool_media_refs`, the picture is listed under
//! its own call's `media` on an exact read, as for Broca, and its bytes come
//! through `session.media`.

use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

const PNG: &str = "fce481932ea5d07a91c7991c09fdadb4bf78f9b4cc8f927188384231f9d12679";

fn samples() -> PathBuf {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-tool-media-refs-v1");
    let sums = std::fs::read(data.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("522dd6b9c3d90699"));
    let sums = String::from_utf8(sums).unwrap();
    // Six bodies and the README.
    assert_eq!(sums.lines().count(), 7);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    data
}

fn sample(host: &str, name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(samples().join(host).join(name)).unwrap()).unwrap();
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

#[tokio::test]
async fn a_picture_a_tool_returned_is_listed_on_its_call_on_every_host() {
    for (host, harness) in [
        ("opencode2", "opencode2"),
        ("pi", "pi"),
        ("claude-code", "claude-code"),
    ] {
        let route = FakeRoute::new();
        *route.entries.lock().unwrap() = sample(host, "session-read.json")["messages"]
            .as_array()
            .unwrap()
            .clone();
        *route.run_state.lock().unwrap() = Value::Null;
        *route.describe.lock().unwrap() = Some(describe_with(&[
            "attachments",
            "transcript_reads",
            "media_refs",
            "tool_media_refs",
        ]));
        let media = sample(host, "session-media-read.json");
        let bytes = crate::base64::decode(media["data"].as_str().unwrap()).unwrap();
        assert_eq!(route.hold_media("image/png", &bytes), PNG, "{host}");
        let app = Arc::new(super::super::super::AppReader::new(Arc::new(
            BrocaSources::new(
                Arc::new(Resolver::new(Arc::new(OneChat(harness)))),
                Arc::new(OneRoute(route.clone())),
            ),
        )));
        // Served only to read the replies; this test keeps no sample set.
        let mut served = Served::new("thalamus-tool-media-refs-v1", app);
        let session = format!("ses_{host}");

        // The newest page: both calls, neither carrying its answer.
        let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
            "params": {"session": session, "harness": harness}});
        let newest = tools(&served.read(1, &request).await);
        assert_eq!(newest.len(), 2, "{host}: {newest:?}");
        for (_, call) in &newest {
            assert!(call.get("media").is_none(), "{host}: {call}");
        }

        // The exact read of each call's message: the picture is on the PNG
        // call only, by digest, beside the text the model read.
        for (corr, (ordinal, _)) in (2..).zip(&newest) {
            let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
                "params": {"session": session, "harness": harness, "messageOrdinal": ordinal}});
            let exact = tools(&served.read(corr, &request).await);
            assert_eq!(exact.len(), 1, "{host}: {exact:?}");
            let call = &exact[0].1;
            let text = call["content"].as_str().unwrap_or_default();
            if text.starts_with("Read image attachment") {
                assert_eq!(
                    call["media"],
                    json!([{"type": "file", "mime": "image/png", "sha256": PNG,
                        "byteCount": 69, "width": 1, "height": 1}]),
                    "{host}: {call}"
                );
            } else {
                assert!(text.contains("pub struct SearchRequest"), "{host}: {call}");
                assert!(call.get("media").is_none(), "{host}: {call}");
            }
            assert!(!call.to_string().contains("iVBORw0K"), "{host}: {call}");
        }

        // The picture's bytes through `session.media`.
        let request = json!({"method": crate::media::OPERATION,
            "params": {"session": session, "harness": harness, "sha256": PNG, "size": "full"}});
        let read = decoded(&served.read(9, &request).await)["result"].clone();
        assert_eq!(read["mime"], "image/png", "{host}: {read}");
        assert_eq!(read["data"], media["data"], "{host}: {read}");

        // Every page read asked for tool media as references.
        let reads: Vec<Value> = route
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call["method"] == "session.read")
            .cloned()
            .collect();
        assert!(!reads.is_empty(), "{host}");
        for read in &reads {
            assert_eq!(read["params"]["tool_media"], "refs", "{host}: {read}");
        }
    }
}
