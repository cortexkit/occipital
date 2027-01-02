//! Model Runner's `session.head` compaction facts (llm-runner §4.3): a chat
//! whose applied compaction view has a durable marker reports `first_ordinal`
//! as the first entry the model still sees, and `cut {mid, digest, written_at}`
//! as the entry just before it. Reads still start at ordinal 1, so the apps
//! keep every entry: the head's `first_ordinal` describes the model's view,
//! never where a chat's history starts.
//!
//! The samples are Model Runner's own `head-cut-v1` bodies, copied byte for
//! byte with their checksums.

use super::*;
use std::path::{Path, PathBuf};

const SAMPLES: [&str; 5] = [
    "advanced-cut.json",
    "after-cut.json",
    "before-cut.json",
    "import-without-marker.json",
    "no-view.json",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-head-cut-v1")
}

fn sample(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_head_cut_samples_keep_their_checksums() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), SAMPLES.len());
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Every head decodes, the new `cut` member included, and each states the
/// first ordinal the samples were recorded with.
#[test]
fn every_head_cut_sample_decodes() {
    for (name, first, cut) in [
        ("no-view.json", 1, false),
        ("before-cut.json", 1, false),
        ("after-cut.json", 3, true),
        ("advanced-cut.json", 5, true),
        ("import-without-marker.json", 1, false),
    ] {
        let head = &sample(name)["result"];
        assert_eq!(head["first_ordinal"], json!(first), "{name}");
        assert_eq!(head["cut"].is_object(), cut, "{name}");
        assert!(head_meta(head).is_ok(), "{name}");
    }
}

/// Model Runner's heads from 0.4.309 on, which say how far a chat is sealed.
#[test]
fn a_head_says_how_far_the_chat_is_sealed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-head-sealed-v1");
    for name in [
        "ended",
        "failed",
        "message-waiting",
        "waiting-for-the-vault",
    ] {
        let file = root.join(format!("{name}.session.head.reply.json"));
        let mut head: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let head = head["result"].as_object_mut().unwrap();
        let meta = head_meta(&json!(head)).unwrap();
        assert_eq!(meta.sealed_through, Some(0), "{name}");
        let blocked = json!({"reason": "unsupported_content", "message": "For a person."});
        head.insert("seal_blocked".into(), blocked);
        assert_eq!(
            head_meta(&json!(head)).unwrap().sealed_through,
            Some(0),
            "{name}"
        );
    }
}

/// A head stating a cut still leaves every entry readable from ordinal 1:
/// the newest page reaches the first entry with nothing older to page to,
/// and a page back from the model's first entry reads the entries before it.
#[tokio::test]
async fn a_cut_head_keeps_every_entry_readable() {
    for (name, first) in [("after-cut.json", 3), ("advanced-cut.json", 5)] {
        let served = sample(name)["result"].clone();
        let route = FakeRoute::new();
        *route.describe.lock().unwrap() = Some(describe_with(&["history_display"]));
        *route.entries.lock().unwrap() = (1..=6_i64)
            .map(|n| entry(&format!("m{n}"), Some(n as u64), 700 + n))
            .collect();
        {
            let mut extra = route.head_extra.lock().unwrap();
            extra.insert("first_ordinal".into(), served["first_ordinal"].clone());
            extra.insert("cut".into(), served["cut"].clone());
        }
        let source = BrocaSource::new(resolved(), route);
        let mids = |page: &HistoryPage| {
            page.rows
                .iter()
                .map(|row| row.mid.clone())
                .collect::<Vec<_>>()
        };
        let head = source.head().await.unwrap();
        let newest = source.newest_from(&head, 6).await.unwrap();
        assert_eq!(
            mids(&newest),
            ["m1", "m2", "m3", "m4", "m5", "m6"],
            "{name}"
        );
        assert!(!newest.older, "{name}: m1 is the first entry");
        let page_back = source.older_from(&head, first, 10).await.unwrap();
        let before: Vec<String> = (1..first).map(|ordinal| format!("m{ordinal}")).collect();
        assert_eq!(mids(&page_back), before, "{name}");
    }
}
