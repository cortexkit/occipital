//! Model Runner's receipts of a message that joined a running turn, once they
//! name the stored message in place of the run (`broca-delivered-message-v1`,
//! from its real serving code). Its replies are copied unchanged into
//! `tests/data/broca-delivered-message-v1/`, with the lines of its `SHA256SUMS`
//! for them. A file is named `<way>.<step>.<operation>.reply.json`.

use super::*;

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-delivered-message-v1")
}

fn sample(name: &str) -> Value {
    let file = data().join(format!("{name}.reply.json"));
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

#[test]
fn the_model_runner_receipt_samples_keep_their_checksums() {
    let sums = std::fs::read_to_string(data().join("SHA256SUMS")).unwrap();
    let files = std::fs::read_dir(data()).unwrap().count();
    assert_eq!(sums.lines().count(), files - 1);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Whatever the receipt names, the message has left the waiting list, and is
/// never undelivered: while the turn still runs, and once it's over.
#[tokio::test]
async fn a_receipt_that_names_the_stored_message_ends_the_wait() {
    for way in ["steer", "ordered-steer", "tool-result", "turn-system"] {
        let end = sample(&format!("{way}.end.session.read"));
        let rows = end["result"]["messages"].as_array().unwrap();
        for step in ["2-delivered", "3-finished"] {
            let status = sample(&format!("{way}.{step}.session.send_status"));
            let receipt = &status["result"]["delivered"];
            assert_eq!(receipt["as"], "step", "{way}.{step}");
            assert!(
                rows.iter().any(|row| row["mid"] == receipt["ref"]),
                "{way}.{step}: {receipt}"
            );
            let f = granted_fixture(Kind::Head);
            let queued = sample(&format!("{way}.1-sent.session.send"));
            let queued = Ok(queued["result"].clone());
            f.runner.scripted.lock().unwrap().push_back(queued);
            let sent = f.sender.send(message("joins", "words")).await.unwrap();
            assert_eq!(sent["ok"], true, "{way}.{step}: {sent}");
            let listed = || f.receipts.queue().list("s", START).unwrap();
            assert_eq!(listed().unwrap().0[0]["state"], "queued", "{way}.{step}");
            let captured = &f.runner.captured;
            captured
                .lock()
                .unwrap()
                .insert("session.send_status", status);
            assert!(f.sender.nudge(sent["effectId"].as_str().unwrap()));
            eventually(|| listed().is_none()).await;
        }
    }
}
