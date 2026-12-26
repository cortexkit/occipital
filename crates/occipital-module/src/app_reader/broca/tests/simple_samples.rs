//! The Simple view of a busy chat, as an app reads it from the chat list. The
//! chat is a Broca head whose plan gives the agent prefrontal's `say` and
//! `ask`, and whose replies record the method `say`: the person's messages and
//! the agent's messages and asks sit among 1,700 messages of the agent's own
//! prose, and a wake holds the person's answer to an ask.

use super::served_samples::{decoded, Served};
use super::tool_display_samples::pin;
use super::*;
use crate::display::store::DisplayStore;
use cortexkit_test_support::ScratchDir;
use subc_client_rs::HandlerOutcome;
use subc_protocol::Principal;

const SESSION: &str = "alfonso:head";
/// The agent's own prose between the messages the view shows: more than one
/// read back goes through.
const FILLER: u64 = 1_700;
/// Entorhinal's record of the one chat.
struct OneChat;

#[async_trait]
impl Entorhinal for OneChat {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        assert_eq!(params["session"], SESSION, "{method}");
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null, "runner":"broca", "session":SESSION,
            "harness":"broca", "project_root": crate::test_paths::absolute("/workspace/head"), "network":"unknown", "network_history":[]}}),
        )
    }
}

struct OneRoute(Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for OneRoute {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// The plan in force: prefrontal's `say` and `ask` beside AFT's `bash`, or
/// `bash` alone.
fn plan(message_tool: bool) -> Value {
    let tool = |name: &str, provider: &str| {
        json!({"name": name, "description": name, "input_schema": {"type": "object"},
            "provider": provider})
    };
    let mut tools = vec![tool("bash", "aft")];
    if message_tool {
        tools.push(tool("say", "prefrontal"));
        tools.push(tool("ask", "prefrontal"));
    }
    json!({"generation": 3, "applied_at_ms": 1_794_400_000_000_u64,
        "system": {"text": "Be brief."}, "tools": tools, "as_planned": true})
}

pub(super) fn entry(ordinal: u64, message: Value) -> Value {
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
        "message": message})
}

pub(super) fn person(ordinal: u64, text: &str) -> Value {
    entry(
        ordinal,
        json!({"role": "user", "content": [{"type": "text", "text": text}]}),
    )
}

pub(super) fn prose(ordinal: u64) -> Value {
    entry(
        ordinal,
        json!({"role": "assistant", "content": [{"type": "text", "text": "Working on it."}]}),
    )
}

pub(super) fn call(id: &str, tool: &str, input: Value) -> Value {
    json!({"type": "tool_call", "tool_call_id": id, "tool_name": tool, "input": input})
}

pub(super) fn result(ordinal: u64, id: &str, text: &str) -> Value {
    entry(
        ordinal,
        json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": id,
            "output": {"kind": "text", "text": text}, "is_error": false}]}),
    )
}

/// A wake prefrontal sent, with its send id.
pub(super) fn wake(ordinal: u64, send: &str) -> Value {
    let mut wake = entry(
        ordinal,
        json!({"role": "user", "content": [{"type": "text",
            "text": "<system-reminder>\nInbox: 1 notice.\n</system-reminder>"}]}),
    );
    wake["sender"] = json!("prefrontal");
    wake["send_id"] = json!(send);
    wake["delivered_as"] = json!({"mode": "idle_start"});
    wake["notice"] = json!(true);
    wake
}

