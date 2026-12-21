//! The sample set `phone-reader-say-pending-v1`: a Model Runner step that
//! sends a `say` message beside four other calls answered out of order, as
//! the apps receive it on a display watch and a transcript watch. It has the
//! shape of a real step (21 Dec, 20:43:55Z): the message, an `ask`, two
//! `bash` calls (one running 21 s) and a `board` call, with synthetic text.
//!
//! Model Runner stores a step once the model has written it, before its calls
//! run, and stores the step's results together when the slowest call ends.
//! The stored copy draws the `say` call as a `message` part from the moment
//! its step is stored, marked `pending` until its result is stored, so the
//! message the live view showed never leaves the screen. A second step's
//! `say` fails: its live text is withdrawn and its stored part becomes a tool
//! card once the failure is stored.
//!
//! `phone-reader-call-outcomes-v1` is the same run from a runner that declares
//! `call_outcomes`: it records how each call ended before it says so live, so
//! the stored step shows each call's end while the slowest still runs.
//!
//! Each set's README says what each file shows; `served_samples` says how a
//! set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{chat_of, stamped, CATALOG, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

const SET: &str = "phone-reader-say-pending-v1";
const OUTCOMES_SET: &str = "phone-reader-call-outcomes-v1";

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

/// The parts of row `mid` in the rows a transcript notice or page carries,
/// newest copy last.
fn row_parts(bodies: &[Vec<u8>], mid: &str) -> Vec<Vec<Value>> {
    let mut found = Vec::new();
    for body in bodies {
        let result = decoded(body);
        let result = result.get("result").cloned().unwrap_or(result);
        let rows = result["messages"]
            .as_array()
            .or_else(|| result["newTurns"].as_array())
            .or_else(|| result["resync"]["messages"].as_array())
            .cloned()
            .unwrap_or_default();
        found.extend(
            rows.iter()
                .filter(|row| row["messageId"] == mid)
                .map(|row| row["parts"].as_array().unwrap().clone()),
        );
    }
    found
}

/// The message parts of row `mid` in the rows a transcript notice or page
/// carries, newest copy last.
fn message_parts(bodies: &[Vec<u8>], mid: &str) -> Vec<Value> {
    row_parts(bodies, mid)
        .into_iter()
        .map(|parts| {
            parts
                .into_iter()
                .filter(|part| part["type"] == "message" || part["tool"] == "say")
                .collect()
        })
        .collect()
}

/// The frames of display notices, each as `kind call`.
fn frames(bodies: &[Vec<u8>]) -> Vec<String> {
    bodies
        .iter()
        .filter_map(|body| decoded(body)["frames"].as_array().cloned())
        .flatten()
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            let call = frame["callId"].as_str().unwrap_or("-");
            match frame["kind"].as_str().unwrap() {
                "message" if frame["withdrawn"] == true => format!("withdrawn {call}"),
                "tool" => format!("tool {call} {}", frame["phase"].as_str().unwrap_or("-")),
                kind => format!("{kind} {call}"),
            }
        })
        .collect()
}

/// The two watches' notices, kept in the order the app receives them.
struct Recorder {
    next: usize,
}

impl Recorder {
    /// Every notice both watches send until they've been quiet past the
    /// transcript watch's slow sweep, kept in order: the display watch's and
    /// the transcript watch's, each of which must be a notice, never an end.
    async fn stage(&mut self, served: &mut Served) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let quiet =
            occipital_app_reader::transcript_watch::TRANSCRIPT_SWEEP + Duration::from_secs(1);
        let (mut shown, mut rows) = (Vec::new(), Vec::new());
        for (corr, ty, body) in served.drain(quiet).await {
            assert_eq!(
                ty,
                FrameType::StreamData,
                "{}",
                String::from_utf8_lossy(&body)
            );
            let body = fixed_clock(body);
            let name = match corr {
                2 => {
                    rows.push(body.clone());
                    "transcript-notice"
                }
                3 => {
                    shown.push(body.clone());
                    "display-notice"
                }
                other => panic!("a frame for request {other}"),
            };
            served.keep_file(&format!("{:02}-{name}.json", self.next), body);
            self.next += 1;
        }
        (shown, rows)
    }
}

/// What the two watches carried at the stages the checks look at.
pub(super) struct Replay {
    /// The transcript notices once the first step is stored.
    pub(super) stored: Vec<Vec<u8>>,
    /// The display notices once the `say` call is answered.
    pub(super) answered: Vec<Vec<u8>>,
    /// The transcript notices of the same stage.
    pub(super) answered_rows: Vec<Vec<u8>>,
    /// A reopened app's page while the step's results wait.
    pub(super) reopened: Vec<u8>,
    /// The transcript notices once the results are stored.
    pub(super) results: Vec<Vec<u8>>,
    /// The display notices of the second step's refused `say`.
    pub(super) refused_live: Vec<Vec<u8>>,
    /// The transcript notices of the same stage, before its failure is stored.
    pub(super) refused_rows: Vec<Vec<u8>>,
    /// The transcript notices once the second step and its failure are stored.
    pub(super) refused_stored: Vec<Vec<u8>>,
}

