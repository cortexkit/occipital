//! Broca's send replies for a send stored while it drained for a restart
//! (`tests/data/broca-send-awaits-v1/`, copied unchanged). A `pending` reply
//! that adds `send_awaits` decodes as before and keeps a person's message
//! listed as waiting, never as unsent, through the restart and once its run
//! has started, until the runner says it landed.

use super::*;
use sha2::{Digest, Sha256};

const DATA: &str = "tests/data/broca-send-awaits-v1";

/// One of Broca's recorded replies.
fn recorded(name: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(DATA)
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The set is the one Broca published, file for file.
#[test]
fn the_send_awaits_samples_keep_their_checksums() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(DATA);
    let sums = std::fs::read(dir.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("14a0ba20e24cb552"));
    let listed = String::from_utf8(sums).unwrap();
    for line in listed.lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest, "{name}");
    }
}

/// Every reply, before and after `send_awaits`, decodes as the send reply it
/// always was: the new member changes nothing a reader keys on.
#[test]
fn every_reply_decodes_with_or_without_send_awaits() {
    for build in ["before", "after"] {
        for case in ["drain", "recovered", "started"] {
            for call in ["send", "send-status"] {
                let name = format!("{build}/{case}-{call}.json");
                let reply: SendReply =
                    serde_json::from_value(recorded(&name)["result"].clone()).unwrap();
                let expected = if case == "started" {
                    "active"
                } else {
                    "pending"
                };
                assert_eq!(reply.state, expected, "{name}");
            }
        }
    }
}

/// A person's message Broca stored during its drain is accepted and stays
/// listed as waiting while the restarted process holds it, and after its run
/// starts, since `active` without `delivered` doesn't say it landed.
#[tokio::test(start_paused = true)]
async fn a_send_stored_during_a_restart_drain_waits_until_its_run_starts() {
    let f = fixture(Kind::Head);
    {
        let mut captured = f.runner.captured.lock().unwrap();
        captured.insert("session.send", recorded("after/drain-send.json"));
        captured.insert(
            "session.send_status",
            recorded("after/recovered-send-status.json"),
        );
    }
    let receipt = f.sender.send(message("p1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true, "{receipt}");
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let (entries, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(entries[0]["state"], "queued", "{entries:?}");
    f.runner.captured.lock().unwrap().insert(
        "session.send_status",
        recorded("after/started-send-status.json"),
    );
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let (entries, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(entries[0]["state"], "queued", "{entries:?}");
}

/// The apps' list says what a waiting message waits on, as the runner last
/// named it: `awaits` from the send's reply while the restart drain holds it,
/// still there when the restarted process names the same wait, and gone once
/// the runner names none, while the message stays listed as waiting.
#[tokio::test(start_paused = true)]
async fn a_waiting_message_carries_what_it_waits_on_until_the_runner_stops_naming_it() {
    let f = fixture(Kind::Head);
    {
        let mut captured = f.runner.captured.lock().unwrap();
        captured.insert("session.send", recorded("after/drain-send.json"));
        captured.insert(
            "session.send_status",
            recorded("after/recovered-send-status.json"),
        );
    }
    let mut changed = f.sender.queue_changes();
    let receipt = f.sender.send(message("p1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true, "{receipt}");
    let wait = recorded("after/drain-send.json")["result"]["send_awaits"].clone();
    let expected = json!({
        "party": "runner",
        "reason": "runner_restart",
        "sinceMs": wait["since_ms"],
        "deadlineMs": wait["deadline_ms"],
    });
    let (entries, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(entries[0]["state"], "queued", "{entries:?}");
    assert_eq!(entries[0]["awaits"], expected, "{entries:?}");
    while changed.try_recv().is_ok() {}
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let (entries, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(entries[0]["awaits"], expected, "{entries:?}");
    f.runner.captured.lock().unwrap().insert(
        "session.send_status",
        recorded("after/started-send-status.json"),
    );
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let (entries, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(entries[0]["state"], "queued", "{entries:?}");
    assert!(entries[0].get("awaits").is_none(), "{entries:?}");
    // The chat's watches were told the list changed.
    assert_eq!(changed.try_recv().as_deref(), Ok("s"));
}
#[test]
fn account_wait_thalamus_recordings() {
    let data: Value = serde_json::from_slice(include_bytes!(
        "../../../../tests/data/thalamus-wait-for-account-v1/cases.json"
    ))
    .unwrap();
    for name in ["limit", "sign_in"] {
        let head: cortexkit_role_llm_runner::read::HeadMeta =
            serde_json::from_value(data[name]["head"].clone()).unwrap();
        assert!(head.snapshot_consistent());
        let mut malformed = data[name]["head"].clone();
        malformed["waiting_send"]["since_ms"] = json!("invalid");
        let cleaned = crate::app_reader::broca::without_malformed_facts(&malformed);
        assert!(cleaned.get("waiting_send").is_none());
        assert_eq!(cleaned["sender"], data[name]["head"]["sender"]);
        let oldest = head.waiting_send.unwrap();
        assert_eq!(oldest.since_ms, 1_000_000);
        for field in ["send", "status"] {
            let reply: SendReply = serde_json::from_value(data[name][field].clone()).unwrap();
            assert!(matches!(head_reply_fate(&reply), Fate::Waiting));
            let wait = reply.send_awaits.unwrap();
            assert_eq!(wait, oldest.awaits);
            let shown = occipital_app_reader::source::awaits_value(&wait);
            if name == "limit" {
                assert_eq!(shown["reason"], "account_limit");
                assert_eq!(shown["nextMs"], 2_000_000);
            } else {
                assert_eq!(shown["person"]["action"], "sign_in");
                assert!(shown.get("nextMs").is_none());
            }
        }
    }
    let fate = |name: &str| head_reply_fate(&serde_json::from_value(data[name].clone()).unwrap());
    assert!(matches!(fate("delivered"), Fate::Delivered));
    assert!(matches!(fate("expired"),Fate::Unsent(why) if why == "expired"));
    assert!(matches!(fate("model_removed"),Fate::Unsent(why) if why == "start_refused"));
}