/// The chat: the person's question, the agent's prose, then each kind the
/// view shows among kinds it leaves out.
fn entries() -> Vec<Value> {
    let mut entries = vec![person(1, "Is the release ready?")];
    entries.extend((2..2 + FILLER).map(prose));
    let at = 2 + FILLER;
    let mut host_only = person(at + 3, "[Request interrupted by user]");
    host_only["host_parts"] = json!([{"part": "0", "host_code": "interrupted"}]);
    let mut photo = entry(
        at + 4,
        json!({"role": "user", "content": [{"type": "media", "kind": "image",
            "mime": "image/png", "sha256": "ab".repeat(32), "byte_size": 3_592,
            "width": 640, "height": 160}]}),
    );
    photo["notice"] = Value::Null;
    let mut asked = entry(
        at + 5,
        json!({"role": "assistant", "content": [
            {"type": "text", "text": "Checking the release notes."},
            call("call_say", "say", json!({"text": "The release notes are ready.", "level": "chat"})),
            call("call_ask_open", "ask", json!({"question": "Publish the release notes?",
                "options": ["Publish", "Hold"]})),
            call("call_dismiss", "ask", json!({"action": "dismiss", "id": "ask_0123456789abcdef"})),
        ]}),
    );
    asked["tool_times"] = json!([
        {"tool_call_id": "call_say", "started_at": 1_000 * (at + 5), "finished_at": 1_000 * (at + 6),
            "call_key": "ck_say", "schema_pin": pin("say", 's')},
        {"tool_call_id": "call_ask_open", "started_at": 1_000 * (at + 5),
            "finished_at": 1_000 * (at + 6), "call_key": "ck_ask_open", "schema_pin": pin("ask", 'a')},
        {"tool_call_id": "call_dismiss", "started_at": 1_000 * (at + 5),
            "finished_at": 1_000 * (at + 6), "call_key": "ck_dismiss", "schema_pin": pin("ask", 'a')},
    ]);
    let mut asked_again = entry(
        at + 7,
        json!({"role": "assistant", "content": [call("call_ask_done", "ask",
            json!({"question": "Tag the release now?", "options": ["Tag it", "Wait"]}))]}),
    );
    asked_again["tool_times"] = json!([{"tool_call_id": "call_ask_done",
        "started_at": 1_000 * (at + 7), "finished_at": 1_000 * (at + 8),
        "call_key": "ck_ask_done", "schema_pin": pin("ask", 'a')}]);
    entries.extend([
        wake(at, "inbox-send_0000000000000001"),
        person(
            at + 1,
            "<system-reminder>\nInbox: 2 notices.\n</system-reminder>",
        ),
        person(
            at + 2,
            "<system-reminder>\nInbox: 1 notice.\n</system-reminder>\nAnd the changelog?",
        ),
        host_only,
        photo,
        asked,
        entry(
            at + 6,
            json!({"role": "tool", "content": [
                {"type": "tool_result", "tool_call_id": "call_say",
                    "output": {"kind": "text", "text": "sent"}, "is_error": false},
                {"type": "tool_result", "tool_call_id": "call_ask_open",
                    "output": {"kind": "text", "text": "ask_1111111111111111 · open"}, "is_error": false},
                {"type": "tool_result", "tool_call_id": "call_dismiss",
                    "output": {"kind": "text", "text": "dismissed"}, "is_error": false},
            ]}),
        ),
        asked_again,
        result(at + 8, "call_ask_done", "ask_2222222222222222 · open"),
        wake(at + 9, "inbox-send_0000000000000002"),
        prose(at + 10),
    ]);
    entries
}

