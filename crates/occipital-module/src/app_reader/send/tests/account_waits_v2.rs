//! Thalamus's account waits and sign-in endings, v2, on this reader's send
//! paths (`tests/data/thalamus-account-waits-v2/`, copied unchanged; its
//! checksums and the chat's last run are checked in
//! `broca::tests::account_waits_v2`). In both cases Thalamus's
//! `session.send_status` says the send was delivered into a turn, so the send
//! leaves the chat's list of waiting messages and its run's `run.status` is
//! never read: what happened to the turn, a sign-in ending or a wait for an
//! account, shows as the chat's last run instead.

use super::*;

fn recorded(name: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-account-waits-v2")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_send_delivered_into_the_turn_leaves_the_list() {
    for host in ["claude-code", "opencode2", "pi"] {
        for case in ["sign-in-needed", "waiting-for-account"] {
            let f = fixture(Kind::Head);
            {
                let mut captured = f.runner.captured.lock().unwrap();
                captured.insert(
                    "session.send_status",
                    json!({"result": recorded(&format!("{host}-{case}-session-send-status.json"))}),
                );
                captured.insert(
                    "run.status",
                    json!({"result": recorded(&format!("{host}-{case}-run-status.json"))}),
                );
            }
            f.sender.send(message("q1", "queued words")).await.unwrap();
            let list = || f.receipts.queue().list("s", START).unwrap();
            eventually(|| list().is_none()).await;
            assert!(
                f.runner
                    .calls()
                    .iter()
                    .all(|(method, _)| method != "run.status"),
                "{host} {case}"
            );
        }
    }
}
