//! A Model Runner step that sends a `say` message beside four other calls
//! answered out of order. It has the shape of a real step (21 Dec, 20:43:55Z):
//! the message, an `ask`, two `bash` calls (one running 21 s) and a `board`
//! call, with synthetic text.
//!
//! Model Runner stores a step once the model has written it, before its calls
//! run, and stores the step's results together when the slowest call ends. The
//! stored copy draws the `say` call as a message from the moment its step is
//! stored, marked `pending` until its result is stored, so the message never
//! leaves the screen. A runner that declares `call_outcomes` records how each
//! call ended before it says so live, so the stored step shows each call's end
//! while the slowest still runs.

use super::say_samples::{chat_of, stamped, CATALOG, SESSION};
use super::*;

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

fn display(event: Value) -> Value {
    json!({"kind": "display", "event": event})
}

fn call(id: &str, tool: &str, input: Value) -> Value {
    json!({"type": "tool_call", "tool_call_id": id, "tool_name": tool, "input": input})
}

fn result(id: &str, text: &str, is_error: bool) -> Value {
    json!({"type": "tool_result", "tool_call_id": id,
        "output": {"kind": "text", "text": text}, "is_error": is_error})
}

/// A stored entry at `ordinal`, written at `at` ms.
fn entry(ordinal: u64, at: u64, message: Value) -> Value {
    let mut entry = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": at,
        "message": message});
    if entry["message"]["role"] == "assistant" {
        entry["rich_ui"] = json!({"dialect": "1.0", "catalog_digest": CATALOG});
    }
    entry
}

const MESSAGE: &str = "Four checks are running now. I'll report when they finish.";
const REFUSED: &str = "This message is refused.";

/// The calls of the first step, in the order the model wrote them, each with
/// its key, its start, and its finish when the runner served one: the
/// message, then four calls that end out of order.
const CALLS: [(&str, &str); 5] = [
    ("call_say", "say"),
    ("call_ask", "ask"),
    ("call_slow", "bash"),
    ("call_quick", "bash"),
    ("call_board", "board"),
];

fn inputs(id: &str) -> Value {
    match id {
        "call_say" => json!({"text": MESSAGE, "level": "chat"}),
        "call_ask" => json!({"action": "dismiss", "id": "ask_example"}),
        "call_slow" => json!({"command": "sleep 21"}),
        "call_quick" => json!({"command": "true"}),
        _ => json!({"verb": "show"}),
    }
}

/// The chat before the run: the person's question and an earlier reply.
fn before() -> Vec<Value> {
    stamped(vec![
        entry(
            1,
            1_000,
            json!({"role": "user", "content": [{"type": "text", "text": "Run the four checks."}]}),
        ),
        entry(
            2,
            2_000,
            json!({"role": "assistant", "content": [{"type": "text", "text": "Starting."}]}),
        ),
    ])
}

/// The first step as stored, before any of its calls end.
fn step() -> Value {
    let mut content = vec![json!({"type": "text", "text": "Checking."})];
    content.extend(CALLS.iter().map(|(id, tool)| call(id, tool, inputs(id))));
    let mut stored = entry(3, 55_446, json!({"role": "assistant", "content": content}));
    stored["reply_method"] = json!("say");
    stored["tool_times"] = json!(CALLS
        .iter()
        .map(
            |(id, _)| json!({"tool_call_id": id, "call_key": format!("broca:{id}"),
            "started_at": 55_454})
        )
        .collect::<Vec<_>>());
    stored
}

/// The step's results, stored together when the slowest call ends.
fn results() -> Value {
    entry(
        4,
        75_989,
        json!({"role": "tool", "content": CALLS.iter().map(|(id, _)| result(id, "ok", false))
            .collect::<Vec<_>>()}),
    )
}

