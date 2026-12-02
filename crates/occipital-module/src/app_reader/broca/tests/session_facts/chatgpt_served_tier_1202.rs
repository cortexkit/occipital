//! Broca's `run.status` for a ChatGPT sign-in run before and after it stops
//! reporting the served speed (`tests/data/broca-chatgpt-served-tier-1202/`,
//! copied unchanged): `usage.service_tier_served` and each generation's
//! `service_tier` become absent. Occipital doesn't read either; both replies
//! still read as the chat's last run.

use super::*;

#[tokio::test]
async fn a_run_without_its_served_speed_reads_as_the_last_run() {
    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-chatgpt-served-tier-1202");
    for side in ["before", "after"] {
        let reply: Value = serde_json::from_slice(
            &std::fs::read(data.join(side).join("run.status.json")).unwrap(),
        )
        .unwrap();
        // The status names no run, as a reply to `run.status {run_id}` needn't;
        // the chat's head names the run it reads.
        let mut run = reply["result"].clone();
        run["run_id"] = json!("r1");
        let (route, app) = run_awaits_chat();
        *route.run_state.lock().unwrap() = run.clone();
        let mut served = super::super::served_samples::Served::new("broca-served-tier", app);
        let details =
            super::super::served_samples::decoded(&served.read(1, &run_awaits_details()).await);
        assert_eq!(
            details["result"]["lastRun"],
            expected_last_run(&run),
            "{side}: {details}"
        );
    }
}
