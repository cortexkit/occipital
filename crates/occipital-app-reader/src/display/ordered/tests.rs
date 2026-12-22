//! The ordered feed, driven through the projection as the display hub drives
//! it: every block shows at its announced place, content carries its order,
//! and a message the runner didn't order shows nothing live.

use crate::display_events::test_support::FakeSession;
use serde_json::{json, Value};

const NOW: u64 = 1_793_500_100_000;

fn display(event: Value) -> Value {
    json!({"kind":"display", "event":event})
}

fn control(event: Value) -> Value {
    json!({"kind":"control", "event":event})
}

fn block(mid: &str, order: u32, kind: &str) -> Value {
    display(json!({"type":"block_started", "mid":mid, "order":order, "kind":kind}))
}

fn call_block(mid: &str, order: u32, call: &str, name: Option<&str>) -> Value {
    let mut event = json!({"type":"block_started", "mid":mid, "order":order, "kind":"tool_call",
        "tool_call_id":call});
    if let Some(name) = name {
        event["name"] = json!(name);
    }
    display(event)
}

fn text(mid: &str, order: Option<u32>, words: &str) -> Value {
    let mut event = json!({"type":"text_delta", "mid":mid, "delta":words});
    if let Some(order) = order {
        event["order"] = json!(order);
    }
    display(event)
}

fn reasoning(mid: &str, order: u32, words: &str) -> Value {
    display(json!({"type":"reasoning_delta", "mid":mid, "delta":words, "order":order}))
}

fn say_chunk(mid: &str, order: u32, call: &str, first: bool, delta: &str) -> Value {
    let mut event = json!({"type":"tool_input_delta", "tool_call_id":call, "delta":delta,
        "mid":mid, "order":order});
    if first {
        event["tool_name"] = json!("say");
    }
    display(event)
}

fn started(mid: &str, call: &str, tool: &str, order: Option<u32>) -> Value {
    let mut event = json!({"type":"tool_started", "mid":mid, "tool_call_id":call,
        "name":tool, "arguments":"{}", "started_at":1_793_500_001_000_u64});
    if let Some(order) = order {
        event["order"] = json!(order);
    }
    control(event)
}

fn finished(call: &str, outcome: &str) -> Value {
    control(
        json!({"type":"tool_finished", "tool_call_id":call, "outcome":outcome,
        "output_bytes":4, "finished_at":1_793_500_002_000_u64}),
    )
}

fn stored(mid: &str) -> Value {
    control(json!({"type":"message_finished", "mid":mid}))
}

fn chat() -> FakeSession {
    let mut session = FakeSession::new("ses", 256);
    session.message_tool = Some("say");
    session.ingest(control(json!({"type":"run_started", "run_id":"r1"})));
    session
}

fn run(session: &FakeSession, events: &[Value]) {
    for event in events {
        session.ingest(event.clone());
    }
    session.flush();
}

fn read(session: &FakeSession, since: Option<u64>, ordered: bool) -> Value {
    let mut params = json!({"session": session.session, "acceptToolFrames": true,
        "acceptMessageFrames": true});
    if ordered {
        params["acceptOrderedFrames"] = json!(true);
    }
    if let Some(since) = since {
        params["sinceSeq"] = json!(since);
        params["sinceRing"] = json!(session.projection.ring());
    }
    let request = crate::display::DisplayReadRequest::parse(&params).unwrap();
    serde_json::to_value(request.read_at(Some(&session.projection), NOW)).unwrap()
}

/// What the ordered feed shows, in arrival order: one line per frame.
fn feed(session: &FakeSession) -> Vec<String> {
    let read = read(session, Some(0), true);
    read.get("frames")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            let order = frame
                .get("order")
                .map_or("-".to_owned(), |order| order.to_string());
            match frame["kind"].as_str().unwrap() {
                "block" => format!("block {order} {}", frame["blockKind"].as_str().unwrap()),
                "display" => format!(
                    "{} {order} {}",
                    frame["partType"].as_str().unwrap(),
                    frame["chunk"].as_str().unwrap()
                ),
                "tool" => format!(
                    "tool {order} {} {}",
                    frame["callId"].as_str().unwrap(),
                    frame["phase"].as_str().unwrap()
                ),
                "message" => format!(
                    "state {order} {}",
                    if frame["withdrawn"] == true {
                        "withdrawn"
                    } else {
                        "frozen"
                    }
                ),
                other => other.to_owned(),
            }
        })
        .collect()
}

