//! The sample set `phone-reader-run-awaits-v3`, for the apps' "Retrying in
//! N s" countdown. It holds `phone-reader-run-awaits-v2`'s ten files byte for
//! byte, then a runner's own retries, recorded by Broca: for each wait, the
//! chat's details and the notice a transcript watch sends, both carrying the
//! wait as `lastRun.awaits`. Its README says what each file shows.

use super::*;
use std::time::Duration;

/// A Broca recording's `session.head` reply, from `tests/data/<set>/<file>`:
/// the head the chat serves for that case.
fn broca_head(set: &str, file: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set)
        .join(file);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Each retry case: its name in the set, then the recording it serves.
const CASES: &[(&str, &str, &str)] = &[
    // A host retry under way, attempt 2, 4 s from `since_ms` to `next_ms`,
    // after a 429 without a quota wall, a 503 and a 500.
    (
        "rate-limited",
        "broca-retry-reasons-1201",
        "rate-limited.session.head.json",
    ),
    (
        "server-busy",
        "broca-retry-reasons-1201",
        "server-busy.session.head.json",
    ),
    (
        "provider-retry",
        "broca-retry-reasons-1201",
        "provider-retry.session.head.json",
    ),
    // A 1.5 s wait: Broca shows it, but it's under the apps' 2 s floor.
    (
        "short-wait",
        "broca-retry-reasons-1201",
        "short-wait.session.head.json",
    ),
    // A wait read after its `next_ms` passed: Broca drops `next_ms`, so the
    // app shows no countdown.
    (
        "retry-past-next",
        "broca-run-awaits-1112",
        "retry.past-floor.session.head.json",
    ),
    // The run while no wait is open, as after the clear that precedes the
    // next attempt: active, with no `awaits`.
    (
        "retry-cleared",
        "broca-run-awaits-1112",
        "retry.before.session.head.json",
    ),
];

#[tokio::test]
async fn the_run_awaits_v3_samples_are_what_the_handlers_answer() {
    let (route, app) = run_awaits_chat();
    let mut served =
        super::super::served_samples::Served::new("phone-reader-run-awaits-v3", app.clone());
    keep_contract_waits(&mut served, &route).await;
    let details_request = run_awaits_details();
    for (index, (name, set, file)) in CASES.iter().enumerate() {
        let run = broca_head(set, file)["last_run_state"].clone();
        *route.run_state.lock().unwrap() = run.clone();
        let expected = expected_last_run(&run);
        let n = 11 + 2 * index;

        let corr = 100 + 2 * index as u64;
        let reply = served.read(corr, &details_request).await;
        assert_eq!(
            super::super::served_samples::decoded(&reply)["result"]["lastRun"],
            expected,
            "{name}"
        );
        served.keep(&format!("{n:02}-details-{name}"), &details_request, reply);

        // The watch's first notice for a claim on the newest page, which
        // carries the session facts at its top level.
        let newest = page(&app, params()).await;
        let watch = json!({"method": crate::app_reader::TRANSCRIPT_WATCH,
            "params": claim(&newest, "m20", "m21")});
        served.send(corr + 1, &watch).await;
        let (_, notice) = served.next(corr + 1, Duration::from_secs(5)).await.unwrap();
        let decoded = super::super::served_samples::decoded(&notice);
        let body = decoded.get("result").unwrap_or(&decoded);
        assert_eq!(body["lastRun"], expected, "{name}: {decoded}");
        served.keep(&format!("{:02}-watch-{name}", n + 1), &watch, notice);
        served.cancel(corr + 1);
    }
    served.check();
}
