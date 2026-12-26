//! `chat-list-draft-11`: one chat with every kind of entry, as
//! `session.chat_read` answers it in both views, and the chat's own state in
//! each case an app draws. Synthetic throughout.

use super::event_cases::App;
use super::say_samples::SESSION;
use super::simple_samples::{
    call, chat, entry, hand_off, hand_off_view, person, prose, result, wake, VOICE,
};
use super::tool_display_samples::{pin, reserved, view};
use super::*;
use crate::app_reader::{chat_list, AppReader, TRANSCRIPT_PAGE};
use occipital_chat_list::{Answer, Entry, Kind};
use std::path::PathBuf;
use subc_protocol::Principal;

/// Compares with the kept file, or writes it when asked to.
fn keep(name: &str, value: &Value) {
    keep_in("chat-list-draft-11", name, value);
}

pub(super) fn keep_in(set: &str, name: &str, value: &Value) {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors")
        .join(set);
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

/// The answer with its versions counted from the top, so that the file stays
/// the same whenever it is written, and whether or not what is kept beside the
/// page came with the first answer.
pub(super) fn steady(mut answer: Value) -> Value {
    let entries = answer["entries"].as_array_mut().into_iter().flatten();
    let mut n = 0;
    for entry in entries {
        n += 1;
        entry["rev"] = json!(n);
    }
    answer["asOf"] = json!(n);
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

/// Keeps prefrontal's record for a call, and the view that joins it.
pub(super) fn record(
    c: &super::simple_samples::Chat,
    tool: &str,
    digit: char,
    call: &str,
    body: Value,
) {
    use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
    let body = body.as_object().unwrap().clone();
    let fields = body
        .iter()
        // Every record has these two, so no view declares them.
        .filter(|(name, _)| !matches!(name.as_str(), "outcome" | "durationMs"))
        .map(|(name, value)| {
            let kind = match name.as_str() {
                "toAgent" => "agent_id",
                "askId" | "messageId" => "id",
                _ if value.is_string() => "code",
                _ => "integer",
            };
            (name.clone(), json!(kind))
        })
        .collect::<serde_json::Map<_, _>>();
    let view = crate::display::store::ViewState::View {
        manifest: view(
            &format!("prefrontal.{tool}"),
            Value::Object(fields),
            "<ToolHeader icon=\"message\" title=\"Sent\" />\n",
            "<TextContent text=\"Sent\" />\n",
            1,
        ),
        input_schema: serde_jcs::to_vec(&json!({"type": "object"})).unwrap(),
    };
    c.store
        .keep_view("prefrontal", &pin(tool, digit), &view, "1.0", 1)
        .unwrap();
    let runner = reserved("broca");
    let write = DisplayWrite::new(runner, call, DisplayKind::Record, pin(tool, digit), body);
    c.store.write(&reserved("prefrontal"), &write, 1).unwrap();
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
            call("call_peer", "peer_send", json!({"message": "Thanks, that works.",
                "reply_to_pmid": "pm_1111111111111111"})),
        ]),
    );
    spoken["rich_ui"] = json!({"dialect": "1.0", "catalog_digest": super::say_samples::CATALOG});
    spoken["tool_times"] = json!([
        {"tool_call_id": "call_say", "started_at": 6_100, "finished_at": 6_200,
            "call_key": "ck_say", "schema_pin": pin("say", 's')},
        {"tool_call_id": "call_ask", "started_at": 6_100, "finished_at": 6_300,
            "call_key": "ck_ask", "schema_pin": pin("ask", 'a')},
        {"tool_call_id": "call_fail", "started_at": 6_100, "finished_at": 6_400,
            "call_key": "ck_fail", "schema_pin": pin("bash", 'b')},
        {"tool_call_id": "call_peer", "started_at": 6_100, "finished_at": 6_500,
            "call_key": "ck_peer", "schema_pin": pin("peer_send", 'c')},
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
            {"type": "tool_result", "tool_call_id": "call_peer",
                "output": {"kind": "text", "text": "queued"}, "is_error": false},
        ]}),
    );
    let mut lost = reply(10, json!([]));
    lost["runner_entry"] = json!({"code": "host_stored_no_reply"});
    let mut stood_in = reply(11, json!([text("Answered by another model.")]));
    stood_in["model_fallback"] = json!({"requested": "claude-opus-5-5",
        "answered": "claude-opus-4-8", "by": "client", "category": "cyber", "cause": "refused_here"});
    let mut unread = reply(12, json!([text("x")]));
    unread["message"] = json!({"role": "assistant", "content": 7});
    let instructions = entry(
        15,
        json!({"role": "system", "content": [text("Check the banner on a phone.")]}),
    );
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
        instructions,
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

