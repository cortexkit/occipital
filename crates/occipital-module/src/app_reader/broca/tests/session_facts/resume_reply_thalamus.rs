//! Agent Runner's `run.status` for a run a restart paused
//! (`tests/data/thalamus-resume-reply-v1/`, copied unchanged), read as the
//! chat's last run: the same pause and runner wait as Broca's.

use super::*;
use std::time::Duration;

#[tokio::test]
async fn agent_runner_s_restart_pause_reads_as_the_last_run() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-resume-reply-v1/run-status.json");
    let mut run: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    run["run_id"] = json!("r1");
    let (route, app) = run_awaits_chat();
    *route.run_state.lock().unwrap() = run.clone();
    let mut served =
        super::super::served_samples::Served::new("thalamus-resume-reply-v1", app.clone());
    let details =
        super::super::served_samples::decoded(&served.read(1, &run_awaits_details()).await);
    let last = &details["result"]["lastRun"];
    assert_eq!(*last, expected_last_run(&run), "{details}");
    assert_eq!(
        (&last["state"], &last["reason"], &last["awaits"]["reason"]),
        (&json!("paused"), &json!("restart"), &json!("restart"))
    );
    assert_eq!(chat_entry(&app).await["lastRun"], *last);
}
