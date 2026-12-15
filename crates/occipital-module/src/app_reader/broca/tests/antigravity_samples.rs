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

use super::ordered_samples::{host_chat, store};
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
