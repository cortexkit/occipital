//! Automations' (Basal's) tool views for `codemode` and `flow`, and the records
//! it writes for their calls, as Chat Views keeps and serves them. Basal's
//! own `basal-tool-views-v1` captures are copied unchanged with their
//! checksums into `tests/data/basal-tool-views-v1/`: its `tool.views` answer
//! for its two current pins, four older ones and a pin it doesn't serve; the
//! `display.write` requests for four calls that finished inline; and a held
//! program's record and later completion.
//!
//! Basal's views have no templates yet (`template: {}`), so each call draws as
//! the plain pill, with its record beside it. Every write goes through
//! Chat Views' real `display.write`, which asks Basal for the pin's view, and
//! every view through the checks a fetched view passes. The sample set the
//! apps pin is `phone-reader-basal-tool-views-v1`; its README says what each
//! file shows.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::reserved;
use super::*;
use crate::display::app::{ToolDisplay, RECORDS, VIEWS};
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;
use std::path::{Path, PathBuf};

const CODEMODE: &str =
    "tp1:codemode:30a862f90a3a50d71e4d33f7c96a5b171bce128bc6a864f0ca68b117e220119e:1";
const FLOW: &str = "tp1:flow:0495edd026837798a2a042d0fc3f21fe556edae807c90a12ed910ab48ee26162:1";
const OLD_FLOW: &str =
    "tp1:flow:a02c2cdc3ba81d4191615c359ffbae8c356424ea0057010c0b387c017e5307d3:1";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/basal-tool-views-v1")
}

/// The file `name` of Basal's recording in `tests/data/{data}`.
fn recorded_in(data: &str, name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(data)
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_basal_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("e58c3023e1529e3a"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 3);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Basal as Chat Views reaches it: a running module that serves views, whose
/// `tool.views` answers are the recorded ones. Its views carry their tool, so
/// no catalog read is needed to check them.
struct Basal(ViewsReply);

#[async_trait]
impl Providers for Basal {
    async fn modules(&self) -> Result<std::collections::HashMap<String, ModuleFacts>, String> {
        Ok([(
            "basal".to_owned(),
            ModuleFacts {
                version: "0.1.0+556a06aa".into(),
                serves_views: true,
            },
        )]
        .into())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        assert_eq!(writer, "basal");
        Ok(vec![])
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        assert_eq!(writer, "basal");
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = self.0.views.get(pin).cloned().unwrap_or(ViewEntry::Unknown);
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

/// The chat: the person's request, then one step per call, each with its key
/// and pin, and each call's result. The held program is still running. Its
/// programs carry the pin `codemode`; `reads` adds a program with a large
/// result and two calls that read on in one.
fn entries(codemode: &str, reads: bool) -> Vec<Value> {
    let mut calls = vec![
        (
            "call_list",
            "flow-list",
            "flow",
            FLOW,
            json!({"action": "list"}),
            Some("2 flows"),
        ),
        (
            "call_enable",
            "flow-enable",
            "flow",
            FLOW,
            json!({"action": "enable", "flow_id": "fixture-flow"}),
            Some("not_permitted"),
        ),
        (
            "call_failed",
            "program-failed",
            "codemode",
            codemode,
            json!({"code": "throw new Error('x')"}),
            Some("Error: x"),
        ),
        (
            "call_ok",
            "program-ok",
            "codemode",
            codemode,
            json!({"code": "return await tools.read({path: 'a'})"}),
            Some("ok"),
        ),
        (
            "call_held",
            "program-held",
            "codemode",
            codemode,
            json!({"code": "await tools.ask({question: 'Go?'})"}),
            None,
        ),
    ];
    if reads {
        let more = |offset: u64| json!({"run_id": "run_1", "offset": offset});
        calls.extend([
            (
                "call_large",
                "program-large",
                "codemode",
                codemode,
                json!({"code": "return await tools.read({path: 'big'})"}),
                Some("The first part. Read on with run_id and offset."),
            ),
            (
                "call_read",
                "result-read",
                "codemode",
                codemode,
                more(1_000),
                Some("The second part."),
            ),
            (
                "call_missing",
                "result-missing",
                "codemode",
                codemode,
                more(2_000),
                Some("run_not_found"),
            ),
        ]);
    }
    let mut entries = vec![json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
        "message": {"role": "user", "content": [{"type": "text", "text": "Run the checks."}]}})];
    for (id, key, tool, pin, input, result) in calls {
        let ordinal = entries.len() as u64 + 1;
        let mut times = json!({"tool_call_id": id, "started_at": 1_000 * ordinal,
            "call_key": key, "schema_pin": pin});
        if result.is_some() {
            times["finished_at"] = json!(1_000 * ordinal + 400);
        }
        entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal, "tool_times": [times],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": tool, "input": input}]}}));
        if let Some(text) = result {
            let failed =
                ["not_permitted", "run_not_found"].contains(&text) || text.starts_with("Error");
            let ordinal = ordinal + 1;
            entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
                "written_at": 1_000 * ordinal,
                "message": {"role": "tool", "content": [{"type": "tool_result",
                    "tool_call_id": id, "output": {"kind": "text", "text": text},
                    "is_error": failed}]}}));
        }
    }
    entries
}

