//! The sample set `phone-reader-say-live-v3`: an agent's `say` message shown
//! as the model writes it. Its README says what each file shows.
//!
//! An app's display watch, with `acceptToolFrames` and `acceptMessageFrames`,
//! is opened on the chat of `say_samples`, whose plan gives the agent
//! prefrontal's `say`. A run then writes one message whole, answered; begins
//! a second that loses chunks to a gap and is withdrawn by a reset; and ends.
//! A reader without `acceptMessageFrames` sees the first `say` as a tool call.
//! A second run sends a `say` as a runner that streams no argument pieces
//! does (OpenCode 2): whole, when its call starts, while the step's next call
//! still runs. The frozen v1 predates two changes: that message, and an
//! answered message staying in a baseline until its message is stored.
//! `served_samples` says how the set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{chat, CATALOG, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

/// The message's text, as the model writes its arguments: split inside the
/// `text` key, and inside a `\u` escape.
const PIECES: [&str; 4] = [
    r#"{"reply_to":"m1","quote":"Did the build pass?","te"#,
    r#"xt":"Build passed. <Badge tone=\"success\">1,651 tests</Badge> \u00"#,
    r#"e9"#,
    r#"","level":"chat"}"#,
];

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

/// A chunk of `call`'s arguments in message `m8`; `tool` names it on the
/// chunk that begins them.
fn chunk(call: &str, tool: Option<&str>, text: &str) -> Value {
    let mut event = json!({"type": "tool_input_delta", "tool_call_id": call, "delta": text,
        "mid": "m8", "part": "0"});
    if let Some(tool) = tool {
        event["tool_name"] = json!(tool);
    }
    json!({"kind": "display", "event": event})
}

/// Every notice the watch sends until it has been quiet for a second.
async fn notices(served: &mut Served) -> Vec<Vec<u8>> {
    let mut bodies = Vec::new();
    while let Some((ty, body)) = served.next(1, Duration::from_secs(1)).await {
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&body)
        );
        // A tool frame's `asOfMs` is the computer's clock, fixed so the set's
        // bytes don't change from run to run.
        bodies.push(fixed_clock(body));
    }
    bodies
}

