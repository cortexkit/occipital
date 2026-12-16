//! Model Runner's receipt for a plain queued send that started its own run
//! (runner contract §9), copied unchanged into
//! `tests/data/broca-queued-turn-receipt-v1/`. `before/` is the answer before
//! Model Runner's fix: the send's run finished, but no reply says it was
//! delivered. `after/` names the run that took it (`delivered.as: "turn"`).
//! `immediate/` is a first send that started its run at once. Chat Views
//! follows only a send accepted as `pending`, so it never asks about that one.
//! `send.status.json` answers prefrontal's method, which Chat Views doesn't
//! read.

use super::*;

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-queued-turn-receipt-v1")
}

fn sample(case: &str, name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(data().join(case).join(name)).unwrap()).unwrap();
    body["result"].clone()
}

#[test]
fn the_queued_turn_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("a780cb5b"));
    let sums = String::from_utf8(sums).unwrap();
    // Three answers in each of the three cases.
    assert_eq!(sums.lines().count(), 9);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// With the receipt, the follower settles the send as delivered from either
/// its status or a repeat of the send. Without it, the run's end reads as the
/// send's run ending without it, so the send would be listed unsent.
#[test]
fn a_queued_send_that_started_its_own_run_reads_delivered() {
    for name in ["session.send_status.json", "resend.json"] {
        assert_eq!(
            head_fate(Ok(&sample("after", name))),
            Fate::Delivered,
            "{name}"
        );
        assert_eq!(
            head_fate(Ok(&sample("before", name))),
            Fate::Unsent("completed".into()),
            "{name}"
        );
    }
}

/// Through the real follower: a held send whose status names its turn leaves
/// the waiting list.
#[tokio::test(start_paused = true)]
async fn the_follower_drops_a_send_its_turn_delivered() {
    let f = fixture(Kind::Head);
    f.runner.captured.lock().unwrap().insert(
        "session.send_status",
        json!({"result": sample("after", "session.send_status.json")}),
    );
    f.sender.send(message("queued", "words")).await.unwrap();
    let list = || f.receipts.queue().list("s", START).unwrap();
    let count = |entries: &Value| entries.as_array().map_or(0, Vec::len);
    assert!(list().is_some_and(|(entries, _)| count(&entries) == 1));
    f.now.store(START + 5_000, Ordering::SeqCst);
    eventually(|| list().is_none_or(|(entries, _)| count(&entries) == 0)).await;
}
