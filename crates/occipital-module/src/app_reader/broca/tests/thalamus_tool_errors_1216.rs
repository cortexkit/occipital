//! Thalamus's samples for a tool result the provider marks as an error on
//! OpenCode 2 and Pi, recorded from real hosts and copied unchanged into
//! `tests/data/thalamus-tool-result-errors-v1/`.
//!
//! Each file selects one call: in `true` a result marked as an error (an
//! `isError` bit, or the legacy `error` member on OpenAI Chat), in `false`
//! the same result without it. A `true` chat also holds the `false` call
//! before it, since each recording reuses its session. Thalamus now records the first as a failed call:
//! its stored result is marked an error, and its live `tool_finished` says
//! `error`. Occipital reads the stored message through `session.read` and the
//! live event, and draws both as a failed call (`isError`). The model's
//! request, the history rows and the run's call list are kept only so the
//! checksums verify whole: Occipital reads none of them.

use super::served_samples::{decoded, Served};
use super::*;
use occipital_app_reader::display_events::DisplayInput;
use std::path::{Path, PathBuf};

const HOSTS: [&str; 2] = ["opencode2", "pi"];
const WIRES: [&str; 2] = ["chat", "messages"];

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-tool-result-errors-v1")
}

fn sample(host: &str, wire: &str, error: bool) -> Value {
    let name = format!("{host}-{wire}-{error}.json");
    serde_json::from_slice(&std::fs::read(data().join(&name)).unwrap())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn the_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("6b7778ed"));
    let sums = String::from_utf8(sums).unwrap();
    // The eight bodies and the README.
    assert_eq!(sums.lines().count(), 9);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The recorded `tool_finished` reaches the live view as a call's end that
/// says `error` when the call failed and `ok` when it didn't. The live view
/// draws an `error` end as an answered, failed call (`isError`).
#[test]
fn a_live_failed_call_ends_failed_and_a_good_one_answered() {
    for host in HOSTS {
        for wire in WIRES {
            for error in [false, true] {
                let what = format!("{host} {wire} {error}");
                let recorded = sample(host, wire, error)["tool_finished"].clone();
                let event = normalize(recorded).unwrap_or_else(|| panic!("{what}: no event"));
                let Some(DisplayInput::ToolFinished(end)) = display_events::map(&event) else {
                    panic!("{what}: not a call's end");
                };
                let expected = if error { "error" } else { "ok" };
                assert_eq!(end.outcome, expected, "{what}: {end:?}");
            }
        }
    }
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
async fn a_stored_failed_call_reads_failed_on_both_hosts() {
    for (host, harness) in [("opencode2", "opencode2"), ("pi", "pi")] {
        for wire in WIRES {
            for error in [false, true] {
                let what = format!("{host} {wire} {error}");
                let route = FakeRoute::new();
                *route.entries.lock().unwrap() = sample(host, wire, error)["session_read"]
                    ["messages"]
                    .as_array()
                    .unwrap()
                    .clone();
                *route.run_state.lock().unwrap() = Value::Null;
                *route.describe.lock().unwrap() = Some(describe_with(&[
                    "attachments",
                    "transcript_reads",
                    "media_refs",
                ]));
                let app = Arc::new(super::super::super::AppReader::new(Arc::new(
                    BrocaSources::new(
                        Arc::new(Resolver::new(Arc::new(OneChat(harness)))),
                        Arc::new(OneRoute(route)),
                    ),
                )));
                // Served only to read the replies; these tests keep no sample set.
                let mut served = Served::new("thalamus-tool-result-errors", app);
                let session = format!("ses_{host}");

                // By its key, since a recording's two calls may share an id.
                let selected =
                    sample(host, wire, error)["tool_finished"]["event"]["call_key"].clone();

                // The newest page: the selected call is marked failed only
                // when it failed, and the control before it never is.
                let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
                    "params": {"session": session, "harness": harness}});
                let newest = tools(&served.read(1, &request).await);
                assert_eq!(
                    newest.len(),
                    if error { 2 } else { 1 },
                    "{what}: {newest:?}"
                );
                for (corr, (ordinal, call)) in (2..).zip(&newest) {
                    let failed = error && call["callKey"] == selected;
                    assert_eq!(call["tool"], "probe_no_properties", "{what}: {call}");
                    assert_eq!(call["isError"] == true, failed, "{what}: {call}");

                    // Its exact read: the answer the model read, and whether
                    // it failed.
                    let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
                        "params": {"session": session, "harness": harness,
                            "messageOrdinal": ordinal}});
                    let exact = tools(&served.read(corr, &request).await);
                    assert_eq!(exact.len(), 1, "{what}: {exact:?}");
                    let call = &exact[0].1;
                    assert_eq!(call["isError"], failed, "{what}: {call}");
                    let content = call["content"].as_str().unwrap();
                    assert!(content.contains("Approval needed"), "{what}: {call}");
                }
                assert!(
                    newest.iter().any(|(_, call)| call["callKey"] == selected),
                    "{what}: {selected} not on the page"
                );
            }
        }
    }
}