/// Keeps the record that Voice and Media writes for a message a call hands over,
/// right before it sends the message, and the view that joins it.
async fn keep_hand_off(c: &super::simple_samples::Chat, send: &str, said: &str) {
    let view = hand_off_view();
    let state = crate::display::store::ViewState::View {
        manifest: serde_jcs::to_vec(&view).unwrap(),
        input_schema: serde_jcs::to_vec(&view.notice.data_schema).unwrap(),
    };
    c.store
        .keep_view(VOICE, "nv1:colliculus:hand_off:1", &state, "1.0", 1)
        .unwrap();
    let write = json!({"kind": "notice", "runner": {"kind": "reserved", "module_id": "broca"},
        "session": SESSION, "send_id": send,
        "body": {"view": "hand_off:1", "data": {"said": said}}});
    let writer = Principal::Reserved {
        module_id: VOICE.into(),
    };
    crate::notices::notice_records::store(Some(&c.notices), None, Some(writer), &write)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_chat_with_every_kind_of_entry() {
    let c = chat(true, chat_with_every_kind()).await;
    c.route
        .voice_fronts
        .lock()
        .unwrap()
        .insert(VOICE.to_owned());
    keep_hand_off(&c, "vf-call-1", "Is the release ready to tag?").await;

    record(
        &c,
        "ask",
        'a',
        "ck_ask",
        json!({"action": "create", "askId": "ask_1111111111111111", "durationMs": 200,
            "outcome": "success"}),
    );
    record(
        &c,
        "peer_send",
        'c',
        "ck_peer",
        json!({"durationMs": 281, "messageId": "pm_2222222222222222", "outcome": "success",
            "state": "sent", "toAgent": "agent_a1a1a1a1a1a1a1a1"}),
    );

    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    // The first answer has them, though the page only now named the calls.
    let first = chat_list::read(&c.app, &ask).await.unwrap();
    let first: Answer = serde_json::from_value(first).unwrap();
    let records: Vec<&Value> = first
        .entries
        .iter()
        .filter_map(|entry| entry.content.get("record"))
        .collect();
    assert_eq!(records.len(), 2, "{first:?}");
    assert_eq!(records[0]["askId"], "ask_1111111111111111");
    assert_eq!(records[1]["toAgent"], "agent_a1a1a1a1a1a1a1a1");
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
            (Kind::Call, false),
            (Kind::AskAnswer, true),
            (Kind::HandOff, true),
            (Kind::Empty, false),
            (Kind::Passage, false),
            (Kind::Unreadable, true),
            (Kind::Arrival, false),
            (Kind::Instructions, false),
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
    let say = answer.entries.iter().find(|entry| entry.kind == Kind::Say);
    assert!(say.unwrap().content.contains_key("richUi"));
    keep("every-kind", &steady(full));
    let mut simple = ask;
    simple["view"] = json!("simple");
    let simple = chat_list::read(&c.app, &simple).await.unwrap();
    keep("every-kind-simple", &steady(simple));
}

/// Prefrontal sends the first message of a quick session together with the plan
/// that opens it. It is the person's own message, under the id their app gave
/// it. Anything else prefrontal or another module sends stays theirs.
#[tokio::test]
async fn the_first_message_of_a_quick_session_is_the_persons() {
    let sent = |ordinal: u64, sender: &str, id: Option<&str>| {
        let mut entry = person(ordinal, "Which time zone does the build use?");
        entry["sender"] = json!(sender);
        entry["send_id"] = json!(format!("send_{ordinal}"));
        if let Some(id) = id {
            entry["client_message_id"] = json!(id);
        }
        entry
    };
    let mut notice = sent(4, "prefrontal", None);
    notice["notice"] = json!(true);
    let entries = vec![
        sent(1, "prefrontal", Some("typed-by-the-person")),
        sent(2, "prefrontal", None),
        sent(3, "magic-context", Some("not-an-apps")),
        notice,
    ];
    let c = chat(true, entries.clone()).await;
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    let answer = chat_list::read(&c.app, &ask).await.unwrap();
    let answer: Answer = serde_json::from_value(answer).unwrap();
    let told: Vec<(&str, Kind, bool)> = answer
        .entries
        .iter()
        .filter(|entry| entry.kind != Kind::Chat)
        .map(|entry| (entry.id.as_str(), entry.kind, entry.simple))
        .collect();
    assert_eq!(
        told,
        [
            ("typed-by-the-person", Kind::Person, true),
            ("m2", Kind::Arrival, false),
            ("not-an-apps", Kind::Arrival, false),
            ("m4", Kind::Arrival, false),
        ]
    );
    // The pages mark them alike.
    let page = json!({"session": SESSION, "harness": "broca", "limit": 10});
    let page = c.app.read(TRANSCRIPT_PAGE, page).await.unwrap();
    let rows = page["messages"].as_array().unwrap();
    let marked = |row: &Value| row.get("sentBy").is_some() || row.get("notice").is_some();
    let marked: Vec<bool> = rows.iter().map(marked).collect();
    assert_eq!(marked, [false, true, true, true], "{rows:#?}");
}

const CALL_VIEW: &str = "nv1:colliculus:call:1";

/// One of Voice and Media's own files of a finished call.
fn recorded_call(name: &str) -> Value {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/colliculus-call-card-v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(folder).unwrap()).unwrap()
}

