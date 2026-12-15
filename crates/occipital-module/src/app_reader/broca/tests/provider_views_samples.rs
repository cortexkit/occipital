//! The sample set `phone-reader-provider-views-v1`: AFT's and Browser and
//! Computer Use's real tool views on the current tool catalog (`91c70fc8`),
//! with the records, completions and details their calls write, as the apps
//! get them through Chat Views. Its README says what each file shows.
//!
//! Each provider's recording is its own, copied unchanged with its checksums:
//! AFT's `aft-provider-views-91c70fc8-v3` (its `tool.views` answer for every
//! pin it serves, its `tool.catalog` answer, and each call's `display.write`
//! requests in order) and Browser and Computer Use's
//! `cerebellum-provider-views-v1` (its `tool.views` answers, and each record
//! and completion as its `display.read` answers it, since that provider's
//! records are pulled). Every view goes through the checks a fetched view
//! passes, and every record through Chat Views' real `display.write`.
//!
//! The one change made to a recording: Browser and Computer Use recorded its
//! calls under a stand-in runner (`synthetic-runner`). A record names the
//! runner that carried its call, so here it names the chat's runner instead.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::reserved;
use super::*;
use crate::display::app::{ToolDisplay, DETAIL, RECORDS, TEMPLATE, VIEWS};
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-provider-views-v1";
const AFT: &str = "aft-provider-views-91c70fc8-v3";
const AFT_SUMS: &str = "d2c7093f1c1d952e";
const CEREBELLUM: &str = "cerebellum-provider-views-v1";
const CEREBELLUM_SUMS: &str = "605706b2d111a2b8";

/// AFT's call cases, in the chat's order. `read` has no view and writes
/// nothing, so it draws as the plain pill.
const AFT_CALLS: [&str; 11] = [
    "bash-finished",
    "bash-failed",
    "bash-running",
    "bash-stopped",
    "edit",
    "edit-hashline-move",
    "edit-hashline-put",
    "edit-hashline-patch",
    "write",
    "read-30-lines",
    "apply-patch",
];

/// Browser and Computer Use's calls: a finished one and one the person
/// declined, for each tool.
const CEREBELLUM_CALLS: [(&str, &str); 4] = [
    ("browser_use", "finished"),
    ("browser_use", "refused"),
    ("computer_use", "finished"),
    ("computer_use", "refused"),
];

/// AFT's notice views.
const NOTICE_VIEWS: [&str; 3] = [
    "nv1:aft:bash_finished:1",
    "nv1:aft:bash_still_running:1",
    "nv1:aft:bash_watch:1",
];

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

fn file(set: &str, path: &str) -> Value {
    serde_json::from_slice(&std::fs::read(folder(set).join(path)).unwrap()).unwrap()
}

/// Browser and Computer Use's file for `tool`'s `case` call, `part` such as
/// `call` or `record.display-read-response`.
fn cerebellum(tool: &str, case: &str, part: &str) -> Option<Value> {
    let path =
        format!("display_primary_{tool}_{case}_catalog-91c70fc8_template-revision-10_{part}.json");
    folder(CEREBELLUM)
        .join(&path)
        .exists()
        .then(|| file(CEREBELLUM, &path))
}

