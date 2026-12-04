//! Thalamus's running-call frames (`tests/data/thalamus-running-call-frames-1204/`,
//! copied unchanged from its recording on OpenCode 2 and Pi). A running
//! call's frame shows its input only when the runner's `tool_started` names
//! the call's `schema_pin`. For OpenCode 2 that event is the only live source,
//! since Thalamus stores the step only once its reply finishes. Before the
//! fix, an OpenCode 2 `tool_started` sent to a subscriber already attached
//! could leave before the call's dispatch, with no pin, so the app showed the
//! call with no command until it ended; a later attach replayed it with the
//! pin. In `after/`, Thalamus holds the event until the call is dispatched,
//! and every frame carries the pin and the input. Pi already did.

use super::*;
use occipital_app_reader::display::ToolFrame;
use occipital_app_reader::display_events::DisplayInput;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-running-call-frames-1204")
}

fn frame(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn the_running_call_frames_keep_their_checksums() {
    for (folder, sha) in [
        (
            "",
            "e8d621a5d2ea74e089c5c465a6946d7cb8ab94bf26d4b33d4e2feafd2ef692cd",
        ),
        (
            "after",
            "47f86135c0be3cd8aa07bf04647a9336188e4ad8b4bf92034b31bea39740c0fb",
        ),
    ] {
        let sums = std::fs::read(root().join(folder).join("SHA256SUMS")).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&sums)), sha, "{folder}");
        let sums = String::from_utf8(sums).unwrap();
        assert_eq!(sums.lines().count(), 3, "{folder}");
        for line in sums.lines() {
            let (expected, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(root().join(folder).join(name)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        }
    }
}

/// The running frame an app gets for the call a recorded frame starts.
fn running(name: &str) -> ToolFrame {
    let event = normalize(frame(name)).unwrap_or_else(|| panic!("{name} carries no event"));
    match display_events::map(&event) {
        Some(DisplayInput::ToolStarted(start)) => ToolFrame::running("s", start),
        other => panic!("{name} is not a call's start: {other:?}"),
    }
}

#[test]
fn every_running_frame_after_the_fix_shows_its_input() {
    for name in [
        "after/opencode2-live.json",
        "after/opencode2-replay.json",
        "after/pi-live.json",
        "opencode2-replay.json",
        "pi-live.json",
    ] {
        let frame = running(name);
        assert_eq!(frame.tool, "bash", "{name}");
        assert!(frame.schema_pin.is_some(), "{name}");
        assert_eq!(
            frame.input.as_ref().unwrap()["command"],
            "printf PROBE_TOOL",
            "{name}"
        );
    }
}

#[test]
fn the_live_open_code_frame_before_the_fix_had_no_input() {
    let frame = running("opencode2-live.json");
    assert_eq!((frame.schema_pin, frame.input), (None, None));
}