async fn write(
    store: &Arc<DisplayStore>,
    views: &crate::display::views::Fetcher,
    hints: &tokio::sync::broadcast::Sender<crate::display::app::Hint>,
    request: &Value,
) {
    assert_eq!(request["name"], "display.write");
    let outcome = crate::display::write(
        Some(&crate::display::State::Open(store.clone())),
        Some(views),
        Some(hints),
        Some(reserved("basal")),
        &request["arguments"],
    )
    .await;
    let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
        panic!("{}: refused", request["arguments"]["call_key"]);
    };
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    assert!(
        reply.get("error").is_none(),
        "{}: {reply}",
        request["arguments"]["call_key"]
    );
}

#[tokio::test]
async fn the_basal_tool_view_samples_are_what_the_reader_serves() {
    serve_samples(
        "basal-tool-views-v1",
        "phone-reader-basal-tool-views-v1",
        CODEMODE,
        false,
    )
    .await;
}

/// Serve Basal's recording in `tests/data/{data}` as the apps read it, and
/// keep the answers as the sample set `set`. `codemode` is the recording's
/// current pin of that tool, and `reads` whether it has calls that read on in
/// a result.
pub(super) async fn serve_samples(data: &str, set: &'static str, codemode: &str, reads: bool) {
    let recorded = |name: &str| recorded_in(data, name);
    let dir = ScratchDir::new("occipital-basal-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let answer: ViewsReply = serde_json::from_value(recorded("tool-views.json")).unwrap();
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) =
        crate::display::views::start(store.clone(), Arc::new(Basal(answer)), Some(hints.clone()));
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries(codemode, reads);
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
    let mut served = Served::new(set, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page holds each call with its key and pin.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let keys: Vec<Value> = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .map(|part| json!([part["callKey"], part["schemaPin"]]))
        .collect();
    assert_eq!(keys.len(), if reads { 8 } else { 5 }, "{keys:?}");
    served.keep("01-page", &page_request, page);
    let mut calls = vec![
        "flow-list",
        "flow-enable",
        "program-failed",
        "program-ok",
        "program-held",
    ];
    if reads {
        calls.extend(["program-large", "result-read", "result-missing"]);
    }
    for key in &calls {
        for _ in 0..1_000 {
            if store.call_pin("broca", key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    // Basal writes its records; each write makes Chat Views ask for the view.
    let inline = recorded("display-writes-inline.json");
    let held = recorded("display-writes-held.json");
    for request in inline.as_array().unwrap() {
        write(&store, &views, &hints, request).await;
    }
    write(&store, &views, &hints, &held[0]).await;
    for pin in [codemode, FLOW] {
        for _ in 0..1_000 {
            if store.view("basal", pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(store.view("basal", pin).unwrap().is_some(), "{pin}");
    }
    views.want("basal", OLD_FLOW);
    for _ in 0..1_000 {
        if store.view("basal", OLD_FLOW).unwrap().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    // 02: Basal's views: a record schema each, and no row or page, so the
    // calls draw as the plain pill. An older pin is served the same way.
    let views_request = json!({"method": VIEWS, "params": {"pins": [codemode, FLOW, OLD_FLOW]}});
    let reply = served.read(2, &views_request).await;
    let served_views = decoded(&reply)["result"]["views"].clone();
    for (pin, name) in [
        (codemode, "basal.codemode"),
        (FLOW, "basal.flow"),
        (OLD_FLOW, "basal.flow"),
    ] {
        let view = &served_views[pin];
        assert_eq!(view["provider"], "basal", "{pin}: {view}");
        assert_eq!(view["recordSchema"]["name"], name, "{pin}");
        assert!(
            view.get("row").is_none() && view.get("page").is_none(),
            "{pin}: {view}"
        );
    }
    served.keep("02-views", &views_request, reply);

    // 03: every call's record, the held program's alone.
    let records_request = session(RECORDS, json!({"callKeys": calls}));
    let reply = served.read(3, &records_request).await;
    let calls = decoded(&reply)["result"]["calls"].clone();
    assert_eq!(calls["flow-list"]["record"]["action"], "list", "{calls}");
    assert_eq!(
        calls["flow-enable"]["record"]["error_code"],
        "not_permitted"
    );
    assert_eq!(calls["flow-enable"]["record"]["flow_id"], "fixture-flow");
    assert_eq!(calls["program-failed"]["record"]["error_code"], "script");
    assert_eq!(calls["program-ok"]["record"]["tools_called"], 1);
    assert_eq!(calls["program-held"]["record"]["outcome"], "held");
    assert!(calls["program-held"].get("completion").is_none(), "{calls}");
    if reads {
        assert_eq!(calls["program-large"]["record"]["outcome"], "success");
        let read = &calls["result-read"]["record"];
        assert_eq!(read["action"], "read_result", "{calls}");
        assert!(read.get("tools_called").is_none(), "{read}");
        assert_eq!(
            calls["result-missing"]["record"]["error_code"],
            "run_not_found"
        );
    }
    served.keep("03-records", &records_request, reply);

    // 04: withdrawal stops the held program, and its completion arrives.
    write(&store, &views, &hints, &held[1]).await;
    let held_request = session(RECORDS, json!({"callKeys": ["program-held"]}));
    let reply = served.read(4, &held_request).await;
    let call = decoded(&reply)["result"]["calls"]["program-held"].clone();
    assert_eq!(call["record"]["outcome"], "held", "{call}");
    assert_eq!(call["completion"]["error_code"], "cancelled", "{call}");
    assert_eq!(call["completion"]["heldMs"], 1000, "{call}");
    served.keep("04-records-held-completion", &held_request, reply);
    served.check();
}
