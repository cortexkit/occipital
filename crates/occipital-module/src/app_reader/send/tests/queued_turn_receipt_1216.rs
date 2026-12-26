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

/// What the person wrote is kept only while the message waits. A module may take
/// something out of it before the chat stores it, and then nothing here may
/// still hold the words from before.
#[tokio::test(start_paused = true)]
async fn the_words_go_when_the_message_is_delivered_or_refused() {
    let f = fixture(Kind::Head);
    f.sender.send(message("queued", "words")).await.unwrap();
    let kept = || f.receipts.kept_words();
    // However long it waits.
    f.receipts
        .prune_words(START + 30 * crate::app_reader::send_store::RETENTION_MS)
        .unwrap();
    assert_eq!(kept(), ["queued"]);
    assert_eq!(f.receipts.words("s").unwrap()["queued"]["text"], "words");
    f.runner.captured.lock().unwrap().insert(
        "session.send_status",
        json!({"result": sample("after", "session.send_status.json")}),
    );
    f.now.store(START + 5_000, Ordering::SeqCst);
    eventually(|| f.receipts.queue().list("s", START).unwrap().is_none()).await;
    assert!(kept().is_empty());

    // Its turn began at once: it was never on a list.
    let began = json!({"state": "active", "run_id": "r2",
        "delivered": {"as": "turn", "ref": "r2"}});
    f.runner.scripted.lock().unwrap().push_back(Ok(began));
    f.sender.send(message("begun", "words")).await.unwrap();
    assert!(kept().is_empty());

    // Refused at once: no list ever shows it.
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(FakeRunner::refuse("pre_user_unavailable", None));
    f.sender.send(message("refused", "more")).await.unwrap_err();
    assert_eq!(kept(), ["refused"]);
    f.receipts.prune_words(START + 60 * 60 * 1000).unwrap();
    assert!(kept().is_empty());
}
