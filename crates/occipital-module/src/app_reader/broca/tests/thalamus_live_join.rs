//! Third-Party Harnesses' recorded live feeds for a reader that joins in the
//! middle of a reply (`tests/data/thalamus-live-join-v1/`, copied byte for
//! byte from OpenCode 2.5.1 and Pi 1.11.0): a `display_reset`, one delta with
//! everything so far, then the rest piece by piece. A chat opened during a
//! reply must show an app every word of it, live, from the first one.

use super::*;
use std::collections::BTreeMap;

fn sample(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-live-join-v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_live_join_recordings_keep_their_checksums() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-live-join-v1");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&sums)),
        "3a77c1d1b0396c7c44562f00695890f90e4197f79bdcfd88d9b7367d70112774"
    );
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The words an app shows after each frame of the recorded reply `name`, by the
/// kind of entry, and the reply as it is stored.
fn joined(name: &str) -> (Vec<BTreeMap<String, String>>, Value) {
    let recorded = sample(name);
    let stored = recorded["read"]["messages"].as_array().unwrap().last();
    let mut live = Live::default();
    let shown = recorded["frames"].as_array().unwrap().iter().map(|frame| {
        live.take(frame, 0);
        let entries = live.entries().into_iter();
        let words = entries.map(|entry| {
            let entry = json!(entry);
            let of = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            (of(&entry["kind"]), of(&entry["content"]["text"]))
        });
        words.collect()
    });
    (shown.collect(), stored.unwrap().clone())
}

fn words(parts: &[(&str, &str)]) -> BTreeMap<String, String> {
    parts
        .iter()
        .map(|(kind, text)| ((*kind).into(), (*text).into()))
        .collect()
}

const REPLY: &str = "A finch sang on the gate today.";

#[test]
fn a_chat_opened_during_a_reply_shows_it_from_its_first_word() {
    for name in ["opencode2-text.json", "pi-live-ids.json"] {
        let (shown, stored) = joined(name);
        assert!(stored.to_string().contains(REPLY), "{name}");
        // From the first words on, every state is a beginning of the reply.
        let first = shown.iter().position(|words| !words.is_empty()).unwrap();
        assert_eq!(
            shown[first],
            words(&[("passage", "A finch sang on")]),
            "{name}"
        );
        for state in &shown[first..] {
            assert!(REPLY.starts_with(&state["passage"]), "{name}: {state:?}");
        }
        assert_eq!(
            shown.last().unwrap(),
            &words(&[("passage", REPLY)]),
            "{name}"
        );
    }
}

#[test]
fn a_chat_opened_during_the_thinking_shows_that_whole_too() {
    let (shown, _) = joined("opencode2-reasoning.json");
    assert!(shown.contains(&words(&[("thinking", "Think of")])));
    assert_eq!(
        shown.last().unwrap(),
        &words(&[("passage", REPLY), ("thinking", "Think of a bird.")])
    );
}

/// Pi's words have no lasting id until it stores the reply, so a reader that
/// doesn't ask for them gets the whole text at once, when it is stored.
#[test]
fn without_live_ids_a_pi_reply_comes_whole() {
    let (shown, _) = joined("pi-default.json");
    assert_eq!(shown.last().unwrap(), &words(&[("passage", REPLY)]));
}
