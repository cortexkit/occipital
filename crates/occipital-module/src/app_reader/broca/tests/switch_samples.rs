//! The sample set `phone-reader-switch-v1`: the chat a harness switch moves a
//! Fonso to, as the apps read it from its destination runner. Its README says
//! what each file shows.
//!
//! Third-Party Harnesses' recording (`thalamus-physical-return-open-1221-v1`,
//! copied unchanged with its checksums) is a private switch rehearsal returning
//! a synthetic chat to OpenCode 2.5.1 as a fresh session, `ses_chat_c`, in two
//! variants: unchanged, and with a new turn added before the return. For each
//! it holds the destination runner's real answers to `role.describe`,
//! `session.head`, the newest `session.read`, an older one, the tip and
//! `session.plan_view`. Those answers stand in for the runner, and every reply
//! byte is what Chat Views' handlers serve: an app opens a switched chat as any
//! chat, by its harness and session, and nothing carries over from the chat it
//! left. The recorded calls have call keys of the new session and no schema
//! pins, so no tool record joins them.

use super::say_samples::OneRoute;
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-switch-v1";
const RECORDING: &str = "thalamus-physical-return-open-1221-v1";
const RECORDING_SUMS: &str = "6583a47b09786011";
/// The destination session, as the recording names it.
const DESTINATION: &str = "ses_chat_c";

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(RECORDING)
}

#[test]
fn the_switch_recording_keeps_its_checksums() {
    let sums = std::fs::read(folder().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with(RECORDING_SUMS));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, file) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(folder().join(file)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{file}");
    }
}

/// Agents and Projects' record of the destination: an OpenCode 2 session on
/// Third-Party Harnesses.
struct Destination;

#[async_trait]
impl Entorhinal for Destination {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        assert_eq!(params["session"], DESTINATION, "{method}");
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":THALAMUS_RUNNER_MODULE_ID, "session":DESTINATION, "harness":"opencode2",
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

/// The destination chat of `variant`, served from its recorded answers.
fn chat(variant: &Value) -> Arc<super::super::super::AppReader> {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(variant["describe"]["answer"].clone());
    *route.run_state.lock().unwrap() = Value::Null;
    super::ordered_samples::store(&route, &variant["newest"]["answer"]);
    *route.head_extra.lock().unwrap() = variant["head"]["answer"].as_object().unwrap().clone();
    *route.plan_view.lock().unwrap() = Some(Ok(variant["plan"]["answer"].clone()));
    Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(Destination))),
            Arc::new(OneRoute(route)),
        ),
    )))
}

fn page(extra: Value) -> Value {
    let mut params = json!({"session": DESTINATION, "harness": "opencode2",
        "acceptTurnEnds": true, "acceptTurnSaid": true});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": params})
}

#[tokio::test]
async fn the_switch_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    for name in ["unchanged", "changed"] {
        let variant: Value =
            serde_json::from_slice(&std::fs::read(folder().join(format!("{name}.json"))).unwrap())
                .unwrap();
        assert_eq!(variant["binding"], DESTINATION);
        let app = chat(&variant);
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        let stored = variant["newest"]["answer"]["messages"]
            .as_array()
            .unwrap()
            .clone();

        // 01: the newest page holds every message the destination stores,
        // in its ordinals.
        corr += 1;
        let request = page(json!({"limit": 20}));
        let reply = served.read(corr, &request).await;
        let body = decoded(&reply)["result"].clone();
        let rows = body["messages"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row["messageId"].clone())
                .collect::<Vec<_>>(),
            stored
                .iter()
                .map(|entry| entry["mid"].clone())
                .collect::<Vec<_>>(),
            "{body}"
        );
        assert_eq!(
            rows.iter()
                .map(|row| row["ordinal"].clone())
                .collect::<Vec<_>>(),
            stored
                .iter()
                .map(|entry| entry["ordinal"].clone())
                .collect::<Vec<_>>(),
            "{body}"
        );
        // Each call carries the new session's key and no schema pin.
        let calls: Vec<&Value> = rows
            .iter()
            .flat_map(|row| row["parts"].as_array().unwrap())
            .filter(|part| part["type"] == "tool")
            .collect();
        assert_eq!(calls.len(), 3, "{body}");
        for call in &calls {
            assert!(
                call["callKey"]
                    .as_str()
                    .is_some_and(|key| key.starts_with("msg_")),
                "{call}"
            );
            assert!(call.get("schemaPin").is_none(), "{call}");
        }
        served.keep(&format!("{name}-01-newest-page"), &request, reply);

        // 02: an older page, the three oldest messages.
        corr += 1;
        let request = page(json!({"beforeOrdinal": 4, "limit": 3}));
        let reply = served.read(corr, &request).await;
        let body = decoded(&reply)["result"].clone();
        assert_eq!(
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["ordinal"].clone())
                .collect::<Vec<_>>(),
            [json!(1), json!(2), json!(3)],
            "{body}"
        );
        served.keep(&format!("{name}-02-older-page"), &request, reply);
    }
    served.unwrap().check();
}
