//! Agent Runner's answer to a re-sent `send_id` whose run a restart paused
//! (`tests/data/thalamus-resume-reply-v1/`, copied unchanged). Unlike Broca's,
//! it carries a turn receipt, `delivered: {as: turn, ref: <run id>}`: the
//! message is already the paused run's turn, so it is delivered, and the
//! chat's list of waiting messages doesn't hold it.

use super::*;
use sha2::{Digest, Sha256};

/// One of Agent Runner's recorded replies, after checking it against the
/// set's sums.
fn recorded(name: &str) -> Value {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-resume-reply-v1");
    let sums = std::fs::read_to_string(data.join("SHA256SUMS")).unwrap();
    let (expected, _) = sums
        .lines()
        .filter_map(|line| line.split_once("  "))
        .find(|(_, file)| *file == name)
        .unwrap();
    let bytes = std::fs::read(data.join(name)).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), expected, "{name}");
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_send_answered_paused_with_a_turn_receipt_is_delivered() {
    let f = fixture(Kind::Head);
    {
        let mut captured = f.runner.captured.lock().unwrap();
        let paused = json!({"result": recorded("session-send.json")});
        captured.insert("session.send", paused.clone());
        captured.insert("session.send_status", paused);
    }
    let receipt = f.sender.send(message("p1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true, "{receipt}");
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let waiting = f.receipts.queue().list("s", START).unwrap();
    assert!(
        waiting
            .as_ref()
            .is_none_or(|(entries, _)| entries.as_array().is_some_and(Vec::is_empty)),
        "{waiting:?}"
    );
}

/// The paused run's `run.status` decodes for Stop, which answers `stopped`
/// once Agent Runner acknowledges the cancel.
#[tokio::test]
async fn stop_reads_the_paused_run() {
    let f = fixture(Kind::Head);
    {
        let mut captured = f.runner.captured.lock().unwrap();
        captured.insert(
            "role.describe",
            json!({"result": {"capabilities": ["run_cancel", "run_cancel_by_interrupt", "run_status"]}}),
        );
        captured.insert("run.cancel", json!({"result": "not_active"}));
        captured.insert("run.status", json!({"result": recorded("run-status.json")}));
    }
    let stop = json!({"session": "s", "runId": "r1", "clientRequestId": "stop-1"});
    // Not active by its cancel and still paused by its status: Occipital says
    // so rather than claiming it stopped.
    assert_eq!(
        f.sender.stop(stop).await.unwrap(),
        json!({"state": "not_active", "runId": "r1"})
    );
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("run.cancel", json!({"result": "ack"}));
    let stop = json!({"session": "s", "runId": "r1", "clientRequestId": "stop-2"});
    assert_eq!(
        f.sender.stop(stop).await.unwrap(),
        json!({"state": "stopped", "runId": "r1"})
    );
}
