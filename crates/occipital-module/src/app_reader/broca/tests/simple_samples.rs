//! The sample set `phone-reader-simple-v9`: the Simple view of a busy chat as
//! the apps read it with `view: "simple"` (`occipital_app_reader::simple`).
//! Its README says what each file shows. The chat is a Broca head whose plan
//! gives the agent prefrontal's `say` and `ask`, and whose replies record the
//! method `say`: the person's messages and the agent's messages and asks sit
//! among 1,700 messages of the agent's own prose, and a wake holds the
//! person's answer to an ask.

use super::served_samples::{decoded, Served};
use super::tool_display_samples::{pin, reserved};
use super::*;
use crate::display::store::DisplayStore;
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_test_support::ScratchDir;
use subc_client_rs::HandlerOutcome;
use subc_protocol::Principal;

// The frozen v1 replies include hidden tool summaries, v2's ask records lack
// the `outcome` every record carries, v3's versions name Simple rule 2, v4's
// newest page read back up to 2,000 messages to fill its limit, v5's
// versions name Simple rule 3, v6's chat without a message tool leaves out
// the answer its history ends on, and v7's versions name Simple rule 4, so
// Occipital no longer serves them.
const SET: &str = "phone-reader-simple-v9";
const SESSION: &str = "alfonso:head";
/// The agent's own prose between the messages the view shows: more than an
/// older page reads past the newest page's window.
const FILLER: u64 = 1_700;
/// The ordinal just before the newest of the view's messages.
const AT: u64 = 2 + FILLER;

/// The id of the message `AT + n`.
fn id(n: u64) -> String {
    format!("m{}", AT + n)
}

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

fn page(extra: Value) -> Value {
    let mut params = json!({"session": SESSION, "harness": "broca", "view": "simple"});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": params})
}

fn ids(reply: &Value) -> Vec<String> {
    reply["result"]["messages"]
        .as_array()
        .or_else(|| reply["result"]["newTurns"].as_array())
        .or_else(|| reply["result"]["resync"]["messages"].as_array())
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .map(|row| row["messageId"].as_str().unwrap().to_owned())
        .collect()
}

fn claim(version: &Value, since: &str, floor: &str) -> Value {
    json!({"heldVersion": version, "sinceMessageId": since, "heldFloorMessageId": floor})
}

/// The set being served, numbering its requests.
struct Sample {
    served: Served,
    corr: u64,
}

impl Sample {
    /// Read `request`, keep the reply as file `name`, and return it decoded.
    async fn read(&mut self, name: &str, request: Value) -> Value {
        self.corr += 1;
        let reply = self.served.read(self.corr, &request).await;
        let decoded = decoded(&reply);
        self.served.keep(name, &request, reply);
        decoded
    }

    /// Read `request` without keeping it, as a read between two samples.
    async fn quiet(&mut self, request: Value) -> Value {
        self.corr += 1;
        decoded(&self.served.read(self.corr, &request).await)
    }

    /// Send `request`, which is refused, and keep the refusal as file `name`.
    async fn refused(&mut self, name: &str, request: Value) -> String {
        self.corr += 1;
        self.served.send(self.corr, &request).await;
        let (_, reply) = self
            .served
            .next(self.corr, Duration::from_secs(5))
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&reply).into_owned();
        self.served.keep(name, &request, reply);
        text
    }
}

