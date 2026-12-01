//! Agent Runner's host retry waits (`tests/data/thalamus-host-retry-waits-v1/`,
//! copied unchanged from Thalamus's recording on OpenCode 2, Pi and Claude
//! Code). While a host retries a failed request itself, the run stays `active`
//! and the head names the wait as `awaits {party: runner, reason, since_ms,
//! next_ms, attempt}`, the shape Broca's retries have. Each reaches the apps as
//! `lastRun.awaits` on the chat's details and on a transcript watch's notice,
//! member for member, for the apps' "Retrying in N s" countdown.

use super::*;
use std::time::Duration;

/// One of Thalamus's recorded replies, without its `result` envelope.
fn recorded(name: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-host-retry-waits-v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[tokio::test]
async fn each_host_s_retry_wait_reaches_the_apps_as_last_run_awaits() {
    let (route, app) = run_awaits_chat();
    let mut served =
        super::super::served_samples::Served::new("thalamus-host-retry-waits-v1", app.clone());
    for (n, host) in ["opencode2", "pi", "claude-code"].into_iter().enumerate() {
        let run = recorded(&format!("{host}-session-head.json"))["last_run_state"].clone();
        let wait = &run["awaits"];
        assert_eq!(
            (&run["state"], &wait["party"]),
            (&json!("active"), &json!("runner")),
            "{host}"
        );
        // The same wait on `run.status`, which Occipital doesn't read for it.
        assert_eq!(
            recorded(&format!("{host}-run-status.json"))["awaits"],
            *wait,
            "{host}"
        );
        *route.run_state.lock().unwrap() = run.clone();
        let expected = expected_last_run(&run);
        assert!(expected["awaits"]["nextMs"].is_u64(), "{host}: {expected}");

        let corr = 10 * n as u64;
        let details = super::super::served_samples::decoded(
            &served.read(corr + 1, &run_awaits_details()).await,
        );
        assert_eq!(details["result"]["lastRun"], expected, "{host}");

        let newest = page(&app, params()).await;
        let watch = json!({"method": crate::app_reader::TRANSCRIPT_WATCH,
            "params": claim(&newest, "m20", "m21")});
        served.send(corr + 2, &watch).await;
        let (_, notice) = served.next(corr + 2, Duration::from_secs(5)).await.unwrap();
        let notice = super::super::served_samples::decoded(&notice);
        assert_eq!(
            notice.get("result").unwrap_or(&notice)["lastRun"],
            expected,
            "{host}: {notice}"
        );
        served.cancel(corr + 2);
    }
}