/// Record the end of call `id` on the stored entry `mid`, as a runner declaring
/// `call_outcomes` does before it publishes the call's `tool_finished`.
fn record_end(stored: &mut [Value], mid: &str, id: &str, outcome: &str, bytes: u64, at: u64) {
    let entry = stored.iter_mut().find(|entry| entry["mid"] == mid).unwrap();
    let times = entry["tool_times"].as_array_mut().unwrap();
    let time = times
        .iter_mut()
        .find(|time| time["tool_call_id"] == id)
        .unwrap();
    time["finished_at"] = json!(at);
    time["outcome"] = json!(outcome);
    time["output_bytes"] = json!(bytes);
}

/// The parts of row `mid` on a page.
fn row_parts(page: &Value, mid: &str) -> Vec<Value> {
    let mut rows = page["messages"].as_array().unwrap().iter();
    let row = rows.find(|row| row["messageId"] == mid).unwrap();
    row["parts"].as_array().unwrap().clone()
}

/// The message parts of row `mid` on a page.
fn message_parts(page: &Value, mid: &str) -> Vec<Value> {
    let mut parts = row_parts(page, mid);
    parts.retain(|part| part["type"] == "message" || part["tool"] == "say");
    parts
}

/// The chat's page at the stages the checks look at.
struct Replay {
    /// Once the first step is stored, before its calls run.
    stored: Value,
    /// While the step's results wait for the slowest call.
    answered: Value,
    /// Once the results are stored.
    results: Value,
    /// Once the second step's refused `say` ended, before its failure is stored.
    refused: Value,
    /// Once that failure is stored.
    refused_stored: Value,
}

