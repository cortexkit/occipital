//! The sample set `phone-reader-view-summary-v1`: a view that declares the
//! summary words the apps use for its calls (tool-provider 0.15.35, a view's
//! `summary`), served by `display.views`, and calls whose start record and
//! then record decide those words. Its README says what each file shows.
//!
//! The provider and its view are made up for the set (`example`, tool
//! `command`): no live provider declares a summary yet. Everything else is
//! Chat Views' real path: the view is fetched and checked as any provider's,
//! and the start records and records go through `display.write`. The words
//! each call gets are worked out with the library's own `call_words` from
//! what Chat Views served, and kept as `05-words.json`.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::reserved;
use super::*;
use crate::display::app::{ToolDisplay, RECORDS, VIEWS};
use crate::display::store::{DisplayStore, ViewState};
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;

const SET: &str = "phone-reader-view-summary-v1";
const WRITER: &str = "example";

const ROW: &str = "<ToolHeader icon=\"terminal\" title={input.command}>\n<Slot width=\"short\" needs={view.record}>\n<Badge text={view.record.outcome} />\n</Slot>\n</ToolHeader>\n";

const PAGE: &str = "<ToolText text={input.command} font=\"mono\" />\n";

fn template(profile: &str, source: &str) -> Value {
    let digest = include_str!("../../../../../occipital-lang/catalog/catalog-tool-v1.1.digest");
    json!({"schema": "occipital.template/1", "profile": profile, "executionDialect": "1.0",
        "catalog": {"version": "1.1", "digest": format!("sha256:{}", digest.trim())},
        "reads": [], "source": source})
}

/// The summary: a read names its files; anything else is a command named by
/// its title. The same two cases as `cortexkit_role_tool_provider`'s
/// `vectors::VIEW_SUMMARY_JSON`.
fn summary() -> Value {
    json!([
        {"when": {"field": "action", "is": ["inspect", "read"]}, "verb": "Read",
            "now": "Reading", "one": "file", "many": "files", "same": "paths",
            "kind": "read", "what": {"field": "paths", "form": "file_name"}},
        {"verb": "Ran", "now": "Running", "kind": "command", "what": {"field": "title"}}
    ])
}

fn view() -> ViewEntry {
    serde_json::from_value(json!({
        "record_schema": {"name": "example/command", "revision": 1,
            "fields": {"action": "code", "paths": "project_path", "title": "label",
                "exit_code": "integer"}},
        "reads": [],
        "template": {"row": template("tool_row", ROW), "page": template("tool_page", PAGE)},
        "template_revision": 1,
        "summary": summary(),
        "tool": {"name": "command", "semantics": 1, "input_schema": {
            "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
            "properties": {"command": {"type": "string",
                "description": "The command to run"}},
            "required": ["command"]}}
    }))
    .unwrap()
}

/// The tool's pin, which its view's tool recomputes to.
fn the_pin() -> String {
    let ViewEntry::Manifest(view) = view() else {
        unreachable!()
    };
    view.tool.as_ref().unwrap().schema_pin().unwrap()
}

struct Example;

#[async_trait]
impl Providers for Example {
    async fn modules(&self) -> Result<std::collections::HashMap<String, ModuleFacts>, String> {
        Ok([(
            WRITER.to_owned(),
            ModuleFacts {
                version: "0.1.0+sample".into(),
                serves_views: true,
            },
        )]
        .into())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        assert_eq!(writer, WRITER);
        Ok(vec![])
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        assert_eq!(writer, WRITER);
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = if *pin == the_pin() {
                        view()
                    } else {
                        ViewEntry::Unknown
                    };
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

/// The chat: the person's request, a read that has finished, and a build
/// still running.
fn entries(pin: &str) -> Vec<Value> {
    let call = |id: &str, key: &str, command: &str, ordinal: u64, finished: bool| {
        let mut times = json!({"tool_call_id": id, "call_key": key, "schema_pin": pin,
            "started_at": 1_000 * ordinal});
        if finished {
            times["finished_at"] = json!(1_000 * ordinal + 400);
        }
        json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
            "tool_times": [times],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": "command", "input": {"command": command}}]}})
    };
    vec![
        json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
            "message": {"role": "user", "content": [{"type": "text",
                "text": "Look at the lexer, then build."}]}}),
        call("call_read", "call-read", "cat src/lexer.rs", 2, true),
        json!({"mid": "m3", "ordinal": 3, "written_at": 3_000,
            "message": {"role": "tool", "content": [{"type": "tool_result",
                "tool_call_id": "call_read", "output": {"kind": "text", "text": "fn lex() {}"},
                "is_error": false}]}}),
        call("call_build", "call-build", "cargo build", 4, false),
    ]
}

