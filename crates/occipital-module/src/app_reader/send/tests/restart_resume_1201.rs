//! Broca's send and Stop replies for a run a restart paused
//! (`tests/data/broca-restart-resume-1201/`, copied unchanged). A person's
//! message whose send Broca answers `paused` with the run's id stays listed as
//! waiting until it is stored, never as unsent, and Stop ends the paused run.

use super::*;

/// One of Broca's recorded replies. The set's checksums are verified by
/// `broca::tests::session_facts::restart_resume_1201`.
fn recorded(name: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-restart-resume-1201")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// A send Broca answers `{"state":"paused","run_id":…,"pause_reason":"restart"}`
/// is accepted, and its entry stays `queued` while the runner says the same.
#[tokio::test(start_paused = true)]
async fn a_send_answered_paused_for_a_restart_waits_in_the_list() {
    let f = fixture(Kind::Head);
    {
        let mut captured = f.runner.captured.lock().unwrap();
        let paused = json!({"result": recorded("02-paused.session_send_retry.json")});
        captured.insert("session.send", paused.clone());
        captured.insert("session.send_status", paused);
    }
    let receipt = f.sender.send(message("p1", "words")).await.unwrap();
    assert_eq!(receipt["ok"], true, "{receipt}");
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let (entries, _) = f.receipts.queue().list("s", START).unwrap().unwrap();
    assert_eq!(entries[0]["state"], "queued", "{entries:?}");
}

/// Stop of a restart-paused run: Broca acknowledges the cancel, and a repeat
/// that finds it already ended reads its `cancelled` status, so both answer
/// `stopped`.
#[tokio::test]
async fn stop_ends_a_run_paused_for_a_restart() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "role.describe",
        json!({"result": {"capabilities": ["run_cancel", "run_cancel_by_interrupt", "run_status"]}}),
    );
    for (n, cancel) in [recorded("04-cancel.run_cancel.json"), json!("not_active")]
        .into_iter()
        .enumerate()
    {
        {
            let mut captured = f.runner.captured.lock().unwrap();
            captured.insert("run.cancel", json!({"result": cancel}));
            captured.insert(
                "run.status",
                json!({"result": recorded("04-cancel.run_status.json")}),
            );
        }
        let stop = json!({"session": "s", "runId": "r1", "clientRequestId": format!("stop-{n}")});
        assert_eq!(
            f.sender.stop(stop).await.unwrap(),
            json!({"state": "stopped", "runId": "r1"}),
            "{n}"
        );
    }
}
