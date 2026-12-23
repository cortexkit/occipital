//! `chat-list-draft-3`: one chat with every kind of entry, as
//! `session.chat_read` answers it in both views, and the chat's own state in
//! each case an app draws. Synthetic throughout.

use super::event_cases::App;
use super::say_samples::SESSION;
use super::simple_samples::{
    call, chat, entry, hand_off, hand_off_view, person, prose, result, wake, VOICE,
};
use super::tool_display_samples::pin;
use super::*;
use crate::app_reader::{chat_list, AppReader};
use occipital_chat_list::{Answer, Kind};
use std::path::PathBuf;
use subc_protocol::Principal;

/// Compares with the kept file, or writes it when asked to.
fn keep(name: &str, value: &Value) {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors/chat-list-draft-3");
    let path = folder.join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(value).unwrap() + "\n";
    if std::env::var_os("OCCIPITAL_BLESS_VECTORS").is_some() {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap();
    assert_eq!(kept, text, "{}", path.display());
}

/// The answer with its numbers counted from 1, so that the file stays the same
/// whenever it is written.
fn steady(mut answer: Value) -> Value {
    let first = answer["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["rev"].as_u64())
        .min()
        .unwrap_or(0);
    let from = |value: &mut Value| {
        if let Some(n) = value.as_u64() {
            *value = json!(n + 1 - first);
        }
    };
    from(&mut answer["asOf"]);
    for entry in answer["entries"].as_array_mut().into_iter().flatten() {
        from(&mut entry["rev"]);
    }
    answer["atMs"] = json!(1_797_940_800_000_u64);
    answer
}

/// The chat once what is kept beside its page has been written, which a first
/// read starts: an entry of `kind` has `member`.
async fn with_kept(app: &Arc<AppReader>, ask: &Value, kind: Kind, member: &str) -> Value {
    for _ in 0..1_000 {
        let answer = chat_list::read(app, ask).await.unwrap();
        let read: Answer = serde_json::from_value(answer.clone()).unwrap();
        let mut entries = read.entries.iter();
        if entries.any(|entry| entry.kind == kind && entry.content.contains_key(member)) {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no {kind:?} with its {member}");
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn reply(ordinal: u64, content: Value) -> Value {
    entry(ordinal, json!({"role": "assistant", "content": content}))
}

fn chat_with_every_kind() -> Vec<Value> {
    let mut photo = entry(
        4,
        json!({"role": "user", "content": [text("What is wrong here?"),
            {"type": "media", "kind": "image", "mime": "image/png", "sha256": "ab".repeat(32),
                "byte_size": 3_592, "width": 640, "height": 160}]}),
    );
    photo["client_message_id"] = json!("c-photo");
    let mut host_only = person(5, "[Request interrupted by user]");
    host_only["host_parts"] = json!([{"part": "0", "host_code": "interrupted"}]);
    let mut spoken = reply(
        6,
        json!([
            {"type": "reasoning", "text": "The banner is cut off."},
            text("Checking the picture."),
            call("call_say", "say", json!({"text": "The banner is too wide for a phone.",
                "level": "chat"})),
            call("call_ask", "ask", json!({"question": "Make the banner narrower?",
                "options": ["Make it narrower", "Leave it"]})),
            call("call_fail", "bash", json!({"command": "false"})),
        ]),
    );
    spoken["tool_times"] = json!([
        {"tool_call_id": "call_say", "started_at": 6_100, "finished_at": 6_200,
            "call_key": "ck_say", "schema_pin": pin("say", 's')},
        {"tool_call_id": "call_ask", "started_at": 6_100, "finished_at": 6_300,
            "call_key": "ck_ask", "schema_pin": pin("ask", 'a')},
        {"tool_call_id": "call_fail", "started_at": 6_100, "finished_at": 6_400,
            "call_key": "ck_fail", "schema_pin": pin("bash", 'b')},
    ]);
    let answers = entry(
        7,
        json!({"role": "tool", "content": [
            {"type": "tool_result", "tool_call_id": "call_say",
                "output": {"kind": "text", "text": "sent"}, "is_error": false},
            {"type": "tool_result", "tool_call_id": "call_ask",
                "output": {"kind": "text", "text": "ask_1111111111111111 · open"}, "is_error": false},
            {"type": "tool_result", "tool_call_id": "call_fail",
                "output": {"kind": "text", "text": "exit 1"}, "is_error": true},
        ]}),
    );
    let mut lost = reply(10, json!([]));
    lost["runner_entry"] = json!({"code": "host_stored_no_reply"});
    let mut stood_in = reply(11, json!([text("Answered by another model.")]));
    stood_in["model_fallback"] = json!({"requested": "claude-opus-5-5",
        "answered": "claude-opus-4-8", "by": "client", "category": "cyber", "cause": "refused_here"});
    let mut unread = reply(12, json!([text("x")]));
    unread["message"] = json!({"role": "assistant", "content": 7});
    let mut other = person(14, "Flow run finished.");
    other["sender"] = json!("basal");
    other["send_id"] = json!("basal-send-1");
    let mut chat = vec![
        person(1, "Is the page ready?"),
        prose(2),
        wake(3, "inbox-send_0000000000000001"),
        photo,
        host_only,
        spoken,
        answers,
        wake(8, "inbox-send_0000000000000002"),
        hand_off(9, "vf-call-1", "Is the release ready to tag?"),
        lost,
        stood_in,
        unread,
        result(13, "call_unknown", "late"),
        other,
    ];
    for entry in &mut chat {
        let turn = if entry["ordinal"].as_u64() < Some(4) {
            "run_1"
        } else {
            "run_2"
        };
        entry["run"] = json!({"run_id": turn, "episode": "1", "final": false});
    }
    chat
}

#[tokio::test]
async fn a_chat_with_every_kind_of_entry() {
    let c = chat(true, chat_with_every_kind()).await;
    c.route
        .voice_fronts
        .lock()
        .unwrap()
        .insert(VOICE.to_owned());
    let view = hand_off_view();
    let state = crate::display::store::ViewState::View {
        manifest: serde_jcs::to_vec(&view).unwrap(),
        input_schema: serde_jcs::to_vec(&view.notice.data_schema).unwrap(),
    };
    c.store
        .keep_view(VOICE, "nv1:colliculus:hand_off:1", &state, "1.0", 1)
        .unwrap();
    let write = json!({"kind": "notice", "runner": {"kind": "reserved", "module_id": "broca"},
        "session": SESSION, "send_id": "vf-call-1",
        "body": {"view": "hand_off:1", "data": {"said": "Is the release ready to tag?"}}});
    let writer = Principal::Reserved {
        module_id: VOICE.into(),
    };
    crate::notices::notice_records::store(Some(&c.notices), None, Some(writer), &write)
        .await
        .unwrap();

    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    let full = with_kept(&c.app, &ask, Kind::HandOff, "noticeRecord").await;
    let answer: Answer = serde_json::from_value(full.clone()).unwrap();
    let kinds: Vec<(Kind, bool)> = answer
        .entries
        .iter()
        .map(|entry| (entry.kind, entry.simple))
        .collect();
    assert_eq!(
        kinds,
        [
            (Kind::Person, true),
            (Kind::Passage, false),
            (Kind::Arrival, false),
            (Kind::Person, true),
            (Kind::Arrival, false),
            (Kind::Thinking, false),
            (Kind::Passage, false),
            (Kind::Say, true),
            (Kind::Call, true),
            (Kind::Call, false),
            (Kind::AskAnswer, true),
            (Kind::HandOff, true),
            (Kind::Empty, false),
            (Kind::Passage, false),
            (Kind::Unreadable, true),
            (Kind::Arrival, false),
            (Kind::Chat, true),
        ],
        "{:#?}",
        answer
            .entries
            .iter()
            .map(|entry| format!(
                "{} {:?} {:?} {} {}",
                entry.id,
                entry.kind,
                entry.state,
                entry.simple,
                Value::Object(entry.content.clone())
            ))
            .collect::<Vec<_>>()
    );
    keep("every-kind", &steady(full));
    let mut simple = ask;
    simple["view"] = json!("simple");
    let simple = chat_list::read(&c.app, &simple).await.unwrap();
    keep("every-kind-simple", &steady(simple));
}

/// The entry `chat` in each state of a head.
#[tokio::test]
async fn the_chat_s_own_state() {
    let runs = [
        (
            "working",
            json!({"run_id": "r1", "state": "active"}),
            json!({}),
        ),
        (
            "done",
            json!({"run_id": "r1", "state": "completed"}),
            json!({}),
        ),
        (
            "stopped-by-an-error",
            json!({"run_id": "r1", "state": "error", "reason": "error"}),
            json!({"last_run_error": {"class": "transient", "code": "provider_error", "message": "refused",
                "provider_code": "account_limit_exhausted", "limit_window": "five_hour",
                "retry_after_secs": 600}}),
        ),
        (
            "waits",
            json!({"run_id": "r1", "state": "active", "awaits": {"party": "provider",
                "reason": "provider_retry", "since_ms": 1_797_940_700_000_u64,
                "attempt": 2, "next_attempt_at_ms": 1_797_940_840_000_u64}}),
            json!({}),
        ),
        (
            "takes-in-its-history",
            json!({"run_id": "r1", "state": "completed"}),
            json!({"history_intake": "running"}),
        ),
        (
            "host-unknown",
            json!({"run_id": "r1", "state": "active"}),
            json!({"host": "unknown"}),
        ),
    ];
    let mut states = serde_json::Map::new();
    for (name, run, extra) in runs {
        let mut said = vec![person(1, "Hello.")];
        if name == "working" {
            let mut works = reply(
                2,
                json!([call("call_run", "bash", json!({"command": "ls"}))]),
            );
            works["tool_times"] = json!([{"tool_call_id": "call_run", "started_at": 2_100,
                "call_key": "ck_run", "schema_pin": pin("bash", 'b')}]);
            said.push(works);
        }
        let c = chat(true, said).await;
        *c.route.run_state.lock().unwrap() = run;
        *c.route.head_extra.lock().unwrap() = extra.as_object().unwrap().clone();
        let ask = json!({"session": SESSION, "harness": "broca"});
        let answer = chat_list::read(&c.app, &ask).await.unwrap();
        let chat = answer["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["kind"] == "chat")
            .unwrap();
        let running = &chat["content"]["running"]["callKey"];
        assert_eq!(running == "ck_run", name == "working", "{name}: {chat}");
        states.insert(name.into(), chat["content"].clone());
    }
    println!("{:#}", Value::Object(states.clone()));
    keep("chat-states", &Value::Object(states));
}

/// A message that waits, as the runner is away.
#[tokio::test(start_paused = true)]
async fn a_message_that_waits() {
    let mut app = App::new("chat-list");
    app.places.here.away(true);
    app.write("c-1", "And the hour before that?").await;
    app.places
        .here
        .route
        .unavailable
        .store(false, Ordering::Relaxed);
    let ask = app.request(chat_list::READ, json!({}));
    let (_, answer) = app.ask(ask).await;
    let waits = answer["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "c-1")
        .unwrap()
        .clone();
    assert_eq!(waits["state"], "waiting", "{waits}");
    keep(
        "waiting",
        &steady(json!({"asOf": waits["rev"], "entries": [waits]})),
    );
}

/// A Fonso without `say`: the first turn has no recorded method, so only its
/// closing words speak to the person; the second recorded that its text does.
/// A finished command's notice rode the first turn's call.
#[tokio::test]
async fn a_chat_in_plain_text() {
    let mut works = reply(
        2,
        json!([
            text("Let me look."),
            call("call_run", "bash", json!({"command": "ls"}))
        ]),
    );
    works["tool_times"] = json!([{"tool_call_id": "call_run", "started_at": 2_100,
        "finished_at": 2_400, "call_key": "ck_run", "schema_pin": pin("bash", 'b')}]);
    let mut output = result(3, "call_run", "README.md");
    output["notices"] = json!([{"part": 0, "call_key": "ck_run", "send_id": "bash-1",
        "sender": "aft", "text": "The background command finished.",
        "delivered_as": "tool_result"}]);
    let mut stamped = [
        reply(
            6,
            json!([
                text("I'm reading it."),
                call("call_read", "read", json!({"path": "README.md"}))
            ]),
        ),
        reply(8, json!([text("It has one section.")])),
    ];
    for reply in &mut stamped {
        reply["reply_method"] = json!("text");
    }
    let [reads, says] = stamped;
    let mut entries = vec![
        person(1, "Which files are there?"),
        works,
        output,
        reply(4, json!([text("Only README.md.")])),
        person(5, "What does it say?"),
        reads,
        result(7, "call_read", "# Hello"),
        says,
    ];
    for (at, entry) in entries.iter_mut().enumerate() {
        let run = if at < 4 { "run_1" } else { "run_2" };
        entry["run"] = json!({"run_id": run, "episode": "1", "final": at == 3 || at == 7});
    }
    let c = chat(false, entries).await;
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    let full = with_kept(&c.app, &ask, Kind::Arrival, "notice").await;
    let answer: Answer = serde_json::from_value(full.clone()).unwrap();
    let shown: Vec<(Kind, bool, &str)> = answer
        .entries
        .iter()
        .filter(|entry| entry.kind != Kind::Chat)
        .map(|entry| {
            let speaks = entry.content.get("final") == Some(&json!(true));
            assert_eq!(speaks, entry.kind == Kind::Passage && entry.simple);
            (entry.kind, speaks, entry.text().unwrap_or_default())
        })
        .collect();
    assert_eq!(
        shown,
        [
            (Kind::Person, false, "Which files are there?"),
            (Kind::Passage, false, "Let me look."),
            (Kind::Call, false, ""),
            (Kind::Arrival, false, "The background command finished."),
            (Kind::Passage, true, "Only README.md."),
            (Kind::Person, false, "What does it say?"),
            (Kind::Passage, true, "I'm reading it."),
            (Kind::Call, false, ""),
            (Kind::Passage, true, "It has one section."),
        ]
    );
    keep("plain-text", &steady(full));
}
