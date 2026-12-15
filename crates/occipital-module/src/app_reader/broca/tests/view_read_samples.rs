//! The sample set `phone-reader-view-read-v2`: a call's declared reads, as
//! an app asks for them when it opens the call's page (`session.view_read`,
//! tool-display §6). Its README says what each file shows.
//!
//! A test chat on Model Runner holds two commands of one tool: one answered
//! and still running in the background, and one that hasn't answered yet.
//! The tool's view declares five named reads and one without a name. The
//! provider is a stand-in that answers each read's operation as a provider
//! would, and records what Chat Views sent it.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::{input_schema, pin, reserved, template, BASH_PAGE, BASH_ROW};
use super::*;
use crate::display::app::view_read::{ProviderReads, OPERATION};
use crate::display::app::{ToolDisplay, TEMPLATE, VIEWS};
use crate::display::daemon::CallFailure;
use crate::display::store::{DisplayStore, ViewState};
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_role_tool_provider::views::{
    RecordSchema, ViewManifest, ViewRead, ViewReadFrom, ViewReadIds,
};
use cortexkit_test_support::ScratchDir;
use subc_protocol::FrameType;

/// v2 holds v1's exchanges, byte for byte, plus the view and its templates.
const SET: &str = "phone-reader-view-read-v2";
const CALL: &str = "ck_tests";

/// The stand-in provider: what it was asked, and its answer to each
/// operation.
#[derive(Default)]
struct Provider {
    asked: Mutex<Vec<(String, String, Value)>>,
}

#[async_trait]
impl ProviderReads for Provider {
    async fn read(&self, writer: &str, op: &str, arguments: Value) -> Result<Value, CallFailure> {
        self.asked
            .lock()
            .unwrap()
            .push((writer.into(), op.into(), arguments.clone()));
        match op {
            "bash.output" => Ok(json!({"lines": ["running 12 tests", "test a ... ok"],
                "omittedLines": 0})),
            "fs.peek" => Ok(json!({"files": [{"path": "src/a.rs", "lines": 120},
                {"path": "src/b.rs", "lines": 48}]})),
            "bash.slow" => Err(CallFailure {
                code: None,
                message: "the call deadline passed".into(),
            }),
            _ => Err(CallFailure {
                code: Some("display_read_denied".into()),
                message: "only the display server may read".into(),
            }),
        }
    }
}

/// The command's view: its row and page, a record schema naming the
/// background task it started, and its declared reads.
fn view() -> ViewManifest {
    let schema: RecordSchema = serde_json::from_value(json!({
        "name": "aft.bash", "revision": 1,
        "fields": {"exitCode": "integer", "taskId": "id"}
    }))
    .unwrap();
    let read = |op: &str, name: &str, from: ViewReadFrom, field: &str| {
        ViewRead::new(op).with_ids(name, ViewReadIds::new(from, field))
    };
    ViewManifest::new(
        schema,
        vec![
            read("bash.output", "output", ViewReadFrom::Record, "taskId"),
            read("fs.peek", "files", ViewReadFrom::Input, "paths"),
            read("bash.output", "summary", ViewReadFrom::Completion, "taskId"),
            read("bash.slow", "slow", ViewReadFrom::Record, "taskId"),
            read("bash.audit", "audit", ViewReadFrom::Record, "taskId"),
            // A read without a name, which no page can ask for.
            ViewRead::new("bash.tail"),
        ],
        json!({"row": template("tool_row", BASH_ROW), "page": template("tool_page", BASH_PAGE)}),
    )
    .with_template_revision(1)
}