#[tokio::test]
async fn the_simple_view_samples_are_what_the_reader_serves() {
    let at = 2 + FILLER;
    let c = chat(true, entries()).await;
    let mut served = Sample {
        served: Served::new(SET, c.app.clone()),
        corr: 0,
    };

    // 01: the newest five rows the view shows, each trimmed to what it draws.
    let newest = served
        .read("01-newest-page", page(json!({"limit": 5})))
        .await;
    let m = |ordinal: u64| format!("m{ordinal}");
    assert_eq!(
        ids(&newest),
        [m(at + 2), m(at + 4), m(at + 5), m(at + 7), m(at + 9)]
    );
    let first = &newest["result"];
    assert_eq!(first["view"], "simple");
    assert!(
        first["version"].as_str().unwrap().ends_with(":simple:5"),
        "{first}"
    );
    let rows = first["messages"].as_array().unwrap();
    let kinds = |row: &Value| -> Vec<String> {
        row["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| part["type"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(kinds(&rows[2]), ["message", "tool"], "{}", rows[2]);
    assert_eq!(rows[2]["parts"][0]["callKey"], "ck_say");
    assert_eq!(rows[2]["parts"][1]["tool"], "ask");
    assert_eq!(rows[2]["text"], "", "the agent's prose isn't drawn");
    assert_eq!(
        kinds(&rows[4]),
        Vec::<String>::new(),
        "the wake draws from its record"
    );
    let next = first["nextBeforeOrdinal"].as_u64().unwrap();

    // 02: older, across more of the agent's prose than one read goes through.
    let older = served
        .read(
            "02-older-past-the-bound",
            page(json!({"limit": 5, "beforeOrdinal": next})),
        )
        .await;
    assert!(ids(&older).is_empty(), "{older}");
    let next = older["result"]["nextBeforeOrdinal"].as_u64().unwrap();
    assert!(older["result"].get("reachedStart").is_none());

    // 03: older again, to the start.
    let start = served
        .read(
            "03-older-to-the-start",
            page(json!({"limit": 5, "beforeOrdinal": next})),
        )
        .await;
    assert_eq!(ids(&start), [m(1)]);
    assert_eq!(start["result"]["reachedStart"], true);

    // 04: a claim on the newest page after the agent's prose and a new
    // message from the person: only the message is new.
    let version = first["version"].clone();
    {
        let mut entries = c.route.entries.lock().unwrap();
        entries.push(prose(at + 11));
        entries.push(person(at + 12, "Ship it."));
    }
    let matched = served
        .read(
            "04-claim-matched",
            page(json!({"limit": 5, "claim": claim(&version, &m(at + 9), &m(at + 2))})),
        )
        .await;
    assert_eq!(matched["result"]["claim"], "matched", "{matched}");
    assert_eq!(ids(&matched), [m(at + 12)]);

    // 05: a `say` call still unanswered when the claimant last read the page
    // was in the view as a pending message. It's answered after the person's
    // next message, which changes its row in place inside the held range, so
    // the claim answers `diverged` from it.
    {
        let mut entries = c.route.entries.lock().unwrap();
        let mut late = entry(
            at + 13,
            json!({"role": "assistant", "content": [call("call_late", "say",
                json!({"text": "Tagging now.", "level": "chat"}))]}),
        );
        late["reply_method"] = json!("say");
        entries.push(late);
        entries.push(person(at + 14, "Also check the docs."));
    }
    let baseline = served
        .quiet(page(
            json!({"limit": 6, "claim": claim(&version, &m(at + 12), &m(at + 4))}),
        ))
        .await;
    assert_eq!(ids(&baseline), [m(at + 13), m(at + 14)]);
    c.route
        .entries
        .lock()
        .unwrap()
        .push(result(at + 15, "call_late", "sent"));
    let diverged = served
        .read(
            "05-claim-diverged-say-answered",
            // Six rows: the pending message is in the view, and the window
            // still reaches `m(at + 5)` for the next claim.
            page(json!({"limit": 6, "claim": claim(&version, &m(at + 14), &m(at + 5))})),
        )
        .await;
    assert_eq!(diverged["result"]["claim"], "diverged", "{diverged}");
    assert!(ids(&diverged).contains(&m(at + 13)), "{diverged}");

    // 06: prefrontal's record for a held `say` arrives late: the row comes
    // back whole, with the record's reply.
    let record = DisplayWrite::new(
        reserved("broca"),
        "ck_say",
        DisplayKind::Message,
        pin("say", 's'),
        json!({"v": 1, "reply_to": m(at + 2), "media": [], "level": "chat"})
            .as_object()
            .unwrap()
            .clone(),
    );
    c.store.write(&reserved("prefrontal"), &record, 1).unwrap();
    let _ = c.hints.send(crate::display::app::Hint::Write {
        runner: "broca".into(),
        call_key: "ck_say".into(),
    });
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let late = served
        .read(
            "06-claim-diverged-late-record",
            // A window wide enough to hold the changed row again.
            page(json!({"limit": 10, "claim": claim(&version, &m(at + 14), &m(at + 5))})),
        )
        .await;
    assert_eq!(late["result"]["claim"], "diverged", "{late}");
    let held = late["result"]["resync"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["messageId"] == m(at + 5))
        .cloned()
        .unwrap_or_else(|| panic!("{late}"));
    assert_eq!(
        held["parts"][0]["replyTo"]["messageId"],
        m(at + 2),
        "{held}"
    );

    // 07: a claimant that last read the oldest message, far behind the
    // window this read goes through, accepts outside_window.
    let mut outside = page(json!({"limit": 5, "claim": claim(&version, &m(1), &m(1))}));
    outside["params"]["acceptClaims"] = json!(["outside_window"]);
    let outside = served.read("07-claim-outside-window", outside).await;
    assert_eq!(outside["result"]["claim"], "outside_window", "{outside}");

    // 08: a full claim sent with the view names the full version: expired.
    let full = version.as_str().unwrap().trim_end_matches(":simple:5");
    let expired = served
        .read(
            "08-full-claim-on-the-view",
            page(json!({"limit": 5, "claim": claim(&json!(full), &m(at + 14), &m(at + 5))})),
        )
        .await;
    assert_eq!(expired["result"]["claim"], "cursor_expired", "{expired}");

    // 09: the history is rewritten: the claim expires with the new page.
    c.route.history.fetch_add(1, Ordering::SeqCst);
    let rewritten = served
        .read(
            "09-claim-after-rewrite",
            page(json!({"limit": 5, "claim": claim(&version, &m(at + 14), &m(at + 5))})),
        )
        .await;
    assert_eq!(
        rewritten["result"]["claim"], "cursor_expired",
        "{rewritten}"
    );
    assert_ne!(rewritten["result"]["resync"]["version"], version);

    // 10: one message by position reads the full stream: the view is refused.
    let refused = served
        .refused("10-exact-read-refused", page(json!({"messageOrdinal": 1})))
        .await;
    assert!(refused.contains("invalid_request"), "{refused}");

    // 11: a chat with messages, none of which the view shows.
    let quiet = chat(true, (1..=30).map(prose).collect()).await;
    served.served.serve_with(quiet.app.clone());
    let nothing = served
        .read("11-nothing-visible", page(json!({"limit": 5})))
        .await;
    assert!(ids(&nothing).is_empty());
    assert_eq!(nothing["result"]["emptyReason"], "nothing_visible");

    // 12: a chat whose agent has no message tool: its `say` calls are tool
    // calls, so only the person's rows, the asks and the answer show.
    let plain = chat(false, entries()).await;
    served.served.serve_with(plain.app.clone());
    let without = served
        .read("12-no-message-tool", page(json!({"limit": 5})))
        .await;
    let rows = without["result"]["messages"].as_array().unwrap();
    assert!(
        rows.iter().all(|row| !row["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|part| part["type"] == "message")),
        "{without}"
    );

    // 13: the asks' ids, from prefrontal's records of the two calls that
    // filed them, read beside the page as any tool record is.
    served.served.serve_with(c.app.clone());
    let ask_view = crate::display::store::ViewState::View {
        manifest: super::tool_display_samples::view(
            "prefrontal.ask",
            json!({"action": "code", "askId": "id"}),
            super::tool_display_samples::BASH_ROW,
            super::tool_display_samples::BASH_PAGE,
            0,
        ),
        input_schema: super::tool_display_samples::input_schema(
            "question",
            json!({"question": {"type": "string"}}),
        ),
    };
    c.store
        .keep_view("prefrontal", &pin("ask", 'a'), &ask_view, "1.0", 1)
        .unwrap();
    for (call_key, ask) in [
        ("ck_ask_open", "ask_1111111111111111"),
        ("ck_ask_done", "ask_2222222222222222"),
    ] {
        let record = DisplayWrite::new(
            reserved("broca"),
            call_key,
            DisplayKind::Record,
            pin("ask", 'a'),
            json!({"durationMs": 40, "outcome": "success", "action": "create", "askId": ask})
                .as_object()
                .unwrap()
                .clone(),
        );
        c.store.write(&reserved("prefrontal"), &record, 1).unwrap();
    }
    let records = served
        .read(
            "13-ask-records",
            json!({"method": crate::display::app::RECORDS, "params": {"session": SESSION,
                "harness": "broca", "callKeys": ["ck_ask_open", "ck_ask_done"]}}),
        )
        .await;
    let calls = &records["result"]["calls"];
    assert_eq!(
        calls["ck_ask_open"]["record"]["askId"], "ask_1111111111111111",
        "{records}"
    );
    assert_eq!(
        calls["ck_ask_done"]["record"]["askId"],
        "ask_2222222222222222"
    );

    served.served.check();
}

/// A busy chat read in both views keeps the Simple copies its claimants were
/// served apart from the full ones: a Simple claim from before 300 full reads
/// still finds its copy, so a `say` record that arrived since answers
/// `diverged` from the row it changed.
#[tokio::test]
async fn a_simple_copy_outlasts_full_reads() {
    late_record_after_full_reads(false).await;
}

/// A record written for a `say` long after its row was kept, and past the
/// newest messages a read checks again, drops the kept rows, so the row is
/// read again with the record.
#[tokio::test]
async fn a_late_record_reaches_a_row_kept_long_ago() {
    late_record_after_full_reads(true).await;
}

/// A Simple claimant reads, 300 full reads follow with a message each, and
/// then prefrontal's record for the first `say` arrives. With `refreshed`,
/// another Simple reader reads the newest rows before the record does, so
/// only dropping the kept rows brings the row back with its record.
async fn late_record_after_full_reads(refreshed: bool) {
    let at = 2 + FILLER;
    let c = chat(true, entries()).await;
    let mut served = Sample {
        served: Served::new(SET, c.app.clone()),
        corr: 0,
    };
    let simple = served.quiet(page(json!({"limit": 10}))).await;
    let version = simple["result"]["version"].clone();
    let rows = simple["result"]["messages"].as_array().unwrap();
    let newest = rows.last().unwrap()["messageId"]
        .as_str()
        .unwrap()
        .to_owned();
    let floor = rows[0]["messageId"].as_str().unwrap().to_owned();

    let full = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 5}});
    for step in 0..300 {
        c.route.entries.lock().unwrap().push(prose(at + 11 + step));
        served.quiet(full.clone()).await;
    }
    if refreshed {
        served.quiet(page(json!({"limit": 10}))).await;
    }

    let record = DisplayWrite::new(
        reserved("broca"),
        "ck_say",
        DisplayKind::Message,
        pin("say", 's'),
        json!({"v": 1, "reply_to": id(2), "media": [], "level": "chat"})
            .as_object()
            .unwrap()
            .clone(),
    );
    c.store.write(&reserved("prefrontal"), &record, 1).unwrap();
    let _ = c.hints.send(crate::display::app::Hint::Write {
        runner: "broca".into(),
        call_key: "ck_say".into(),
    });
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let claimed = served
        .quiet(page(
            json!({"limit": 10, "claim": claim(&version, &newest, &floor)}),
        ))
        .await;
    assert_eq!(claimed["result"]["claim"], "diverged", "{claimed}");
    assert_eq!(
        claimed["result"]["validThroughMessageId"],
        id(4),
        "{claimed}"
    );
}

/// The sample set `phone-reader-held-copy-v5` (v1's versions name Simple rule
/// 2, v2's newest page read back up to 2,000 messages, v3's versions name
/// Simple rule 3, and v4's Simple rule 4): claims that name
/// the copy they hold (`heldCopy`). The phone reads the Simple view's newest
/// three rows and pages back; prefrontal's record for the `say` in the first
/// of them then lands, which
/// changes that row in place; the desktop reads a wider page. Both copies end
/// at the same message and the desktop's holds the phone's floor, so a claim
/// naming no copy would be checked against the desktop's and answered
/// `matched`, and the phone would keep the row without its record.
#[tokio::test]
async fn a_claim_naming_its_copy_is_checked_against_that_copy() {
    let c = chat(true, entries()).await;
    let mut served = Sample {
        served: Served::new("phone-reader-held-copy-v5", c.app.clone()),
        corr: 0,
    };
    let held = |extra: Value| {
        let mut request = page(extra);
        request["params"]["acceptHeldCopy"] = json!(true);
        request
    };
    let phone = served
        .read("01-newest-page", held(json!({"limit": 3})))
        .await;
    assert_eq!(ids(&phone), [id(5), id(7), id(9)]);
    let phone = &phone["result"];
    let named = phone["heldCopy"].as_str().unwrap().to_owned();
    let back = served
        .read(
            "02-page-back",
            held(json!({"limit": 2, "beforeOrdinal": phone["nextBeforeOrdinal"]})),
        )
        .await;
    assert_eq!(ids(&back), [id(2), id(4)]);
    assert!(back["result"].get("heldCopy").is_none(), "{back}");

    let record = DisplayWrite::new(
        reserved("broca"),
        "ck_say",
        DisplayKind::Message,
        pin("say", 's'),
        json!({"v": 1, "reply_to": id(2), "media": [], "level": "chat"})
            .as_object()
            .unwrap()
            .clone(),
    );
    c.store.write(&reserved("prefrontal"), &record, 1).unwrap();
    let _ = c.hints.send(crate::display::app::Hint::Write {
        runner: "broca".into(),
        call_key: "ck_say".into(),
    });
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let desktop = served
        .read("03-wider-page", held(json!({"limit": 10})))
        .await;
    assert_eq!(ids(&desktop).last().unwrap(), &id(9));
    assert!(ids(&desktop).contains(&id(2)));
    let desktop = &desktop["result"];
    assert_eq!(desktop["version"], phone["version"]);
    assert_ne!(desktop["heldCopy"], phone["heldCopy"]);

    let named_claim = |copy: &str| {
        let mut claim = claim(&phone["version"], &id(9), &id(2));
        claim["heldCopy"] = json!(copy);
        held(json!({"limit": 10, "claim": claim}))
    };
    let diverged = served.read("04-claim-named", named_claim(&named)).await;
    assert_eq!(diverged["result"]["claim"], "diverged", "{diverged}");
    assert_eq!(ids(&diverged)[0], id(5), "{diverged}");
    // The phone now holds the desktop's rows, so the two copies share a name.
    assert_eq!(diverged["result"]["heldCopy"], desktop["heldCopy"]);

    let caught_up = served
        .read(
            "05-claim-caught-up",
            named_claim(diverged["result"]["heldCopy"].as_str().unwrap()),
        )
        .await;
    assert_eq!(caught_up["result"]["claim"], "matched", "{caught_up}");
    assert_eq!(caught_up["result"]["newTurns"], json!([]));

    // A name no longer kept, as after eviction, is checked by the rules for a
    // claim that names none.
    let unknown = format!("c{}", "0".repeat(32));
    let fallback = served
        .read("06-claim-unknown-copy", named_claim(&unknown))
        .await;
    assert_eq!(fallback["result"]["claim"], "matched", "{fallback}");

    // The full view's copies have names of their own.
    let mut full = held(json!({"limit": 3}));
    full["params"].as_object_mut().unwrap().remove("view");
    let full = served.read("07-full-newest-page", full).await;
    assert!(full["result"]["heldCopy"].is_string(), "{full}");
    assert_ne!(full["result"]["heldCopy"], desktop["heldCopy"]);

    // An app that doesn't ask is served no name, as before.
    let plain = served.quiet(page(json!({"limit": 3}))).await;
    assert!(plain["result"].get("heldCopy").is_none(), "{plain}");
    served.served.check();
}

#[tokio::test]
async fn answered_say_crossing_a_page_boundary_is_kept_in_either_view() {
    let mut entries: Vec<_> = (1..=201).map(prose).collect();
    entries[100] = entry(
        101,
        json!({"role":"assistant","content":[call("c","say",json!({"text":"Done."}))]}),
    );
    entries[101] = result(102, "c", "sent");
    let c = chat(true, entries).await;
    let mut sample = Sample {
        served: Served::new(SET, c.app.clone()),
        corr: 0,
    };
    let simple = sample.quiet(page(json!({"limit":1}))).await;
    let mut request = page(json!({"beforeOrdinal":102,"limit":1}));
    request["params"].as_object_mut().unwrap().remove("view");
    let full = sample.quiet(request).await;
    for reply in [&full, &simple] {
        assert_eq!(ids(reply), ["m101"], "{reply}");
        assert_eq!(
            reply["result"]["messages"][0]["parts"][0]["type"], "message",
            "{reply}"
        );
        assert_eq!(reply["result"]["messages"][0]["parts"][0]["text"], "Done.");
    }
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
async fn the_hand_off_samples_are_what_the_reader_serves() {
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
    let mut served = Sample {
        served: Served::new("phone-reader-simple-hand-off-v8", c.app.clone()),
        corr: 0,
    };

    // 01: the person's message, both hand-offs marked `handOff` with their
    // text, and the `say` answer; not the prose, nor the other module's message.
    let newest = served
        .read("01-simple-page", page(json!({"limit": 10})))
        .await;
    assert_eq!(ids(&newest), ["m1", "m3", "m5", "m7"]);
    let rows = newest["result"]["messages"].as_array().unwrap();
    for row in [&rows[1], &rows[3]] {
        assert_eq!(row["handOff"], json!(true), "{row}");
        assert_eq!(row["sentBy"], json!({"module": VOICE}), "{row}");
        assert_eq!(row["parts"].as_array().unwrap().len(), 1, "{row}");
    }
    assert!(rows[0].get("handOff").is_none() && rows[2].get("handOff").is_none());

    // 02: the full view: every row, and the two hand-offs marked `handOff`
    // too, with all their parts; the other module's message carries only
    // `sentBy`.
    let mut full = page(json!({"limit": 10}));
    full["params"].as_object_mut().unwrap().remove("view");
    let whole = served.read("02-full-page", full).await;
    let marked: Vec<&str> = whole["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["handOff"] == true)
        .map(|row| row["messageId"].as_str().unwrap())
        .collect();
    assert_eq!(marked, ["m3", "m7"]);

    // The voice module is switched off: its hand-offs stay hand-offs.
    let listed = std::mem::take(&mut *c.route.voice_fronts.lock().unwrap());
    let off = served.quiet(page(json!({"limit": 10}))).await;
    assert_eq!(ids(&off), ["m1", "m3", "m5", "m7"]);
    *c.route.voice_fronts.lock().unwrap() = listed;

    // 03: the hand-offs' records: the first joins, the second has none.
    let records = json!({"method": crate::notices::wakes::READ, "params": {"session": SESSION,
        "harness": "broca", "messageIds": ["m3", "m7"], "acceptNoticeRecords": true}});
    let read = served.read("03-hand-off-records", records).await;
    assert_eq!(
        read["result"],
        json!({"messages": {}, "notices": {"m3": {"sender": VOICE,
            "view": "nv1:colliculus:hand_off:1",
            "data": {"said": "Is the release ready to tag?"}}}})
    );

    // 04 to 06: the voice front's notice view, and its row and page templates.
    let views = json!({"method": crate::display::app::VIEWS,
        "params": {"pins": ["nv1:colliculus:hand_off:1"]}});
    let answer = served.read("04-notice-view", views).await;
    let answer = answer["result"]["views"]["nv1:colliculus:hand_off:1"].clone();
    assert_eq!(answer["provider"], VOICE, "{answer}");
    for (n, slot, source) in [(5, "row", HAND_OFF_ROW), (6, "page", HAND_OFF_PAGE)] {
        let request = json!({"method": crate::display::app::TEMPLATE,
            "params": {"digest": answer[slot]}});
        let document = served
            .read(&format!("{n:02}-template-{slot}"), request)
            .await;
        assert_eq!(document["result"]["template"]["source"], source);
    }
    served.served.check();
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
