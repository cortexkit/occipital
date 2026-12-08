//! Thalamus's `role.describe` once it declares `retract_own_send` (a
//! submission's recorded sender may retract its own pending send) on its
//! OpenCode 2, Pi and Claude Code hosts, recorded from its serve path with
//! `implementation_version` normalized, and copied unchanged into
//! `tests/data/thalamus-describe-retract-1208/`. Occipital retracts only a
//! worker steer it sent itself and never reads this group, so each
//! description must still pass this reader's check and keep the groups it
//! does read.

use super::*;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-describe-retract-1208")
}

fn body(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap()
}

#[test]
fn the_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("229a064b"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Each host's description passes this reader's check with the new group,
/// and still declares the groups the reader acts on.
#[test]
fn each_hosts_description_passes_with_retract_own_send() {
    for (name, live_ids) in [
        ("opencode2.json", false),
        ("pi.json", true),
        ("claude-code.json", false),
    ] {
        let describe = check_describe(&body(name))
            .unwrap_or_else(|error| panic!("{name}: check_describe refused: {error:?}"));
        assert!(describe.declares("retract_own_send"), "{name}");
        for group in ["send_promote", "plan_view", "media_refs", "app_readers"] {
            assert!(describe.declares(group), "{name}: {group}");
        }
        assert_eq!(describe.declares("live_ids"), live_ids, "{name}");
    }
}
