//! Model Runner's receipt for a send that starts its own run on an idle chat
//! (runner contract 0.10.40 §9), copied unchanged into
//! `tests/data/broca-immediate-turn-receipt-v1/`: a plain send, an
//! `interrupt` and an ordered `idle_start`, each answered `delivered: {as:
//! "turn"}` on its first reply, on `session.send_status` and on exact retries
//! while its run is active, after it finished, and after the runner
//! restarted.

use super::*;

const FORMS: [&str; 3] = ["plain", "interrupt", "idle-start"];

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-immediate-turn-receipt-v1")
}

fn sample(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
    body["result"].clone()
}

#[test]
fn the_immediate_turn_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("976cce7b"));
    let sums = String::from_utf8(sums).unwrap();
    // Seven answers for each of the three forms.
    assert_eq!(sums.lines().count(), 21);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Every answer, first, status or retry, at every stage, reads as delivered:
/// a resend of a held send or a follower asking after one settles it, and a
/// finished run never reads as the send's run ending without it.
#[test]
fn every_immediate_answer_reads_delivered() {
    for form in FORMS {
        for name in [
            "initial.session.send",
            "active.session.send",
            "active.session.send_status",
            "finished.session.send",
            "finished.session.send_status",
            "restarted.session.send",
            "restarted.session.send_status",
        ] {
            let file = format!("{form}.{name}.json");
            assert_eq!(head_fate(Ok(&sample(&file))), Fate::Delivered, "{file}");
        }
    }
}

/// Through the real send path: the first answer names its turn, so the app
/// gets its receipt and the send is never listed as waiting.
#[tokio::test(start_paused = true)]
async fn an_immediate_send_is_answered_and_never_listed() {
    for (form, mode) in [
        ("plain", "queue"),
        ("interrupt", "interrupt"),
        ("idle-start", "steer"),
    ] {
        let f = granted_fixture(Kind::Head);
        f.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Ok(sample(&format!("{form}.initial.session.send.json"))));
        let mut request = message("t1", "words");
        request["mode"] = json!(mode);
        let receipt = f.sender.send(request).await.unwrap();
        assert_eq!(receipt["ok"], true, "{form}: {receipt}");
        tokio::time::sleep(FOLLOW_INTERVAL * 3).await;
        assert!(
            f.receipts
                .queue()
                .list("s", START)
                .unwrap()
                .is_none_or(|(entries, _)| entries.as_array().is_none_or(Vec::is_empty)),
            "{form}"
        );
    }
}