/// The frames of every incremental notice, in order.
fn frames(notices: &[Value]) -> Vec<Value> {
    notices
        .iter()
        .filter_map(|notice| notice["frames"].as_array())
        .flatten()
        .map(|sequenced| sequenced["frame"].clone())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_say_live_samples_are_what_the_reader_serves() {
    let (app, route) = chat(true);
    *route.run_state.lock().unwrap() = json!({"run_id": "r0", "state": "completed"});
    let mut served = Served::new("phone-reader-say-live-v3", app);
    let session = json!({"session": SESSION, "harness": "broca"});
    let mut watch_params = session.clone();
    watch_params["acceptToolFrames"] = json!(true);
    watch_params["acceptMessageFrames"] = json!(true);
    let watch = json!({"method": super::super::super::DISPLAY_WATCH, "params": watch_params});

    let mut kept: Vec<Value> = Vec::new();
    let keep_notices =
        |served: &mut Served, kept: &mut Vec<Value>, bodies: Vec<Vec<u8>>, from: &mut usize| {
            for body in bodies {
                kept.push(decoded(&body));
                served.keep_file(&format!("{:02}-watch-notice.json", *from), body);
                *from += 1;
            }
        };
    let mut next = 2;

    // 01, 02: the watch opens on the idle chat and sends its first notice. The
    // live feed opens with no plan answer kept, so it reads the chat's plan
    // and learns that its agent talks through `say`.
    served.keep_file(
        "01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(1, &watch).await;
    let opened = notices(&mut served).await;
    assert_eq!(opened.len(), 1, "the first notice");
    keep_notices(&mut served, &mut kept, opened, &mut next);
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(route.attaches.load(Ordering::Relaxed), 1);

    // The run starts, and the model writes the first message's arguments.
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    route
        .emit(control(json!({"type": "run_started", "run_id": "r1",
            "rich_ui": {"dialect": "1.0", "catalog_digest": CATALOG}})))
        .await;
    route.emit(chunk("call_live", Some("say"), PIECES[0])).await;
    for piece in &PIECES[1..] {
        route.emit(chunk("call_live", None, piece)).await;
    }
    // The call goes to its tool and is answered; another call's arguments
    // stream meanwhile and show nothing.
    route
        .emit(control(
            json!({"type": "tool_started", "mid": "m8", "tool_call_id": "call_live",
            "name": "say", "arguments": PIECES.concat(), "started_at": 1_794_400_001_000_u64,
            "call_key": "broca:call_live"}),
        ))
        .await;
    route
        .emit(control(
            json!({"type": "tool_finished", "mid": "m8", "tool_call_id": "call_live",
            "outcome": "ok", "output_bytes": 4, "finished_at": 1_794_400_001_200_u64}),
        ))
        .await;
    route
        .emit(chunk("call_read", Some("read"), r#"{"path":"gate.log"}"#))
        .await;
    let streamed = notices(&mut served).await;
    keep_notices(&mut served, &mut kept, streamed, &mut next);

    // A second message begins; a read without a cursor shows it so far, and
    // the first, answered, until its message is stored.
    route
        .emit(chunk("call_gap", Some("say"), r#"{"text":"Checking the"#))
        .await;
    let streamed = notices(&mut served).await;
    keep_notices(&mut served, &mut kept, streamed, &mut next);
    let mut read_params = session.clone();
    read_params["acceptToolFrames"] = json!(true);
    read_params["acceptMessageFrames"] = json!(true);
    let baseline_read = json!({"method": super::super::super::DISPLAY_READ, "params": read_params});
    let baseline = served.read(2, &baseline_read).await;
    assert_eq!(
        decoded(&baseline)["result"]["messages"],
        json!([{"messageID": "m8", "partKey": "0", "callId": "call_live",
                "callKey": "broca:call_live",
                "text": "Build passed. <Badge tone=\"success\">1,651 tests</Badge> é",
                "richUi": {"dialect": "1.0", "catalogDigest": CATALOG}},
            {"messageID": "m8", "partKey": "0", "callId": "call_gap", "text": "Checking the",
            "richUi": {"dialect": "1.0", "catalogDigest": CATALOG}}]),
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep(
        &format!("{next:02}-session.display_read-baseline"),
        &baseline_read,
        baseline,
    );
    next += 1;

    // Chunks are lost: the message freezes, and a reset withdraws it.
    route
        .emit(json!({"kind": "display", "event": {"type": "display_gap", "dropped": 2}}))
        .await;
    route.emit(chunk("call_gap", None, " logs")).await;
    route
        .emit(json!({"kind": "display", "event": {"type": "display_reset"}}))
        .await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "completed"});
    route
        .emit(control(json!({"type": "run_finished", "run_id": "r1"})))
        .await;
    let ended = notices(&mut served).await;
    keep_notices(&mut served, &mut kept, ended, &mut next);

    // A reader of tool frames alone sees the first `say` as a tool call, and
    // none of the messages' text.
    let mut tools_params = session.clone();
    tools_params["acceptToolFrames"] = json!(true);
    tools_params["sinceSeq"] = json!(0);
    let tools_read = json!({"method": super::super::super::DISPLAY_READ, "params": tools_params});
    let tools = served.read(3, &tools_read).await;
    let tool_frames: Vec<Value> = decoded(&tools)["result"]["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sequenced| sequenced["frame"].clone())
        .collect();
    assert!(
        tool_frames
            .iter()
            .all(|frame| frame["partType"] != "message" && frame["kind"] != "message"),
        "{tool_frames:?}"
    );
    assert_eq!(
        tool_frames
            .iter()
            .filter(|frame| frame["kind"] == "tool" && frame["callId"] == "call_live")
            .count(),
        2,
        "{tool_frames:?}"
    );
    // Its tool frames carry the computer's clock as `asOfMs`, fixed here so
    // the set's bytes don't change from run to run.
    served.keep(
        &format!("{next:02}-session.display_read-tools-only"),
        &tools_read,
        fixed_clock(tools),
    );

    next += 1;
    let first_run = kept.len();

    // A second run, on a runner that streams no argument pieces: the `say`
    // call starts with its whole arguments while the step's next call runs,
    // and its text shows then, as one chunk.
    *route.run_state.lock().unwrap() = json!({"run_id": "r2", "state": "active"});
    route
        .emit(control(json!({"type": "run_started", "run_id": "r2",
            "rich_ui": {"dialect": "1.0", "catalog_digest": CATALOG}})))
        .await;
    for (call, tool, arguments) in [
        (
            "call_whole",
            "say",
            r#"{"text":"Starting now.","level":"chat"}"#,
        ),
        ("call_bash", "bash", r#"{"command":"cargo test"}"#),
    ] {
        route
            .emit(control(
                json!({"type": "tool_started", "mid": "m9", "tool_call_id": call,
                "name": tool, "arguments": arguments, "started_at": 1_794_400_002_000_u64,
                "call_key": format!("thalamus-harness:m9/{call}")}),
            ))
            .await;
        if call == "call_whole" {
            route
                .emit(control(
                    json!({"type": "tool_finished", "mid": "m9", "tool_call_id": call,
                    "outcome": "ok", "output_bytes": 4, "finished_at": 1_794_400_002_100_u64}),
                ))
                .await;
        }
    }
    let streamed = notices(&mut served).await;
    keep_notices(&mut served, &mut kept, streamed, &mut next);
    // A reopened watch's baseline carries the answered message while its
    // step is unstored, beside the call still running.
    let baseline = served.read(4, &baseline_read).await;
    assert_eq!(
        decoded(&baseline)["result"]["messages"],
        json!([{"messageID": "m9", "callId": "call_whole",
            "callKey": "thalamus-harness:m9/call_whole", "text": "Starting now.",
            "richUi": {"dialect": "1.0", "catalogDigest": CATALOG}}]),
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep(
        &format!("{next:02}-session.display_read-baseline-unstored"),
        &baseline_read,
        fixed_clock(baseline),
    );
    next += 1;
    // The step's next call ends, and the runner stores the step: the page
    // shows the message now, so a baseline no longer carries it.
    route
        .emit(control(
            json!({"type": "tool_finished", "mid": "m9", "tool_call_id": "call_bash",
            "outcome": "ok", "output_bytes": 4, "finished_at": 1_794_400_009_000_u64}),
        ))
        .await;
    route
        .emit(control(json!({"type": "message_finished", "mid": "m9"})))
        .await;
    let streamed = notices(&mut served).await;
    keep_notices(&mut served, &mut kept, streamed, &mut next);
    let baseline = served.read(5, &baseline_read).await;
    assert!(
        decoded(&baseline)["result"].get("messages").is_none(),
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep(
        &format!("{next:02}-session.display_read-baseline-stored"),
        &baseline_read,
        fixed_clock(baseline),
    );
    let second: Vec<String> = frames(&kept[first_run..])
        .iter()
        .map(|frame| match frame["kind"].as_str().unwrap() {
            "display" => format!(
                "{} {}",
                frame["callId"].as_str().unwrap(),
                frame["chunk"].as_str().unwrap()
            ),
            "tool" => format!(
                "tool {} {}",
                frame["callId"].as_str().unwrap(),
                frame["phase"].as_str().unwrap()
            ),
            kind => kind.to_owned(),
        })
        .collect();
    assert_eq!(
        second,
        [
            "call_whole Starting now.",
            "tool call_bash running",
            "tool call_bash answered",
        ],
        "{second:?}"
    );

    // The watch's frames: the first message whole, as decoded; no tool frame
    // for a `say` and nothing for the other call's arguments; the second
    // message's start, frozen by the gap and withdrawn by the reset.
    let frames = frames(&kept[..first_run]);
    let message: String = frames
        .iter()
        .filter(|frame| frame["partType"] == "message" && frame["callId"] == "call_live")
        .map(|frame| {
            assert_eq!(frame["messageID"], "m8", "{frame}");
            assert_eq!(frame["partKey"], "0", "{frame}");
            assert_eq!(frame["richUi"]["catalogDigest"], CATALOG, "{frame}");
            frame["chunk"].as_str().unwrap()
        })
        .collect();
    assert_eq!(
        message,
        "Build passed. <Badge tone=\"success\">1,651 tests</Badge> é"
    );
    assert!(
        frames
            .iter()
            .all(|frame| frame["kind"] != "tool" && frame["callId"] != "call_read"),
        "{frames:?}"
    );
    let rest: Vec<String> = frames
        .iter()
        .filter(|frame| frame["callId"] != "call_live")
        .map(|frame| match frame["kind"].as_str().unwrap() {
            "message" if frame["frozen"] == true => "frozen".to_owned(),
            "message" => "withdrawn".to_owned(),
            "display" => format!("text {}", frame["chunk"].as_str().unwrap()),
            kind => kind.to_owned(),
        })
        .collect();
    assert_eq!(
        rest,
        [
            "text Checking the",
            "display_gap",
            "frozen",
            "display_gap",
            "withdrawn",
            "display_end",
        ],
        "{frames:?}"
    );
    served.check();
}

/// A running `say` is a message from its first words in both live feeds, also
/// when the chat's plan can't be read: the run says how its agent talks, and
/// while nothing says it, a call with that name counts as a message. The plan
/// decides only for a run that names no method.
#[tokio::test(start_paused = true)]
async fn a_running_say_is_a_message_before_the_plan_was_read() {
    for (method, plan, is_message) in [
        (json!("say"), false, true),
        (json!("say"), true, true),
        (Value::Null, false, true),
        (Value::Null, true, false),
    ] {
        let case = format!("{method} {plan}");
        // The plan that can be read gives the agent no `say`.
        let (app, route) = chat(false);
        if !plan {
            *route.plan_view.lock().unwrap() = None;
        }
        *route.run_state.lock().unwrap() = json!({"run_id": "r0", "state": "completed"});
        let mut served = Served::new("phone-reader-say-live-v3", app.clone());
        let session = json!({"session": SESSION, "harness": "broca", "acceptToolFrames": true,
            "acceptMessageFrames": true});
        let watch = json!({"method": super::super::super::DISPLAY_WATCH, "params": session});
        served.send(1, &watch).await;
        notices(&mut served).await;
        let ask = json!({"session": SESSION, "harness": "broca", "count": 50});
        let list = || crate::app_reader::chat_list::read(&app, &ask);
        list().await.unwrap();
        *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
        let words = r#"{"text":"On it."}"#;
        // The watch and the list have a subscription each.
        let feeds = route.senders.lock().unwrap().clone();
        for event in [
            control(json!({"type": "run_started", "run_id": "r1", "reply_method": method})),
            chunk("call_live", Some("say"), words),
            control(json!({"type": "tool_started", "mid": "m8",
                "tool_call_id": "call_live", "name": "say", "arguments": words,
                "started_at": 1_794_400_001_000_u64, "call_key": "broca:call_live"})),
        ] {
            for feed in &feeds {
                feed.send(Ok(event.clone())).await.unwrap();
            }
        }
        let bodies = notices(&mut served).await;
        let bodies: Vec<Value> = bodies.iter().map(|body| decoded(body)).collect();
        let calls = frames(&bodies)
            .iter()
            .filter(|frame| frame["callId"] == "call_live" && frame["tool"] == "say")
            .count();
        assert_eq!(calls == 0, is_message, "{case}: {bodies:?}");
        let list = list().await.unwrap();
        let entries = list["entries"].as_array().unwrap();
        let entry = entries.iter().find(|entry| entry["message"] == "m8");
        let kind = if is_message { "say" } else { "call" };
        assert_eq!(entry.unwrap()["kind"], kind, "{case}: {list}");
    }
}
