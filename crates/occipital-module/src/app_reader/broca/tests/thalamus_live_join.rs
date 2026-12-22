//! Third-Party Harnesses' recorded live feeds for a reader that joins in the
//! middle of a reply (`tests/data/thalamus-live-join-v1/`, copied byte for
//! byte from OpenCode 2.5.1 and Pi 1.11.0): a `display_reset`, one delta with
//! everything so far, then the rest piece by piece. A chat opened during a
//! reply must show an app every word of it, live, from the first one.

use super::ordered_samples::{host_chat, store};
use super::reply_method_samples::attached;
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;
use std::collections::BTreeMap;
use subc_protocol::FrameType;

fn sample(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-live-join-v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_live_join_recordings_keep_their_checksums() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-live-join-v1");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&sums)),
        "3a77c1d1b0396c7c44562f00695890f90e4197f79bdcfd88d9b7367d70112774"
    );
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The words an app shows, by the kind of part they belong to.
type Words = BTreeMap<String, String>;

/// Apply one display notice as an app does: a gap drops the live words, a
/// baseline replaces them, and a text frame adds to its part.
fn apply(words: &mut Words, notice: &Value) {
    let single = notice.get("frame").map(|_| notice.clone());
    let frames = notice["frames"].as_array().cloned().unwrap_or_default();
    if let Some(parts) = notice["parts"].as_array() {
        words.clear();
        for part in parts {
            words.insert(
                part["partType"].as_str().unwrap().into(),
                part["text"].as_str().unwrap().into(),
            );
        }
    }
    for sequenced in single.iter().chain(&frames) {
        let frame = &sequenced["frame"];
        match frame["kind"].as_str().unwrap() {
            "display_gap" => words.clear(),
            "display" => words
                .entry(frame["partType"].as_str().unwrap().into())
                .or_default()
                .push_str(frame["chunk"].as_str().unwrap()),
            _ => {}
        }
    }
}

/// Open the chat while the reply of `name` is being written, pass on its feed
/// frame by frame, and answer what an app shows after each of them.
async fn joined(harness: &'static str, name: &str, live_ids: bool) -> (Vec<Words>, Value) {
    let recorded = sample(name);
    let (app, route) = host_chat(harness);
    let mut groups = vec!["transcript_reads", "read_display_facts", "live_events"];
    if live_ids {
        groups.push("live_ids");
    }
    *route.describe.lock().unwrap() = Some(describe_with(&groups));
    // The reply isn't stored yet: the page ends with the person's message.
    let mut before = recorded["read"].clone();
    let stored = before["messages"].as_array_mut().unwrap().pop().unwrap();
    store(&route, &before);
    *route.run_state.lock().unwrap() =
        json!({"run_id": stored["run"]["run_id"], "state": "active"});
    let mut served = Served::new("unused", app);
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": {"session": SESSION, "harness": harness, "acceptToolFrames": true}});
    served.send(1, &watch).await;
    attached(&route, 1).await;

    let (mut words, mut shown) = (Words::new(), Vec::new());
    for frame in recorded["frames"].as_array().unwrap() {
        route.emit(frame.clone()).await;
        while let Some((ty, body)) = served.next(1, Duration::from_secs(1)).await {
            assert_eq!(ty, FrameType::StreamData, "{name}");
            apply(&mut words, &decoded(&body));
        }
        shown.push(words.clone());
    }
    served.cancel(1);
    (shown, stored)
}

fn words(parts: &[(&str, &str)]) -> Words {
    parts
        .iter()
        .map(|(kind, text)| ((*kind).into(), (*text).into()))
        .collect()
}

const REPLY: &str = "A finch sang on the gate today.";

#[tokio::test(start_paused = true)]
async fn a_chat_opened_during_a_reply_shows_it_from_its_first_word() {
    for (harness, name, live_ids) in [
        ("opencode2", "opencode2-text.json", false),
        ("pi", "pi-live-ids.json", true),
    ] {
        let (shown, stored) = joined(harness, name, live_ids).await;
        assert!(stored.to_string().contains(REPLY), "{name}");
        // From the first words on, every state is a beginning of the reply.
        let first = shown.iter().position(|words| !words.is_empty()).unwrap();
        assert_eq!(
            shown[first],
            words(&[("text", "A finch sang on")]),
            "{name}"
        );
        for state in &shown[first..] {
            assert!(REPLY.starts_with(&state["text"]), "{name}: {state:?}");
        }
        assert_eq!(shown.last().unwrap(), &words(&[("text", REPLY)]), "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_chat_opened_during_the_thinking_shows_that_whole_too() {
    let (shown, _) = joined("opencode2", "opencode2-reasoning.json", false).await;
    assert!(shown.contains(&words(&[("reasoning", "Think of")])));
    assert_eq!(
        shown.last().unwrap(),
        &words(&[("reasoning", "Think of a bird."), ("text", REPLY)])
    );
}

/// Pi's words have no lasting id until it stores the reply, so a reader that
/// doesn't ask for them gets the whole text at once, when it is stored.
#[tokio::test(start_paused = true)]
async fn without_live_ids_a_pi_reply_comes_whole() {
    let (shown, _) = joined("pi", "pi-default.json", false).await;
    assert_eq!(shown.last().unwrap(), &words(&[("text", REPLY)]));
}

/// The same however the feed and the watch interleave: any number of frames
/// before the app gets its first notice, and a second watch opened at any
/// point of the reply.
#[tokio::test(start_paused = true)]
async fn the_first_words_dont_depend_on_when_a_watch_opens() {
    let recorded = sample("opencode2-text.json");
    let frames = recorded["frames"].as_array().unwrap();
    // The last frame says that the reply is stored, which ends its live words.
    let live = &frames[..frames.len() - 1];
    for early in 0..=live.len() {
        let (app, route) = host_chat("opencode2");
        *route.describe.lock().unwrap() = Some(describe_with(&[
            "transcript_reads",
            "read_display_facts",
            "live_events",
        ]));
        let mut before = recorded["read"].clone();
        before["messages"].as_array_mut().unwrap().pop();
        store(&route, &before);
        *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
        let mut served = Served::new("unused", app);
        let watch = json!({"method": super::super::super::DISPLAY_WATCH,
            "params": {"session": SESSION, "harness": "opencode2", "acceptToolFrames": true}});
        served.send(1, &watch).await;
        attached(&route, 1).await;
        for frame in &live[..early] {
            route.emit(frame.clone()).await;
        }
        served.send(2, &watch).await;
        let mut words = [Words::new(), Words::new()];
        for rest in std::iter::once(None).chain(live[early..].iter().map(Some)) {
            if let Some(frame) = rest {
                route.emit(frame.clone()).await;
            }
            for (corr, ty, body) in served.drain(Duration::from_secs(1)).await {
                assert_eq!(ty, FrameType::StreamData);
                apply(&mut words[corr as usize - 1], &decoded(&body));
            }
            for shown in &words {
                let text = shown.get("text").map_or("", String::as_str);
                assert!(REPLY.starts_with(text), "{early}: {text:?}");
            }
        }
        let whole = self::words(&[("text", REPLY)]);
        assert_eq!(words, [whole.clone(), whole], "{early}");
        served.cancel(1);
        served.cancel(2);
    }
}
