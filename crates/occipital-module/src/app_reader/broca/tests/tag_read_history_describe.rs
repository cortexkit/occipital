//! Thalamus's `role.describe` on all three hosts once it lists the
//! `tag_read_history` group (runner contract 0.10.28 §9.6.1), copied unchanged
//! with its checksums into `tests/data/thalamus-tag-read-history-v1/`. Chat
//! Views never reads tags, so the new group must change nothing: each answer
//! still passes the check the reader caches it by, and still declares the
//! groups the reader relies on.

use super::*;
use std::path::{Path, PathBuf};

const HOSTS: [&str; 3] = ["opencode2", "pi", "claude-code"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-tag-read-history-v1")
}

#[test]
fn the_tag_read_history_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("5cfc51c7"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 5);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[test]
fn every_host_describe_with_tag_read_history_still_checks() {
    for host in HOSTS {
        let value: Value = serde_json::from_slice(
            &std::fs::read(root().join(format!("role-describe-{host}.json"))).unwrap(),
        )
        .unwrap();
        assert!(
            value["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!("tag_read_history")),
            "{host}"
        );
        let checked = check_describe(&value)
            .unwrap_or_else(|error| panic!("{host}: check_describe refused: {error:?}"));
        for group in ["head_sender", "history_display", "plan_view", "media_refs"] {
            assert!(checked.declares(group), "{host}: {group}");
        }
    }
}
