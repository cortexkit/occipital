//! The sample set `phone-reader-reply-method-v5`: how each reply was meant to
//! reach the person (runner contract §9.28), as the apps read it before any
//! runner records it. The replies are made up for the set and fed through
//! Chat Views' real handlers: a runner that declares `reply_method` serves
//! them as recorded, so rows carry `replyMethod`, live words and baselines
//! carry the method of the step writing them, and `turnSaid` decides each
//! turn whose method is unknown (`occipital_app_reader::turns`). Its README
//! says what each file shows.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::{pin, reserved};
use super::*;
use crate::display::store::DisplayStore;
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_test_support::ScratchDir;
use subc_protocol::FrameType;

/// v1 to v4 are frozen. v2 added the ordered feed and both feeds'
/// baselines with a `say` message being written; v3 added a chat of imported
/// history whose newest turn ends it, and the first chat's newest page asking
/// for `turnEnds` too; v4's ordered notices and reads name their `mode`; v5
/// shows every text part of a `text` reply in Simple pages (Simple rule 5).
const SET: &str = "phone-reader-reply-method-v5";

fn entry(ordinal: u64, run: Option<(&str, bool)>, message: Value) -> Value {
    let mut entry = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
        "written_at": 1_000 * ordinal, "message": message});
    if let Some((run, last)) = run {
        entry["run"] = json!({"run_id": run, "episode": "e1", "final": last});
    }
    entry
}

fn person(ordinal: u64, run: Option<&str>, words: &str) -> Value {
    entry(
        ordinal,
        run.map(|run| (run, false)),
        json!({"role": "user", "content": [{"type": "text", "text": words}]}),
    )
}

fn reply(ordinal: u64, run: (&str, bool), method: Option<&str>, content: Value) -> Value {
    let mut reply = entry(
        ordinal,
        Some(run),
        json!({"role": "assistant", "content": content}),
    );
    if let Some(method) = method {
        reply["reply_method"] = json!(method);
    }
    reply
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn call(id: &str, tool: &str, input: Value) -> Value {
    json!({"type": "tool_call", "tool_call_id": id, "tool_name": tool, "input": input})
}

fn result(ordinal: u64, run: &str, id: &str, output: &str) -> Value {
    entry(
        ordinal,
        Some((run, false)),
        json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": id,
            "output": {"kind": "text", "text": output}, "is_error": false}]}),
    )
}

/// Each call's key and pin, as a runner serving call identity stores them.
fn keyed(mut entry: Value, id: &str, tool: &str) -> Value {
    entry["tool_times"] = json!([{"tool_call_id": id, "started_at": 1_500, "finished_at": 1_600,
        "call_key": format!("ck_{id}"), "schema_pin": pin(tool, 's')}]);
    entry
}

/// The chat. Imported history with no run ids, `m1` and `m2`; then four
/// runs. `r1` and `r2` were written before the runner recorded methods: `r1`
/// sends a `say` message, which prefrontal's record marks as its, and ends
/// with a note; `r2` sends none and ends with its plain answer. `r3` records
/// `text` and `r4` records `say`.
fn entries() -> Vec<Value> {
    vec![
        person(1, None, "Is the old report done?"),
        entry(
            2,
            None,
            json!({"role": "assistant", "content": [text("Yes, it's in docs/report.md.")]}),
        ),
        person(3, Some("r1"), "Did the build pass?"),
        keyed(
            reply(
                4,
                ("r1", false),
                None,
                json!([
                    text("Checking."),
                    call("c1", "say", json!({"text": "Build passed."}))
                ]),
            ),
            "c1",
            "say",
        ),
        result(5, "r1", "c1", "sent"),
        reply(
            6,
            ("r1", true),
            None,
            json!([text("Logged it in the notes.")]),
        ),
        person(7, Some("r2"), "What changed?"),
        keyed(
            reply(
                8,
                ("r2", false),
                None,
                json!([
                    text("Reading the diff."),
                    call("c2", "read", json!({"path": "a.diff"}))
                ]),
            ),
            "c2",
            "read",
        ),
        result(9, "r2", "c2", "a.rs, b.rs"),
        reply(
            10,
            ("r2", true),
            None,
            json!([text("Two files changed: a.rs and b.rs.")]),
        ),
        person(11, Some("r3"), "Summarize it."),
        reply(
            12,
            ("r3", true),
            Some("text"),
            json!([text("Two small files.")]),
        ),
        person(13, Some("r4"), "Tell me when it's merged."),
        keyed(
            reply(
                14,
                ("r4", false),
                Some("say"),
                json!([call("c4", "say", json!({"text": "Merged."}))]),
            ),
            "c4",
            "say",
        ),
        result(15, "r4", "c4", "sent"),
        reply(16, ("r4", true), Some("say"), json!([text("sent")])),
    ]
}

