//! Thalamus hosting Google's Antigravity agent (`antigravity`), recorded on
//! Linux with agent 1.5.29 against a loopback stand-in for Google's service:
//! its `role.describe`, `session.head`, `session.read` and `session.history`
//! after one turn, copied unchanged with their checksums into
//! `tests/data/thalamus-antigravity-chat-v1/`.
//!
//! Antigravity stores one Gemini step per message: the person's prompt, each
//! model step, and each tool step answering a model step's calls. The runner
//! contract's `gemini-steps` projection turns a step into a display row, its
//! role taken from the step's `kind`. Chat Views reads such a chat as it
//! reads the other Thalamus hosts, through that projection, so it reaches the
//! apps in the same row shape.

use super::ordered_samples::{host_chat, plain_chat, store};
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-antigravity-chat-v1")
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_antigravity_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("8d38a125e4e98a76"));
    let sums = String::from_utf8(sums).unwrap();
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The recorded turn reaches the apps as four rows, in the row shape of every
/// other harness: the person's message, the model's words with its tool call
/// (the call's result joined to it), the tool step, which holds nothing of its
/// own to draw, and the final reply. The page and the chat's details are the
/// sample set `phone-reader-antigravity-v1`; its README says what each file
/// shows.
#[tokio::test]
async fn an_antigravity_chat_reads_as_rows() {
    let (app, route) = host_chat("antigravity");
    *route.describe.lock().unwrap() = Some(recorded("role-describe.json"));
    store(&route, &recorded("session-read.json"));
    // The head as the runner served it after the turn.
    let head = recorded("session-head.json");
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    let mut served = Served::new("phone-reader-antigravity-v1", app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let reply = served.read(1, &page).await;
    let result = decoded(&reply)["result"].clone();
    let rows = result["messages"].as_array().unwrap();
    let roles: Vec<&str> = rows
        .iter()
        .map(|row| row["role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        ["user", "assistant", "tool", "assistant"],
        "{result}"
    );
    assert_eq!(
        rows[0]["text"],
        "ANTIGRAVITY_READER_SAMPLE: Please echo the sample text."
    );
    let call = &rows[1]["parts"][1];
    assert_eq!(call["type"], "tool", "{call}");
    assert_eq!(call["tool"], "mcp_thalamus_echo");
    assert_eq!(call["callId"], "f4a61f17-5197-4a71-9cae-962d18a2c9e8");
    // The result's 14 bytes, "ECHO_RECOVERED", joined to the call.
    assert_eq!(call["outputBytes"], 14);
    assert_eq!(rows[2]["parts"], json!([]));
    assert_eq!(rows[3]["text"], "The echo is complete.");
    assert!(!reply.windows(10).any(|w| w == b"unreadable"), "{result}");
    served.keep("01-page", &page, reply);

    let details = json!({"method": super::super::super::DETAILS,
        "params": {"session": SESSION, "harness": "antigravity"}});
    let reply = served.read(2, &details).await;
    let facts = decoded(&reply)["result"].clone();
    assert_eq!(
        facts["model"]["model"], "antigravity-gemini-4-neon",
        "{facts}"
    );
    assert_eq!(facts["lastRun"]["state"], "completed", "{facts}");
    served.keep("02-details", &details, reply);
    served.check();
}

/// `thalamus-antigravity-chat-v2`: the same kind of turn, from a real agent
/// 1.5.29 chat, after Thalamus began serving display facts on this route
/// (`read_display_facts`, `history_display`). Each row now carries when it
/// was created and finished, and the call its time. The page and details are
/// the sample set `phone-reader-antigravity-v2`.
fn recorded_v2(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-chat-v2")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_antigravity_v2_samples_keep_their_checksums() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-antigravity-chat-v2");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("814d65522f3d2d54"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[tokio::test]
async fn an_antigravity_chat_with_display_facts_reads_as_rows() {
    let (app, route) = host_chat("antigravity");
    let describe = recorded_v2("role-describe.json");
    let checked = check_describe(&describe).unwrap();
    assert!(checked.declares("read_display_facts") && checked.declares("history_display"));
    *route.describe.lock().unwrap() = Some(describe);
    store(&route, &recorded_v2("session-read.json"));
    let head = recorded_v2("session-head.json");
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    let mut served = Served::new("phone-reader-antigravity-v2", app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let reply = served.read(1, &page).await;
    let result = decoded(&reply)["result"].clone();
    println!(
        "ANTIGRAVITY-V2 {}",
        serde_json::to_string_pretty(&result).unwrap()
    );
    let rows = result["messages"].as_array().unwrap();
    let roles: Vec<&str> = rows
        .iter()
        .map(|row| row["role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        ["user", "assistant", "tool", "assistant"],
        "{result}"
    );
    for reply in [&rows[1], &rows[3]] {
        assert!(reply["completedAtMs"].is_u64(), "{reply}");
        assert_ne!(reply["completion"], "unknown", "{reply}");
    }
    assert!(!reply.windows(10).any(|w| w == b"unreadable"), "{result}");
    served.keep("01-page", &page, reply);
    let details = json!({"method": super::super::super::DETAILS,
        "params": {"session": SESSION, "harness": "antigravity"}});
    let reply = served.read(2, &details).await;
    let facts = decoded(&reply)["result"].clone();
    assert_eq!(
        facts["model"]["model"], "antigravity-gemini-4-neon",
        "{facts}"
    );
    served.keep("02-details", &details, reply);
    served.check();
}

/// A file of `thalamus-antigravity-call-identity-v1` (copied unchanged): an
/// Antigravity chat after the route declared `call_identity`, with one call
/// answered and one failed. Its `tool_times` and live tool frames name each
/// call's `call_key`, `schema_pin` and times.
fn recorded_identity(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-call-identity-v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_antigravity_call_identity_samples_keep_their_checksums() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-call-identity-v1");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("0ff1aab2ee0e7cfd"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 5);
}

/// `phone-reader-antigravity-v3`: each Antigravity call now reaches the apps
/// as other hosts' calls do. On a page it carries its `callKey` and its start
/// and finish times, the answered call as succeeded and the failed one as
/// failed. On a live watch each call's frames carry its `callKey` and
/// times, and the failed call ends answered with `isError`.
#[tokio::test(start_paused = true)]
async fn antigravity_calls_carry_their_key_and_times() {
    let describe = recorded_identity("role-describe.json");
    let checked = check_describe(&describe).unwrap();
    assert!(checked.declares("call_identity"));
    let read = recorded_identity("session-read.json");
    let read = read.get("result").cloned().unwrap_or(read);
    let times: Vec<Value> = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["tool_times"].as_array())
        .flatten()
        .cloned()
        .collect();
    assert_eq!(times.len(), 2);

    let (app, route) = plain_chat("antigravity");
    *route.describe.lock().unwrap() = Some(describe);
    let mut served = Served::new("phone-reader-antigravity-v3", app.clone());

    // The live watch, while the two calls run.
    let frames: Vec<Value> =
        serde_json::from_value(recorded_identity("live-tool-frames.json")).unwrap();
    let watched = super::ordered_samples::watch_case_on(
        &mut served,
        &route,
        "antigravity",
        "live",
        1,
        &frames,
    )
    .await;
    let tool: Vec<Value> = watched
        .iter()
        .flat_map(|body| {
            decoded(body)["frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|sequenced| sequenced["frame"].clone())
        .filter(|frame| frame["kind"] == "tool")
        .collect();
    let seen: Vec<(&str, &str, bool)> = tool
        .iter()
        .map(|frame| {
            (
                frame["callKey"].as_str().unwrap_or_default(),
                frame["phase"].as_str().unwrap_or_default(),
                frame["isError"] == true,
            )
        })
        .collect();
    let (answered, failed) = (
        times[0]["call_key"].as_str().unwrap(),
        times[1]["call_key"].as_str().unwrap(),
    );
    assert_eq!(
        seen,
        [
            (answered, "running", false),
            (answered, "answered", false),
            (failed, "running", false),
            (failed, "answered", true),
        ],
        "{tool:?}"
    );
    for (frame, time) in tool.iter().skip(1).step_by(2).zip(&times) {
        assert_eq!(frame["startedAtMs"], time["started_at"], "{frame}");
        assert_eq!(frame["finishedAtMs"], time["finished_at"], "{frame}");
    }

    // The stored chat: each call with its key and times.
    store(&route, &read);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let reply = served.read(10, &page).await;
    let result = decoded(&reply)["result"].clone();
    assert!(!reply.windows(10).any(|w| w == b"unreadable"), "{result}");
    let calls: Vec<Value> = result["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .collect();
    assert_eq!(calls.len(), 2, "{result}");
    for (call, time) in calls.iter().zip(&times) {
        assert_eq!(call["callKey"], time["call_key"], "{call}");
        assert_eq!(call["schemaPin"], time["schema_pin"], "{call}");
        assert_eq!(call["startedAtMs"], time["started_at"], "{call}");
        assert_eq!(call["finishedAtMs"], time["finished_at"], "{call}");
    }
    assert_ne!(calls[0]["isError"], true, "{}", calls[0]);
    assert_eq!(calls[1]["isError"], true, "{}", calls[1]);
    served.keep("page", &page, reply);
    served.check();
}

/// A call's `tool_times` item may name the tool as the runner names it to
/// readers (llm-runner 0.10.45 §4.2), when the stored body names it another
/// way. Antigravity's own steps name a plan tool by its MCP name
/// (`mcp_thalamus_echo`), and its live frames by its plan name (`echo`); with
/// the item's `name`, the stored row names it as the live frames did. This
/// adds `name` to the recorded read of `thalamus-antigravity-call-identity-v1`
/// until Thalamus records it.
#[tokio::test]
async fn a_runner_reader_name_names_the_call() {
    let mut read = recorded_identity("session-read.json");
    if let Some(result) = read.get("result").cloned() {
        read = result;
    }
    for message in read["messages"].as_array_mut().unwrap() {
        for item in message["tool_times"].as_array_mut().into_iter().flatten() {
            item["name"] = json!("echo");
        }
    }
    let (app, route) = plain_chat("antigravity");
    *route.describe.lock().unwrap() = Some(recorded_identity("role-describe.json"));
    store(&route, &read);
    let mut served = Served::new("unkept", app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let result = decoded(&served.read(1, &page).await)["result"].clone();
    let rows = result["messages"].as_array().unwrap();
    let tools: Vec<&Value> = rows
        .iter()
        .flat_map(|row| row["parts"].as_array().into_iter().flatten())
        .filter(|part| part["type"] == "tool")
        .map(|part| &part["tool"])
        .collect();
    assert_eq!(tools, [&json!("echo"), &json!("echo")], "{result}");
    let named: Vec<&Value> = rows
        .iter()
        .flat_map(|row| row["toolCalls"].as_array().into_iter().flatten())
        .map(|call| &call["name"])
        .collect();
    assert_eq!(named, [&json!("echo"), &json!("echo")], "{result}");
}