/// A chat with a message the first of `calls` handed over, and with the message
/// each of them ended with.
fn chat_with_calls(calls: &[Value; 2]) -> Vec<Value> {
    let send = |call: &Value| call["arguments"]["send_id"].as_str().unwrap().to_owned();
    let passed_on = &calls[0]["arguments"]["body"]["data"]["passed_on"][0];
    let transcript = "The call has ended. This is what was said on it.";
    let mut entries = vec![
        person(1, "I'll call you."),
        hand_off(2, passed_on.as_str().unwrap(), "Then please publish it."),
        prose(3),
        hand_off(4, &send(&calls[0]), transcript),
        prose(5),
        hand_off(6, &send(&calls[1]), transcript),
    ];
    for entry in &mut entries {
        entry["run"] = json!({"run_id": "run_1", "episode": "1", "final": false});
    }
    entries
}

fn keep_call_view(store: &crate::display::store::DisplayStore) {
    let view: cortexkit_role_tool_provider::views::NoticeView = serde_json::from_value(
        recorded_call("tool_views.json")["answer"]["views"][CALL_VIEW].clone(),
    )
    .unwrap();
    let state = crate::display::store::ViewState::View {
        manifest: serde_jcs::to_vec(&view).unwrap(),
        input_schema: serde_jcs::to_vec(&view.notice.data_schema).unwrap(),
    };
    store.keep_view(VOICE, CALL_VIEW, &state, "1.0", 1).unwrap();
}

async fn keep_call(notices: &Arc<crate::notices::Notices>, call: &Value) {
    let mut write = call["arguments"].clone();
    write["session"] = json!(SESSION);
    write["runner"]["module_id"] = json!("broca");
    let writer = Principal::Reserved {
        module_id: VOICE.into(),
    };
    crate::notices::notice_records::store(Some(notices), None, Some(writer), &write)
        .await
        .unwrap();
}

/// A finished voice call is an entry of its own, with the record its module
/// wrote for it and the entries it handed the agent. The calls are Voice and
/// Media's own recordings (`colliculus-call-card-v1`).
#[tokio::test]
async fn a_finished_voice_call_is_an_entry_of_its_own() {
    let calls = [
        recorded_call("display_write_gpt_live_camera.json"),
        recorded_call("display_write_gemini_no_camera.json"),
    ];
    let c = chat(true, chat_with_calls(&calls)).await;
    c.route
        .voice_fronts
        .lock()
        .unwrap()
        .insert(VOICE.to_owned());
    keep_call_view(&c.store);
    for call in &calls {
        keep_call(&c.notices, call).await;
    }
    let data = &calls[0]["arguments"]["body"]["data"];
    let passed_on = data["passed_on"][0].as_str().unwrap();
    keep_hand_off(&c, passed_on, "Then please publish it.").await;

    for view in ["full", "simple"] {
        let ask = json!({"session": SESSION, "harness": "broca", "count": 200, "view": view});
        let told = with_kept(&c.app, &ask, Kind::VoiceCall, "noticeRecord").await;
        let answer: Answer = serde_json::from_value(told.clone()).unwrap();
        let entries: Vec<_> = answer
            .entries
            .iter()
            .filter(|entry| matches!(entry.kind, Kind::HandOff | Kind::VoiceCall))
            .collect();
        let [handed, first, second] = entries[..] else {
            panic!("{entries:#?}");
        };
        assert_eq!(handed.kind, Kind::HandOff);
        let said = &handed.content["noticeRecord"]["data"]["said"];
        assert_eq!(said, "Then please publish it.", "{handed:?}");
        assert_eq!(first.content["passedOn"], json!([handed.id]));
        assert_eq!(second.content["passedOn"], json!([]));
        for (entry, call) in [(first, &calls[0]), (second, &calls[1])] {
            assert!(entry.simple && entry.kind == Kind::VoiceCall, "{entry:?}");
            let record = &entry.content["noticeRecord"];
            assert_eq!(record["view"], CALL_VIEW);
            assert_eq!(record["data"], call["arguments"]["body"]["data"]);
            assert!(entry.content.get("text").is_none(), "{entry:?}");
        }
        keep_in("chat-list-voice-call-v2", view, &steady(told));
    }
}