/// Replay the run, from a runner that declares `call_outcomes` when `outcomes`
/// is set.
async fn replay(outcomes: bool) -> Replay {
    let (app, route) = chat_of(before(), true);
    let look = json!({"session": SESSION, "harness": "broca", "limit": 20});
    let page = || async { page(&app, &look).await.unwrap() };
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});

    // 55.446Z: the step is stored, before its calls run.
    let mut stored = before();
    stored.push(step());
    *route.entries.lock().unwrap() = stored.clone();
    let first = page().await;

    // They end out of order: `board`, `ask`, the message, the quick `bash`.
    for (id, at) in [
        ("call_board", 55_482),
        ("call_ask", 55_488),
        ("call_say", 55_564),
        ("call_quick", 57_601),
    ] {
        if outcomes {
            record_end(&mut stored, "m3", id, "ok", 2, at);
        }
    }
    *route.entries.lock().unwrap() = stored.clone();
    let answered = page().await;

    // 75.989Z: the slowest call ends, and the step's results are stored together.
    if outcomes {
        record_end(&mut stored, "m3", "call_slow", "ok", 2, 75_989);
    }
    stored.push(results());
    *route.entries.lock().unwrap() = stored.clone();
    let done = page().await;

    // A second step sends a message under the same call id, and the call fails:
    // once the step and its failure are stored the call is a tool card.
    let mut second = entry(
        5,
        80_000,
        json!({"role": "assistant", "content": [call("call_say", "say", json!({"text": REFUSED}))]}),
    );
    second["reply_method"] = json!("say");
    second["tool_times"] = json!([{"tool_call_id": "call_say", "call_key": "broca:call_say_2",
        "started_at": 80_010}]);
    stored.push(second);
    if outcomes {
        record_end(&mut stored, "m5", "call_say", "error", 7, 80_020);
    }
    *route.entries.lock().unwrap() = stored.clone();
    let refused = page().await;
    stored.push(entry(
        6,
        80_030,
        json!({"role": "tool", "content": [result("call_say", "refused", true)]}),
    ));
    *route.entries.lock().unwrap() = stored;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "completed"});
    let refused_stored = page().await;
    Replay {
        stored: first,
        answered,
        results: done,
        refused,
        refused_stored,
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_stands_in_its_step_while_a_slow_call_runs() {
    let replay = replay(false).await;
    let pending = json!([{"type": "message", "partIndex": 1, "partKey": "1",
        "callId": "call_say", "callKey": "broca:call_say", "text": MESSAGE, "pending": true}]);
    let sent = json!([{"type": "message", "partIndex": 1, "partKey": "1",
        "callId": "call_say", "callKey": "broca:call_say", "text": MESSAGE, "level": "chat"}]);

    // Once the step is stored, its copy holds the message, pending, at the
    // call's place, though no call has ended. Its answer changes nothing
    // stored.
    assert_eq!(json!(message_parts(&replay.stored, "m3")), pending);
    assert_eq!(json!(message_parts(&replay.answered, "m3")), pending);
    // Once the results are stored, the same part is the sent message.
    assert_eq!(json!(message_parts(&replay.results, "m3")), sent);

    // Once the refused message's failure is stored it's a tool card.
    let card = message_parts(&replay.refused_stored, "m5");
    assert_eq!(card[0]["type"], "tool", "{card:?}");
    assert_eq!(card[0]["isError"], true, "{card:?}");
}

/// Live, a message is on screen from its first words on, stays when its call
/// ends well, and leaves when the call fails.
#[test]
fn a_refused_message_leaves_the_screen_as_its_call_fails() {
    for (outcome, stays) in [("ok", true), ("error", false)] {
        let mut live = Live::default();
        live.message_tool = Some("say".into());
        let words = json!({"text": REFUSED});
        for (frame, shown) in [
            (
                display(json!({"type": "tool_input_delta", "mid": "m5", "part": "0",
                    "tool_call_id": "call_say", "tool_name": "say",
                    "delta": words.to_string()})),
                true,
            ),
            (
                control(json!({"type": "tool_started", "mid": "m5",
                    "tool_call_id": "call_say", "name": "say",
                    "arguments": words.to_string(), "started_at": 80_010})),
                true,
            ),
            (
                control(json!({"type": "tool_finished", "mid": "m5",
                    "tool_call_id": "call_say", "outcome": outcome, "output_bytes": 7,
                    "finished_at": 80_020})),
                stays,
            ),
        ] {
            live.take(&frame, 0);
            let entries = json!(live.entries());
            let says = entries[0]["kind"] == "say" && entries[0]["content"]["text"] == REFUSED;
            assert_eq!(says, shown, "{outcome}: {entries}");
        }
    }
}

/// With `call_outcomes`, the stored step shows each call's end as soon as the
/// runner records it: the message is sent, a finished call is finished, and
/// only the slow one still runs. The results change nothing but that one.
#[tokio::test(start_paused = true)]
async fn each_call_that_ended_reads_as_ended_while_a_slow_one_runs() {
    let replay = replay(true).await;
    // Each part of a row by its call, as (sent, ended).
    let ends = |parts: &[Value]| {
        parts
            .iter()
            .filter_map(|part| {
                let call = part["callId"].as_str()?.to_owned();
                let ended = part.get("outputBytes").is_some()
                    || (part["type"] == "message" && part.get("pending").is_none());
                Some((call, ended))
            })
            .collect::<Vec<_>>()
    };
    let waiting = CALLS.map(|(id, _)| (id.to_owned(), id != "call_slow"));
    let done = CALLS.map(|(id, _)| (id.to_owned(), true));
    let answered = row_parts(&replay.answered, "m3");
    assert_eq!(ends(&answered), waiting);

    // The grouped results end the slow call and leave every other part alone.
    let results = row_parts(&replay.results, "m3");
    assert_eq!(ends(&results), done);
    for (before, after) in answered.iter().zip(&results) {
        if before["callId"] != "call_slow" {
            assert_eq!(before, after);
        }
    }

    // The refused message is a failed card before its result is stored, and
    // storing it changes nothing.
    let refused = &row_parts(&replay.refused, "m5")[0];
    assert_eq!(refused["type"], "tool", "{refused}");
    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(row_parts(&replay.refused_stored, "m5")[0], *refused);
}
