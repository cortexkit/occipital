//! One chat of each harness read twice, as Third-Party Harnesses recorded it
//! (`sealed-pairs-v1`): from the harness's own store, and from a sealed file as
//! after a move to another session. Its `session.read` pages are copied
//! unchanged into `tests/data/thalamus-sealed-pairs-v1/`, with the lines of
//! its `SHA256SUMS` for them.
//!
//! The apps must get the same chat from both. These tests build their rows
//! from each side and allow only the differences named here.

use super::*;
use std::path::{Path, PathBuf};

const HARNESSES: [&str; 4] = ["opencode2", "pi", "claude-code", "antigravity"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-sealed-pairs-v1")
}

fn recorded(harness: &str, name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(root().join(harness).join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

/// A runner that answers from one recorded page, and only a reader that asks
/// for closed rows.
struct Recorded {
    harness: &'static str,
    page: Value,
}

#[async_trait]
impl BrocaRoute for Recorded {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let messages = self.page["messages"].as_array().unwrap();
        match op {
            ReadOp::Head => Ok(json!({"first_ordinal":1,
                "last_ordinal":messages.last().unwrap()["ordinal"],
                "history_version":self.page["history_version"],
                "incarnation":self.page["incarnation"], "updated_at":5_000,
                "last_run_state":{"run_id":"fixture-run", "state":"completed"}})),
            ReadOp::Describe => {
                let mut describe = describe_with(&[
                    "host_history",
                    "read_display_facts",
                    "rich_ui_stamp",
                    "sealed_history",
                ]);
                describe["sealed_history"] =
                    json!({"store":"thalamus-harness", "reads":["thalamus-harness", "broca"]});
                Ok(describe)
            }
            ReadOp::Read => {
                assert_eq!(params["include_sealed"], true, "{}", self.harness);
                let from = params["from_ordinal"].as_u64().unwrap();
                let end = from + params["limit"].as_u64().unwrap();
                let mut page = self.page.clone();
                page["messages"] = messages
                    .iter()
                    .filter(|entry| (from..end).contains(&entry["ordinal"].as_u64().unwrap()))
                    .cloned()
                    .collect();
                page["next_from_ordinal"] = Value::Null;
                Ok(page)
            }
            _ => panic!("unexpected read: {op:?}"),
        }
    }

    async fn subscribe(&self, _: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        panic!("a page read subscribed")
    }
}

struct Route(Arc<Recorded>);

#[async_trait]
impl BrocaRoutes for Route {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

struct Hosted(&'static str);

#[async_trait]
impl Entorhinal for Hosted {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":THALAMUS_RUNNER_MODULE_ID, "session":params["session"], "harness":self.0,
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

/// The page the apps get for `extra` from `side` of the pair.
async fn page(harness: &'static str, side: &str, extra: Value) -> Value {
    let runner = Arc::new(Recorded {
        harness,
        page: recorded(harness, &format!("session-read.{side}.json")),
    });
    let app = crate::app_reader::AppReader::new(Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(Hosted(harness)))),
        Arc::new(Route(runner)),
    )));
    let mut params = json!({"session":"ses_1", "harness":harness,
        "acceptTurnEnds":true, "acceptTurnSaid":true});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    app.read(crate::app_reader::TRANSCRIPT_PAGE, params)
        .await
        .unwrap()
}

#[test]
fn the_sealed_pairs_keep_their_checksums() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), 2 * HARNESSES.len());
    for line in sums.lines() {
        let (expected, file) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(file)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{file}");
    }
}

/// Every member in which `sealed` differs from `live`, by its path, with both
/// values.
fn differences(path: &str, live: &Value, sealed: &Value, out: &mut Vec<(String, Value, Value)>) {
    match (live, sealed) {
        (Value::Object(x), Value::Object(y)) => {
            let names: std::collections::BTreeSet<_> = x.keys().chain(y.keys()).collect();
            for name in names {
                let of = |object: &serde_json::Map<String, Value>| {
                    object.get(name).cloned().unwrap_or(Value::Null)
                };
                differences(&format!("{path}.{name}"), &of(x), &of(y), out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (x, y) in x.iter().zip(y) {
                differences(path, x, y, out);
            }
        }
        _ if live == sealed => {}
        _ => out.push((path.into(), live.clone(), sealed.clone())),
    }
}

/// Whether the apps may get `sealed` in place of `live` at `path`.
fn allowed(harness: &str, path: &str, live: &Value, sealed: &Value) -> bool {
    // The harness's side was recorded without `media_refs`, which Chat Views
    // always asks for, so OpenCode's and Claude Code's pictures stand there as
    // text, or are left out of a message read by itself. A sealed picture
    // carries its size.
    let shown = live.is_null() || live.to_string().contains("[media not shown");
    let picture = [
        ".messages.files",
        ".messages.files.width",
        ".messages.files.height",
        ".messages.parts.media",
        ".messages.parts.media.width",
        ".messages.parts.media.height",
        ".messages.parts.byteCount",
        ".messages.parts.filename",
        ".messages.parts.mime",
        ".messages.parts.sha256",
        ".messages.parts.width",
        ".messages.parts.height",
        ".messages.parts.text",
        ".messages.parts.content",
        ".messages.parts",
        ".messages.text",
    ];
    let as_text = harness == "opencode2" || harness == "claude-code";
    match path {
        path if picture.contains(&path) => shown,
        ".messages.parts.type" => live == "text" && sealed == "file",
        // The text's bytes, without that sentence.
        ".messages.parts.outputBytes" | ".messages.toolCalls.outputBytes" => {
            as_text && live == 108 && sealed == 13
        }
        // Claude Code's message has no time of its own, and its row leaves out
        // the calls' keys when it has no time to tell.
        ".messages.createdAtMs" => harness == "claude-code",
        ".messages.parts.callKey" => harness == "claude-code" && live.is_null(),
        _ => false,
    }
}

/// The apps get the same chat from a sealed file as from the harness: on a
/// page, in the Simple view, and for each message read by itself.
#[tokio::test]
async fn a_sealed_chat_reads_as_it_did_from_its_harness() {
    for harness in HARNESSES {
        let count = recorded(harness, "session-read.sealed.json")["messages"]
            .as_array()
            .unwrap()
            .len();
        let whole = [json!({"limit":50}), json!({"limit":50, "view":"simple"})];
        let single = (1..=count).map(|at| json!({"messageOrdinal":at}));
        for extra in whole.into_iter().chain(single) {
            let live = page(harness, "harness", extra.clone()).await;
            let sealed = page(harness, "sealed", extra.clone()).await;
            let mut out = Vec::new();
            differences("", &live, &sealed, &mut out);
            out.retain(|(path, live, sealed)| !allowed(harness, path, live, sealed));
            assert!(out.is_empty(), "{harness} {extra}: {out:#?}");
        }
        let page = page(harness, "sealed", json!({"limit":50})).await;
        assert_eq!(page["messages"].as_array().unwrap().len(), count);
    }
}
