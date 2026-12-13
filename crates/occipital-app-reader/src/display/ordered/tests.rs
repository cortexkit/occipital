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
    assert_eq!(
        blocks,
        [
            (0, "text", "Before"),
            (1, "message", "Half"),
            (3, "tool", "")
        ]
    );
    assert_eq!(baseline["blocks"][2]["call"]["callId"], "c1");
    assert_eq!(baseline["blocks"][2]["call"]["order"], 3);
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

/// The opt-in needs tool and message frames.
#[test]
fn the_opt_in_needs_tool_and_message_frames() {
    let params = json!({"session":"s", "acceptOrderedFrames":true, "acceptToolFrames":true});
    assert!(crate::display::DisplayReadRequest::parse(&params).is_err());
}
