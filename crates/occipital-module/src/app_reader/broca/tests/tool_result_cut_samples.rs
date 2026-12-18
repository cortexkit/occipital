//! Model Runner's tool results cut at intake (llm-runner 0.10.39,
//! `tests/data/broca-tool-result-cut-v1/`, copied unchanged): raw
//! `session.read` replies for one oversized result, cut (`cut-on`) and
//! discarded as today (`cut-off`). A cut result keeps its stored `output`
//! envelope plain, with the runner's notice as the last line of its text, and
//! records `cut` beside it in the `tool_result` part. Chat Views reads both
//! through its real row builder, and the call's output is the text the model
//! was given. The replies are the sample set `phone-reader-tool-result-cut-v1`.

use super::ordered_samples::store;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-tool-result-cut-v1";
const NOTICE: &str = "[The runner cut this result: 1 more lines (65537 bytes) were left out.]";

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-tool-result-cut-v1")
}

fn read(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_cut_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("6e89be33"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The recorded call's tool part in `reply`.
fn call(reply: &[u8]) -> Value {
    let page = decoded(reply);
    let rows = page["result"]["messages"].as_array().unwrap().clone();
    assert!(
        rows.iter().all(|row| row["parts"]
            .as_array()
            .is_some_and(|parts| parts.iter().all(|part| part["type"] != "unreadable"))),
        "{page}"
    );
    rows.iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .find(|part| part["type"] == "tool" && part["callId"] == "cut-fixture")
        .unwrap_or_else(|| panic!("no call: {page}"))
}

/// Serve `name`'s chat: its newest page, and an exact read of the message
/// holding the call (ordinal 2), as `first` and `first + 1`. Returns the
/// call's part from each.
async fn serve(served: &mut Served, name: &str, first: u64, label: &str) -> (Value, Value) {
    let recorded = read(name);
    let (app, route) = chat_of(recorded["messages"].as_array().unwrap().clone(), false);
    store(&route, &recorded);
    served.serve_with(app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}});
    let reply = served.read(first, &page).await;
    let on_page = call(&reply);
    served.keep(&format!("{first:02}-{label}-page"), &page, reply);
    let exact = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "messageOrdinal": 2}});
    let reply = served.read(first + 1, &exact).await;
    let exactly = call(&reply);
    served.keep(&format!("{:02}-{label}-exact", first + 1), &exact, reply);
    (on_page, exactly)
}

/// A cut result reads as a call that succeeded, its output the text the
/// model was given, ending with the runner's notice; the `cut` beside the
/// envelope breaks nothing. Today's discarded result still reads as a failed
/// call carrying the runner's error.
#[tokio::test]
async fn cut_and_discarded_results_read_as_the_model_saw_them() {
    let (app, _) = chat_of(Vec::new(), false);
    let mut served = Served::new(SET, app);

    let (page, exact) = serve(&mut served, "cut-on.entries.json", 1, "cut-on").await;
    for part in [&page, &exact] {
        assert_ne!(part["isError"], true, "{part}");
    }
    let content = exact["content"]
        .as_str()
        .unwrap_or_else(|| panic!("{exact}"));
    assert!(
        content.ends_with(NOTICE),
        "{}",
        &content[content.len().saturating_sub(200)..]
    );

    let (page, exact) = serve(&mut served, "cut-off.entries.json", 3, "cut-off").await;
    for part in [&page, &exact] {
        assert_eq!(part["isError"], true, "{part}");
    }
    let content = exact["content"]
        .as_str()
        .unwrap_or_else(|| panic!("{exact}"));
    assert!(content.contains("tool_result_too_large"), "{content}");

    served.check();
}
