//! Which usage limit stopped a run (runner contract 0.10.20), as both runners
//! recorded it, copied unchanged with their READMEs into `tests/data/`:
//! Model Runner's Claude 5-hour limit, ChatGPT weekly limit and a ChatGPT
//! limit whose window the provider didn't name
//! (`broca-limit-window-v1/`), and Thalamus's weekly limit passed on from
//! routing (`thalamus-limit-window-v1/`).
//!
//! Each head's last run goes through the module's handlers. The window
//! reaches the apps as `lastRun.error.limitWindow` beside `resetsAtMs`, so an
//! app can say "5-hour limit · resets in …"; an absent window stays absent.
//! Each `lastRun` is a file of [`SET`].

use super::*;
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-limit-window-v1";

/// `value` as file `name` of [`SET`]: written there when
/// `OCCIPITAL_WRITE_SAMPLES` names a folder, else compared with the published
/// file.
fn sample(name: &str, value: &Value) {
    if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
        let folder = PathBuf::from(folder).join(SET);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        return;
    }
    let published = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors")
        .join(SET)
        .join(name);
    let published: Value = serde_json::from_slice(&std::fs::read(published).unwrap()).unwrap();
    assert_eq!(value, &published, "{name}");
}

fn data(recording: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(recording)
}

/// A recorded `session.head` reply's result.
fn head(recording: &str, name: &str) -> Value {
    let reply: Value =
        serde_json::from_slice(&std::fs::read(data(recording).join(name)).unwrap()).unwrap();
    reply.get("result").cloned().unwrap_or(reply)
}

#[test]
fn the_limit_window_recordings_keep_their_checksums() {
    for (recording, digest) in [
        ("broca-limit-window-v1", "9aa282eb"),
        ("thalamus-limit-window-v1", "40d918ab"),
    ] {
        let sums = std::fs::read(data(recording).join("SHA256SUMS")).unwrap();
        assert!(
            format!("{:x}", Sha256::digest(&sums)).starts_with(digest),
            "{recording}"
        );
        for line in String::from_utf8(sums).unwrap().lines() {
            let (expected, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(data(recording).join(name)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        }
    }
}

#[tokio::test]
async fn a_usage_limit_run_names_its_window_to_the_apps() {
    for (recording, name, file, window) in [
        (
            "broca-limit-window-v1",
            "claude-five-hour.session_head.json",
            "01-last-run-five-hour.json",
            Some("five_hour"),
        ),
        (
            "broca-limit-window-v1",
            "chatgpt-seven-day.session_head.json",
            "02-last-run-seven-day.json",
            Some("seven_day"),
        ),
        (
            "broca-limit-window-v1",
            "unknown-window.session_head.json",
            "03-last-run-window-unknown.json",
            None,
        ),
        (
            "thalamus-limit-window-v1",
            "session-head.json",
            "04-last-run-seven-day-thalamus.json",
            Some("seven_day"),
        ),
    ] {
        let head = head(recording, name);
        let route = FakeRoute::new();
        *route.run_state.lock().unwrap() = head["last_run_state"].clone();
        route
            .head_extra
            .lock()
            .unwrap()
            .insert("last_run_error".into(), head["last_run_error"].clone());
        let app = super::session_facts::read_only(&route);
        let last_run = super::session_facts::details(&app).await["lastRun"].clone();
        let error = &last_run["error"];
        assert_eq!(error["providerCode"], "account_limit_exhausted", "{name}");
        assert_eq!(error["resetsAtMs"], head["last_run_error"]["resets_at_ms"]);
        assert_eq!(error["limitWindow"].as_str(), window, "{name}");
        // Pages, claims and watches carry the same `lastRun`.
        super::session_facts::assert_last_run_phone_bytes(
            head["last_run_state"].clone(),
            Some(head["last_run_error"].clone()),
            &serde_json::to_string(&last_run).unwrap(),
        )
        .await;
        sample(file, &json!({"lastRun": last_run}));
    }
}

/// The window is a code an app looks up, so only a short lowercase identifier
/// passes. An unknown one passes too, for the app to word as a plain usage
/// limit; text a runner copied from a provider never does.
#[tokio::test]
async fn only_an_identifier_passes_as_a_limit_window() {
    for (window, passes) in [
        ("five_hour", true),
        ("future_window_2", true),
        ("Weekly limit reached", false),
        ("", false),
        (&"x".repeat(65) as &str, false),
    ] {
        let route = FakeRoute::new();
        *route.run_state.lock().unwrap() =
            json!({"run_id": "run_limit", "state": "error", "reason": "error"});
        route.head_extra.lock().unwrap().insert(
            "last_run_error".into(),
            json!({"class": "transient", "provider_code": "account_limit_exhausted",
                "limit_window": window}),
        );
        let app = super::session_facts::read_only(&route);
        let error = super::session_facts::details(&app).await["lastRun"]["error"].clone();
        assert_eq!(error.get("limitWindow").is_some(), passes, "{window}");
    }
}
