//! Service Connections' `plexus-tool-views-v2` (plexus main `5f498ed7`,
//! copied unchanged with its checksums): v1.1's recording with summary words
//! on both search views (`template_revision` 2), and start records a running
//! search writes before its end record. Each goes through Chat Views' real
//! view fetch, `display.write` and record join.
//!
//! The one change made to the recording: each write names the chat's runner
//! (`broca`) instead of the stand-in `direct` runner it was recorded under.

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
use std::path::{Path, PathBuf};

const SET: &str = "plexus-tool-views-v2";
const SUMS: &str = "3f02331fcd38a671";
/// The sample set the apps pin: the views and records as Chat Views serves
/// them, a running search included.
const SAMPLES: &str = "phone-reader-search-views-v1";
const WEB: &str =
    "tp1:web_search:9c6179e29664abe50038a65ecaf48cdd29f97f2b55c5f3f3a8a19ea5c86fcd51:2";
const CODE: &str =
    "tp1:code_search:3679ba1a9176b57ac0b1d211c5c63a63f49cc87eec690a690d8777328c244a7f:2";

/// A running search's start record, then its end record, one call each.
const RUNNING: [&str; 2] = ["sample-web-running-success", "sample-web-running-refused"];

/// The recorded writes, one call each.
const CASES: [&str; 7] = [
    "web-search-results",
    "web-search-zero",
    "web-search-refused",
    "web-search-refused-redacted",
    "code-search-results",
    "code-search-zero",
    "code-search-refused",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(SET)
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_service_connections_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with(SUMS));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Service Connections as Chat Views reaches it: running and serving views,
/// with its recorded catalog and views answers.
struct Plexus {
    views: ViewsReply,
    catalog: Vec<CatalogTool>,
}

#[async_trait]
impl Providers for Plexus {
    async fn modules(&self) -> Result<std::collections::HashMap<String, ModuleFacts>, String> {
        Ok([(
            "plexus".to_owned(),
            ModuleFacts {
                version: "0.1.0+48abda85".into(),
                serves_views: true,
            },
        )]
        .into())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        assert_eq!(writer, "plexus");
        Ok(self.catalog.clone())
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        assert_eq!(writer, "plexus");
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = self
                        .views
                        .views
                        .get(pin)
                        .cloned()
                        .unwrap_or(ViewEntry::Unknown);
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

/// The chat: the person's request, then each recorded call with its key and
/// pin, and its result.
fn entries() -> Vec<Value> {
    let mut entries = vec![json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
        "message": {"role": "user", "content": [{"type": "text", "text": "Search."}]}})];
    let names = CASES
        .iter()
        .map(|case| format!("{case}.json"))
        .chain(RUNNING.iter().map(|case| format!("{case}-record.json")));
    for (index, name) in names.enumerate() {
        let case = name.trim_end_matches(".json");
        let write = recorded(&name);
        let key = write["call_key"].as_str().unwrap();
        let pin = write["schema_pin"].as_str().unwrap();
        let tool = pin.split(':').nth(1).unwrap();
        let id = format!("call_{index}");
        let ordinal = entries.len() as u64 + 1;
        let times = json!({"tool_call_id": id, "started_at": 1_000 * ordinal,
            "finished_at": 1_000 * ordinal + 400, "call_key": key, "schema_pin": pin});
        entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal, "tool_times": [times],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": tool, "input": {"query": "q"}}]}}));
        let ordinal = ordinal + 1;
        entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal,
            "message": {"role": "tool", "content": [{"type": "tool_result",
                "tool_call_id": id, "output": {"kind": "text", "text": "done"},
                "is_error": case.contains("refused")}]}}));
    }
    entries
}