/// Replay the run through Chat Views' real handlers as `set`, from a runner
/// that declares `call_outcomes` when `outcomes` is set.
pub(super) async fn replay(set: &'static str, outcomes: bool) -> Replay {
    let (app, route) = chat_of(before(), true);
    let mut served = Served::new(set, app);
    let session = json!({"session": SESSION, "harness": "broca"});

    // 01: the app's page before the run, then its two watches.
    let mut page_params = session.clone();
    page_params["limit"] = json!(20);
    page_params["acceptHeldCopy"] = json!(true);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": page_params});
    let held = served.read(1, &page).await;
    served.keep("01-page", &page, held.clone());
    let held = decoded(&held)["result"].clone();
    let mut watch = page.clone();
    watch["method"] = json!(super::super::super::TRANSCRIPT_WATCH);
    watch["params"]["claim"] = json!({"heldVersion": held["version"],
        "heldFloorMessageId": "m1", "sinceMessageId": "m2", "heldCopy": held["heldCopy"]});
    served.keep_file(
        "02-session.transcript_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(2, &watch).await;
    let mut display_params = session.clone();
    display_params["acceptToolFrames"] = json!(true);
    display_params["acceptMessageFrames"] = json!(true);
    let display_watch =
        json!({"method": super::super::super::DISPLAY_WATCH, "params": display_params});
    served.keep_file(
        "03-session.display_watch.request.json",
        display_watch.to_string().into_bytes(),
    );
    served.send(3, &display_watch).await;
    let mut recorder = Recorder { next: 4 };
    recorder.stage(&mut served).await;

    // The model writes the step: its text, then the message as it streams.
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1",
            "rich_ui": {"dialect": "1.0", "catalog_digest": CATALOG}, "reply_method": "say"})),
        display(json!({"type": "text_delta", "mid": "m3", "message_id": "", "delta": "Checking."})),
        display(json!({"type": "tool_input_delta", "mid": "m3", "part": "1",
            "tool_call_id": "call_say", "tool_name": "say",
            "delta": inputs("call_say").to_string()})),
    ] {
        route.emit(event).await;
    }
    recorder.stage(&mut served).await;

    // 55.446Z: the step is stored, before its calls run.
    let mut stored = before();
    stored.push(step());
    *route.entries.lock().unwrap() = stored.clone();
    route
        .emit(control(json!({"type": "message_finished", "mid": "m3"})))
        .await;
    let (_, stored_rows) = recorder.stage(&mut served).await;
    // 55.454Z: the five calls start.
    for (id, tool) in CALLS {
        route
            .emit(control(
                json!({"type": "tool_started", "mid": "m3", "tool_call_id": id,
                "name": tool, "arguments": inputs(id).to_string(), "started_at": 55_454,
                "call_key": format!("broca:{id}")}),
            ))
            .await;
    }
    recorder.stage(&mut served).await;

    // They end out of order: `board`, `ask`, the message, the quick `bash`.
    let finished = |id: &str, at: u64| {
        control(
            json!({"type": "tool_finished", "mid": "m3", "tool_call_id": id,
            "outcome": "ok", "output_bytes": 2, "finished_at": at}),
        )
    };
    for (id, at) in [
        ("call_board", 55_482),
        ("call_ask", 55_488),
        ("call_say", 55_564),
        ("call_quick", 57_601),
    ] {
        if outcomes {
            record_end(&mut stored, "m3", id, "ok", 2, at);
            *route.entries.lock().unwrap() = stored.clone();
        }
        route.emit(finished(id, at)).await;
    }
    let (answered, answered_rows) = recorder.stage(&mut served).await;

    // A reopened app reads the chat while the results wait.
    let reopened = served.read(9, &page).await;
    let reopened = fixed_clock(reopened);
    served.keep(
        &format!("{:02}-page-reopened", recorder.next),
        &page,
        reopened.clone(),
    );
    recorder.next += 1;

    // 75.989Z: the slowest call ends, and the step's results are stored together.
    if outcomes {
        record_end(&mut stored, "m3", "call_slow", "ok", 2, 75_989);
    }
    stored.push(results());
    *route.entries.lock().unwrap() = stored.clone();
    route.emit(finished("call_slow", 75_989)).await;
    let (_, result_rows) = recorder.stage(&mut served).await;

    // A second step sends a message under the same call id, and the call
    // fails: the live text is withdrawn, and once the step and its failure are
    // stored the call is a tool card.
    let mut second = entry(
        5,
        80_000,
        json!({"role": "assistant", "content": [call("call_say", "say", json!({"text": REFUSED}))]}),
    );
    second["reply_method"] = json!("say");
    second["tool_times"] = json!([{"tool_call_id": "call_say", "call_key": "broca:call_say_2",
        "started_at": 80_010}]);
    for event in [display(
        json!({"type": "tool_input_delta", "mid": "m5", "part": "0",
            "tool_call_id": "call_say", "tool_name": "say",
            "delta": json!({"text": REFUSED}).to_string()}),
    )] {
        route.emit(event).await;
    }
    stored.push(second);
    *route.entries.lock().unwrap() = stored.clone();
    for event in [
        control(json!({"type": "message_finished", "mid": "m5"})),
        control(
            json!({"type": "tool_started", "mid": "m5", "tool_call_id": "call_say",
            "name": "say", "arguments": json!({"text": REFUSED}).to_string(),
            "started_at": 80_010, "call_key": "broca:call_say_2"}),
        ),
    ] {
        route.emit(event).await;
    }
    if outcomes {
        record_end(&mut stored, "m5", "call_say", "error", 7, 80_020);
        *route.entries.lock().unwrap() = stored.clone();
    }
    route
        .emit(control(
            json!({"type": "tool_finished", "mid": "m5", "tool_call_id": "call_say",
            "outcome": "error", "output_bytes": 7, "finished_at": 80_020}),
        ))
        .await;
    let (refused_live, refused_rows) = recorder.stage(&mut served).await;
    stored.push(entry(
        6,
        80_030,
        json!({"role": "tool", "content": [result("call_say", "refused", true)]}),
    ));
    *route.entries.lock().unwrap() = stored;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "completed"});
    route
        .emit(control(json!({"type": "run_finished", "run_id": "r1"})))
        .await;
    let (_, refused_stored) = recorder.stage(&mut served).await;
    served.cancel(2);
    served.cancel(3);
    served.check();
    Replay {
        stored: stored_rows,
        answered,
        answered_rows,
        reopened,
        results: result_rows,
        refused_live,
        refused_rows,
        refused_stored,
    }
}

