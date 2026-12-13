//! The sample set `phone-reader-ordered-v2`: the apps' ordered feed
//! (`acceptOrderedFrames`), as a display watch and page reads serve it. Its
//! README says what each file shows.
//!
//! Recorded cases come from Model Runner's `block_order` streams
//! (`tests/data/broca-block-order-v1.1/`, copied unchanged): an Anthropic, a
//! Gemini and two OpenAI Responses replies (one whose reasoning has a summary,
//! one without), an OpenAI Chat reply the runner leaves unordered, a reset
//! that withdraws a dropped call, and a watch attaching mid-step.
//! The frozen `phone-reader-ordered-v1` came from Model Runner's first
//! recording, whose Responses reasoning was announced as a block apps don't
//! draw, and its message state frames named no message, so Occipital no longer
//! serves it. The cases the apps
//! asked for that no recording holds yet (a `say` around a call, five blocks of
//! one step, a call announced before its tool, a replayed call, a gap) feed
//! contract-shaped events to the chat of `say_samples`, whose agent talks
//! through `say`. Every reply byte is what the module's handlers serve.
//! `served_samples` says how the set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{chat, OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-ordered-v2";

fn recording() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-block-order-v1.1")
}

fn recorded(name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(recording().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

fn stream(name: &str) -> Vec<Value> {
    std::fs::read_to_string(recording().join(name))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn the_block_order_recording_keeps_its_checksums() {
    let sums = std::fs::read(recording().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("4a8414c4"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(recording().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Every recorded frame decodes and keeps the feed, opted in or not.
#[test]
fn every_recorded_frame_keeps_the_feed() {
    for line in std::fs::read_to_string(recording().join("SHA256SUMS"))
        .unwrap()
        .lines()
    {
        let (_, name) = line.split_once("  ").unwrap();
        if !name.ends_with(".jsonl") {
            continue;
        }
        let source = BrocaSource::new(resolved(), FakeRoute::new());
        for (index, frame) in stream(name).into_iter().enumerate() {
            assert!(source.observe(frame), "{name}:{index} ended the feed");
        }
    }
}

/// Model Runner's display history now shows a Responses reasoning summary as a
/// `reasoning` part. Occipital reads display history only for the person's
/// rows (their `clientMessageId`), so every family's page still decodes and
/// its replies are left to `session.read`.
#[test]
fn every_display_history_page_decodes() {
    for family in [
        "anthropic",
        "gemini",
        "openai_chat",
        "openai_responses",
        "openai_responses_no_summary",
    ] {
        let page: DisplayPage =
            serde_json::from_value(recorded(&format!("{family}.session_history.display.json")))
                .unwrap_or_else(|error| panic!("{family}: {error}"));
        assert!(
            page.messages
                .iter()
                .any(|entry| entry.row.role == "assistant"),
            "{family}"
        );
    }
}

/// A page read by an app on the ordered feed names the `live_id` of each row
/// the chat streamed under one, from Pi's recorded reply
/// (`tests/data/thalamus-block-order-v1/`), so the app can join a stored row
/// that reaches it before the `rekey` frame. Other readers' pages, and pages
/// without such a row, are as before.
#[tokio::test]
async fn an_ordered_page_names_each_stored_live_id() {
    let (app, route) = recorded_chat();
    // The stored reply, as Model Runner's recording holds it, under the `mid`
    // Pi stored it as.
    let mut stored = recorded("anthropic.session_read.display_facts.json")["messages"]
        .as_array()
        .unwrap()
        .clone();
    stored[0]["mid"] = json!("e5fe8ee1");
    *route.entries.lock().unwrap() = stored.clone();
    let pi: Value = serde_json::from_slice(
        &std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/thalamus-block-order-v1/pi.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let runner = app.resolver.display_runner(SESSION, None).await.unwrap();
    let display = app.display.runner(&runner);
    let mut live_id = None;
    for frame in pi["live"].as_array().unwrap() {
        if let Some(id) = frame["event"]["live_id"].as_str() {
            live_id.get_or_insert_with(|| id.to_owned());
        }
        if let Some(input) = occipital_app_reader::display_events::map(frame) {
            display.ingest(SESSION, input);
        }
    }
    let page = |ordered: bool| {
        let mut params = json!({"session": SESSION, "harness": "broca", "limit": 20});
        if ordered {
            params["acceptOrderedFrames"] = json!(true);
        }
        params
    };
    let ordered = app
        .read(super::super::super::TRANSCRIPT_PAGE, page(true))
        .await
        .unwrap();
    assert_eq!(
        ordered["liveIDs"],
        json!([{"liveID": live_id.unwrap(), "messageID": "e5fe8ee1"}]),
        "{ordered}"
    );
    let plain = app
        .read(super::super::super::TRANSCRIPT_PAGE, page(false))
        .await
        .unwrap();
    assert!(plain.get("liveIDs").is_none(), "{plain}");
    stored[0]["mid"] = json!("another");
    *route.entries.lock().unwrap() = stored;
    route.history.fetch_add(1, Ordering::Relaxed);
    let other = app
        .read(super::super::super::TRANSCRIPT_PAGE, page(true))
        .await
        .unwrap();
    assert!(other.get("liveIDs").is_none(), "{other}");
}

fn display(event: Value) -> Value {
    json!({"kind": "display", "event": event})
}

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

/// Every notice the watch opened under request id `corr` sends until it has
/// been quiet for a second.
async fn notices(served: &mut Served, corr: u64) -> Vec<Vec<u8>> {
    let mut bodies = Vec::new();
    while let Some((ty, body)) = served.next(corr, Duration::from_secs(1)).await {
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&body)
        );
        bodies.push(fixed_clock(body));
    }
    bodies
}

/// What the ordered feed showed, one line per frame, in arrival order.
fn feed(bodies: &[Vec<u8>]) -> Vec<String> {
    bodies
        .iter()
        .flat_map(|body| {
            let notice = decoded(body);
            let notice = notice.get("result").cloned().unwrap_or(notice);
            match (notice.get("frames"), notice.get("frame")) {
                (Some(frames), _) => frames.as_array().cloned().unwrap_or_default(),
                (None, Some(frame)) => vec![json!({"frame": frame})],
                _ => Vec::new(),
            }
        })
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            let order = frame
                .get("order")
                .map_or("-".to_owned(), |order| order.to_string());
            match frame["kind"].as_str().unwrap_or_default() {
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

/// The ordered watch request every case opens.
fn ordered_watch() -> Value {
    json!({"method": super::super::super::DISPLAY_WATCH, "params": {"session": SESSION,
        "harness": "broca", "acceptToolFrames": true, "acceptMessageFrames": true,
        "acceptOrderedFrames": true}})
}

/// A chat on a runner declaring `block_order`, with the recorded run's
/// stored messages served at `moment` once the run ended.
fn recorded_chat() -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "live_events",
        "read_display_facts",
        "block_order",
    ]));
    route.entries.lock().unwrap().clear();
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route.clone())),
        ),
    )));
    (app, route)
}