async fn write(
    store: &Arc<DisplayStore>,
    views: &crate::display::views::Fetcher,
    hints: &tokio::sync::broadcast::Sender<crate::display::app::Hint>,
    arguments: Value,
) {
    let key = arguments["call_key"].clone();
    let outcome = crate::display::write(
        Some(&crate::display::State::Open(store.clone())),
        Some(views),
        Some(hints),
        Some(reserved(WRITER)),
        &arguments,
    )
    .await;
    let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
        panic!("{key}: refused: {outcome:?}");
    };
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(reply["result"], "stored", "{key}: {reply}");
}

#[tokio::test]
async fn the_view_summary_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-view-summary-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) =
        crate::display::views::start(store.clone(), Arc::new(Example), Some(hints.clone()));
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let pin = the_pin();
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries(&pin);
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route)),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(Arc::new(ToolDisplay::new(
        store.clone(),
        Some(views.clone()),
        hints.clone(),
    )));
    let mut served = Served::new(SET, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the newest page holds both calls with their keys and the pin.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let parts: Vec<Value> = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .collect();
    assert_eq!(parts.len(), 2, "{parts:?}");
    served.keep("01-page", &page_request, page);
    for key in ["call-read", "call-build"] {
        for _ in 0..1_000 {
            if store.call_pin("broca", key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    // Each call's start record, as the provider writes it when the call
    // starts; the first write makes Chat Views fetch and check the view.
    let runner = json!({"kind": "reserved", "module_id": "broca"});
    for (key, body) in [
        (
            "call-read",
            json!({"action": "read", "paths": ["src/lexer.rs"], "title": "cat src/lexer.rs"}),
        ),
        (
            "call-build",
            json!({"action": "run", "title": "cargo build"}),
        ),
    ] {
        write(
            &store,
            &views,
            &hints,
            json!({"kind": "start", "call_key": key, "schema_pin": pin,
                "runner": runner, "body": body}),
        )
        .await;
    }
    for _ in 0..2_000 {
        if store.view(WRITER, &pin).unwrap().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(
        matches!(
            store.view(WRITER, &pin).unwrap(),
            Some(ViewState::View { .. })
        ),
        "the view was refused"
    );

    // 02: the view, its summary served beside its record schema.
    let views_request = json!({"method": VIEWS, "params": {"pins": [pin]}});
    let reply = served.read(2, &views_request).await;
    let view = decoded(&reply)["result"]["views"][pin.as_str()].clone();
    assert_eq!(view["provider"], WRITER, "{view}");
    assert_eq!(view["summary"], summary(), "{view}");
    served.keep("02-views", &views_request, reply);

    // 03: both calls running: each is served its start record.
    let records_request = session(RECORDS, json!({"callKeys": ["call-read", "call-build"]}));
    let reply = served.read(3, &records_request).await;
    let running = decoded(&reply)["result"]["calls"].clone();
    for key in ["call-read", "call-build"] {
        assert!(running[key]["start"].is_object(), "{running}");
        assert!(running[key].get("record").is_none(), "{running}");
    }
    served.keep("03-records-started", &records_request, reply);

    // The read ends: its record arrives.
    write(
        &store,
        &views,
        &hints,
        json!({"kind": "record", "call_key": "call-read", "schema_pin": pin, "runner": runner,
            "body": {"outcome": "success", "durationMs": 40, "action": "read",
                "paths": ["src/lexer.rs", "src/parser.rs"], "title": "cat src/lexer.rs"}}),
    )
    .await;

    // 04: the read is served its record alone; the build still its start.
    let reply = served.read(4, &records_request).await;
    let after = decoded(&reply)["result"]["calls"].clone();
    assert!(after["call-read"]["record"].is_object(), "{after}");
    assert!(after["call-read"].get("start").is_none(), "{after}");
    assert!(after["call-build"]["start"].is_object(), "{after}");
    served.keep("04-records-one-ended", &records_request, reply);

    // 05: the words each call gets, worked out with the library from what
    // Chat Views served, before and after the record: a running call's words
    // come from its start record, then the record decides.
    let words = |calls: &Value, key: &str| {
        let call = &calls[key];
        occipital_lang::chat::call_words(
            "command",
            Some(&view["summary"]),
            call.get("record"),
            call.get("start"),
        )
    };
    let worded = json!({
        "03-records-started": {
            "call-read": words(&running, "call-read"),
            "call-build": words(&running, "call-build"),
        },
        "04-records-one-ended": {
            "call-read": words(&after, "call-read"),
            "call-build": words(&after, "call-build"),
        },
    });
    assert_eq!(
        worded["03-records-started"]["call-read"]["what"],
        "lexer.rs"
    );
    assert_eq!(
        worded["04-records-one-ended"]["call-read"]["same"],
        json!(["src/lexer.rs", "src/parser.rs"])
    );
    assert_eq!(
        worded["04-records-one-ended"]["call-build"]["what"],
        "cargo build"
    );
    let mut text = serde_json::to_string_pretty(&worded).unwrap();
    text.push('\n');
    served.keep_file("05-words.json", text.into_bytes());
    served.check();
}