/// Agent Coordination can hand the agent a finished call for the voice module, as
/// a wake that points at the module's record. The apps draw the same call from it,
/// also with the module's own view gone. A pointer to another module's record
/// makes no call.
#[tokio::test]
async fn a_call_that_comes_as_a_wake_is_the_call() {
    let call = recorded_call("display_write_gpt_live_camera.json");
    let passed_on = &call["arguments"]["body"]["data"]["passed_on"][0];
    let wake = |ordinal: u64, send: &str| {
        let mut entry = hand_off(ordinal, send, "This is what was said.");
        entry["sender"] = json!("prefrontal");
        entry
    };
    let mut entries = vec![
        hand_off(1, passed_on.as_str().unwrap(), "Then please publish it."),
        wake(2, "wake_call"),
        wake(3, "wake_other"),
    ];
    for entry in &mut entries {
        entry["run"] = json!({"run_id": "run_1", "episode": "1", "final": false});
    }
    let c = chat(true, entries).await;
    c.route.voice_fronts.guard().insert(VOICE.to_owned());
    keep_call(&c.notices, &call).await;
    let id = &call["arguments"]["send_id"];
    for (send, writer) in [("wake_call", VOICE), ("wake_other", "aft")] {
        let write = json!({"kind": "wake", "runner": {"kind": "reserved", "module_id": "broca"},
            "session": SESSION, "send_id": send, "body": {
                "items": [{"kind": "notice",
                    "refs": {"family": "voice_call", "title": "Voice call"},
                    "at": 1_793_800_000_000_u64, "excerpt": "This is what was said."}],
                "notice_record": {"writer": writer, "id": id}}});
        let sender = Some(reserved("prefrontal"));
        let outcome = crate::notices::wakes::write(Some(&c.notices), sender, &write).await;
        let written = matches!(outcome, subc_client_rs::HandlerOutcome::Response(_));
        assert!(written, "{outcome:?}");
    }
    for view in ["full", "simple"] {
        let ask = json!({"session": SESSION, "harness": "broca", "count": 200, "view": view});
        let told = with_kept(&c.app, &ask, Kind::VoiceCall, "noticeRecord").await;
        let answer: Answer = serde_json::from_value(told).unwrap();
        let of = |kind: Kind| {
            answer
                .entries
                .iter()
                .filter(move |entry| entry.kind == kind)
        };
        let calls: Vec<_> = of(Kind::VoiceCall).collect();
        let [told] = calls[..] else {
            panic!("{view}: {calls:#?}");
        };
        assert!(told.simple, "{told:?}");
        let record = &told.content["noticeRecord"];
        assert_eq!(record["data"], call["arguments"]["body"]["data"]);
        let handed: Vec<_> = of(Kind::HandOff).map(|entry| &entry.id).collect();
        assert_eq!(told.content["passedOn"], json!(handed), "{view}");
        assert_eq!(of(Kind::Arrival).count(), usize::from(view == "full"));
    }
}

