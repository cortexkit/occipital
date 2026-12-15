//! Which usage limit stopped a run (runner contract 0.10.20), as both runners
//! recorded it, copied unchanged with their READMEs into `tests/data/`:
//! Model Runner's Claude 5-hour limit, ChatGPT weekly limit and a ChatGPT
//! limit whose window the provider didn't name
//! (`broca-limit-window-v1/`), and Thalamus's weekly limit passed on from
//! routing (`thalamus-limit-window-v1/`, and `-v2/` once routing's time to
//! ask again no longer rides as the provider's reset, `resets_at_ms`).
//!
//! Each head's last run goes through the module's handlers. The window
//! reaches the apps as `lastRun.error.limitWindow` beside `resetsAtMs`, so an
//! app can say "5-hour limit · resets in …"; an absent window stays absent.
//! Each `lastRun` is a file of a sample set: [`V1`]; [`V2`], whose Thalamus
//! file comes from Thalamus's v2 recording; and [`V3`], which adds Thalamus's
//! ChatGPT plan usage limit (`thalamus-chatgpt-usage-limit-v1`).

use super::*;
use std::path::{Path, PathBuf};

const V1: &str = "phone-reader-limit-window-v1";
const V2: &str = "phone-reader-limit-window-v2";
const V3: &str = "phone-reader-limit-window-v3";

/// `value` as file `name` of sample set `set`: written there when
/// `OCCIPITAL_WRITE_SAMPLES` names a folder, else compared with the published
/// file.
fn sample(set: &str, name: &str, value: &Value) {
    if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
        let folder = PathBuf::from(folder).join(set);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        return;
    }
    let published = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors")
        .join(set)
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
        ("thalamus-limit-window-v2", "52067f71"),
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
    let thalamus = |set| match set {
        V1 => "thalamus-limit-window-v1",
        _ => "thalamus-limit-window-v2",
    };
    for (set, recording, name, file, window) in [V1, V2, V3].into_iter().flat_map(|set| {
        [
            (
                set,
                "broca-limit-window-v1",
                "claude-five-hour.session_head.json",
                "01-last-run-five-hour.json",
                Some("five_hour"),
            ),
            (
                set,
                "broca-limit-window-v1",
                "chatgpt-seven-day.session_head.json",
                "02-last-run-seven-day.json",
                Some("seven_day"),
            ),
            (
                set,
                "broca-limit-window-v1",
                "unknown-window.session_head.json",
                "03-last-run-window-unknown.json",
                None,
            ),
            (
                set,
                thalamus(set),
                "session-head.json",
                "04-last-run-seven-day-thalamus.json",
                Some("seven_day"),
            ),
        ]
    }) {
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
        sample(set, file, &json!({"lastRun": last_run}));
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

/// Thalamus's ChatGPT plan usage limit (`thalamus-chatgpt-usage-limit-v1`): a
/// 429 `usage_limit_reached` now ends the run as an account limit with its
/// weekly window and ChatGPT's own reset, not as spent credit, and the run
/// waits on its caller until then (`awaits.next_ms`).
#[tokio::test]
async fn a_chatgpt_usage_limit_reads_as_an_account_limit_with_its_reset() {
    let recording = "thalamus-chatgpt-usage-limit-v1";
    let sums = std::fs::read(data(recording).join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("fd18cdb2"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data(recording).join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let head = head(recording, "session-head.json");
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
    assert_eq!(
        error["providerCode"], "account_limit_exhausted",
        "{last_run}"
    );
    assert_eq!(error["limitWindow"], "seven_day", "{last_run}");
    assert_eq!(error["resetsAtMs"], 1_797_653_100_000_i64, "{last_run}");
    assert_eq!(last_run["awaits"]["party"], "caller", "{last_run}");
    assert_eq!(
        last_run["awaits"]["nextMs"], 1_797_653_100_000_i64,
        "{last_run}"
    );
    super::session_facts::assert_last_run_phone_bytes(
        head["last_run_state"].clone(),
        Some(head["last_run_error"].clone()),
        &serde_json::to_string(&last_run).unwrap(),
    )
    .await;
    sample(
        V3,
        "05-last-run-chatgpt-usage-limit-thalamus.json",
        &json!({"lastRun": last_run}),
    );
    for name in ["run-status.json", "run-finished.json"] {
        let body: Value =
            serde_json::from_slice(&std::fs::read(data(recording).join(name)).unwrap()).unwrap();
        let body = body.get("result").cloned().unwrap_or(body);
        let awaits: cortexkit_role_llm_runner::awaits::RunAwaits =
            serde_json::from_value(body["awaits"].clone()).unwrap();
        assert_eq!(awaits.next_ms, Some(1_797_653_100_000), "{name}");
    }
}
