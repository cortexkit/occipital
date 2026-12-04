//! Thalamus's account waits and sign-in endings, v2 (`tests/data/thalamus-account-waits-v2/`,
//! copied unchanged from its recording on Claude Code, OpenCode 2 and Pi).
//! v2 re-records the same bodies after Thalamus put the runner contract's
//! `awaits` on every run that ends in `error`: a sign-in ending now carries
//! `awaits {party: person, person: {action: sign_in}, since_ms}` beside its
//! `auth_required` error, on `run.status`, `run.result`, the head's last run
//! and the `run_finished` frame. A wait for an account, while the run is still
//! `active`, is unchanged from v1.
//!
//! What this reader takes from them:
//! - The head's last run, which Thalamus serves with the same `awaits` and
//!   error as `run.status` (its README); the set holds no head, so each
//!   `run.status` is read here as the head's `last_run_state`. An ended run's
//!   wait reaches the apps as `lastRun.awaits`, beside its error's `class`
//!   (`auth_required`, which isn't one of the contract's provider codes, so no
//!   `providerCode`).
//! - `session.subscribe`: the `run_finished` control frame does exactly what it
//!   did without the wait, and the `run_status` display frame makes the chat's
//!   watches read the head again, without clearing the reply text the apps
//!   show as the model writes it.
//! - `session.send_status` and a queued send's `run.status`: in
//!   `send::tests::account_waits_v2`.
//! - `run.result`: never read.

use super::session_facts::{assert_last_run_phone_bytes, expected_last_run};
use super::*;

const HOSTS: [&str; 3] = ["claude-code", "opencode2", "pi"];

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-account-waits-v2")
}

pub(super) fn body(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn the_account_wait_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&sums)),
        "7bd5b983f74678a388db04b356fd79488ae3df20e0e1450f4e40b1517ee440e4"
    );
    let sums = String::from_utf8(sums).unwrap();
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    assert_eq!(sums.lines().count(), 22);
}

/// `run.status` as the head's last run: the run's id from its frame, its
/// error apart, as the head carries them.
fn head_run(host: &str, case: &str) -> (Value, Option<Value>) {
    let mut status = body(&format!("{host}-{case}-run-status.json"));
    let frame = body(&format!("{host}-{case}-session-subscribe.json"));
    let object = status.as_object_mut().unwrap();
    let error = object.remove("error");
    object.remove("usage");
    object.remove("undelivered_steers");
    let run_id = frame["run_id"].clone();
    object.insert(
        "run_id".into(),
        if run_id.is_null() {
            json!("run_wait")
        } else {
            run_id
        },
    );
    (status, error)
}

/// A sign-in ending reaches the apps as an ended run with its error's class
/// and the person's wait; an account wait as a running run with the runner's
/// wait and its next try.
#[tokio::test]
async fn each_ending_and_wait_reaches_the_apps_as_last_run() {
    for host in HOSTS {
        let (state, error) = head_run(host, "sign-in-needed");
        let error = error.unwrap();
        let mut expected = expected_last_run(&state);
        expected["error"] = super::run_awaits_1112::expected_error(&error);
        assert_eq!(
            (&expected["state"], &expected["awaits"]["person"]["action"]),
            (&json!("error"), &json!("sign_in")),
            "{host}"
        );
        assert_eq!(expected["error"]["class"], "auth_required", "{host}");
        let expected = serde_json::to_string(&expected).unwrap();
        assert_last_run_phone_bytes(state, Some(error), &expected).await;

        let (state, error) = head_run(host, "waiting-for-account");
        assert!(error.is_none(), "{host}");
        let expected = expected_last_run(&state);
        assert!(expected["awaits"]["nextMs"].is_u64(), "{host}: {expected}");
        let expected = serde_json::to_string(&expected).unwrap();
        assert_last_run_phone_bytes(state, None, &expected).await;
    }
}

/// The sign-in ending's `run_finished` frame maps to what the same frame
/// without its wait maps to; the account wait's `run_status` frame leaves the
/// reply text the apps show as the model writes it as it was, and makes the
/// chat's watches read the head again.
#[test]
fn the_subscribe_frames_do_what_they_did_without_the_wait() {
    for host in HOSTS {
        let ended = body(&format!("{host}-sign-in-needed-session-subscribe.json"));
        assert_eq!(
            (&ended["kind"], &ended["event"]["type"]),
            (&json!("control"), &json!("run_finished")),
            "{host}"
        );
        let mut without = ended.clone();
        without["event"].as_object_mut().unwrap().remove("awaits");
        let mapped =
            |frame: &Value| normalize(frame.clone()).map(|event| display_events::map(&event));
        assert!(mapped(&ended).is_some(), "{host}");
        assert_eq!(mapped(&ended), mapped(&without), "{host}");
        assert_eq!(
            carries_live_event(&ended),
            carries_live_event(&without),
            "{host}"
        );

        let waiting = body(&format!(
            "{host}-waiting-for-account-session-subscribe.json"
        ));
        assert_eq!(
            (&waiting["kind"], &waiting["event"]["type"]),
            (&json!("display"), &json!("run_status")),
            "{host}"
        );
        assert_eq!(mapped(&waiting), Some(None), "{host}");
        let source = BrocaSource::new(resolved(), FakeRoute::new());
        let mut changes = source.changes();
        changes.mark_unchanged();
        assert!(source.observe(waiting), "{host}");
        assert!(changes.has_changed().unwrap(), "{host}");
    }
}
