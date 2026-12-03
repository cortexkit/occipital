//! Thalamus's `run-media-limit-v1` samples (runner contract 0.10.11), copied
//! unchanged into `tests/data/thalamus-run-media-limit-v1/` with its README: a
//! run on OpenCode 2, Pi and Claude Code that ended because the model request
//! broke a media limit, refused before it reached the model. Each host's
//! `run.status`, `run.result` and `run_finished` event; Occipital reads the
//! first and the last.
//!
//! - A message queued behind that run is listed unsent, naming the run's
//!   code `media_limit_exceeded` as `runnerCode`, with no wait: the same
//!   request can't pass later. The listing carries neither the broken
//!   limit nor the runner's message.
//! - The `run_finished` event ends the run's live view like any run ending.
//!
//! The waiting list is the same on every host, and is file
//! `03-unsent-media-limit.json` of `phone-reader-media-limit-v1`, whose
//! `lastRun` files the broca tests' `media_limit_error_1203` write.

use super::*;
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-media-limit-v1";

/// `value` as file `name` of [`SET`]: written there when
/// `OCCIPITAL_WRITE_SAMPLES` names a folder, else compared with the published
/// file.
fn sample(name: &str, value: &Value) {
    if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
        let folder = PathBuf::from(folder).join(SET);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        return;
    }
    let published = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors")
        .join(SET)
        .join(name);
    let published: Value = serde_json::from_slice(&std::fs::read(published).unwrap()).unwrap();
    assert_eq!(value, &published, "{name}");
}

const HOSTS: [&str; 3] = ["opencode2", "pi", "claude-code"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-run-media-limit-v1")
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_run_media_limit_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("e7968362"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 10);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_queued_behind_a_media_limited_run_names_its_code() {
    for host in HOSTS {
        let f = fixture(Kind::Head);
        let status = recorded(&format!("{host}-run-status.json"));
        let run_id = recorded(&format!("{host}-run-result.json"))["run_id"].clone();
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert(
                "session.send_status",
                json!({"result": {"state": "finished", "run_id": run_id, "reason": "error"}}),
            );
            captured.insert("run.status", json!({"result": status}));
        }
        f.sender.send(message("q1", "queued words")).await.unwrap();
        f.now.store(START + 5_000, Ordering::SeqCst);
        let list = || f.receipts.queue().list("s", START).unwrap();
        eventually(|| list().is_some_and(|(entries, _)| entries[0]["state"] == "unsent")).await;
        let (entries, _) = list().unwrap();
        let entry = &entries[0];
        assert_eq!(entry["reason"], "error", "{host}: {entry}");
        assert_eq!(
            entry["runnerCode"], "media_limit_exceeded",
            "{host}: {entry}"
        );
        assert!(entry.get("retryAfterMs").is_none(), "{host}: {entry}");
        let text = entry.to_string();
        assert!(!text.contains("media limit"), "{host}: {entry}");
        assert!(!text.contains("request_bytes"), "{host}: {entry}");
        let mut reply = json!({});
        f.sender.attach_queued(&mut reply, "s").await;
        sample(
            "03-unsent-media-limit.json",
            &json!({"queuedSends": reply["queuedSends"]}),
        );
    }
}

#[test]
fn the_run_finished_event_ends_the_live_view() {
    use occipital_app_reader::display_events;
    for host in HOSTS {
        let event = recorded(&format!("{host}-run-finished.json"));
        let plain = display_events::map(&json!({"kind": "control", "event": {
            "type": "run_finished", "run_id": event["run_id"], "reason": "error"}}));
        assert!(plain.is_some(), "{host}");
        let mapped = display_events::map(&json!({"kind": "control", "event": event}));
        assert_eq!(mapped, plain, "{host}");
    }
}
