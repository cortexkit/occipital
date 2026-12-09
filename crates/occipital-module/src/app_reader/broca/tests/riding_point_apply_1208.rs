//! Model Runner's samples for llm-runner 0.10.16 (`tests/data/broca-riding-point-apply-v1/`,
//! copied unchanged). A change to a session's plan (its prompt or tools) waits
//! until applying it costs no cached history anyway: a "riding point" (§10.2),
//! such as a run starting after the provider's cache has expired, or on a
//! different model family. Model Runner no longer forces the change in after
//! six hours, nor when the change can't be announced to the model as a note.
//! Reply shapes are unchanged: the samples are one session's `session.head`,
//! `run.status` and `session.baseline` before and after each case. This reader
//! reads `session.head` and a run's `error` from `run.status`, never
//! `session.baseline`, so each head must still decode and no run's error may
//! move.

use super::*;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-riding-point-apply-v1")
}

fn body(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap()
}

#[test]
fn the_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("686f9406b4bf94c3"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Every head, before and after, decodes as this reader reads it, and no
/// run's error moves.
#[test]
fn heads_decode_and_run_errors_stay() {
    for case in ["ttl-lapse", "six-hours", "no-note-form"] {
        for side in ["before", "after"] {
            let name = format!("{case}.{side}.session.head.json");
            let head = body(&name);
            let head = head.get("result").unwrap_or(&head);
            super::super::head_meta(head).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        }
        let error = |side: &str| {
            let status = body(&format!("{case}.{side}.run.status.json"));
            status.get("result").unwrap_or(&status)["error"].clone()
        };
        assert_eq!(error("before"), error("after"), "{case}");
    }
}
