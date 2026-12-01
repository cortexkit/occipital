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
    let newest = page(&app, params()).await;
    let watch = json!({"method": crate::app_reader::TRANSCRIPT_WATCH,
        "params": claim(&newest, "m20", "m21")});
    served.send(2, &watch).await;
    let (_, notice) = served.next(2, Duration::from_secs(5)).await.unwrap();
    let notice = super::super::served_samples::decoded(&notice);
    assert_eq!(notice.get("result").unwrap_or(&notice)["lastRun"], *last);
    served.cancel(2);
}
