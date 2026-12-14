//! Model Runner's fallback round on `session.head` (llm-runner 0.10.29
//! `fallback`) and the round's replies, recorded from a test daemon whose
//! stand-in provider refuses. Copied byte for byte into
//! `tests/data/broca-head-fallback-v1/` with their checksums.
//!
//! - `session-head-idle.json`: a round in force, which ends when the chat has
//!   been idle until `until_ms`, with 9 replies left on the fallback model.
//! - `session-head-idle-passed.json`, `session-head-used-up.json`: rounds that
//!   ended, by the idle deadline passing and by the replies running out. The
//!   head then names no round.
//! - `session-read-display-facts.json`: the round's two replies, the first
//!   answered after the refusal (`cause: refused_here`) and the second because
//!   the round was still in force (`cause: round`).

use super::*;
use std::path::{Path, PathBuf};

const SAMPLES: [&str; 4] = [
    "session-head-idle.json",
    "session-head-idle-passed.json",
    "session-head-used-up.json",
    "session-read-display-facts.json",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-head-fallback-v1")
}

/// The round in force on Model Runner's recorded idle head, as `session.head`
/// states it.
pub(super) fn recorded_idle_round() -> Value {
    sample("session-head-idle.json")["result"]["fallback"].clone()
}

fn sample(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_head_fallback_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("2e0f397723be7f4c"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), SAMPLES.len());
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The round in force reaches the apps as `fallback`, with every member the
/// head states; an ended round leaves no `fallback` on the apps' facts.
#[test]
fn only_the_head_in_a_round_carries_fallback() {
    let round = |name: &str| {
        let head = sample(name)["result"].clone();
        let meta =
            head_meta(&without_malformed_facts(&head)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        meta.fallback.as_ref().map(fallback_value)
    };
    assert_eq!(
        round("session-head-idle.json"),
        Some(json!({
            "requested": "anthropic/claude-opus-5",
            "answered": "anthropic/claude-opus-4-8",
            "sinceMs": 1_800_000_000_000_u64,
            "until": "idle",
            "untilMs": 1_800_000_300_000_u64,
            "category": "cyber",
            "remainingReplies": 9,
        }))
    );
    assert_eq!(round("session-head-idle-passed.json"), None);
    assert_eq!(round("session-head-used-up.json"), None);
}

/// Both replies of the round name their fallback as `modelFallback`, with who
/// chose the other model, the refusal's category and why this reply was
/// answered by it; the person's messages carry none.
#[test]
fn the_rounds_replies_name_their_fallback() {
    let page: RawPage =
        serde_json::from_value(runner_result(sample("session-read-display-facts.json")).unwrap())
            .unwrap();
    let source = BrocaSource::new(resolved(), FakeRoute::new());
    let rows = source
        .rows(&page.messages, false, &page.pruned_reasoning)
        .unwrap();
    let fallbacks: Vec<Value> = rows
        .iter()
        .map(|row| row.display["modelFallback"].clone())
        .collect();
    let note = |cause: &str| {
        json!({
            "requested": "anthropic/claude-opus-5",
            "answered": "anthropic/claude-opus-4-8",
            "by": "client",
            "category": "cyber",
            "cause": cause,
        })
    };
    assert_eq!(
        fallbacks,
        [
            Value::Null,
            note("refused_here"),
            Value::Null,
            note("round")
        ]
    );
}