/// The plan in force now: prefrontal's `say`. It decides nothing about the
/// rows; `session.details` alone reads it.
fn plan() -> Value {
    json!({"generation": 3, "applied_at_ms": 1_794_400_000_000_u64,
        "system": {"text": "Talk to the person through say."},
        "tools": [{"name": "say", "description": "Send the person a message.",
            "input_schema": {"type": "object", "properties": {"text": {"type": "string"}}},
            "provider": "prefrontal"}],
        "as_planned": true})
}

struct Chat {
    app: Arc<super::super::super::AppReader>,
    route: Arc<FakeRoute>,
    _dir: ScratchDir,
    _task: tokio::task::JoinHandle<()>,
}

/// An app reading the chat, on a runner that declares `reply_method`, with
/// prefrontal's message record for `r1`'s `say` call.
fn chat() -> Chat {
    let dir = ScratchDir::new("occipital-reply-method");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let record = DisplayWrite::new(
        reserved("broca"),
        "ck_c1",
        DisplayKind::Message,
        pin("say", 's'),
        json!({"v": 1, "reply_to": "m3", "media": [], "level": "chat"})
            .as_object()
            .unwrap()
            .clone(),
    );
    store.write(&reserved("prefrontal"), &record, 1).unwrap();
    let (call_pins, task) = crate::display::call_pins::start(store, None);
    let slot = crate::display::call_pins::CallPinSlot::default();
    let _ = slot.set(call_pins);
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries();
    *route.run_state.lock().unwrap() = json!({"run_id": "r4", "state": "completed"});
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plans",
        "plan_view",
        "live_events",
        "read_display_facts",
        "reply_method",
        "block_order",
    ]));
    *route.plan_view.lock().unwrap() = Some(Ok(plan()));
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route.clone())),
        )
        .with_call_pins(slot),
    )));
    Chat {
        app,
        route,
        _dir: dir,
        _task: task,
    }
}

fn page(extra: Value) -> Value {
    let mut params = json!({"session": SESSION, "harness": "broca", "limit": 20,
        "acceptTurnSaid": true});
    for (key, value) in extra.as_object().unwrap() {
        params[key] = value.clone();
    }
    json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": params})
}

/// Each row of a page as `id method: part kinds`.
fn rows(reply: &[u8]) -> Vec<String> {
    decoded(reply)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let kinds: Vec<&str> = row["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| part["type"].as_str().unwrap())
                .collect();
            format!(
                "{} {}: {}",
                row["messageId"].as_str().unwrap(),
                row["replyMethod"].as_str().unwrap_or("-"),
                kinds.join(" ")
            )
        })
        .collect()
}

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

fn delta(mid: &str, words: &str) -> Value {
    json!({"kind": "display", "event": {"type": "text_delta", "mid": mid, "delta": words}})
}

