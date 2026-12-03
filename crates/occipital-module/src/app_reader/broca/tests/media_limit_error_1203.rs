//! Broca's run error for a media limit (runner contract 0.10.11), copied
//! unchanged with its README into `tests/data/broca-media-limit-error-1203/`.
//! `before.json` is the error a provider's "request too large" refusal gives
//! today; `after.json` is the same refusal in a session whose compaction
//! provider can shrink media, once Broca's smaller retry couldn't remove
//! anything: `provider_code: media_limit_exceeded`, with the broken limit in
//! `detail` and the provider's own code beside it.
//!
//! Each goes through the module's handlers as a head's last run error. The
//! contract's code reaches the apps as `lastRun.error.providerCode`; the
//! provider's own code (`request_too_large`) never does, and neither does the
//! detail, the provider's name or its message. Each `lastRun` is a file of
//! [`SET`], whose unsent message the send tests' `run_media_limit_thalamus`
//! writes.

use super::*;
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-media-limit-v1";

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

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-media-limit-error-1203")
}

fn error(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_media_limit_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("444641bb"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[tokio::test]
async fn a_media_limit_run_error_names_its_code_to_the_apps() {
    let state = json!({"run_id": "run_media", "state": "error", "reason": "error"});
    for (name, file, expected) in [
        (
            "before.json",
            "02-last-run-provider-code-only.json",
            r#"{"error":{"class":"permanent"},"reason":"error","runId":"run_media","state":"error"}"#,
        ),
        (
            "after.json",
            "01-last-run-media-limit.json",
            r#"{"error":{"class":"permanent","providerCode":"media_limit_exceeded"},"reason":"error","runId":"run_media","state":"error"}"#,
        ),
    ] {
        super::session_facts::assert_last_run_phone_bytes(
            state.clone(),
            Some(error(name)),
            expected,
        )
        .await;
        let app = json!({"lastRun": serde_json::from_str::<Value>(expected).unwrap()});
        sample(file, &app);
    }
}