/// A `say` whose arguments came whole when its call started, with no pieces
/// (OpenCode 2): its text fills its announced block then, and a baseline
/// carries it with its call key, while the step's next call still runs.
#[test]
fn a_say_sent_whole_fills_its_block_when_its_call_starts() {
    let session = chat();
    let mut start = started("m1", "s1", "say", Some(0));
    start["event"]["arguments"] = json!(r#"{"text":"Starting now."}"#);
    start["event"]["call_key"] = json!("ck_s1");
    run(
        &session,
        &[
            call_block("m1", 0, "s1", Some("say")),
            call_block("m1", 1, "c1", Some("bash")),
            start,
            finished("s1", "ok"),
            started("m1", "c1", "bash", Some(1)),
        ],
    );
    assert_eq!(
        feed(&session),
        [
            "block 0 message",
            "block 1 tool",
            "message 0 Starting now.",
            "tool 1 c1 running",
        ]
    );
    let baseline = read(&session, None, true);
    assert_eq!(baseline["blocks"][0]["text"], "Starting now.", "{baseline}");
    assert_eq!(baseline["blocks"][0]["callKey"], "ck_s1", "{baseline}");
}

/// A model may use a call id again in its next message (Gemini's start over
/// in each reply): that's another call. A later `say` sent whole under a used
/// id shows its text, and a later call isn't placed or shown by the earlier
/// one's: it waits for its own message's announcement.
#[test]
fn a_call_id_used_again_in_a_later_message_is_another_call() {
    let session = chat();
    let say = |mid: &str, text: &str| {
        let mut start = started(mid, "call_1", "say", Some(0));
        start["event"]["arguments"] = json!(json!({"text": text}).to_string());
        start
    };
    run(
        &session,
        &[
            call_block("m1", 0, "call_1", Some("say")),
            stored("m1"),
            say("m1", "First."),
            finished("call_1", "ok"),
            call_block("m2", 0, "call_1", Some("say")),
            say("m2", "Second."),
            finished("call_1", "ok"),
            stored("m2"),
            started("m3", "call_1", "bash", None),
        ],
    );
    assert_eq!(
        feed(&session),
        ["block 0 message", "block 0 message", "message 0 Second."]
    );
    // The plain feed shows both messages, each once, and the later call.
    let plain = read(&session, Some(0), false);
    let shown: Vec<(&str, &str)> = plain["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sequenced| &sequenced["frame"])
        .filter(|frame| frame["callId"] == "call_1")
        .map(|frame| {
            (
                frame["messageID"].as_str().unwrap(),
                frame["chunk"]
                    .as_str()
                    .unwrap_or_else(|| frame["phase"].as_str().unwrap()),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [("m1", "First."), ("m2", "Second."), ("m3", "running")]
    );
    // Its message is announced: the call goes out at its own place.
    run(&session, &[call_block("m3", 0, "call_1", Some("bash"))]);
    assert_eq!(
        feed(&session)[3..],
        ["block 0 tool", "tool 0 call_1 running"]
    );
}

/// A `say` whose text streamed as pieces gets its call key when its call
/// goes to its tool; its block on a baseline names the key from then on.
#[test]
fn a_streamed_say_block_names_its_call_key_once_its_call_starts() {
    let session = chat();
    let mut start = started("m1", "s1", "say", Some(0));
    start["event"]["call_key"] = json!("ck_s1");
    run(
        &session,
        &[
            call_block("m1", 0, "s1", Some("say")),
            say_chunk("m1", 0, "s1", true, r#"{"text":"On it."}"#),
        ],
    );
    let before = read(&session, None, true);
    assert!(before["blocks"][0].get("callKey").is_none(), "{before}");
    run(&session, &[start]);
    let after = read(&session, None, true);
    assert_eq!(after["blocks"][0]["callKey"], "ck_s1", "{after}");
    assert_eq!(after["blocks"][0]["text"], "On it.", "{after}");
}

/// The order an app places each piece by, live and stored: the `say` written
/// before a call whose arguments are still streaming stays above it.
#[test]
fn a_say_before_a_streaming_call_stays_above_it() {
    let session = chat();
    run(
        &session,
        &[
            call_block("m1", 0, "s1", Some("say")),
            say_chunk("m1", 0, "s1", true, r#"{"text":"On it"#),
            call_block("m1", 1, "c1", Some("bash")),
            say_chunk("m1", 0, "s1", false, r#"."}"#),
            stored("m1"),
            started("m1", "c1", "bash", Some(1)),
        ],
    );
    assert_eq!(
        feed(&session),
        [
            "block 0 message",
            "message 0 On it",
            "block 1 tool",
            "message 0 .",
            "tool 1 c1 running",
        ]
    );
}

/// A `peer_send` before a `say` whose text arrives whole before the earlier
/// call starts: the card's place is known first, so the message sits below it.
#[test]
fn a_call_before_a_one_chunk_say_keeps_its_place_above() {
    let session = chat();
    run(
        &session,
        &[
            call_block("m1", 0, "p1", Some("peer_send")),
            call_block("m1", 1, "s1", Some("say")),
            say_chunk("m1", 1, "s1", true, r#"{"text":"Sent."}"#),
            stored("m1"),
            started("m1", "p1", "peer_send", Some(0)),
            finished("p1", "ok"),
        ],
    );
    assert_eq!(
        feed(&session),
        [
            "block 0 tool",
            "block 1 message",
            "message 1 Sent.",
            "tool 0 p1 running",
            "tool 0 p1 answered",
        ]
    );
}

/// Text, a call, a call with a card, reasoning and more text in one step:
/// each is its own block, so the two texts never join.
#[test]
fn five_blocks_of_one_step_keep_their_places() {
    let session = chat();
    run(
        &session,
        &[
            block("m1", 0, "text"),
            text("m1", Some(0), "Before"),
            call_block("m1", 1, "c1", Some("read")),
            call_block("m1", 2, "c2", Some("bash")),
            block("m1", 3, "reasoning"),
            reasoning("m1", 3, "Thinking"),
            block("m1", 4, "text"),
            text("m1", Some(4), "After"),
        ],
    );
    assert_eq!(
        feed(&session),
        [
            "block 0 text",
            "text 0 Before",
            "block 1 tool",
            "block 2 tool",
            "block 3 reasoning",
            "reasoning 3 Thinking",
            "block 4 text",
            "text 4 After",
        ]
    );
}

/// A message the runner didn't order shows nothing live on the ordered
/// feed; its call waits for the stored row, then goes out.
#[test]
fn an_unordered_message_waits_for_its_stored_row() {
    let session = chat();
    run(
        &session,
        &[
            text("m1", None, "Unordered words"),
            started("m1", "c1", "bash", None),
        ],
    );
    assert!(feed(&session).is_empty(), "{:?}", feed(&session));
    run(&session, &[stored("m1"), finished("c1", "ok")]);
    assert_eq!(feed(&session), ["tool - c1 running", "tool - c1 answered"]);
    // A reader without the opt-in still gets the words, as today.
    let plain = read(&session, Some(0), false).to_string();
    assert!(
        plain.contains("Unordered words") && !plain.contains("block"),
        "{plain}"
    );
}

/// A call replayed before its block's announcement waits for it.
#[test]
fn a_call_replayed_before_its_block_waits_for_the_announcement() {
    let session = chat();
    run(
        &session,
        &[
            started("m1", "c1", "bash", Some(0)),
            call_block("m1", 0, "c1", Some("bash")),
        ],
    );
    assert_eq!(feed(&session), ["block 0 tool", "tool 0 c1 running"]);
}

/// A call block announced before its tool was known becomes a message in
/// place when its first chunk names `say`, and a withdrawal stays there too.
#[test]
fn a_say_announced_as_a_call_turns_into_a_message_in_place() {
    let session = chat();
    run(
        &session,
        &[
            call_block("m1", 0, "s1", None),
            say_chunk("m1", 0, "s1", true, r#"{"text":"Hi"#),
            finished("s1", "error"),
        ],
    );
    assert_eq!(
        feed(&session),
        [
            "block 0 tool",
            "block 0 message",
            "message 0 Hi",
            "state 0 withdrawn"
        ]
    );
    // The state frame names its block by message as well as order.
    let frames = read(&session, Some(0), true)["frames"].clone();
    let state = frames.as_array().unwrap().last().unwrap()["frame"].clone();
    assert_eq!(
        (state["messageID"].as_str(), state["callId"].as_str()),
        (Some("m1"), Some("s1"))
    );
}

/// A reset withdraws the unstored blocks; the runner announces them again
/// from 0, and Chat Views sends the call still running in its block again.
#[test]
fn a_reset_withdraws_and_the_blocks_come_again() {
    let session = chat();
    run(
        &session,
        &[
            call_block("m1", 0, "c1", Some("bash")),
            started("m1", "c1", "bash", Some(0)),
            display(json!({"type":"display_reset"})),
            call_block("m1", 0, "c1", Some("bash")),
            block("m1", 1, "text"),
            text("m1", Some(1), "Again"),
        ],
    );
    assert_eq!(
        feed(&session),
        [
            "block 0 tool",
            "tool 0 c1 running",
            "display_gap",
            "block 0 tool",
            "tool 0 c1 running",
            "block 1 text",
            "text 1 Again",
        ]
    );
}

/// Lost frames may hide an announcement, so the message shows nothing more
/// live until it is stored.
#[test]
fn after_a_gap_an_unstored_message_waits_for_its_stored_row() {
    let session = chat();
    run(
        &session,
        &[block("m1", 0, "text"), text("m1", Some(0), "Before")],
    );
    run(
        &session,
        &[
            display(json!({"type":"display_gap"})),
            text("m1", Some(0), " lost"),
            block("m1", 1, "text"),
        ],
    );
    assert_eq!(
        feed(&session),
        ["block 0 text", "text 0 Before", "display_gap"]
    );
}

/// A reader opening mid-step gets every live block in order, with its text
/// so far and the call running in it.
#[test]
fn a_baseline_places_every_live_block() {
    let session = chat();
    run(
        &session,
        &[
            block("m1", 0, "text"),
            text("m1", Some(0), "Before"),
            call_block("m1", 1, "s1", Some("say")),
            say_chunk("m1", 1, "s1", true, r#"{"text":"Half"#),
            block("m1", 2, "other"),
            call_block("m1", 3, "c1", Some("bash")),
            started("m1", "c1", "bash", Some(3)),
        ],
    );
    let baseline = read(&session, None, true);
    let blocks: Vec<(u64, &str, &str)> = baseline["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| {
            (
                block["order"].as_u64().unwrap(),
                block["blockKind"].as_str().unwrap(),
                block["text"].as_str().unwrap_or(""),
            )
        })
        .collect();
    // Order 2 is a block apps don't draw: placed, so the order has no hole.
    assert_eq!(
        blocks,
        [
            (0, "text", "Before"),
            (1, "message", "Half"),
            (2, "other", ""),
            (3, "tool", "")
        ]
    );
    assert_eq!(baseline["blocks"][3]["call"]["callId"], "c1");
    assert_eq!(baseline["blocks"][3]["call"]["order"], 3);
    assert_eq!(baseline["frame"]["kind"], "display_gap");
    assert!(baseline.get("tools").is_none(), "{baseline}");
}

/// A reader without the opt-in sees no block frame and no order.
#[test]
fn a_reader_without_the_opt_in_sees_todays_frames() {
    let session = chat();
    run(
        &session,
        &[
            block("m1", 0, "text"),
            text("m1", Some(0), "Before"),
            call_block("m1", 1, "c1", Some("bash")),
            started("m1", "c1", "bash", Some(1)),
        ],
    );
    let plain = read(&session, Some(0), false).to_string();
    assert!(
        !plain.contains("\"block\"") && !plain.contains("\"order\""),
        "{plain}"
    );
    assert!(plain.contains("Before") && plain.contains("c1"), "{plain}");
}

/// An ordered cursor is read only in the ring that issued it: a cursor sent
/// without that ring, or with another one, is answered `windowExpired`.
#[test]
fn an_ordered_cursor_is_read_only_in_its_ring() {
    let session = chat();
    run(
        &session,
        &[block("m1", 0, "text"), text("m1", Some(0), "Before")],
    );
    let ring = session.projection.ring().to_owned();
    let read_with = |ring: Option<&str>| {
        let mut params = json!({"session": session.session, "acceptToolFrames": true,
            "acceptMessageFrames": true, "acceptOrderedFrames": true, "sinceSeq": 0});
        if let Some(ring) = ring {
            params["sinceRing"] = json!(ring);
        }
        let request = crate::display::DisplayReadRequest::parse(&params).unwrap();
        serde_json::to_value(request.read_at(Some(&session.projection), NOW)).unwrap()
    };
    assert!(read_with(Some(&ring))["frames"].is_array());
    assert!(read_with(Some("another"))["windowExpired"].is_object());
    assert!(read_with(None)["windowExpired"].is_object());
    // Another projection never has the same ring.
    assert_ne!(chat().projection.ring(), ring);
}

/// The opt-in needs tool and message frames.
#[test]
fn the_opt_in_needs_tool_and_message_frames() {
    let params = json!({"session":"s", "acceptOrderedFrames":true, "acceptToolFrames":true});
    assert!(crate::display::DisplayReadRequest::parse(&params).is_err());
}

/// Recordings of real OpenCode 2, Pi and Claude Code replies, made by the
/// runner that hosts them (Thalamus) and copied unchanged into
/// `occipital-module/tests/data/thalamus-block-order-v1.3/`.
fn thalamus(host: &str) -> Value {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-module/tests/data/thalamus-block-order-v1.3");
    serde_json::from_slice(&std::fs::read(root.join(format!("{host}.json"))).unwrap()).unwrap()
}

/// Each block an app holds once the feed is replayed, as (message, order),
/// with live blocks renamed as `rekey` frames say.
fn placed(session: &FakeSession) -> std::collections::BTreeSet<(String, u64)> {
    let mut renamed = std::collections::HashMap::new();
    let mut blocks = std::collections::BTreeSet::new();
    for sequenced in read(session, Some(0), true)["frames"].as_array().unwrap() {
        let frame = &sequenced["frame"];
        let message = frame["messageID"].as_str().unwrap_or_default().to_owned();
        match frame["kind"].as_str().unwrap() {
            "rekey" => {
                renamed.insert(frame["liveID"].as_str().unwrap().to_owned(), message);
            }
            "block" => {
                blocks.insert((message, frame["order"].as_u64().unwrap()));
            }
            _ => {}
        }
    }
    blocks
        .into_iter()
        .map(|(message, order)| (renamed.get(&message).cloned().unwrap_or(message), order))
        .collect()
}

/// The (message, order) of every part the stored replies carry.
fn stored_orders(recording: &Value) -> std::collections::BTreeSet<(String, u64)> {
    recording["read"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|message| {
            let mid = message["mid"].as_str().unwrap().to_owned();
            message["part_orders"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |fact| (mid.clone(), fact["order"].as_u64().unwrap()))
        })
        .collect()
}

/// On every host the live view places each block where the stored reply
/// puts its part. On Pi, whose host names a message only when it stores it,
/// the live blocks are renamed to the stored `mid` before the call runs.
#[test]
fn thalamus_live_blocks_land_where_the_stored_parts_are() {
    for host in ["opencode2", "pi", "claude-code"] {
        let recording = thalamus(host);
        let session = FakeSession::new("ses", 256);
        for frame in recording["live"].as_array().unwrap() {
            session.ingest(frame.clone());
        }
        session.flush();
        let live = placed(&session);
        let stored = stored_orders(&recording);
        assert!(!stored.is_empty(), "{host}");
        assert!(
            live.is_superset(&stored),
            "{host}: live {live:?} stored {stored:?}"
        );
        // The call runs in the block the stored reply gives it, named by the
        // stored message.
        let calls: Vec<(String, u64)> = read(&session, Some(0), true)["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sequenced| &sequenced["frame"])
            .filter(|frame| frame["kind"] == "tool")
            .map(|frame| {
                (
                    frame["messageID"].as_str().unwrap().to_owned(),
                    frame["order"].as_u64().unwrap(),
                )
            })
            .collect();
        assert!(!calls.is_empty(), "{host}");
        for call in &calls {
            assert!(stored.contains(call), "{host}: {call:?} not in {stored:?}");
        }
    }
}

/// The chat keeps each `live_id` it renamed, past the run's end, so a page
/// served after the run can still name the stored message's live blocks; a
/// page asks only for the messages it holds.
#[test]
fn pi_renames_are_kept_past_the_run() {
    let recording = thalamus("pi");
    let session = FakeSession::new("ses", 256);
    for frame in recording["live"].as_array().unwrap() {
        session.ingest(frame.clone());
    }
    session.ingest(control(json!({"type":"run_finished"})));
    session.flush();
    let renames = session
        .projection
        .live_ids(&["bdac2b21"].into_iter().collect());
    assert_eq!(renames.len(), 1, "{renames:?}");
    assert!(renames[0].0.starts_with("live-"), "{renames:?}");
    assert_eq!(renames[0].1, "bdac2b21");
    assert!(session
        .projection
        .live_ids(&["another"].into_iter().collect())
        .is_empty());
}

/// A watch attaching mid-reply: the step's call replays before the
/// snapshot's announcements, and waits for its block.
#[test]
fn thalamus_attach_places_the_replayed_call_in_its_block() {
    for host in ["opencode2", "pi", "claude-code"] {
        let recording = thalamus(host);
        let session = FakeSession::new("ses", 256);
        for frame in recording["attach"].as_array().unwrap() {
            session.ingest(frame.clone());
        }
        session.flush();
        let shown = feed(&session);
        let block = shown.iter().position(|line| line == "block 2 tool");
        let call = shown.iter().position(|line| line.starts_with("tool 2 "));
        assert!(block.is_some(), "{host}: {shown:?}");
        if let Some(call) = call {
            assert!(block.unwrap() < call, "{host}: {shown:?}");
        }
    }
}

/// When the live words were lost, nothing more of the reply shows live, and
/// no block placed is one the stored reply contradicts; the stored row then
/// fixes every place.
#[test]
fn thalamus_replies_that_lost_their_words_follow_the_stored_reply() {
    for host in ["opencode2-gap", "pi-gap", "claude-code-gap"] {
        let recording = thalamus(host);
        let session = FakeSession::new("ses", 256);
        for frame in recording["live"].as_array().unwrap() {
            session.ingest(frame.clone());
        }
        session.flush();
        let live = placed(&session);
        let stored = stored_orders(&recording);
        assert!(
            live.is_subset(&stored),
            "{host}: live {live:?} stored {stored:?}"
        );
        assert_eq!(
            feed(&session).last().map(String::as_str),
            Some("display_end"),
            "{host}"
        );
    }
}

/// After its call returns, Claude Code rewrites the stored reply under the
/// same `mid` without its empty first block. The rewritten reply keeps the
/// orders the live view placed (a hole where the dropped block was), so the
/// stored row never moves a block an app holds.
#[test]
fn a_claude_code_rewrite_keeps_the_live_orders() {
    let live = thalamus("claude-code");
    let session = FakeSession::new("ses", 256);
    for frame in live["live"].as_array().unwrap() {
        session.ingest(frame.clone());
    }
    session.flush();
    let placed = placed(&session);
    let first = stored_orders(&live);
    let rewritten: std::collections::BTreeSet<_> =
        stored_orders(&thalamus("claude-code-after-rewrite"))
            .into_iter()
            .filter(|(mid, _)| first.iter().any(|(stored, _)| stored == mid))
            .collect();
    let orders: Vec<u64> = rewritten.iter().map(|(_, order)| *order).collect();
    assert_eq!(orders, [1, 2], "{rewritten:?}");
    assert!(rewritten.is_subset(&placed), "{rewritten:?} {placed:?}");
}

/// A reply the runner can't give orders (its stored parts don't match what
/// was announced live) is stored with none. Its live blocks were placed as
/// announced, and its call still reaches the app, named by the stored
/// message, so the app replaces the live blocks with the stored row whole and
/// finds the call by its `callId`. The session's next reply is ordered as
/// usual.
#[test]
fn an_unrepairable_reply_is_stored_without_orders() {
    for host in [
        "opencode2-unrepairable",
        "pi-unrepairable",
        "claude-code-unrepairable",
    ] {
        let recording = thalamus(host);
        let replies: Vec<&Value> = recording["read"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "assistant")
            .collect();
        let unordered = replies[0]["mid"].as_str().unwrap();
        assert!(replies[0].get("part_orders").is_none(), "{host}");
        assert!(replies[1].get("part_orders").is_some(), "{host}");
        let session = FakeSession::new("ses", 256);
        for frame in recording["live"].as_array().unwrap() {
            session.ingest(frame.clone());
        }
        session.flush();
        let frames = read(&session, Some(0), true)["frames"].clone();
        let calls: Vec<&Value> = frames
            .as_array()
            .unwrap()
            .iter()
            .map(|sequenced| &sequenced["frame"])
            .filter(|frame| frame["kind"] == "tool")
            .collect();
        assert!(!calls.is_empty(), "{host}");
        for call in calls {
            assert_eq!(call["messageID"], unordered, "{host}: {call}");
            assert!(call["callId"].is_string(), "{host}: {call}");
        }
    }
}

/// A message first heard at a later order lost its first announcements, so it
/// shows only once stored.
#[test]
fn a_message_first_heard_past_order_zero_waits_for_its_stored_row() {
    let session = chat();
    run(
        &session,
        &[
            block("m1", 1, "text"),
            text("m1", Some(1), "Late"),
            call_block("m1", 2, "c1", Some("bash")),
            started("m1", "c1", "bash", Some(2)),
        ],
    );
    assert!(feed(&session).is_empty(), "{:?}", feed(&session));
    run(&session, &[stored("m1")]);
    assert_eq!(feed(&session), ["tool 2 c1 running"]);
}