/// Every notice the watch sent as request `corr` sends, until it has been
/// quiet for a second.
pub(super) async fn notices(served: &mut Served, corr: u64) -> Vec<Vec<u8>> {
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

/// The reply words the notices carry, as `chunk method`, in arrival order.
pub(super) fn words(bodies: &[Vec<u8>]) -> Vec<String> {
    bodies
        .iter()
        .flat_map(|body| {
            decoded(body)["frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|sequenced| sequenced["frame"]["kind"] == "display")
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            format!(
                "{} {}",
                frame["chunk"].as_str().unwrap(),
                frame["replyMethod"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

pub(super) async fn attached(route: &FakeRoute, count: usize) {
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) >= count {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("the live feed never attached");
}

#[tokio::test(start_paused = true)]
async fn the_reply_method_samples_are_what_the_reader_serves() {
    let c = chat();
    let mut served = Served::new(SET, c.app.clone());

    // 01: every row carries the method its runner recorded, and the `say`
    // calls draw by it: `r1`'s by prefrontal's record, `r4`'s by its method.
    // `turnSaid` names each turn whose method is unknown: the imported one
    // sent nothing, `r1` sent a message, `r2` none. `r3` and `r4` record
    // their method, so it names neither.
    let newest = page(json!({}));
    let reply = served.read(1, &newest).await;
    assert_eq!(
        rows(&reply),
        [
            "m1 -: text",
            "m2 -: text",
            "m3 -: text",
            "m4 -: text message",
            "m5 -: ",
            "m6 -: text",
            "m7 -: text",
            "m8 -: text tool",
            "m9 -: ",
            "m10 -: text",
            "m11 -: text",
            "m12 text: text",
            "m13 -: text",
            "m14 say: message",
            "m15 -: ",
            "m16 say: text",
        ],
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(
        decoded(&reply)["result"]["turnSaid"],
        json!({"m2": false, "m6": true, "m10": false})
    );
    served.keep("01-newest-page", &newest, reply);

    // 02: a page holding only the end of `r1`: its message sits on the page
    // before. Chat Views reads the run back, so `turnSaid` still says it sent
    // one.
    let split = page(json!({"beforeOrdinal": 7, "limit": 2}));
    let reply = served.read(2, &split).await;
    assert_eq!(rows(&reply), ["m5 -: ", "m6 -: text"]);
    assert_eq!(decoded(&reply)["result"]["turnSaid"], json!({"m6": true}));
    served.keep("02-page-split-after-say", &split, reply);

    // 03: the end of `r2`, which sent no message. `r1`'s message before it is
    // another turn's, so it doesn't count.
    let split = page(json!({"beforeOrdinal": 11, "limit": 2}));
    let reply = served.read(3, &split).await;
    assert_eq!(rows(&reply), ["m9 -: ", "m10 -: text"]);
    assert_eq!(decoded(&reply)["result"]["turnSaid"], json!({"m10": false}));
    served.keep("03-page-split-no-say", &split, reply);

    // 04: without the opt-in, no `turnSaid`.
    let plain = page(json!({}));
    let mut plain_params = plain.clone();
    plain_params["params"]
        .as_object_mut()
        .unwrap()
        .remove("acceptTurnSaid");
    let reply = served.read(4, &plain_params).await;
    assert!(decoded(&reply)["result"].get("turnSaid").is_none());
    served.keep("04-newest-page-without-opt-in", &plain_params, reply);

    // 05: the Simple view shows each turn's final plain answer where the
    // method is `text`, or unknown with no message in the turn: `m2`, `m10`
    // and `m12`, each trimmed to that text. `r1` sent a message, so its note
    // `m6` stays out, and `r4` answers through `say`.
    let simple = page(json!({"view": "simple"}));
    let reply = served.read(5, &simple).await;
    assert_eq!(
        rows(&reply),
        [
            "m1 -: text",
            "m2 -: text",
            "m3 -: text",
            "m4 -: message",
            "m7 -: text",
            "m10 -: text",
            "m11 -: text",
            "m12 text: text",
            "m13 -: text",
            "m14 say: message",
        ],
        "{}",
        String::from_utf8_lossy(&reply)
    );
    served.keep("05-simple-page", &simple, reply);

    // 06: a display watch while `r5` runs. It starts under `text`; a plan
    // applied between steps clears the method (`null`), and the next sets
    // `say`. Each word carries the method of the step that wrote it.
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": {"session": SESSION, "harness": "broca",
            "acceptToolFrames": true, "acceptMessageFrames": true}});
    served.keep_file(
        "06-watch-01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(6, &watch).await;
    let mut heard = notices(&mut served, 6).await;
    attached(&c.route, 1).await;
    *c.route.run_state.lock().unwrap() = json!({"run_id": "r5", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r5", "reply_method": "text"})),
        delta("m17", "Looking at the gate. "),
        control(json!({"type": "message_finished", "mid": "m17"})),
        control(json!({"type": "reply_method_changed", "reply_method": null})),
        delta("m18", "Still looking. "),
        control(json!({"type": "message_finished", "mid": "m18"})),
        control(json!({"type": "reply_method_changed", "reply_method": "say"})),
        delta("m19", "Noting it."),
    ] {
        c.route.emit(event).await;
        heard.extend(notices(&mut served, 6).await);
    }
    assert_eq!(
        words(&heard),
        [
            "Looking at the gate.  text",
            "Still looking.  -",
            "Noting it. say"
        ],
        "{heard:?}"
    );
    for (at, body) in heard.iter().enumerate() {
        served.keep_file(&format!("06-watch-{:02}-notice.json", at + 2), body.clone());
    }

    // 07: a read with no cursor now: its baseline carries the method in
    // force.
    let read = json!({"method": super::super::super::DISPLAY_READ,
        "params": {"session": SESSION, "harness": "broca",
            "acceptToolFrames": true, "acceptMessageFrames": true}});
    let baseline = fixed_clock(served.read(7, &read).await);
    assert_eq!(
        decoded(&baseline)["result"]["frame"]["replyMethod"],
        "say",
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep("07-baseline", &read, baseline);
    served.cancel(6);

    check_ordered(&mut served).await;
    check_imported(&mut served).await;
    check_text_turns(&mut served).await;
    served.check();
}

/// A part's words, by type, of each row of a page, as `id: type words`.
fn words_of(reply: &[u8]) -> Vec<String> {
    decoded(reply)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let parts: Vec<String> = row["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| format!("{} {}", part["type"].as_str().unwrap(), part["text"]))
                .collect();
            format!(
                "{}: {}",
                row["messageId"].as_str().unwrap(),
                parts.join(" | ")
            )
        })
        .collect()
}

/// v5's cases. 15 and 16: a turn recorded `text` that speaks between its
/// calls, read in the Simple view while it runs and once it has ended, and
/// a turn of the same shape recorded `say` as the control. A row written
/// under `text` shows every text part with words as soon as it is stored;
/// a block of only spaces shows nothing.
async fn check_text_turns(served: &mut Served) {
    let c = chat();
    let mut entries = vec![
        person(1, Some("r1"), "Why does the build fail?"),
        keyed(
            reply(
                2,
                ("r1", false),
                Some("text"),
                json!([
                    text("Reading the log."),
                    call("c1", "read", json!({"path": "test.log"}))
                ]),
            ),
            "c1",
            "read",
        ),
        result(3, "r1", "c1", "timeout in suite"),
        keyed(
            reply(
                4,
                ("r1", false),
                Some("text"),
                json!([
                    text(" \n"),
                    text("The test times out. Fixing it."),
                    call("c2", "bash", json!({"command": "cargo test"}))
                ]),
            ),
            "c2",
            "bash",
        ),
        result(5, "r1", "c2", "ok"),
    ];
    *c.route.entries.lock().unwrap() = entries.clone();
    *c.route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "running"});
    served.serve_with(c.app.clone());

    // 15: while `r1` runs, its words between calls already show, each row
    // trimmed to its text parts with words.
    let simple = page(json!({"view": "simple"}));
    let body = served.read(15, &simple).await;
    assert_eq!(
        words_of(&body),
        [
            r#"m1: text "Why does the build fail?""#,
            r#"m2: text "Reading the log.""#,
            r#"m4: text "The test times out. Fixing it.""#,
        ],
        "{}",
        String::from_utf8_lossy(&body)
    );
    served.keep("15-text-turn-running-simple-page", &simple, body);

    // 16: `r1` has ended with its last words, and `r2`, the same shape
    // recorded `say`, shows only its message.
    entries.extend([
        reply(
            6,
            ("r1", true),
            Some("text"),
            json!([text("Fixed: the suite passes.")]),
        ),
        person(7, Some("r2"), "And the docs?"),
        keyed(
            reply(
                8,
                ("r2", false),
                Some("say"),
                json!([
                    text("Checking the docs."),
                    call("c3", "say", json!({"text": "The docs are current."}))
                ]),
            ),
            "c3",
            "say",
        ),
        result(9, "r2", "c3", "sent"),
        reply(10, ("r2", true), Some("say"), json!([text("Logged it.")])),
    ]);
    *c.route.entries.lock().unwrap() = entries;
    c.route.history.store(8, Ordering::Relaxed);
    *c.route.run_state.lock().unwrap() = json!({"run_id": "r2", "state": "completed"});
    let body = served.read(16, &simple).await;
    assert_eq!(
        words_of(&body),
        [
            r#"m1: text "Why does the build fail?""#,
            r#"m2: text "Reading the log.""#,
            r#"m4: text "The test times out. Fixing it.""#,
            r#"m6: text "Fixed: the suite passes.""#,
            r#"m7: text "And the docs?""#,
            r#"m8: message "The docs are current.""#,
        ],
        "{}",
        String::from_utf8_lossy(&body)
    );
    served.keep("16-text-turn-ended-simple-page", &simple, body);
}

/// v3's cases. 12 and 13: a chat holding only imported history, with no run
/// ids, that ends on a reply while no run goes. Nothing can join that turn,
/// so Chat Views counts it as ended at once, not only when a next message
/// arrives. With no run ids, `turnEnds` is left out even when asked: the
/// app takes the end from `turnSaid`. 14: the first chat's newest page
/// asking for both, as the apps read a chat.
async fn check_imported(served: &mut Served) {
    let c = chat();
    *c.route.entries.lock().unwrap() = vec![
        person(1, None, "Is the old report done?"),
        entry(
            2,
            None,
            json!({"role": "assistant", "content": [text("Yes, it's in docs/report.md.")]}),
        ),
    ];
    *c.route.run_state.lock().unwrap() = Value::Null;
    served.serve_with(c.app.clone());

    // 12: the newest page names the trailing reply's turn: no `say` message.
    let newest = page(json!({"acceptTurnEnds": true}));
    let reply = served.read(12, &newest).await;
    let result = &decoded(&reply)["result"];
    assert_eq!(
        result["turnSaid"],
        json!({"m2": false}),
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert!(result.get("turnEnds").is_none(), "{result}");
    served.keep("12-imported-newest-page", &newest, reply);

    // 13: so the Simple view shows its answer.
    let simple = page(json!({"view": "simple"}));
    let reply = served.read(13, &simple).await;
    assert_eq!(rows(&reply), ["m1 -: text", "m2 -: text"]);
    served.keep("13-imported-simple-page", &simple, reply);

    // 14: the first chat's newest page as the apps read it, asking for both:
    // `turnEnds` names every row that ends its run, and `turnSaid` each turn
    // end whose method is unknown. `m2` ends a turn with no run ids, so only
    // `turnSaid` names it.
    let c = chat();
    served.serve_with(c.app.clone());
    let both = page(json!({"acceptTurnEnds": true}));
    let reply = served.read(14, &both).await;
    let result = &decoded(&reply)["result"];
    assert_eq!(
        result["turnSaid"],
        json!({"m2": false, "m6": true, "m10": false}),
        "{result}"
    );
    assert_eq!(
        result["turnEnds"],
        json!(["m6", "m10", "m12", "m16"]),
        "{result}"
    );
    served.keep("14-newest-page-turn-ends", &both, reply);
}

/// v2's cases: live words and a `say` message being written, on the ordered
/// feed and in both feeds' baselines, each carrying the method of its step.
async fn check_ordered(served: &mut Served) {
    use super::ordered_samples::fixed_ring;
    let c = chat();
    served.serve_with(c.app.clone());
    let display = |event: Value| json!({"kind": "display", "event": event});
    let block = |order: u32, kind: &str, call: Option<&str>| {
        let mut event =
            json!({"type": "block_started", "mid": "m21", "order": order, "kind": kind});
        if let Some(call) = call {
            event["tool_call_id"] = json!(call);
            event["name"] = json!("say");
        }
        display(event)
    };

    // 08: an ordered watch while `r6`, under `say`, writes a note and then
    // a `say` message.
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": {"session": SESSION, "harness": "broca", "acceptToolFrames": true,
            "acceptMessageFrames": true, "acceptOrderedFrames": true}});
    served.keep_file(
        "08-ordered-watch-01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(8, &watch).await;
    let mut heard = notices(served, 8).await;
    attached(&c.route, 1).await;
    *c.route.run_state.lock().unwrap() = json!({"run_id": "r6", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r6", "reply_method": "say"})),
        block(0, "text", None),
        display(
            json!({"type": "text_delta", "mid": "m21", "delta": "Checking the gate.",
            "order": 0, "part": "0"}),
        ),
        block(1, "tool_call", Some("s6")),
        display(
            json!({"type": "tool_input_delta", "mid": "m21", "tool_call_id": "s6",
            "tool_name": "say", "delta": r#"{"text":"The gate is green"#, "order": 1,
            "part": "1"}),
        ),
    ] {
        c.route.emit(event).await;
        heard.extend(notices(served, 8).await);
    }
    let methods: Vec<String> = heard
        .iter()
        .flat_map(|body| {
            decoded(body)["frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            format!(
                "{} {} {}",
                frame["kind"].as_str().unwrap(),
                frame["partType"].as_str().unwrap_or("-"),
                frame["replyMethod"].as_str().unwrap_or("-")
            )
        })
        .collect();
    assert_eq!(
        methods,
        [
            "block - -",
            "display text say",
            "block - -",
            "display message say"
        ],
        "{heard:?}"
    );
    for (at, body) in heard.into_iter().enumerate() {
        served.keep_file(
            &format!("08-ordered-watch-{:02}-notice.json", at + 2),
            fixed_ring(body),
        );
    }

    // 09: the ordered feed's baseline then: each live block carries the
    // method, the `say` block its text so far.
    let ordered = json!({"method": super::super::super::DISPLAY_READ,
        "params": {"session": SESSION, "harness": "broca", "acceptToolFrames": true,
            "acceptMessageFrames": true, "acceptOrderedFrames": true}});
    let baseline = fixed_ring(fixed_clock(served.read(9, &ordered).await));
    let blocks: Vec<(String, String)> = decoded(&baseline)["result"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| {
            (
                block["blockKind"].as_str().unwrap().to_owned(),
                block["replyMethod"].as_str().unwrap_or("-").to_owned(),
            )
        })
        .collect();
    assert_eq!(
        blocks,
        [
            ("text".to_owned(), "say".to_owned()),
            ("message".to_owned(), "say".to_owned())
        ],
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep("09-ordered-baseline", &ordered, baseline);

    // 10: the plain feed's baseline: its words and the message being written
    // (`messages`) carry the method.
    let plain = json!({"method": super::super::super::DISPLAY_READ,
        "params": {"session": SESSION, "harness": "broca", "acceptToolFrames": true,
            "acceptMessageFrames": true}});
    let baseline = fixed_clock(served.read(10, &plain).await);
    let result = decoded(&baseline)["result"].clone();
    assert_eq!(result["frame"]["replyMethod"], "say", "{result}");
    assert_eq!(result["messages"][0]["replyMethod"], "say", "{result}");
    served.keep("10-message-baseline", &plain, baseline);

    // 11: the ordered watch goes on. `m21` is stored, a plan applied before
    // the next step sets `text`, and the next step's words carry it.
    let mut heard = Vec::new();
    for event in [
        control(json!({"type": "message_finished", "mid": "m21"})),
        control(json!({"type": "reply_method_changed", "reply_method": "text"})),
        display(json!({"type": "block_started", "mid": "m22", "order": 0, "kind": "text"})),
        display(
            json!({"type": "text_delta", "mid": "m22", "delta": "All green.",
            "order": 0, "part": "0"}),
        ),
    ] {
        c.route.emit(event).await;
        heard.extend(notices(served, 8).await);
    }
    let words: Vec<(String, String)> = heard
        .iter()
        .flat_map(|body| {
            decoded(body)["frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|sequenced| sequenced["frame"]["kind"] == "display")
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            (
                frame["messageID"].as_str().unwrap().to_owned(),
                frame["replyMethod"].as_str().unwrap_or("-").to_owned(),
            )
        })
        .collect();
    assert_eq!(words, [("m22".to_owned(), "text".to_owned())], "{heard:?}");
    for (at, body) in heard.into_iter().enumerate() {
        served.keep_file(
            &format!("11-ordered-watch-{:02}-notice.json", at + 1),
            fixed_ring(body),
        );
    }
    served.cancel(8);
}

/// An app that starts watching while a run is already going. The feed
/// joins at the live tail, so it never hears the run start; it takes the
/// method from the head (`last_run_reply_method`), as of the last plan
/// applied inside the run.
#[tokio::test(start_paused = true)]
async fn a_watch_that_attaches_mid_run_takes_the_method_from_the_head() {
    let c = chat();
    *c.route.run_state.lock().unwrap() = json!({"run_id": "r5", "state": "active"});
    c.route
        .head_extra
        .lock()
        .unwrap()
        .insert("last_run_reply_method".into(), json!("text"));
    let mut served = Served::new(SET, c.app.clone());
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": {"session": SESSION, "harness": "broca", "acceptMessageFrames": true}});
    served.send(8, &watch).await;
    let mut heard = notices(&mut served, 8).await;
    attached(&c.route, 1).await;
    c.route.emit(delta("m17", "Looking at the gate.")).await;
    heard.extend(notices(&mut served, 8).await);
    assert_eq!(words(&heard), ["Looking at the gate. text"], "{heard:?}");
    served.cancel(8);
}
