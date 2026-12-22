//! Thalamus's recorded heads for a run stopped because the model list isn't
//! trusted (`tests/data/thalamus-head-error-cause-1222/`, copied unchanged):
//! the last run's error names which case it is, and the app gets the same
//! cause.

use super::*;

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-head-error-cause-1222")
}

#[tokio::test]
async fn thalamus_recorded_heads_say_which_model_list_case_stopped_the_run() {
    for line in std::fs::read_to_string(data().join("SHA256SUMS"))
        .unwrap()
        .lines()
    {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    for (name, cause) in [
        ("catalog_withdrawn", None),
        ("catalog_replaced", Some("model_list_replaced")),
        ("catalog_unchecked", Some("trust_record_unreadable")),
    ] {
        let head: Value = serde_json::from_slice(
            &std::fs::read(data().join(format!("{name}.session-head.json"))).unwrap(),
        )
        .unwrap();
        // The whole recorded head decodes as the module reads every head.
        super::super::head_meta(&head).unwrap();
        let route = FakeRoute::new();
        *route.run_state.lock().unwrap() = head["last_run_state"].clone();
        route
            .head_extra
            .lock()
            .unwrap()
            .insert("last_run_error".into(), head["last_run_error"].clone());
        let app = super::session_facts::read_only(&route);
        let last_run = super::session_facts::details(&app).await["lastRun"].clone();
        assert_eq!(last_run["state"], "error", "{name}: {last_run}");
        let error = &last_run["error"];
        assert_eq!(error["class"], "transient", "{name}: {last_run}");
        assert_eq!(
            error["providerCode"], "catalog_withdrawn",
            "{name}: {last_run}"
        );
        assert_eq!(error["cause"].as_str(), cause, "{name}: {last_run}");
    }
}