#[test]
fn the_provider_view_recordings_keep_their_checksums() {
    for (set, prefix) in [(AFT, AFT_SUMS), (CEREBELLUM, CEREBELLUM_SUMS)] {
        let sums = std::fs::read(folder(set).join("SHA256SUMS")).unwrap();
        assert!(
            format!("{:x}", Sha256::digest(&sums)).starts_with(prefix),
            "{set}"
        );
        for line in String::from_utf8(sums).unwrap().lines() {
            let (expected, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(folder(set).join(name)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        }
    }
}

/// Each provider as Chat Views reaches it: running and serving views, with
/// its recorded `tool.views` answers and its recorded `tool.catalog` answer
/// to Chat Views' own request (empty arguments).
struct Recorded {
    views: HashMap<&'static str, HashMap<String, ViewEntry>>,
    catalogs: HashMap<&'static str, Vec<CatalogTool>>,
}

impl Recorded {
    fn load() -> Self {
        let mut views = HashMap::new();
        for (writer, set, dir) in [("aft", AFT, "tool-views"), ("cerebellum", CEREBELLUM, "")] {
            let mut served = HashMap::new();
            for entry in std::fs::read_dir(folder(set).join(dir)).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                // Browser and Computer Use's primary views only; its control
                // set is the catalog live today.
                if writer == "cerebellum" && !name.starts_with("tool-views_primary_") {
                    continue;
                }
                if !name.ends_with(".json") {
                    continue;
                }
                let reply: ViewsReply =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                served.extend(reply.views);
            }
            views.insert(writer, served);
        }
        let mut catalogs = HashMap::new();
        for (writer, set, path) in [
            ("aft", AFT, "tool-catalog/default.json"),
            (
                "cerebellum",
                CEREBELLUM,
                "tool-catalog_macos_catalog-ca7e7e31_default.json",
            ),
        ] {
            let catalog = file(set, path);
            catalogs.insert(
                writer,
                serde_json::from_value(catalog["tools"].clone()).unwrap(),
            );
        }
        Self { views, catalogs }
    }
}

#[async_trait]
impl Providers for Recorded {
    async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String> {
        Ok(["aft", "cerebellum"]
            .map(|writer| {
                (
                    writer.to_owned(),
                    ModuleFacts {
                        version: "0.1.0+recorded".into(),
                        serves_views: true,
                    },
                )
            })
            .into())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        self.catalogs
            .get(writer)
            .cloned()
            .ok_or_else(|| format!("{writer} has no recorded catalog"))
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        let served = &self.views[writer];
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = served.get(pin).cloned().unwrap_or(ViewEntry::Unknown);
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

/// One call in the chat: its key, tool, pin, input, whether it has ended, and
/// whether it failed.
struct Call {
    key: String,
    tool: String,
    pin: Option<String>,
    input: Value,
    ended: bool,
    failed: bool,
}

fn calls() -> Vec<Call> {
    let mut calls = Vec::new();
    for case in AFT_CALLS {
        let dir = folder(AFT).join("calls").join(case);
        let record = dir.join("001-record.json");
        let pin = record.exists().then(|| {
            file(AFT, &format!("calls/{case}/001-record.json"))["arguments"]["schema_pin"]
                .as_str()
                .unwrap()
                .to_owned()
        });
        let tool = match &pin {
            Some(pin) => pin.split(':').nth(1).unwrap().to_owned(),
            None => case.split('-').next().unwrap().to_owned(),
        };
        calls.push(Call {
            key: case.to_owned(),
            tool,
            pin,
            input: file(AFT, &format!("calls/{case}/input.json")),
            ended: case != "bash-running",
            failed: case == "bash-failed",
        });
    }
    for (tool, case) in CEREBELLUM_CALLS {
        let call = cerebellum(tool, case, "call").unwrap();
        let record = cerebellum(tool, case, "record.display-read-response").unwrap();
        calls.push(Call {
            key: record["call_key"].as_str().unwrap().to_owned(),
            tool: tool.to_owned(),
            pin: Some(record["schema_pin"].as_str().unwrap().to_owned()),
            input: call["arguments"].clone(),
            ended: true,
            failed: case == "refused",
        });
    }
    calls
}

/// The chat: the person's request, then one step per call with its key and
/// pin, and each ended call's result.
fn entries(calls: &[Call]) -> Vec<Value> {
    let mut entries = vec![json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
        "message": {"role": "user", "content": [{"type": "text", "text": "Run the checks."}]}})];
    for (index, call) in calls.iter().enumerate() {
        let id = format!("call_{index}");
        let ordinal = entries.len() as u64 + 1;
        let mut times = json!({"tool_call_id": id, "started_at": 1_000 * ordinal,
            "call_key": call.key});
        if let Some(pin) = &call.pin {
            times["schema_pin"] = json!(pin);
        }
        if call.ended {
            times["finished_at"] = json!(1_000 * ordinal + 400);
        }
        entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal, "tool_times": [times],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": call.tool, "input": call.input}]}}));
        if call.ended {
            let ordinal = ordinal + 1;
            let text = if call.failed { "failed" } else { "done" };
            entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
                "written_at": 1_000 * ordinal,
                "message": {"role": "tool", "content": [{"type": "tool_result",
                    "tool_call_id": id, "output": {"kind": "text", "text": text},
                    "is_error": call.failed}]}}));
        }
    }
    entries
}

async fn write(
    store: &Arc<DisplayStore>,
    views: &crate::display::views::Fetcher,
    hints: &tokio::sync::broadcast::Sender<crate::display::app::Hint>,
    writer: &str,
    arguments: &Value,
) {
    let outcome = crate::display::write(
        Some(&crate::display::State::Open(store.clone())),
        Some(views),
        Some(hints),
        Some(reserved(writer)),
        arguments,
    )
    .await;
    let reply = match outcome {
        subc_client_rs::HandlerOutcome::Response(reply) => reply,
        other => panic!(
            "{writer} {} {}: refused: {}",
            arguments["kind"],
            arguments["call_key"],
            format!("{other:?}").chars().take(400).collect::<String>()
        ),
    };
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    assert!(reply.get("error").is_none(), "{writer}: {reply}");
}

