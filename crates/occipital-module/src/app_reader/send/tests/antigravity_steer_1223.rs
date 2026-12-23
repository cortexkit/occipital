//! Third-Party Harnesses' answers for a message sent into a running
//! Antigravity turn (`tests/data/thalamus-antigravity-steer-v1.1/`, whose
//! checksums `broca::tests::antigravity_samples` keeps): one that joined the
//! run, and one that came during the run's last answer and got a run of its
//! own.

use super::*;

fn sample(name: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-steer-v1.1")
        .join(format!("{name}.reply.json"));
    let body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    body["result"].clone()
}

/// Neither first answer says delivered, though it names a running turn. A
/// message that came too late stays waiting after that turn's end, and isn't
/// called undelivered, until its own turn takes it.
#[test]
fn a_late_message_waits_for_its_own_turn() {
    let fate = |name: &str| head_fate(Ok(&sample(name)));
    assert_eq!(fate("session-send-steer"), Fate::Waiting);
    assert_eq!(fate("session-send-status"), Fate::Delivered);
    assert_eq!(fate("late-session-send-steer"), Fate::Waiting);
    assert_eq!(fate("late-session-send-status-run-ended"), Fate::Waiting);
    assert_eq!(fate("late-session-send-status-own-run"), Fate::Delivered);
}