/// Both search views are kept, each record is stored, and each call's record
/// is served field for field as written, the redacted query included.
#[tokio::test]
async fn service_connections_search_views_and_records_join() {
    let dir = ScratchDir::new("occipital-plexus-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) = crate::display::views::start(
        store.clone(),
        Arc::new(Plexus {
            views: serde_json::from_value(recorded("views.reply.json")).unwrap(),
            catalog: serde_json::from_value(recorded("catalog.reply.json")["tools"].clone())
                .unwrap(),
        }),
        Some(hints.clone()),
    );
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries();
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
    let mut served = Served::new(SAMPLES, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // The page names each call's key and pin, which Chat Views keeps.
    let page = served
        .read(
            1,
            &session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50})),
        )
        .await;
    let tools = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .count();
    assert_eq!(tools, CASES.len() + RUNNING.len());
    let mut keys = Vec::new();
    let names = CASES
        .iter()
        .map(|case| format!("{case}.json"))
        .chain(RUNNING.iter().map(|case| format!("{case}-record.json")));
    for name in names {
        let key = recorded(&name)["call_key"].as_str().unwrap().to_owned();
        for _ in 0..1_000 {
            if store.call_pin("broca", &key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        keys.push(key);
    }

    let write = |name: String| {
        let store = store.clone();
        let views = views.clone();
        let hints = hints.clone();
        async move {
            let mut arguments = recorded(&name);
            assert_eq!(arguments["runner"], json!({"kind": "direct"}), "{name}");
            arguments["runner"] = json!({"kind": "reserved", "module_id": "broca"});
            let outcome = crate::display::write(
                Some(&crate::display::State::Open(store)),
                Some(&views),
                Some(&hints),
                Some(reserved("plexus")),
                &arguments,
            )
            .await;
            let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
                panic!("{name}: refused: {outcome:?}");
            };
            let reply: Value = serde_json::from_slice(&reply).unwrap();
            assert_eq!(reply["result"], "stored", "{name}: {reply}");
        }
    };
    for case in CASES {
        write(format!("{case}.json")).await;
    }
    for case in RUNNING {
        write(format!("{case}-start.json")).await;
    }
    for pin in [WEB, CODE] {
        views.want("plexus", pin);
        for _ in 0..2_000 {
            if store.view("plexus", pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(
            matches!(
                store.view("plexus", pin).unwrap(),
                Some(ViewState::View { .. })
            ),
            "{pin}"
        );
    }

    let request = json!({"method": VIEWS, "params": {"pins": [WEB, CODE]}});
    let reply = served.read(2, &request).await;
    let answers = decoded(&reply)["result"]["views"].clone();
    served.keep("01-views", &request, reply);
    for (pin, name) in [(WEB, "plexus.web_search"), (CODE, "plexus.code_search")] {
        let view = &answers[pin];
        assert_eq!(view["provider"], "plexus", "{pin}: {view}");
        assert_eq!(view["recordSchema"]["name"], name, "{pin}: {view}");
        assert_eq!(view["recordSchema"]["revision"], 2, "{pin}: {view}");
        assert_eq!(view["recordSchema"]["fields"]["query"], "label", "{pin}");
        // The summary words pass as the writer served them.
        assert_eq!(view["summary"][0]["kind"], "read", "{pin}: {view}");
        assert_eq!(
            view["summary"][0]["what"],
            json!({"field": "query"}),
            "{pin}"
        );
    }
    assert_eq!(answers[WEB]["summary"][0]["verb"], "Searched the web");
    assert_eq!(answers[CODE]["summary"][0]["now"], "Searching code");

    let request = session(RECORDS, json!({"callKeys": keys}));
    let reply = served.read(3, &request).await;
    let calls = decoded(&reply)["result"]["calls"].clone();
    served.keep("02-records-running", &request, reply);
    for case in CASES {
        let write = recorded(&format!("{case}.json"));
        let record = &calls[write["call_key"].as_str().unwrap()]["record"];
        for (name, value) in write["body"].as_object().unwrap() {
            assert_eq!(&record[name.as_str()], value, "{case} {name}: {record}");
        }
    }
    assert_eq!(
        calls["sample-web-refused-redacted"]["record"]["query"],
        "docs for [redacted]"
    );

    // A running search is served its start record until its end record
    // joins, which then replaces it.
    for case in RUNNING {
        let start = &calls[case];
        assert_eq!(
            start["start"]["query"],
            recorded(&format!("{case}-start.json"))["body"]["query"],
            "{case}: {start}"
        );
        assert!(start.get("record").is_none(), "{case}: {start}");
    }
    for case in RUNNING {
        write(format!("{case}-record.json")).await;
    }
    let reply = served.read(4, &request).await;
    let calls = decoded(&reply)["result"]["calls"].clone();
    served.keep("03-records-finished", &request, reply);
    for case in RUNNING {
        let call = &calls[case];
        assert!(call.get("start").is_none(), "{case}: {call}");
        assert_eq!(
            call["record"]["outcome"],
            recorded(&format!("{case}-record.json"))["body"]["outcome"],
            "{case}: {call}"
        );
    }
    served.check();
}
