//! Thalamus's samples for tool calls that run on another computer (runner
//! contract `tool_routes`), recorded from its committed tree and copied
//! unchanged into `tests/data/thalamus-tool-routes-v1/`.
//!
//! Each host's `role.describe` gains the `tool_routes` group and nothing
//! else, and it still passes this reader's check. A routed call's result
//! ends with one more text part saying where it ran; Occipital reads that
//! from the stored tool result like any other text. The run's call read
//! (`run.tool_calls`) and the provider's call reply are kept only so the
//! checksums verify whole: Occipital reads neither.

use super::*;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-tool-routes-v1")
}

fn body(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap()
}

#[test]
fn the_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("45dcd5ad"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Each host's description passes this reader's check and declares
/// `tool_routes`, and the groups Occipital acts on stay declared.
#[test]
fn each_hosts_description_passes() {
    for name in [
        "role-describe-opencode2.json",
        "role-describe-claude-code.json",
        "role-describe-pi.json",
    ] {
        let describe = check_describe(&body(name))
            .unwrap_or_else(|error| panic!("{name}: check_describe refused: {error:?}"));
        assert!(describe.declares("tool_routes"), "{name}");
        assert!(describe.declares("send_promote"), "{name}");
        assert!(describe.declares("media_refs"), "{name}");
    }
}