/// The person's answer to the second ask, as prefrontal writes the wake's
/// record before it sends the wake: the first `ask_answer` item in the
/// tool-display contract's `wakes.json` vector.
fn answer() -> Value {
    let (_, text) = cortexkit_role_tool_display::vectors::FILES
        .iter()
        .find(|(name, _)| *name == "wakes.json")
        .unwrap();
    let vectors: Value = serde_json::from_str(text).unwrap();
    let item = vectors["writes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|case| case["write"]["body"]["items"].as_array().unwrap().clone())
        .find(|item| item["kind"] == "ask_answer")
        .unwrap();
    json!({ "items": [item] })
}

/// A reader of the chat on `route`, with its notices and display store.
pub(super) struct Chat {
    pub(super) app: Arc<super::super::super::AppReader>,
    pub(super) route: Arc<FakeRoute>,
    pub(super) store: Arc<DisplayStore>,
    pub(super) notices: Arc<crate::notices::Notices>,
    pub(super) hints: tokio::sync::broadcast::Sender<crate::display::app::Hint>,
    pins: crate::display::call_pins::CallPinSlot,
    notice_slot: crate::notices::NoticeSlot,
    _dir: ScratchDir,
    _tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Chat {
    /// Another reader of the same runner and the same files, which knows
    /// nothing yet: what the module is after a restart.
    pub(super) fn reader(&self) -> Arc<super::super::super::AppReader> {
        let app = Arc::new(super::super::super::AppReader::new(Arc::new(
            BrocaSources::new(
                Arc::new(Resolver::new(Arc::new(OneChat))),
                Arc::new(OneRoute(self.route.clone())),
            )
            .with_call_pins(self.pins.clone())
            .with_notices(self.notice_slot.clone()),
        )));
        app.set_notices(self.notices.clone());
        app.set_tool_display(Arc::new(crate::display::app::ToolDisplay::new(
            self.store.clone(),
            None,
            self.hints.clone(),
        )));
        app
    }
}

pub(super) async fn chat(message_tool: bool, entries: Vec<Value>) -> Chat {
    let dir = ScratchDir::new("occipital-simple-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let main = crate::store::open(&descriptor).unwrap();
    let file = Arc::new(crate::notices::NoticeStore::open(&descriptor, main.data_root()).unwrap());
    let (notices, notices_task) = crate::notices::Notices::start(file);
    let notice_slot = crate::notices::NoticeSlot::default();
    let _ = notice_slot.set(notices.clone());
    let write = json!({"kind": "wake", "runner": {"kind": "reserved", "module_id": "broca"},
        "session": SESSION, "send_id": "inbox-send_0000000000000002", "body": answer()});
    let reply = crate::notices::wakes::write(
        Some(&notices),
        Some(Principal::Reserved {
            module_id: "prefrontal".into(),
        }),
        &write,
    )
    .await;
    assert!(matches!(reply, HandlerOutcome::Response(_)), "{reply:?}");

    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let (call_pins, pins_task) = crate::display::call_pins::start(store.clone(), None);
    let pins = crate::display::call_pins::CallPinSlot::default();
    let _ = pins.set(call_pins);
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;

    // An agent given `say` wrote each reply under a plan whose method is
    // `say`, which the runner records with the reply.
    let entries = if message_tool {
        super::say_samples::stamped(entries)
    } else {
        entries
    };
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries;
    *route.run_state.lock().unwrap() = Value::Null;
    let mut groups = vec!["attachments", "transcript_reads", "plan_view"];
    if message_tool {
        groups.extend(["plans", "reply_method"]);
    }
    *route.describe.lock().unwrap() = Some(describe_with(&groups));
    *route.plan_view.lock().unwrap() = Some(Ok(plan(message_tool)));
    let mut chat = Chat {
        app: Arc::default(),
        route,
        store,
        notices,
        hints,
        pins,
        notice_slot,
        _dir: dir,
        _tasks: vec![notices_task, pins_task],
    };
    chat.app = chat.reader();
    chat
}

/// The request for the chat's entries in `view`, with `extra`.
fn list(view: &str, extra: Value) -> Value {
    let mut params = json!({"session": SESSION, "harness": "broca", "view": view, "count": 20});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    params
}

async fn read(c: &Chat, view: &str, extra: Value) -> Value {
    let asked = list(view, extra);
    let answer = super::super::super::chat_list::read(&c.app, &asked).await;
    json!(answer.unwrap())
}

/// The entries of `answer` but the chat's own state, each as its message and
/// kind, by their places.
fn drawn_of(answer: &Value) -> Vec<(String, String)> {
    let entries = answer["entries"].as_array().unwrap().iter();
    let mut entries: Vec<&Value> = entries.filter(|entry| entry["kind"] != "chat").collect();
    entries.sort_by_key(|entry| entry["place"].as_str().unwrap_or("~").to_owned());
    let word = |value: &Value| value.as_str().unwrap_or("-").to_owned();
    let line = |entry: &&Value| (word(&entry["message"]), word(&entry["kind"]));
    entries.iter().map(line).collect()
}

fn expected(rows: &[(u64, &str)]) -> Vec<(String, String)> {
    let line = |(ordinal, kind): &(u64, &str)| (format!("m{ordinal}"), (*kind).to_owned());
    rows.iter().map(line).collect()
}

/// The view shows the person's messages, the agent's `say` messages, its asks
/// and the answers to them, and none of the agent's prose. A read back past
/// more prose than it looks through brings nothing and says how far it came.
#[tokio::test]
async fn the_simple_view_shows_who_speaks_to_whom() {
    let at = 2 + FILLER;
    let c = chat(true, entries()).await;
    let newest = read(&c, "simple", json!({})).await;
    assert_eq!(
        drawn_of(&newest),
        expected(&[
            (at + 2, "person"),
            (at + 4, "person"),
            (at + 5, "say"),
            (at + 5, "call"),
            (at + 7, "call"),
            (at + 9, "askAnswer"),
        ]),
        "{newest}"
    );
    let mut answer = newest;
    let mut reads = 0;
    while answer["stretches"][0].get("from").is_some() {
        reads += 1;
        assert!(reads < 10, "the way back ends: {answer}");
        let from = answer["stretches"][0]["from"].clone();
        answer = read(&c, "simple", json!({"before": from})).await;
    }
    assert!(reads > 1, "one read doesn't go through everything");
    assert_eq!(drawn_of(&answer), expected(&[(1, "person")]), "{answer}");

    // A chat with messages, none of which the view shows.
    let quiet = chat(true, (1..=30).map(prose).collect()).await;
    assert!(drawn_of(&read(&quiet, "simple", json!({})).await).is_empty());

    // An agent without a message tool: its `say` calls are tool calls, which
    // the view doesn't show.
    let plain = chat(false, entries()).await;
    let plain = read(&plain, "simple", json!({})).await;
    assert!(
        drawn_of(&plain).iter().all(|(_, kind)| kind != "say"),
        "{plain}"
    );
}

/// The voice front in the hand-off samples, as the daemon's catalog lists it.
pub(super) const VOICE: &str = "colliculus";

/// A message the voice front sent the agent from a call, with its send id.
pub(super) fn hand_off(ordinal: u64, send: &str, said: &str) -> Value {
    let mut entry = person(
        ordinal,
        &format!(
            "The person said on the call:\n{said}\nAnswer with say, replying to this message."
        ),
    );
    entry["sender"] = json!(VOICE);
    entry["send_id"] = json!(send);
    entry["delivered_as"] = json!({"mode": "steer"});
    entry
}

/// The voice front's notice view for a hand-off's record: the person's words
/// from the call, as `said`.
pub(super) fn hand_off_view() -> cortexkit_role_tool_provider::views::NoticeView {
    use cortexkit_role_tool_provider::views::{
        NoticeView, NoticeViewDefinition, NoticeViewTemplates,
    };
    NoticeView::new(
        NoticeViewDefinition::new(
            "hand_off",
            1,
            json!({"type": "object", "properties": {"said": {"type": "string"}},
                "required": ["said"], "additionalProperties": false}),
        ),
        NoticeViewTemplates::new(
            super::tool_display_samples::template("tool_row", HAND_OFF_ROW),
            super::tool_display_samples::template("tool_page", HAND_OFF_PAGE),
        ),
        1,
    )
}

const HAND_OFF_ROW: &str = "<ToolHeader icon=\"message\" title=\"From your call\" />\n";
const HAND_OFF_PAGE: &str = "<TextContent text={input.said} />\n";

/// The sample set `phone-reader-simple-hand-off-v8`: what a voice call hands
/// the agent, in both views (v1's full view had no `handOff` mark, and v7's
/// Simple versions name rule 4, so Occipital no longer serves them). The person types a message; a call hands
/// the agent a question, which it answers with `say`; a second hand-off's
/// record never arrived; and a module that doesn't front calls sends the
/// agent a message too. The voice front writes each hand-off's record, the
/// person's words from the call, before it sends.
#[tokio::test]
async fn a_voice_call_s_hand_offs_are_drawn_in_both_views() {
    let mut answered = entry(
        5,
        json!({"role": "assistant", "content": [
            {"type": "text", "text": "Checking the tag."},
            call("call_say", "say", json!({"text": "Yes, the release is ready to tag.",
                "level": "chat"})),
        ]}),
    );
    answered["tool_times"] = json!([{"tool_call_id": "call_say", "started_at": 5_000,
        "finished_at": 6_000, "call_key": "ck_say", "schema_pin": pin("say", 's')}]);
    let mut other = person(8, "Flow run finished.");
    other["sender"] = json!("basal");
    other["send_id"] = json!("basal-send-1");
    let entries = vec![
        person(1, "Morning."),
        prose(2),
        hand_off(3, "vf-call-1", "Is the release ready to tag?"),
        prose(4),
        answered,
        result(6, "call_say", "sent"),
        hand_off(7, "vf-call-2", "And tell me when it's out."),
        other,
        prose(9),
    ];
    let c = chat(true, entries).await;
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
    let reply = crate::notices::notice_records::store(
        Some(&c.notices),
        None,
        Some(Principal::Reserved {
            module_id: VOICE.into(),
        }),
        &write,
    )
    .await;
    assert_eq!(reply, Ok(cortexkit_role_tool_display::WriteReply::Stored));

    // The person's message, both hand-offs and the `say` answer; not the prose,
    // nor the other module's message.
    let simple = read(&c, "simple", json!({})).await;
    assert_eq!(
        drawn_of(&simple),
        expected(&[(1, "person"), (3, "handOff"), (5, "say"), (7, "handOff")]),
        "{simple}"
    );
    // The full view draws them as hand-offs, too, and the first with what the
    // person said.
    let full = read(&c, "full", json!({})).await;
    let entries = full["entries"].as_array().unwrap();
    let of = |ordinal: u64| {
        let message = format!("m{ordinal}");
        let mut of = entries.iter().filter(|entry| entry["message"] == message);
        of.next().unwrap()
    };
    assert_eq!(of(3)["kind"], "handOff");
    assert_eq!(of(7)["kind"], "handOff");
    assert_ne!(of(8)["kind"], "handOff");
    assert_eq!(
        of(3)["content"]["noticeRecord"],
        json!({"sender": VOICE, "view": "nv1:colliculus:hand_off:1",
            "data": {"said": "Is the release ready to tag?"}}),
        "{}",
        of(3)
    );
    assert!(of(7)["content"].get("noticeRecord").is_none(), "{}", of(7));

    // The voice module is switched off: its hand-offs stay hand-offs.
    c.route.voice_fronts.lock().unwrap().clear();
    let one = json!({"session": SESSION, "harness": "broca", "messageOrdinal": 3});
    let one = c.app.read(crate::app_reader::TRANSCRIPT_PAGE, one).await;
    assert_eq!(one.unwrap()["messages"][0]["handOff"], true);

    // The voice front's notice view, and its row and page templates.
    let mut served = Served::new("phone-reader-simple-hand-off-v8", c.app.clone());
    let mut corr = 0;
    let mut ask = async |name: String, request: Value| {
        corr += 1;
        let reply = served.read(corr, &request).await;
        let answer = decoded(&reply);
        served.keep(&name, &request, reply);
        answer
    };
    let views = json!({"method": crate::display::app::VIEWS,
        "params": {"pins": ["nv1:colliculus:hand_off:1"]}});
    let answer = ask("04-notice-view".into(), views).await;
    let answer = answer["result"]["views"]["nv1:colliculus:hand_off:1"].clone();
    assert_eq!(answer["provider"], VOICE, "{answer}");
    for (n, slot, source) in [(5, "row", HAND_OFF_ROW), (6, "page", HAND_OFF_PAGE)] {
        let request = json!({"method": crate::display::app::TEMPLATE,
            "params": {"digest": answer[slot]}});
        let document = ask(format!("{n:02}-template-{slot}"), request).await;
        assert_eq!(document["result"]["template"]["source"], source);
    }
    served.check();
}

/// Only a module the daemon verified by its launch nonce counts as a voice
/// front, since any module may claim the capability in its manifest.
#[test]
fn a_voice_front_is_a_verified_module_providing_the_capability() {
    let entry = |id: &str, provides: &[&str], verified: bool| -> subc_client_rs::CatalogEntry {
        serde_json::from_value(json!({"module_id": id, "roles": [], "control_ops": [],
            "capabilities": {"provides": provides, "requires": [], "must_never_reach": []},
            "nonce_verified": verified}))
        .unwrap()
    };
    let modules = [
        entry(
            VOICE,
            &["media-provider/v1", "head-session-voice-front/v1"],
            true,
        ),
        entry("claimant", &["head-session-voice-front/v1"], false),
        entry("aft", &["tool-views/v1"], true),
    ];
    assert_eq!(
        super::super::voice_fronts(&modules),
        HashSet::from([VOICE.to_owned()])
    );
}