/// A call's record can come after the call's message, and its view after both.
/// Each time the open chat shows it without being opened anew.
#[tokio::test]
async fn a_voice_calls_record_that_comes_late_shows() {
    let calls = [
        recorded_call("display_write_gpt_live_camera.json"),
        recorded_call("display_write_gemini_no_camera.json"),
    ];
    let c = chat(true, chat_with_calls(&calls)).await;
    c.route
        .voice_fronts
        .lock()
        .unwrap()
        .insert(VOICE.to_owned());
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    let kinds = |answer: &Value| -> Vec<Kind> {
        let answer: Answer = serde_json::from_value(answer.clone()).unwrap();
        let all = answer.entries.iter().map(|entry| entry.kind);
        all.filter(|kind| matches!(kind, Kind::HandOff | Kind::VoiceCall))
            .collect()
    };
    let first = chat_list::read(&c.app, &ask).await.unwrap();
    assert_eq!(kinds(&first), [Kind::HandOff; 3]);

    keep_call(&c.notices, &calls[0]).await;
    keep_call_view(&c.store);
    let kept = crate::display::app::Hint::Pin(CALL_VIEW.into());
    c.hints.send(kept).unwrap();
    let second = with_kept(&c.app, &ask, Kind::VoiceCall, "noticeRecord").await;
    let expected = [Kind::HandOff, Kind::VoiceCall, Kind::HandOff];
    assert_eq!(kinds(&second), expected);

    keep_call(&c.notices, &calls[1]).await;
    let expected = [Kind::HandOff, Kind::VoiceCall, Kind::VoiceCall];
    for _ in 0..1_000 {
        let third = chat_list::read(&c.app, &ask).await.unwrap();
        if kinds(&third) == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the second call's record never showed");
}

/// A module's notice can reach the agent with the result of a call that is
/// stored already. It gets its entry when it arrives, not with the next
/// message.
#[tokio::test]
async fn a_notice_that_rides_a_result_shows_when_it_arrives() {
    let c = chat(true, chat_with_every_kind()).await;
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    chat_list::read(&c.app, &ask).await.unwrap();
    let text = "The build on the server is done.";
    c.route
        .emit(
            json!({"kind": "control", "event": {"type": "notice_delivered",
            "mid": "m9", "part": 0, "call_key": "ck_peer", "send_id": "send_9",
            "sender": "magic-context", "text": text, "delivered_as": "tool_result"}}),
        )
        .await;
    let shows = async |kind: Kind| {
        for _ in 0..200 {
            let answer = chat_list::read(&c.app, &ask).await.unwrap();
            let answer: Answer = serde_json::from_value(answer).unwrap();
            let of = |entry: &&Entry| entry.text() == Some(text);
            if answer.entries.iter().find(of).map(|entry| entry.kind) == Some(kind) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the notice never showed as {kind:?}");
    };
    shows(Kind::Arrival).await;

    // Its record comes later, and says that it brought the answer to an ask.
    let wake = json!({"kind": "wake", "runner": {"kind": "reserved", "module_id": "broca"},
        "session": SESSION, "send_id": "send_9", "body": {"items": [{"kind": "ask_answer",
            "refs": {"ask": "ask_1", "question": "Is it done?", "answer": {"text": "Yes."},
                "by": "person"},
            "at": 1_793_800_000_000_u64, "excerpt": "You answered: Yes."}]}});
    let sender = Some(reserved("magic-context"));
    let outcome = crate::notices::wakes::write(Some(&c.notices), sender, &wake).await;
    let written = matches!(outcome, subc_client_rs::HandlerOutcome::Response(_));
    assert!(written, "{outcome:?}");
    shows(Kind::AskAnswer).await;
}

/// Prefrontal's record of a message can come after the message is stored: its
/// files show then, not with the next message.
#[tokio::test]
async fn the_files_of_a_message_that_come_late() {
    let c = chat(true, chat_with_every_kind()).await;
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    let first = chat_list::read(&c.app, &ask).await.unwrap();
    assert!(!first.to_string().contains("art_0000000000000009"));
    let media = json!({"kind": "file", "artifact": "art_0000000000000009", "mime": "image/png",
        "name": "banner.png", "byteCount": 3_592});
    let record = super::say_video_samples::message_record("ck_say", vec![media]);
    c.store.write(&reserved("prefrontal"), &record, 1).unwrap();
    let _ = c.hints.send(crate::display::app::Hint::Write {
        runner: "broca".into(),
        call_key: "ck_say".into(),
    });
    with_kept(&c.app, &ask, Kind::Say, "media").await;
}

/// A call's record is written while the chat is open, and its entry shows it.
#[tokio::test]
async fn a_record_that_comes_while_the_chat_is_open() {
    let c = chat(true, chat_with_every_kind()).await;
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    chat_list::read(&c.app, &ask).await.unwrap();
    let body = json!({"durationMs": 281, "messageId": "pm_2222222222222222",
        "outcome": "success", "state": "sent", "toAgent": "agent_a1a1a1a1a1a1a1a1"});
    record(&c, "peer_send", 'c', "ck_peer", body);
    let _ = c.hints.send(crate::display::app::Hint::Write {
        runner: "broca".into(),
        call_key: "ck_peer".into(),
    });
    with_kept(&c.app, &ask, Kind::Call, "record").await;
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
            json!({"run_id": "r1", "state": "active", "awaits": {"party": "runner",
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
    // Everything at once, over a runner this module may send to.
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    app.places
        .here
        .sends_here
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let head = json!({"model": {"provider": "anthropic", "model": "claude-opus-5",
            "variant": "high"},
        "service_tier": "fast",
        "fallback": super::head_fallback_samples::recorded_idle_round(),
        "sender": {"modes": ["steer", "idle_start"], "interrupt": true, "owner": false},
        "input": {"attachments": "yes", "modalities": ["text", "image", "pdf"],
            "mime_types": ["image/png", "image/jpeg", "application/pdf"]}});
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    let ask = app.request(chat_list::READ, json!({}));
    let (_, answer) = app.ask(ask).await;
    let entries = answer["result"]["entries"].as_array().unwrap();
    let chat = entries
        .iter()
        .find(|entry| entry["kind"] == "chat")
        .unwrap();
    for fact in [
        "sender",
        "model",
        "serviceTier",
        "fallback",
        "acceptsAttachments",
    ] {
        assert!(chat["content"].get(fact).is_some(), "{fact}: {chat:#}");
    }
    states.insert("everything-named".into(), chat["content"].clone());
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

/// An agent without `say`: the first turn has no recorded method, and the second
/// recorded that its text speaks to the person. All its words count as said in both.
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
            (Kind::Passage, true, "Let me look."),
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

/// Messages a host took together and wrote into one: each is an entry with its
/// own name and sender.
#[tokio::test]
async fn several_messages_in_one() {
    let words = "First thing.\n\nSecond thing.\n\nThe build finished.";
    let sent = |text: &str, sender: &str| {
        let start = words.find(text).unwrap();
        json!({"part": 0, "start": start, "end": start + text.len(), "sender": sender})
    };
    let mut first = sent("First thing.", crate::MODULE_ID);
    first["client_message_id"] = json!("c-first");
    let mut second = sent("Second thing.", crate::MODULE_ID);
    second["client_message_id"] = json!("c-second");
    let mut third = sent("The build finished.", "prefrontal");
    third["notice"] = json!(true);
    let mut together = person(1, words);
    together["sender"] = json!(crate::MODULE_ID);
    together["client_message_id"] = json!("c-first");
    together["joined_sends"] = json!([first, second, third]);
    let c = chat(true, vec![together, prose(2)]).await;
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200});
    let full = chat_list::read(&c.app, &ask).await.unwrap();
    let answer: Answer = serde_json::from_value(full.clone()).unwrap();
    let shown: Vec<(&str, Kind, &str)> = answer
        .entries
        .iter()
        .take(3)
        .map(|entry| (&*entry.id, entry.kind, entry.text().unwrap_or_default()))
        .collect();
    assert_eq!(
        shown,
        [
            ("c-first", Kind::Person, "First thing."),
            ("c-second", Kind::Person, "Second thing."),
            ("m1#s2", Kind::Arrival, "The build finished."),
        ]
    );
    assert_eq!(answer.entries[2].content["notice"]["sender"], "prefrontal");
    keep("several-in-one", &steady(full));
}

/// A host stores the person's answer to an ask together with the message they sent
/// right after. Both are theirs: the answer's wake record is found by its own send.
#[tokio::test]
async fn an_answer_stored_with_another_message_stays_an_answer() {
    let words = "And please hurry.\n\nYes, publish it.";
    let mut first = json!({"part": 0, "start": 0, "end": 17, "sender": crate::MODULE_ID});
    first["client_message_id"] = json!("c-first");
    let second = json!({"part": 0, "start": 19, "end": words.len(), "sender": "prefrontal",
        "send_id": "send_answer", "notice": true});
    let mut together = person(1, words);
    together["sender"] = json!(crate::MODULE_ID);
    together["client_message_id"] = json!("c-first");
    together["joined_sends"] = json!([first, second]);
    let c = chat(true, vec![together, prose(2)]).await;
    let wake = json!({"kind": "wake", "runner": {"kind": "reserved", "module_id": "broca"},
        "session": SESSION, "send_id": "send_answer", "body": {"items": [{"kind": "ask_answer",
            "refs": {"ask": "ask_1", "question": "Publish it?", "answer": {"text": "Yes"},
                "by": "person"},
            "at": 1_793_800_000_000_u64, "excerpt": "You answered: Yes"}]}});
    let ask = json!({"session": SESSION, "harness": "broca", "count": 200, "view": "simple"});
    let shown = async || {
        let answer = chat_list::read(&c.app, &ask).await.unwrap();
        let answer: Answer = serde_json::from_value(answer).unwrap();
        let entries = answer
            .entries
            .into_iter()
            .filter(|entry| entry.kind != Kind::Chat);
        let entries = entries.take(2).map(|entry| (entry.id.clone(), entry.kind));
        entries.collect::<Vec<_>>()
    };
    let first = ("c-first".to_owned(), Kind::Person);
    let is_answer = |(_, kind): &(String, Kind)| *kind == Kind::AskAnswer;
    assert!(!shown().await.iter().any(is_answer));

    let outcome =
        crate::notices::wakes::write(Some(&c.notices), Some(reserved("prefrontal")), &wake).await;
    let written = matches!(outcome, subc_client_rs::HandlerOutcome::Response(_));
    assert!(written, "{outcome:?}");
    let expected = [first, ("m1#s1".to_owned(), Kind::AskAnswer)];
    for _ in 0..500 {
        if shown().await == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the answer never showed: {:?}", shown().await);
}

/// `tests/data/broca-reply-model-v1`, copied unchanged from Model Runner's
/// recording: each step of the list names the model that wrote it, and the
/// page the apps read today is the same with and without that fact.
#[tokio::test]
async fn each_step_names_its_model() {
    let recorded = |name: &str| -> Vec<Value> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/broca-reply-model-v1")
            .join(name);
        let page: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        page["messages"].as_array().unwrap().clone()
    };
    let with = chat(false, recorded("read-with-reply-model.json")).await;
    let without = chat(false, recorded("read-without-reply-model.json")).await;
    let page = json!({"session": SESSION, "harness": "broca", "limit": 50});
    let method = super::super::super::TRANSCRIPT_PAGE;
    let new = with.app.read(method, page.clone()).await.unwrap();
    let old = without.app.read(method, page).await.unwrap();
    assert_eq!(new["messages"], old["messages"]);
    assert_eq!(new["messages"].as_array().unwrap().len(), 10);

    let ask = json!({"session": SESSION, "harness": "broca", "count": 50});
    let full = chat_list::read(&with.app, &ask).await.unwrap();
    let answer: Answer = serde_json::from_value(full).unwrap();
    let models: Vec<Option<&str>> = answer
        .entries
        .iter()
        .filter(|entry| entry.kind == Kind::Passage)
        .map(|entry| entry.content["step"]["model"]["model"].as_str())
        .collect();
    assert_eq!(
        models,
        [
            Some("claude-sonnet-5"),
            None,
            Some("claude-opus-5"),
            Some("gpt-5.6"),
            Some("claude-opus-4-8"),
        ]
    );
}

/// A runner can offer something else after a restart with other settings,
/// though its build is the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_runner_is_asked_again_what_it_offers() {
    let c = super::simple_samples::chat(
        false,
        vec![super::simple_samples::person(1, "Is the page ready?")],
    )
    .await;
    let ask = json!({"session": "alfonso:head", "harness": "broca", "count": 10});
    crate::app_reader::chat_list::read(&c.app, &ask)
        .await
        .unwrap();
    assert_eq!(*c.route.block_orders.lock().unwrap(), [false]);
    *c.route.describe.lock().unwrap() = Some(super::describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
        "live_events",
        "read_display_facts",
        "block_order",
    ]));
    // The feed breaks off as the runner goes away.
    c.route.senders.lock().unwrap().clear();
    let begun = std::time::Instant::now();
    while c.route.block_orders.lock().unwrap().len() < 2 {
        assert!(begun.elapsed().as_secs() < 30, "never followed again");
        // With no app on the chat, the next one that asks has it followed.
        let _ = crate::app_reader::chat_list::read(&c.app, &ask).await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(*c.route.block_orders.lock().unwrap(), [false, true]);
}
