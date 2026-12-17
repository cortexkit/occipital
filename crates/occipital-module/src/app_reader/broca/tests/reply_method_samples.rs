//! The sample set `phone-reader-reply-method-v1`: how each reply was meant to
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

const SET: &str = "phone-reader-reply-method-v1";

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

/// The reply words the notices carry, as `chunk method`, in arrival order.
fn words(bodies: &[Vec<u8>]) -> Vec<String> {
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

async fn attached(route: &FakeRoute, count: usize) {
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
    served.check();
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
