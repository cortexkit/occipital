//! Broca's samples for tool calls that run on another computer (runner
//! contract `tool_routes`), recorded from its real serve loop and copied
//! unchanged into `tests/data/broca-tool-routes-1128/`.
//!
//! A routed call's display facts gain `dispatched_to` and a `tool_route`
//! fact, and its result's text ends with one more line saying where it ran.
//! Occipital builds rows from the stored call and result, so a routed call
//! reads as the same call unrouted, with the added line as part of its
//! result. A call interrupted before it was sent carries neither fact. The
//! run's call reads (`run.tool_calls`) and Broca's own records are kept only
//! so the checksums verify whole: Occipital reads neither.

use super::*;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-tool-routes-1128")
}

fn result(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap();
    runner_result(body).unwrap()
}

/// The same read with every `dispatched_to` and `tool_route` member removed,
/// as Broca serves an unrouted call.
fn unrouted(mut value: Value) -> Value {
    match &mut value {
        Value::Object(map) => {
            map.remove("dispatched_to");
            map.remove("tool_route");
            for item in map.values_mut() {
                *item = unrouted(item.take());
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                *item = unrouted(item.take());
            }
        }
        _ => {}
    }
    value
}

#[test]
fn the_tool_routes_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("32e02226"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 6);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

async fn rows_of(read: Value) -> Vec<Value> {
    let page: RawPage = serde_json::from_value(read).unwrap();
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = page.messages;
    let newest = BrocaSource::new(resolved(), route)
        .newest(20)
        .await
        .unwrap();
    newest
        .rows
        .iter()
        .map(|row| json!({"mid": row.mid, "ordinal": row.ordinal, "display": row.display}))
        .collect()
}

/// A routed call reads as the same call unrouted, and its result carries the
/// line naming where it ran; a call interrupted before it was sent reads as
/// any interrupted call.
#[tokio::test]
async fn a_routed_call_reads_as_the_same_call_unrouted() {
    for name in [
        "session_read.reply.json",
        "interrupted_session_read.reply.json",
    ] {
        let read = result(name);
        let routed = rows_of(read.clone()).await;
        assert!(!routed.is_empty(), "{name}");
        assert_eq!(routed, rows_of(unrouted(read)).await, "{name}");
    }
    let rows = rows_of(result("session_read.reply.json")).await;
    let text = serde_json::to_string(&rows).unwrap();
    assert!(!text.contains("tool_route") && !text.contains("dispatched_to"));
    // A page names a result's size; the line saying where the call ran is
    // part of it, and an exact read serves it whole.
    let routed = &rows[1]["display"]["parts"][0];
    assert_eq!(routed["callId"], "model-call-1");
    assert_eq!(routed["outputBytes"], "file contents\nRan on laptop.".len());
    let page: RawPage = serde_json::from_value(result("session_read.reply.json")).unwrap();
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = page.messages;
    let exact = BrocaSource::new(resolved(), route)
        .exact(&Anchor::Ordinal(2))
        .await
        .unwrap()
        .unwrap();
    let whole = serde_json::to_string(&exact.display).unwrap();
    assert!(whole.contains("file contents\\nRan on laptop."), "{whole}");
}
