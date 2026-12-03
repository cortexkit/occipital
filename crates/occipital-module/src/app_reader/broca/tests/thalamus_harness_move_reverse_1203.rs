//! Thalamus's samples for moving an agent's chat from Claude Code back to a
//! new OpenCode 2 session, recorded from a real Claude Code 2.1.332 to
//! OpenCode 2.4.3 round trip with synthetic messages. The reads and sends the
//! apps make are copied unchanged into
//! `tests/data/thalamus-harness-move-reverse-1203/`. Thalamus recorded each
//! read and refusal before and after the new host started; both recordings
//! are the same bytes, so one of each is kept.
//!
//! - The frozen Claude Code session still reads: its newest page and a page
//!   by position build rows, none unreadable.
//! - A send to it is refused `session_moving`, which reaches the apps as
//!   Occipital's own `session_moving` (`send_runner_moving_samples`).
//! - The new OpenCode 2 session reads, and takes a send.

use super::*;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-harness-move-reverse-1203")
}

fn read(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

/// The page's rows: each one's role and the texts of its text parts.
fn rows(name: &str, profile: broca_entries::DisplayProfile) -> Vec<(String, Vec<String>)> {
    let page = read(name);
    let entries = page["messages"].as_array().unwrap().clone();
    let rows = broca_entries::display_rows(&entries, false, profile, &[]).unwrap();
    assert_eq!(rows.len(), entries.len(), "{name}");
    rows.into_iter()
        .map(|row| {
            assert!(row.display.get("unreadable").is_none(), "{name}: {row:?}");
            for part in row.display["parts"].as_array().unwrap() {
                assert_ne!(part["type"], "unreadable", "{name}: {row:?}");
            }
            let texts = row.display["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|part| part["type"] == "text")
                .map(|part| part["text"].as_str().unwrap().to_owned())
                .collect();
            (row.display["role"].as_str().unwrap().to_owned(), texts)
        })
        .collect()
}

#[test]
fn the_reverse_move_samples_keep_their_checksums() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), 5);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[test]
fn the_frozen_claude_code_session_still_reads() {
    let newest = rows(
        "read-head-before-host-start.json",
        broca_entries::DisplayProfile::ClaudeCode,
    );
    assert_eq!(newest.len(), 22);
    // Claude Code keeps the person's merged message as two text blocks.
    assert_eq!(
        newest[0],
        (
            "user".to_owned(),
            vec!["First.".to_owned(), "SYNTHETIC-MERGED-PERSON".to_owned()]
        )
    );
    let page = rows(
        "read-page-before-host-start.json",
        broca_entries::DisplayProfile::ClaudeCode,
    );
    assert_eq!(page, newest[..2]);
}

#[test]
fn the_new_opencode_session_reads() {
    let rows = rows(
        "read-destination-page.json",
        broca_entries::DisplayProfile::OpenCode2,
    );
    assert_eq!(rows.len(), 2);
    // OpenCode 2 stores the same message as one text.
    assert_eq!(
        rows[0],
        (
            "user".to_owned(),
            vec!["First.\n\nSYNTHETIC-MERGED-PERSON".to_owned()]
        )
    );
}

#[test]
fn a_send_to_the_frozen_session_waits_for_the_move() {
    let body = read("send-before-host-start.json");
    let refusal = crate::app_reader::send::refused(
        body["code"].as_str().unwrap(),
        body["message"].as_str().unwrap(),
        body.get("detail"),
    );
    assert_eq!(refusal.code, crate::moves::SESSION_MOVING);
    assert!(refusal.detail.is_none());
}

#[test]
fn the_new_session_takes_a_send() {
    let reply: cortexkit_role_llm_runner::send::SendReply =
        serde_json::from_value(read("send-destination.json")).unwrap();
    assert_eq!(reply.state, "pending");
}
