//! Model Runner's tool results cut at intake, re-recorded for llm-runner
//! 0.10.43 (`tests/data/broca-tool-result-cut-v2/`, copied unchanged): raw
//! `session.read` replies for v1's case (`cut-on`, kept text that already ends
//! a line, so the note follows it directly) and a new one (`cut-line`, a single
//! long line, so the note starts a line of its own after an added `\n`). The
//! note's counts are singular where they count one. Chat Views reads both
//! through its real row builder, and each call's output is the text the model
//! was given. The replies are the sample set `phone-reader-tool-result-cut-v2`.

use super::ordered_samples::store;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-tool-result-cut-v2";

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-tool-result-cut-v2")
}

fn read(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_cut_v2_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("138a691d"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 7);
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
        .find(|part| part["type"] == "tool")
        .unwrap_or_else(|| panic!("no call: {page}"))
}

/// Serve `name`'s chat: its newest page, and an exact read of the message
/// holding the call (ordinal 2), as `first` and `first + 1`. Returns the
/// call's part from the exact read.
async fn serve(served: &mut Served, name: &str, first: u64, label: &str) -> Value {
    let recorded = read(name);
    let (app, route) = chat_of(recorded["messages"].as_array().unwrap().clone(), false);
    store(&route, &recorded);
    served.serve_with(app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}});
    let reply = served.read(first, &page).await;
    assert_ne!(call(&reply)["isError"], true);
    served.keep(&format!("{first:02}-{label}-page"), &page, reply);
    let exact = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "messageOrdinal": 2}});
    let reply = served.read(first + 1, &exact).await;
    let exactly = call(&reply);
    served.keep(&format!("{:02}-{label}-exact", first + 1), &exact, reply);
    exactly
}

/// Each cut result reads as a call that succeeded, its output the text the
/// model was given: when the kept text ends a line the note follows it, and
/// when it doesn't the note starts a line of its own.
#[tokio::test]
async fn cut_results_end_with_the_note_on_its_own_line() {
    let (app, _) = chat_of(Vec::new(), false);
    let mut served = Served::new(SET, app);
    for (at, case, tail) in [
        (
            1,
            "cut-on",
            "\n\n[The runner cut this result: 1 more line (65537 bytes) was left out.]",
        ),
        (
            3,
            "cut-line",
            "x\n[The runner cut this result: 0 more lines (1 byte) were left out.]",
        ),
    ] {
        let part = serve(&mut served, &format!("{case}.entries.json"), at, case).await;
        assert_ne!(part["isError"], true, "{case}: {part}");
        let content = part["content"]
            .as_str()
            .unwrap_or_else(|| panic!("{case}: {part}"));
        assert!(
            content.ends_with(tail),
            "{case}: {:?}",
            &content[content.len().saturating_sub(120)..]
        );
    }
    served.check();
}
