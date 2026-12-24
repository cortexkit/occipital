//! Runners' recorded live frames that say nothing an app draws, or that no
//! other test plays: the chat list takes each of them and goes on following.

use super::*;
use std::path::{Path, PathBuf};

fn recorded(name: &str) -> Value {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

/// The frame of a file that holds a frame, or only its event.
fn frame(name: &str) -> Value {
    let recorded = recorded(name);
    match recorded.get("kind") {
        Some(_) => recorded,
        None => json!({"kind": "control", "event": recorded}),
    }
}

/// `tool_changed`, on every runner that sends it, changes what later calls of
/// a tool are drawn with, and nothing of what is on the screen.
#[test]
fn a_changed_tool_leaves_the_list_as_it_is() {
    for name in [
        "broca-tool-changed-1121/tool_changed.frame.json",
        "runner-tool-versions-v1/opencode2/tool-changed.json",
        "runner-tool-versions-v1/pi/tool-changed.json",
        "runner-tool-versions-v1/claude-code/tool-changed.json",
        "runner-tool-versions-v1-cc2/claude-code/tool-changed.json",
    ] {
        let changed = frame(name);
        assert_eq!(changed["event"]["type"], "tool_changed", "{name}");
        let words = [
            json!({"kind": "display", "event": {"type": "block_started", "mid": "m1",
                "order": 0, "kind": "text"}}),
            json!({"kind": "display", "event": {"type": "text_delta", "mid": "m1",
                "order": 0, "delta": "Still here."}}),
        ];
        let mut live = Live::default();
        let before = drawn(&played(&mut live, &words));
        assert_eq!(before, ["m1 passage Still here."]);
        assert_ne!(take(&mut live, &changed), Next::Follow, "{name}");
        assert_eq!(
            json!(live.entries())[0]["content"]["text"],
            "Still here.",
            "{name}"
        );
    }
}

/// Model Runner's control events of a whole turn, sent without a reset among
/// them, and Antigravity's feed, whose blocks aren't ordered.
#[test]
fn whole_recorded_turns_are_followed() {
    let folder = "broca-control-no-reset-1116/after";
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(folder);
    let mut names: Vec<String> = std::fs::read_dir(path)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names.len(), 15);
    let turn: Vec<Value> = names
        .iter()
        .map(|name| frame(&format!("{folder}/{name}")))
        .collect();
    stays_open(folder, &turn);
    let plain = "thalamus-antigravity-plain-feed-v1.1/plain-subscribe.reply.json";
    stays_open(plain, recorded(plain).as_array().unwrap());
}
