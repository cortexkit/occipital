//! Live words when a plan applied in the middle of a run changes the run's
//! rich UI stamp: the runner sends `rich_ui_changed` (llm-runner 0.10.17) as a
//! control event between two steps, and the later step's words carry the new
//! stamp. The recordings in `mid_run_rich_ui_v1/` are copied unchanged, each
//! with its runner's checksum file: Model Runner's frames from its serve loop
//! (`broca/`) and Thalamus's from OpenCode 2.4.6 (`thalamus/`). In both, step 1
//! runs under the stamp `aaaa…` and step 2 under `bbbb…`.

use super::test_support::FakeSession;
use serde_json::{json, Value};
use sha2::Digest;

fn digest(letter: char) -> String {
    letter.to_string().repeat(64)
}

/// Each file a checksum file names is the runner's bytes.
fn check_sums(sums: &str, files: &[(&str, &[u8])]) {
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let Some((_, bytes)) = files.iter().find(|(file, _)| *file == name) else {
            continue;
        };
        assert_eq!(
            format!("{:x}", sha2::Sha256::digest(bytes)),
            expected,
            "{name}"
        );
    }
}

/// Each display frame's message, words and stamp digest, in order.
fn words(session: &FakeSession) -> Vec<(String, String, String)> {
    let read = serde_json::to_value(session.projection.display_read(Some(0))).unwrap();
    read["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sequenced| &sequenced["frame"])
        .filter(|frame| frame["kind"] == "display")
        .map(|frame| {
            (
                frame["messageID"].as_str().unwrap_or_default().to_owned(),
                frame["chunk"].as_str().unwrap_or_default().to_owned(),
                frame["richUi"]["catalogDigest"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect()
}

/// Model Runner's 23 frames, fed one at a time: the change arrives as a
/// control frame with its record's cursor, and resets nothing, so step 1's
/// words keep `aaaa…` and step 2's carry `bbbb…`.
#[test]
fn model_runners_stamp_change_stamps_the_next_steps_words() {
    let frames = include_str!("mid_run_rich_ui_v1/broca/session.subscribe.frames.jsonl");
    check_sums(
        include_str!("mid_run_rich_ui_v1/broca/SHA256SUMS"),
        &[("session.subscribe.frames.jsonl", frames.as_bytes())],
    );
    let session = FakeSession::new("ses", 64);
    let mut gaps_after_change = None;
    for line in frames.lines() {
        let frame: Value = serde_json::from_str(line).unwrap();
        let change = frame["event"]["type"] == "rich_ui_changed";
        if change {
            assert_eq!(frame["kind"], "control", "{frame}");
            assert!(frame["cursor"].is_object(), "{frame}");
        }
        session.ingest(frame);
        session.flush();
        if change {
            gaps_after_change = Some(gaps(&session));
        }
    }
    assert_eq!(
        words(&session),
        [
            (
                "g19998317712ff8ef.8".to_owned(),
                "I’ll inspect the report first.".to_owned(),
                digest('a')
            ),
            (
                "g19998317712ff8ef.21".to_owned(),
                "The report is ready under the new rubric.".to_owned(),
                digest('b')
            ),
        ]
    );
    // The two gaps are the recording's own `display_reset` frames, both
    // before the change; the change adds none.
    assert_eq!(gaps_after_change, Some(2));
}

/// The number of display gaps the projection has served so far.
fn gaps(session: &FakeSession) -> usize {
    let read = serde_json::to_value(session.projection.display_read(Some(0))).unwrap();
    read["frames"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|sequenced| sequenced["frame"]["kind"] == "display_gap")
        .count()
}

/// Thalamus's `rich_ui_changed` frame between two steps of a run started
/// under `head_before`'s stamp: the later words carry the frame's stamp, which
/// is also `head_after`'s.
#[test]
fn thalamus_stamp_change_stamps_the_next_steps_words() {
    let capture = include_str!("mid_run_rich_ui_v1/thalamus/capture.json");
    check_sums(
        include_str!("mid_run_rich_ui_v1/thalamus/SHA256SUMS"),
        &[("capture.json", capture.as_bytes())],
    );
    let capture: Value = serde_json::from_str(capture).unwrap();
    let change = capture["live_frame"].clone();
    assert_eq!(change["kind"], "control");
    assert_eq!(
        change["event"]["rich_ui"],
        capture["head_after"]["last_run_rich_ui"]
    );
    let session = FakeSession::new("ses", 64);
    let started = capture["head_before"]["last_run_rich_ui"].clone();
    for frame in [
        json!({"kind":"control", "event":{"type":"run_started", "run_id":"r1", "rich_ui":started}}),
        json!({"kind":"control", "event":{"type":"message_started", "mid":"m1"}}),
        json!({"kind":"display", "event":{"type":"text_delta", "mid":"m1", "delta":"step 1"}}),
        json!({"kind":"control", "event":{"type":"message_finished", "mid":"m1"}}),
        change,
        json!({"kind":"control", "event":{"type":"message_started", "mid":"m2"}}),
        json!({"kind":"display", "event":{"type":"text_delta", "mid":"m2", "delta":"step 2"}}),
    ] {
        session.ingest(frame);
        session.flush();
    }
    assert_eq!(
        words(&session),
        [
            ("m1".to_owned(), "step 1".to_owned(), digest('a')),
            ("m2".to_owned(), "step 2".to_owned(), digest('b')),
        ]
    );
    assert_eq!(gaps(&session), 0);
}