/// Open the ordered watch `corr` on `app`'s chat, wait for its live feed,
/// feed it `frames`, and keep every notice as `<case>-NN-watch-notice.json`.
async fn watch_case(
    served: &mut Served,
    route: &FakeRoute,
    case: &str,
    corr: u64,
    frames: &[Value],
) -> Vec<Vec<u8>> {
    let watch = ordered_watch();
    served.keep_file(
        &format!("{case}-01-session.display_watch.request.json"),
        watch.to_string().into_bytes(),
    );
    served.send(corr, &watch).await;
    let mut kept = notices(served, corr).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) >= 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    for frame in frames {
        route.emit(frame.clone()).await;
    }
    kept.extend(notices(served, corr).await);
    for (index, body) in kept.iter().enumerate() {
        served.keep_file(
            &format!("{case}-{:02}-watch-notice.json", index + 2),
            body.clone(),
        );
    }
    served.cancel(corr);
    kept
}

/// The tools a served page's reply rows call, with each part's order.
fn page_orders(page: &[u8]) -> Vec<(String, Option<u64>)> {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "assistant")
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .map(|part| {
            (
                part["type"].as_str().unwrap_or_default().to_owned(),
                part.get("order").and_then(Value::as_u64),
            )
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_ordered_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    let mut next = || {
        corr += 10;
        corr
    };
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}});

    // Recorded: each family's reply, then the page once stored.
    for (case, family, ordered) in [
        ("anthropic", "anthropic", true),
        ("gemini", "gemini", true),
        ("openai-responses", "openai_responses", true),
        (
            "openai-responses-no-summary",
            "openai_responses_no_summary",
            true,
        ),
        ("openai-chat-unordered", "openai_chat", false),
    ] {
        let (app, route) = recorded_chat();
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        let frames = stream(&format!("{family}.subscribe.block_order.jsonl"));
        let watched = watch_case(served, &route, case, next(), &frames).await;
        let shown = feed(&watched);
        let read = recorded(&format!("{family}.session_read.display_facts.json"));
        *route.entries.lock().unwrap() = read["messages"].as_array().unwrap().clone();
        route
            .history
            .store(read["history_version"].as_u64().unwrap(), Ordering::Relaxed);
        *route.incarnation.lock().unwrap() = read["incarnation"].as_str().unwrap().to_owned();
        let reply = served.read(next(), &page).await;
        let stored = page_orders(&reply);
        served.keep(&format!("{case}-page"), &page, reply);
        if ordered {
            // The reply's blocks are announced before its call runs, and each
            // stored part sits at an order announced live: the live view and
            // the stored row place the same blocks.
            let announced: Vec<u64> = shown
                .iter()
                .take_while(|line| !line.starts_with("tool"))
                .filter_map(|line| line.strip_prefix("block "))
                .filter_map(|line| line.split(' ').next()?.parse().ok())
                .collect();
            assert!(!announced.is_empty(), "{case}: {shown:?}");
            for (_, order) in &stored {
                let order = order.unwrap_or_else(|| panic!("{case}: {stored:?}"));
                assert!(announced.contains(&order), "{case}: {shown:?} {stored:?}");
            }
        } else {
            // The wait rule: nothing of the unordered reply streams; only the
            // call of its stored message is shown.
            assert!(
                shown
                    .iter()
                    .all(|line| line.starts_with("tool") || line.starts_with("display_")),
                "{case}: {shown:?}"
            );
            assert!(
                stored.iter().all(|(_, order)| order.is_none()),
                "{case}: {stored:?}"
            );
        }
    }
    let mut recorder = served.unwrap();
    let served = &mut recorder;

    // Recorded: a reset withdraws a call dropped before storage, and the
    // reply is announced again from 0.
    let (app, route) = recorded_chat();
    served.serve_with(app);
    let reset = watch_case(
        served,
        &route,
        "reset",
        next(),
        &stream("reset.subscribe.block_order.jsonl"),
    )
    .await;
    let shown = feed(&reset);
    let gap = shown
        .iter()
        .rposition(|line| line == "display_gap")
        .unwrap();
    assert_eq!(
        shown[gap + 1..],
        ["block 0 text", "text 0 final answer", "display_end"]
    );

    // Recorded: a watch attaching mid-step gets the runner's snapshot; a read
    // with no cursor then places every live block.
    let (app, route) = recorded_chat();
    served.serve_with(app);
    watch_case(
        served,
        &route,
        "attach",
        next(),
        &stream("attach.subscribe.snapshot.jsonl"),
    )
    .await;
    let baseline_read = json!({"method": super::super::super::DISPLAY_READ, "params": {
        "session": SESSION, "harness": "broca", "acceptToolFrames": true,
        "acceptMessageFrames": true, "acceptOrderedFrames": true}});
    let baseline = fixed_clock(served.read(next(), &baseline_read).await);
    let blocks: Vec<(u64, String)> = decoded(&baseline)["result"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| {
            (
                block["order"].as_u64().unwrap(),
                block["blockKind"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        blocks,
        [
            (0, "reasoning".into()),
            (2, "text".into()),
            (3, "tool".into())
        ]
    );
    served.keep("attach-baseline", &baseline_read, baseline);

    // Contract-shaped: the chat's agent talks through `say`.
    let say_chunk = |order: u32, call: &str, first: bool, delta: &str| {
        let mut event = json!({"type": "tool_input_delta", "tool_call_id": call,
            "delta": delta, "mid": "m8", "order": order, "part": order.to_string()});
        if first {
            event["tool_name"] = json!("say");
        }
        display(event)
    };
    let block = |order: u32, kind: &str| {
        display(json!({"type": "block_started", "mid": "m8", "order": order, "kind": kind}))
    };
    let call_block = |order: u32, call: &str, name: Option<&str>| {
        let mut event = json!({"type": "block_started", "mid": "m8", "order": order,
            "kind": "tool_call", "tool_call_id": call});
        if let Some(name) = name {
            event["name"] = json!(name);
        }
        display(event)
    };
    let started = |call: &str, tool: &str, order: u32| {
        control(
            json!({"type": "tool_started", "mid": "m8", "tool_call_id": call,
            "name": tool, "arguments": "{}", "started_at": 1_794_400_001_000_u64,
            "order": order}),
        )
    };
    let finished = |call: &str, outcome: &str| {
        control(
            json!({"type": "tool_finished", "mid": "m8", "tool_call_id": call,
            "outcome": outcome, "output_bytes": 4, "finished_at": 1_794_400_002_000_u64}),
        )
    };
    let text = |order: u32, kind: &str, words: &str| {
        display(
            json!({"type": kind, "mid": "m8", "delta": words, "order": order,
            "part": order.to_string()}),
        )
    };
    let run_started = control(json!({"type": "run_started", "run_id": "r1"}));
    let stored = control(json!({"type": "message_finished", "mid": "m8"}));
    let cases: Vec<(&str, Vec<Value>, Vec<&str>)> = vec![
        (
            "say-before-streaming-call",
            vec![
                run_started.clone(),
                call_block(0, "s1", Some("say")),
                say_chunk(0, "s1", true, r#"{"text":"On it"#),
                call_block(1, "c1", Some("bash")),
                say_chunk(0, "s1", false, r#"."}"#),
                stored.clone(),
                started("c1", "bash", 1),
            ],
            vec![
                "block 0 message",
                "message 0 On it",
                "block 1 tool",
                "message 0 .",
                "tool 1 c1 running",
            ],
        ),
        (
            "call-before-one-chunk-say",
            vec![
                run_started.clone(),
                call_block(0, "p1", Some("peer_send")),
                call_block(1, "s1", Some("say")),
                say_chunk(1, "s1", true, r#"{"text":"Sent."}"#),
                stored.clone(),
                started("p1", "peer_send", 0),
                finished("p1", "ok"),
            ],
            vec![
                "block 0 tool",
                "block 1 message",
                "message 1 Sent.",
                "tool 0 p1 running",
                "tool 0 p1 answered",
            ],
        ),
        (
            "five-blocks",
            vec![
                run_started.clone(),
                block(0, "text"),
                text(0, "text_delta", "Before"),
                call_block(1, "c1", Some("read")),
                call_block(2, "c2", Some("bash")),
                block(3, "reasoning"),
                text(3, "reasoning_delta", "Thinking"),
                block(4, "text"),
                text(4, "text_delta", "After"),
            ],
            vec![
                "block 0 text",
                "text 0 Before",
                "block 1 tool",
                "block 2 tool",
                "block 3 reasoning",
                "reasoning 3 Thinking",
                "block 4 text",
                "text 4 After",
            ],
        ),
        (
            "say-announced-as-call",
            vec![
                run_started.clone(),
                call_block(0, "s1", None),
                say_chunk(0, "s1", true, r#"{"text":"Hi"#),
                finished("s1", "error"),
            ],
            vec![
                "block 0 tool",
                "block 0 message",
                "message 0 Hi",
                "state 0 withdrawn",
            ],
        ),
        (
            "replayed-call-before-its-block",
            vec![
                run_started.clone(),
                started("c1", "bash", 0),
                call_block(0, "c1", Some("bash")),
            ],
            vec!["block 0 tool", "tool 0 c1 running"],
        ),
        (
            "gap",
            vec![
                run_started.clone(),
                block(0, "text"),
                text(0, "text_delta", "Before"),
                block(1, "reasoning"),
                display(json!({"type": "display_gap"})),
                text(0, "text_delta", " lost"),
                block(2, "text"),
            ],
            vec![
                "block 0 text",
                "text 0 Before",
                "block 1 reasoning",
                "display_gap",
            ],
        ),
    ];
    for (case, frames, expected) in cases {
        let (app, route) = chat(true);
        served.serve_with(app);
        let watched = watch_case(served, &route, case, next(), &frames).await;
        let shown: Vec<String> = feed(&watched)
            .into_iter()
            .filter(|line| line != "display_gap" || case == "gap")
            .collect();
        let tail = &shown[shown.len().saturating_sub(expected.len())..];
        assert_eq!(tail, expected.as_slice(), "{case}: {shown:?}");
    }
    recorder.check();
}
