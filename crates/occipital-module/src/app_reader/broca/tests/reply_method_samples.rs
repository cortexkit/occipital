//! How each reply was meant to reach the person (runner contract §9.28), as the
//! chat list shows it: a row carries the method its runner recorded, and a turn
//! whose method is unknown is judged by whether it sent a message
//! (`occipital_app_reader::turns`). The replies are made up for these tests and
//! fed through Chat Views' real handlers.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::tool_display_samples::{pin, reserved};
use super::*;
use crate::display::store::DisplayStore;
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_test_support::ScratchDir;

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

/// What the Simple view shows of the chat, as `message kind text`.
async fn simple(app: &Arc<super::super::super::AppReader>) -> Vec<String> {
    let ask = json!({"session": SESSION, "harness": "broca", "count": 50});
    let read = super::super::super::chat_list::READ;
    let reply = super::super::super::tests::serve(app, read, &ask).await;
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    let entries = reply["result"]["entries"].as_array().unwrap().iter();
    let shown = entries.filter(|entry| entry["simple"] == true && entry["kind"] != "chat");
    drawn(&shown.cloned().collect::<Vec<_>>())
}

/// The plain words that show are those of a turn whose method is `text`, or
/// unknown with no message in it: `m2`, `m10` and `m12`. `r1` sent a message, so
/// its note `m6` stays out, and `r4` answers through `say`.
#[tokio::test(start_paused = true)]
async fn the_simple_view_goes_by_how_each_reply_was_meant() {
    let c = chat();
    assert_eq!(
        simple(&c.app).await,
        [
            "m1 person Is the old report done?",
            "m2 passage Yes, it's in docs/report.md.",
            "m3 person Did the build pass?",
            "m4 say Build passed.",
            "m7 person What changed?",
            "m10 passage Two files changed: a.rs and b.rs.",
            "m11 person Summarize it.",
            "m12 passage Two small files.",
            "m13 person Tell me when it's merged.",
            "m14 say Merged.",
        ]
    );
}

/// A turn recorded `text` that speaks between its calls shows every text part
/// with words as soon as it is stored, and a block of only spaces shows nothing.
/// A turn of the same shape recorded `say` shows only its message.
#[tokio::test(start_paused = true)]
async fn words_between_the_calls_of_a_text_turn_show_at_once() {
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

    let running = [
        "m1 person Why does the build fail?",
        "m2 passage Reading the log.",
        "m4 passage The test times out. Fixing it.",
    ];
    assert_eq!(simple(&c.app).await, running);

    let c = chat();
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
    let ended = [
        "m6 passage Fixed: the suite passes.",
        "m7 person And the docs?",
        "m8 say The docs are current.",
    ];
    assert_eq!(simple(&c.app).await, [&running[..], &ended].concat());
}

/// A chat holding only imported history, with no run ids, that ends on a reply
/// while no run goes: nothing can join that turn, so it counts as ended at once
/// and its answer shows.
#[tokio::test(start_paused = true)]
async fn the_last_answer_of_an_imported_chat_shows() {
    let c = chat();
    *c.route.entries.lock().unwrap() = entries()[..2].to_vec();
    *c.route.run_state.lock().unwrap() = Value::Null;
    assert_eq!(
        simple(&c.app).await,
        [
            "m1 person Is the old report done?",
            "m2 passage Yes, it's in docs/report.md.",
        ]
    );
}