#[tokio::test(start_paused = true)]
async fn the_say_pending_samples_are_what_the_reader_serves() {
    let replay = replay(SET, false).await;
    let pending = json!([{"type": "message", "partIndex": 1, "partKey": "1",
        "callId": "call_say", "callKey": "broca:call_say", "text": MESSAGE, "pending": true}]);
    let sent = json!([{"type": "message", "partIndex": 1, "partKey": "1",
        "callId": "call_say", "callKey": "broca:call_say", "text": MESSAGE, "level": "chat"}]);

    // Once the step is stored, its copy holds the message, pending, at the
    // call's place, though no call has ended.
    assert_eq!(
        message_parts(&replay.stored, "m3"),
        std::slice::from_ref(&pending)
    );
    // Its answer arrives live with the other calls' ends and withdraws
    // nothing: a message call has no tool frames. The stored copy hasn't
    // changed, so a reopened app's page still holds it pending.
    assert_eq!(
        frames(&replay.answered),
        [
            "tool call_board answered",
            "tool call_ask answered",
            "tool call_quick answered"
        ]
    );
    assert_eq!(
        message_parts(std::slice::from_ref(&replay.reopened), "m3"),
        [pending]
    );
    // Once the results are stored, the same part is the sent message.
    assert_eq!(message_parts(&replay.results, "m3").last(), Some(&sent));

    // The refused message is withdrawn live, and once its failure is stored
    // it's a tool card.
    assert!(
        frames(&replay.refused_live).contains(&"withdrawn call_say".to_owned()),
        "{:?}",
        frames(&replay.refused_live)
    );
    let last = message_parts(&replay.refused_stored, "m5");
    let card = last.last().unwrap();
    assert_eq!(card[0]["type"], "tool", "{card}");
    assert_eq!(card[0]["isError"], true, "{card}");
}

/// With `call_outcomes`, the stored step shows each call's end as soon as the
/// runner records it: the message is sent, a finished call is finished, and
/// only the slow one still runs. The results change nothing but that one.
#[tokio::test(start_paused = true)]
async fn the_call_outcomes_samples_are_what_the_reader_serves() {
    let replay = replay(OUTCOMES_SET, true).await;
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

    let answered = row_parts(&replay.answered_rows, "m3");
    assert_eq!(ends(answered.last().unwrap()), waiting);
    let reopened = row_parts(std::slice::from_ref(&replay.reopened), "m3");
    assert_eq!(ends(&reopened[0]), waiting);
    assert_eq!(reopened[0], *answered.last().unwrap());

    // The grouped results end the slow call and leave every other part alone.
    let results = row_parts(&replay.results, "m3");
    let results = results.last().unwrap();
    assert_eq!(ends(results), done);
    for (before, after) in reopened[0].iter().zip(results) {
        if before["callId"] != "call_slow" {
            assert_eq!(before, after);
        }
    }

    // The refused message is a failed card before its result is stored, and
    // storing it changes nothing.
    let refused = row_parts(&replay.refused_rows, "m5");
    let refused = &refused.last().unwrap()[0];
    assert_eq!(refused["type"], "tool", "{refused}");
    assert_eq!(refused["isError"], true, "{refused}");
    for parts in row_parts(&replay.refused_stored, "m5") {
        assert_eq!(parts[0], *refused);
    }
}