#[tokio::test]
async fn the_provider_view_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-provider-view-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) = crate::display::views::start(
        store.clone(),
        Arc::new(Recorded::load()),
        Some(hints.clone()),
    );
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let calls = calls();
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries(&calls);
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

    // 01: the page holds each call with its key and pin.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let parts: Vec<Value> = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .collect();
    assert_eq!(parts.len(), calls.len());
    served.keep("01-page", &page_request, page);
    for call in &calls {
        for _ in 0..1_000 {
            if store.call_pin("broca", &call.key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    // Each provider writes its records, completions and details in order;
    // each write makes Chat Views fetch the pin's view.
    for case in AFT_CALLS {
        let mut frames: Vec<PathBuf> = std::fs::read_dir(folder(AFT).join("calls").join(case))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                let name = path.file_name().unwrap().to_str().unwrap();
                name.as_bytes()[0].is_ascii_digit()
            })
            .collect();
        frames.sort();
        for frame in frames {
            let request: Value = serde_json::from_slice(&std::fs::read(frame).unwrap()).unwrap();
            assert_eq!(request["name"], "display.write");
            write(&store, &views, &hints, "aft", &request["arguments"]).await;
        }
    }
    for (tool, case) in CEREBELLUM_CALLS {
        for kind in ["record", "completion"] {
            let Some(mut arguments) =
                cerebellum(tool, case, &format!("{kind}.display-read-response"))
            else {
                continue;
            };
            arguments["runner"] = json!({"kind": "reserved", "module_id": "broca"});
            write(&store, &views, &hints, "cerebellum", &arguments).await;
        }
    }
    let pins: BTreeSet<(&str, String)> = calls
        .iter()
        .filter_map(|call| {
            let writer = if call.tool.ends_with("_use") {
                "cerebellum"
            } else {
                "aft"
            };
            call.pin.clone().map(|pin| (writer, pin))
        })
        .chain(NOTICE_VIEWS.map(|key| ("aft", key.to_owned())))
        .collect();
    for (writer, pin) in &pins {
        views.want(writer, pin);
        for _ in 0..2_000 {
            if store.view(writer, pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(store.view(writer, pin).unwrap().is_some(), "{writer} {pin}");
    }

    // 02: every view the chat's calls name, and AFT's notice views, each with
    // the digests of its row and page.
    let keys: Vec<&String> = pins.iter().map(|(_, pin)| pin).collect();
    let views_request = json!({"method": VIEWS, "params": {"pins": keys}});
    let reply = served.read(2, &views_request).await;
    let answers = decoded(&reply)["result"]["views"].clone();
    for (writer, pin) in &pins {
        let view = &answers[pin];
        assert_eq!(view["provider"], *writer, "{pin}: {view}");
        assert!(view["row"].is_string(), "{pin}: {view}");
        assert!(view["page"].is_string(), "{pin}: {view}");
    }
    served.keep("02-views", &views_request, reply);

    // 03: every call's record and completion.
    let call_keys: Vec<&String> = calls.iter().map(|call| &call.key).collect();
    let records_request = session(RECORDS, json!({"callKeys": call_keys}));
    let reply = served.read(3, &records_request).await;
    let records = decoded(&reply)["result"]["calls"].clone();
    for call in &calls {
        let served = &records[&call.key];
        if call.pin.is_some() {
            assert!(served["record"].is_object(), "{}: {records}", call.key);
        } else {
            assert!(served.is_null(), "{}: {records}", call.key);
        }
    }
    served.keep("03-records", &records_request, reply);

    // 04: each call's detail, for the calls that write one.
    let mut corr = 4;
    for case in AFT_CALLS {
        if !folder(AFT)
            .join(format!("calls/{case}/002-detail.json"))
            .exists()
        {
            continue;
        }
        let detail_request = session(DETAIL, json!({"callKey": case}));
        let reply = served.read(corr, &detail_request).await;
        assert!(
            decoded(&reply)["result"]["detail"].is_object(),
            "{case}: {}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(&format!("04-detail-{case}"), &detail_request, reply);
        corr += 1;
    }

    // 05: each row and page template, by digest, once.
    let mut digests: BTreeMap<String, String> = BTreeMap::new();
    for (_, pin) in &pins {
        for slot in ["row", "page"] {
            let digest = answers[pin][slot].as_str().unwrap().to_owned();
            // A tool's pin names the tool second; a notice view's key names
            // its notice third (`nv1:<writer>:<name>:<version>`).
            let mut segments = pin.split(':');
            let name = match segments.next() {
                Some("nv1") => format!("notice-{}", segments.nth(1).unwrap()),
                _ => segments.next().unwrap().to_owned(),
            };
            digests
                .entry(digest)
                .or_insert_with(|| format!("{name}-{slot}"));
        }
    }
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for (digest, name) in digests {
        let count = named.entry(name.clone()).or_default();
        *count += 1;
        let template_request = json!({"method": TEMPLATE, "params": {"digest": digest}});
        let reply = served.read(corr, &template_request).await;
        assert!(
            decoded(&reply)["result"]["template"]["source"].is_string(),
            "{name}"
        );
        served.keep(
            &format!("05-template-{name}-{count}"),
            &template_request,
            reply,
        );
        corr += 1;
    }
    served.check();
}