/// Send `request` and return it with its one reply's frame type and bytes.
async fn ask(served: &mut Served, corr: u64, request: Value) -> (Value, FrameType, Vec<u8>) {
    served.send(corr, &request).await;
    let (ty, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
    (request, ty, reply)
}

#[tokio::test]
async fn the_view_read_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-view-read-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    store
        .keep_view(
            "aft",
            &pin("bash", 'b'),
            &ViewState::View {
                manifest: serde_jcs::to_vec(&view()).unwrap(),
                input_schema: input_schema(
                    "command",
                    json!({"command": {"type": "string"},
                        "paths": {"type": "array", "items": {"type": "string"}}}),
                ),
            },
            "1.0",
            1,
        )
        .unwrap();
    let record = DisplayWrite::new(
        reserved("broca"),
        CALL,
        DisplayKind::Record,
        pin("bash", 'b'),
        json!({"durationMs": 40, "outcome": "held", "taskId": "bg_7f3a"})
            .as_object()
            .unwrap()
            .clone(),
    );
    store.write(&reserved("aft"), &record, 1).unwrap();
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _task) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = vec![
        json!({"mid": "m1", "ordinal": 1, "written_at": 1_793_500_000_000_u64,
            "message": {"role": "user", "content": [{"type": "text", "text": "Run the tests."}]}}),
        json!({"mid": "m2", "ordinal": 2, "written_at": 1_793_500_001_000_u64,
            "tool_times": [{"tool_call_id": "call_tests", "started_at": 1_793_500_001_000_u64,
                "call_key": CALL, "schema_pin": pin("bash", 'b')}],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": "call_tests", "tool_name": "bash",
                "input": {"command": "cargo test", "paths": ["src/a.rs", "src/b.rs"]}}]}}),
        json!({"mid": "m3", "ordinal": 3, "written_at": 1_793_500_001_040_u64,
            "message": {"role": "tool", "content": [{"type": "tool_result",
                "tool_call_id": "call_tests",
                "output": {"kind": "text", "text": "Running in the background as bg_7f3a."}}]}}),
        json!({"mid": "m4", "ordinal": 4, "written_at": 1_793_500_002_000_u64,
            "tool_times": [{"tool_call_id": "call_build", "started_at": 1_793_500_002_000_u64,
                "call_key": "ck_build", "schema_pin": pin("bash", 'b')}],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": "call_build", "tool_name": "bash",
                "input": {"command": "cargo build", "paths": ["src/a.rs"]}}]}}),
    ];
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route)),
        )
        .with_call_pins(slot),
    )));
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let tool = Arc::new(ToolDisplay::new(store.clone(), None, hints));
    let provider = Arc::new(Provider::default());
    tool.set_reads(provider.clone());
    app.set_tool_display(tool);
    let mut served = Served::new(SET, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page holds the command, in message `m2`.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let message = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["parts"][0]["callKey"] == CALL)
        .cloned()
        .unwrap();
    let message_id = message["messageId"].as_str().unwrap().to_owned();
    served.keep("01-page", &page_request, page);

    let read = |read: &str, message_id: &str| {
        session(
            OPERATION,
            json!({"messageId": message_id, "callKey": CALL, "read": read}),
        )
    };

    // 02: a read whose ids are in the call's record: the background task the
    // command started. The provider is asked with the call and those ids,
    // and its answer is passed on as it came.
    let (request, ty, reply) = ask(&mut served, 2, read("output", &message_id)).await;
    assert_eq!(
        ty,
        FrameType::Response,
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(
        decoded(&reply)["result"],
        json!({"lines": ["running 12 tests", "test a ... ok"], "omittedLines": 0})
    );
    assert_eq!(
        provider.asked.lock().unwrap().last().cloned().unwrap(),
        (
            "aft".to_owned(),
            "bash.output".to_owned(),
            json!({"call": {"runner": {"kind": "reserved", "module_id": "broca"},
                "session": SESSION, "call_key": CALL}, "ids": ["bg_7f3a"]})
        )
    );
    served.keep("02-read-record-ids", &request, reply);

    // 03: a read whose ids are in the call's input, as the runner stored it.
    let (request, ty, reply) = ask(&mut served, 3, read("files", &message_id)).await;
    assert_eq!(
        ty,
        FrameType::Response,
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(
        provider.asked.lock().unwrap().last().unwrap().2["ids"],
        json!(["src/a.rs", "src/b.rs"])
    );
    served.keep("03-read-input-ids", &request, reply);

    // 04 to 09: refusals. Only 07 and 08 reach the provider.
    let asked = provider.asked.lock().unwrap().len();
    for (corr, name, read_name, message, code) in [
        (
            4,
            "04-not-declared",
            "diff",
            message_id.as_str(),
            "read_not_declared",
        ),
        (
            5,
            "05-ids-absent",
            "summary",
            message_id.as_str(),
            "read_ids_absent",
        ),
        (6, "06-not-in-message", "output", "m1", "not_found"),
    ] {
        let (request, ty, reply) = ask(&mut served, corr, read(read_name, message)).await;
        assert_eq!(ty, FrameType::Error, "{name}");
        assert_eq!(
            decoded(&reply)["code"],
            code,
            "{name}: {}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(name, &request, reply);
    }
    // 09: a call that hasn't answered yet: its message can't be read whole,
    // so the read is retried later, as one whose provider didn't answer is.
    let running = session(
        OPERATION,
        json!({"messageId": "m4", "callKey": "ck_build", "read": "output"}),
    );
    let (request, ty, reply) = ask(&mut served, 9, running).await;
    assert_eq!(ty, FrameType::Error);
    assert_eq!(
        decoded(&reply)["code"],
        "read_unavailable",
        "{}",
        String::from_utf8_lossy(&reply)
    );
    served.keep("09-call-running", &request, reply);
    assert_eq!(provider.asked.lock().unwrap().len(), asked);
    for (corr, name, read_name, code) in [
        (7, "07-provider-unavailable", "slow", "read_unavailable"),
        (8, "08-provider-refused", "audit", "read_refused"),
    ] {
        let (request, ty, reply) = ask(&mut served, corr, read(read_name, &message_id)).await;
        assert_eq!(ty, FrameType::Error, "{name}");
        assert_eq!(
            decoded(&reply)["code"],
            code,
            "{name}: {}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(name, &request, reply);
    }
    // 10 to 12: the view, whose `reads` the page asks by name, and its row and
    // page templates by digest.
    let views_request = json!({"method": VIEWS, "params": {"pins": [pin("bash", 'b')]}});
    let views = served.read(10, &views_request).await;
    let view = decoded(&views)["result"]["views"][pin("bash", 'b')].clone();
    assert_eq!(view["reads"].as_array().map(Vec::len), Some(6), "{view}");
    served.keep("10-views", &views_request, views);
    for (corr, name, slot) in [
        (11, "11-template-row", "row"),
        (12, "12-template-page", "page"),
    ] {
        let request = json!({"method": TEMPLATE, "params": {"digest": view[slot]}});
        let template = served.read(corr, &request).await;
        assert!(decoded(&template)["result"]["template"]["source"].is_string());
        served.keep(name, &request, template);
    }
    served.check();
}
