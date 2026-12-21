//! Third-Party Harnesses' synthetic Antigravity chat for carried tool cards
//! (`thalamus-archived-cards-1221-v3`, copied unchanged): its runner replies
//! (`role.describe`, `session.head`, `session.plan_view`, `session.read`) for
//! one session of nine steps. A step calls `echo` twice: one call keyed
//! `old-a` by this runner, pinned to `echo` major 1, and one keyed `old-b`
//! that Model Runner minted (`call_carrier: broca`), pinned to major 2. A
//! later step calls the same two model ids again: one keyed `old-a-reused`
//! with no pin, the other with no key at all.
//!
//! Chat Views serves the chat through its real handlers, with a stand-in
//! provider serving a view for each pin through the checks a fetched view
//! passes, and synthetic records written through `display.write`: one for
//! each pinned call, under its carrier, and one for `old-a-reused` that
//! mustn't join, since the runner stored no pin for that call. The replies
//! are the sample set `phone-reader-carried-cards-v1`.

use super::antigravity_samples::keeps_checksums;
use super::ordered_samples::{store, HostChat};
use super::say_samples::{OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::{template, BASH_PAGE};
use super::*;
use crate::display::app::{ToolDisplay, RECORDS, TEMPLATE, VIEWS};
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::{CatalogTool, ToolVersion};
use cortexkit_role_tool_provider::views::{
    RecordSchema, ViewEntry, ViewManifest, ViewTool, ViewsReply, ViewsRequest,
};
use cortexkit_test_support::ScratchDir;
use std::collections::HashMap;
use std::path::Path;

const SET: &str = "phone-reader-carried-cards-v1";
const FOLDER: &str = "thalamus-archived-cards-1221-v3";
/// The module the recording's calls were dispatched to.
const WRITER: &str = "fixture-provider";
const ROW: &str = "<ToolHeader icon=\"terminal\" title=\"Echo\">\n<Slot width=\"short\" needs={view.record}>\n<Badge text={view.record.said} />\n</Slot>\n</ToolHeader>\n";

fn recording() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(FOLDER)
        .join("reader-replies.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_carried_cards_recording_keeps_its_checksums() {
    keeps_checksums(FOLDER, "5a551b1c0c5258bf", 1);
}

/// `echo` at major `major`, with the recording's input schema.
fn echo(input_schema: &Value, major: u64) -> ViewTool {
    ViewTool::new_versioned("echo", input_schema.clone(), ToolVersion::new(major, 0, 0))
}

/// The stand-in provider's view of `tool`: a row showing what the record
/// says, and a page showing the call's reply.
fn view(tool: ViewTool) -> Value {
    let schema: RecordSchema = serde_json::from_value(
        json!({"name": "fixture.echo", "revision": 1, "fields": {"said": "label"}}),
    )
    .unwrap();
    let manifest = ViewManifest::new(
        schema,
        vec![],
        json!({"row": template("tool_row", ROW), "page": template("tool_page", BASH_PAGE)}),
    )
    .with_template_revision(1)
    .with_tool(tool);
    serde_json::to_value(manifest).unwrap()
}

struct Fixture(HashMap<String, ViewEntry>);

#[async_trait]
impl Providers for Fixture {
    async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String> {
        Ok([(
            WRITER.to_owned(),
            ModuleFacts {
                version: "0.1.0".into(),
                serves_views: true,
            },
        )]
        .into())
    }

    async fn catalog(&self, _writer: &str) -> Result<Vec<CatalogTool>, String> {
        Ok(vec![])
    }

    async fn views(&self, _writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = self.0.get(pin).cloned().unwrap_or(ViewEntry::Unknown);
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

#[tokio::test]
async fn the_carried_cards_samples_are_what_the_reader_serves() {
    let recording = recording();
    let input_schema = &recording["schema"]["input_schema"];
    // The recording's pins are `echo`'s at majors 1 and 2, as the Tool
    // Provider library computes them.
    let pins: Vec<String> = [1, 2]
        .into_iter()
        .map(|major| echo(input_schema, major).schema_pin().unwrap())
        .collect();
    assert_eq!(json!(pins), recording["schema"]["pins"]);
    let mut served_views = HashMap::new();
    for (major, pin) in [1, 2].into_iter().zip(&pins) {
        let reply: ViewsReply =
            serde_json::from_value(json!({"views": {pin: view(echo(input_schema, major))}}))
                .unwrap();
        served_views.extend(reply.views);
    }

    let dir = ScratchDir::new("occipital-carried-cards");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store_db = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) = crate::display::views::start(
        store_db.clone(),
        Arc::new(Fixture(served_views)),
        Some(hints.clone()),
    );
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store_db.clone(), None);
    let _ = slot.set(call_pins);

    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(recording["role.describe"]["result"].clone());
    *route.plan_view.lock().unwrap() = Some(Ok(recording["session.plan_view"]["result"].clone()));
    *route.run_state.lock().unwrap() = Value::Null;
    store(&route, &recording["session.read"]["result"]);
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(HostChat("antigravity")))),
            Arc::new(OneRoute(route)),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(Arc::new(ToolDisplay::new(
        store_db.clone(),
        Some(views.clone()),
        hints.clone(),
    )));
    let mut served = Served::new(SET, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "antigravity"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page. Each call carries the key and pin the runner stored for
    // it: both calls of the first step keyed and pinned, the later step's
    // first call keyed with no pin and its second with neither. Every call
    // is answered.
    let page_request = session(
        super::super::super::TRANSCRIPT_PAGE,
        json!({"limit": 20, "acceptTurnEnds": true, "acceptTurnSaid": true}),
    );
    let page = served.read(1, &page_request).await;
    assert!(!page.windows(10).any(|w| w == b"unreadable"));
    let calls: Vec<Value> = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .collect();
    let identities: Vec<(Value, Value, Value)> = calls
        .iter()
        .map(|part| {
            (
                part["callKey"].clone(),
                part["schemaPin"].clone(),
                part["tool"].clone(),
            )
        })
        .collect();
    assert_eq!(
        identities,
        [
            (json!("old-a"), json!(pins[0]), json!("echo")),
            (json!("old-b"), json!(pins[1]), json!("echo")),
            (json!("old-a-reused"), Value::Null, json!("echo")),
            (Value::Null, Value::Null, json!("echo")),
        ],
        "{calls:?}"
    );
    for part in &calls {
        assert!(part["outputBytes"].is_u64(), "{part}");
    }
    served.keep("01-page", &page_request, page);
    // Each pinned call is filed under the runner that minted its key.
    for (carrier, key) in [(THALAMUS_RUNNER_MODULE_ID, "old-a"), ("broca", "old-b")] {
        for _ in 0..1_000 {
            if store_db.call_pin(carrier, key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(store_db.call_pin(carrier, key).unwrap().is_some(), "{key}");
    }

    // The synthetic records, each under its call's carrier: one for each
    // pinned call, and one for `old-a-reused`, whose call the runner stored
    // without a pin.
    for pin in &pins {
        views.want(WRITER, pin);
        for _ in 0..2_000 {
            if store_db.view(WRITER, pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    for (carrier, key, pin, said) in [
        (
            THALAMUS_RUNNER_MODULE_ID,
            "old-a",
            &pins[0],
            "Echoed from this runner",
        ),
        ("broca", "old-b", &pins[1], "Echoed from Model Runner"),
        (
            THALAMUS_RUNNER_MODULE_ID,
            "old-a-reused",
            &pins[0],
            "Must not join",
        ),
    ] {
        let arguments = json!({"body": {"durationMs": 40, "outcome": "success", "said": said}, "call_key": key, "kind": "record",
            "runner": {"kind": "reserved", "module_id": carrier}, "schema_pin": pin});
        let outcome = crate::display::write(
            Some(&crate::display::State::Open(store_db.clone())),
            Some(&views),
            Some(&hints),
            Some(super::tool_display_samples::reserved(WRITER)),
            &arguments,
        )
        .await;
        let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
            panic!("{key}: refused: {outcome:?}");
        };
        let reply: Value = serde_json::from_slice(&reply).unwrap();
        assert!(reply.get("error").is_none(), "{key}: {reply}");
    }

    // 02: the views for both pins, from the stand-in provider.
    let views_request = session(VIEWS, json!({"pins": pins}));
    let reply = served.read(2, &views_request).await;
    let answers = decoded(&reply)["result"]["views"].clone();
    for pin in &pins {
        assert!(answers[pin]["row"].is_string(), "{pin}: {answers}");
        assert_eq!(answers[pin]["provider"], WRITER, "{pin}");
    }
    let row = answers[&pins[0]]["row"].clone();
    let page_template = answers[&pins[0]]["page"].clone();
    served.keep("02-views", &views_request, reply);

    // 03: the records. Each pinned call gets its own, from its own carrier;
    // `old-a-reused` gets none, though a record is stored under its key, and
    // never `old-a`'s.
    let records_request = session(
        RECORDS,
        json!({"callKeys": ["old-a", "old-b", "old-a-reused"]}),
    );
    let reply = served.read(3, &records_request).await;
    let records = decoded(&reply)["result"]["calls"].clone();
    assert_eq!(
        records["old-a"]["record"],
        json!({"durationMs": 40, "outcome": "success", "said": "Echoed from this runner"}),
        "{records}"
    );
    assert_eq!(
        records["old-b"]["record"],
        json!({"durationMs": 40, "outcome": "success", "said": "Echoed from Model Runner"})
    );
    assert!(records["old-a-reused"]["record"].is_null(), "{records}");
    served.keep("03-records", &records_request, reply);

    // 04 and 05: the row and page templates, by digest.
    for (corr, name, digest) in [
        (4, "04-template-row", &row),
        (5, "05-template-page", &page_template),
    ] {
        let request = json!({"method": TEMPLATE, "params": {"digest": digest}});
        let reply = served.read(corr, &request).await;
        assert!(decoded(&reply)["result"]["template"]["source"].is_string());
        served.keep(name, &request, reply);
    }
    served.check();
}
