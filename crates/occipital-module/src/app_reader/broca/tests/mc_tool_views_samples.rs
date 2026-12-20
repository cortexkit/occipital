//! Magic Context's tool views (`mc-tool-views-v1`, copied unchanged from its
//! recording): one file per tool (`ctx_expand`, `ctx_keep`, `ctx_memory`,
//! `ctx_note` with two versions, `ctx_reduce`, `ctx_search`), each version
//! with its `tool.views` answer and three calls as the apps should see them:
//! `green` (its record, and its detail and declared reads where it has them),
//! `red` (a failed call with its record) and `legacy` (a stored result with no
//! call key, so no display data). Chat Views serves them through its real
//! handlers: each view through the checks a fetched view passes, each record
//! and detail through `display.write`, each declared read through
//! `session.view_read` to a stand-in provider answering what the recording
//! says. The served replies must equal the recording's view of each call, and
//! they are the sample set `phone-reader-mc-tool-views-v1`.
//!
//! The recording names every version's calls `fixture-green` and
//! `fixture-red`. One chat holds them all here, so each call's key is
//! `<tool>-<version>-<case>`, such as `ctx_note-1-green`.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::reserved;
use super::*;
use crate::display::app::view_read::{ProviderReads, OPERATION};
use crate::display::app::{ToolDisplay, DETAIL, RECORDS, TEMPLATE, VIEWS};
use crate::display::daemon::CallFailure;
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-mc-tool-views-v1";
const WRITER: &str = "magic-context";
const TOOLS: &[&str] = &[
    "ctx_expand",
    "ctx_keep",
    "ctx_memory",
    "ctx_note",
    "ctx_reduce",
    "ctx_search",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mc-tool-views-v1")
}

fn json_file(path: PathBuf) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_mc_tool_view_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("7bae88ce8ab8e49e"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 6);
}

/// One call of the recording: its tool, the version's pin and view, the call
/// as made, and the view of it the apps should see.
struct Case {
    key: Option<String>,
    tool: String,
    pin: String,
    arguments: Value,
    view: Value,
}

/// Each version's view by pin, and every call.
fn recording() -> (BTreeMap<String, Value>, Vec<Case>) {
    let mut views = BTreeMap::new();
    let mut cases = Vec::new();
    for tool in TOOLS {
        let file = json_file(root().join(format!("{tool}.json")));
        for (version, variant) in file["variants"].as_array().unwrap().iter().enumerate() {
            let pin = variant["green"]["call"]["schema_pin"]
                .as_str()
                .unwrap()
                .to_owned();
            views.insert(pin.clone(), variant["manifest"].clone());
            for name in ["green", "red", "legacy"] {
                let case = &variant[name];
                let keyed = case["call"].get("call_key").is_some();
                if keyed {
                    assert_eq!(case["call"]["schema_pin"], json!(pin), "{tool} {name}");
                }
                cases.push(Case {
                    key: keyed.then(|| format!("{tool}-{version}-{name}")),
                    tool: (*tool).to_owned(),
                    pin: pin.clone(),
                    arguments: case["call"]["arguments"].clone(),
                    view: case["view"].clone(),
                });
            }
        }
    }
    (views, cases)
}

struct Mc(HashMap<String, ViewEntry>);

#[async_trait]
impl Providers for Mc {
    async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String> {
        Ok([(
            WRITER.to_owned(),
            ModuleFacts {
                version: "0.1.0+33d963d76d".into(),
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

/// The stand-in provider for declared reads: for each call key, the answer
/// the recording's view of that call shows for each read's operation.
#[derive(Default)]
struct Reads {
    answers: HashMap<(String, String), Value>,
    asked: Mutex<Vec<(String, String, Value)>>,
}

#[async_trait]
impl ProviderReads for Reads {
    async fn read(&self, writer: &str, op: &str, arguments: Value) -> Result<Value, CallFailure> {
        self.asked
            .lock()
            .unwrap()
            .push((writer.into(), op.into(), arguments.clone()));
        let key = arguments["call"]["call_key"].as_str().unwrap_or_default();
        self.answers
            .get(&(key.to_owned(), op.to_owned()))
            .cloned()
            .ok_or_else(|| CallFailure {
                code: Some("not_found".into()),
                message: format!("no recorded answer for {op} of {key}"),
            })
    }
}

#[tokio::test]
async fn the_mc_tool_view_samples_are_what_the_reader_serves() {
    let (documents, cases) = recording();
    assert_eq!(documents.len(), 7);
    assert_eq!(cases.len(), 21);
    let mut served_views = HashMap::new();
    for (pin, manifest) in &documents {
        let reply: ViewsReply = serde_json::from_value(json!({"views": {pin: manifest}})).unwrap();
        served_views.extend(reply.views);
    }

    // The answers of each call's declared reads, by the read's operation.
    let mut reads = Reads::default();
    for case in &cases {
        let (Some(key), Some(answers)) = (&case.key, case.view["reads"].as_object()) else {
            continue;
        };
        for declared in documents[&case.pin]["reads"].as_array().unwrap() {
            let name = declared["name"].as_str().unwrap();
            let op = declared["op"].as_str().unwrap();
            assert_eq!(answers[name]["status"], "ready", "{key} {name}");
            reads
                .answers
                .insert((key.clone(), op.to_owned()), answers[name]["value"].clone());
        }
    }
    let reads = Arc::new(reads);

    let dir = ScratchDir::new("occipital-mc-tool-views");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) = crate::display::views::start(
        store.clone(),
        Arc::new(Mc(served_views)),
        Some(hints.clone()),
    );
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);

    // One chat: the person's message, then each call and its result.
    let mut entries = vec![json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
        "message": {"role": "user", "content": [{"type": "text", "text": "Tidy the context."}]}})];
    for (index, case) in cases.iter().enumerate() {
        let id = format!("call_{index}");
        let ordinal = entries.len() as u64 + 1;
        let mut call = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal,
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": case.tool, "input": case.arguments}]}});
        if let Some(key) = &case.key {
            call["tool_times"] = json!([{"tool_call_id": id, "started_at": 1_000 * ordinal,
                "finished_at": 1_000 * ordinal + 400, "call_key": key, "schema_pin": case.pin}]);
        }
        entries.push(call);
        entries.push(
            json!({"mid": format!("m{}", ordinal + 1), "ordinal": ordinal + 1,
            "written_at": 1_000 * ordinal + 500,
            "message": {"role": "tool", "content": [{"type": "tool_result",
                "tool_call_id": id,
                "output": {"kind": "text", "text": case.view["output"]},
                "is_error": case.view["call"]["isError"]}]}}),
        );
    }
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries;
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route)),
        )
        .with_call_pins(slot),
    )));
    let tool = Arc::new(ToolDisplay::new(
        store.clone(),
        Some(views.clone()),
        hints.clone(),
    ));
    tool.set_reads(reads.clone());
    app.set_tool_display(tool);
    let mut served = Served::new(SET, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page. A keyed call carries its key and pin; a legacy one has
    // neither, so no display data joins it.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 100}));
    let page = served.read(1, &page_request).await;
    let rows = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .clone();
    let ordinal_of: HashMap<String, u64> = rows
        .iter()
        .map(|row| {
            (
                row["messageId"].as_str().unwrap_or_default().to_owned(),
                row["ordinal"].as_u64().unwrap_or_default(),
            )
        })
        .collect();
    let parts: Vec<(String, Value)> = rows
        .iter()
        .flat_map(|row| {
            let id = row["messageId"].as_str().unwrap_or_default().to_owned();
            row["parts"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|part| part["type"] == "tool")
                .map(move |part| (id.clone(), part))
        })
        .collect();
    assert_eq!(parts.len(), cases.len());
    let mut message_of = HashMap::new();
    for ((message, part), case) in parts.iter().zip(&cases) {
        assert_eq!(part["tool"], json!(case.tool), "{part}");
        match &case.key {
            Some(key) => {
                assert_eq!(part["callKey"], json!(key), "{part}");
                assert_eq!(part["schemaPin"], json!(case.pin), "{part}");
                message_of.insert(key.clone(), message.clone());
            }
            None => assert!(part.get("callKey").is_none(), "{part}"),
        }
        assert_eq!(
            part["isError"] == true,
            case.view["call"]["isError"] == true,
            "{part}"
        );
    }
    served.keep("01-page", &page_request, page);
    for case in &cases {
        let Some(key) = &case.key else { continue };
        for _ in 0..1_000 {
            if store.call_pin("broca", key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    // Each keyed call's record, and its detail where it has one.
    for case in &cases {
        let Some(key) = &case.key else { continue };
        for (kind, body) in [
            ("record", &case.view["record"]),
            ("detail", &case.view["detail"]),
        ] {
            if body.is_null() {
                continue;
            }
            let arguments = json!({"body": body, "call_key": key, "kind": kind,
                "runner": {"kind": "reserved", "module_id": "broca"}, "schema_pin": case.pin});
            let outcome = crate::display::write(
                Some(&crate::display::State::Open(store.clone())),
                Some(&views),
                Some(&hints),
                Some(reserved(WRITER)),
                &arguments,
            )
            .await;
            let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
                panic!("{key}: {kind} refused: {outcome:?}");
            };
            let reply: Value = serde_json::from_slice(&reply).unwrap();
            assert!(reply.get("error").is_none(), "{key}: {kind}: {reply}");
        }
    }

    // 02: the seven views, from writer `magic-context`.
    for pin in documents.keys() {
        views.want(WRITER, pin);
        for _ in 0..2_000 {
            if store.view(WRITER, pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    let views_request = session(VIEWS, json!({"pins": documents.keys().collect::<Vec<_>>()}));
    let reply = served.read(2, &views_request).await;
    let answers = decoded(&reply)["result"]["views"].clone();
    for (pin, document) in &documents {
        let view = &answers[pin];
        assert!(view["row"].is_string(), "{pin}: {view}");
        // `ctx_keep` and `ctx_reduce` draw a row and no page.
        assert_eq!(
            view["page"].is_string(),
            document["template"].get("page").is_some(),
            "{pin}: {view}"
        );
        assert_eq!(view["provider"], WRITER, "{pin}");
        assert_eq!(view["summary"], document["summary"], "{pin}");
        assert_eq!(view["reads"], document["reads"], "{pin}");
    }
    served.keep("02-views", &views_request, reply);

    // 03: the keyed calls' records. Each equals the recording's view of it,
    // and says whether a detail is kept.
    let keys: Vec<&String> = cases.iter().filter_map(|case| case.key.as_ref()).collect();
    let records_request = session(RECORDS, json!({"callKeys": keys}));
    let reply = served.read(3, &records_request).await;
    let records = decoded(&reply)["result"]["calls"].clone();
    for case in &cases {
        let Some(key) = &case.key else { continue };
        let served = &records[key];
        assert_eq!(served["record"], case.view["record"], "{key}");
        assert_eq!(
            served["completion"].is_null(),
            case.view["completion"].is_null(),
            "{key}"
        );
        assert_eq!(
            served["detail"],
            json!(!case.view["detail"].is_null()),
            "{key}"
        );
    }
    served.keep("03-records", &records_request, reply);

    // 04: each detail, equal to the recording's.
    let mut corr = 4;
    for case in &cases {
        let Some(key) = &case.key else { continue };
        if case.view["detail"].is_null() {
            continue;
        }
        let request = session(DETAIL, json!({"callKey": key}));
        let reply = served.read(corr, &request).await;
        assert_eq!(
            decoded(&reply)["result"]["detail"],
            case.view["detail"],
            "{key}"
        );
        served.keep(&format!("04-detail-{key}"), &request, reply);
        corr += 1;
    }

    // 05: each declared read, made as an app makes it when it opens the
    // call's page. The provider is asked with the call and the record's ids,
    // and its answer is passed on as it came.
    let mut made = 0;
    for case in &cases {
        let (Some(key), Some(answers)) = (&case.key, case.view["reads"].as_object()) else {
            continue;
        };
        for name in answers.keys() {
            let request = session(
                OPERATION,
                json!({"messageId": message_of[key], "callKey": key, "read": name}),
            );
            let reply = served.read(corr, &request).await;
            assert_eq!(
                decoded(&reply)["result"],
                answers[name]["value"],
                "{key} {name}: {}",
                String::from_utf8_lossy(&reply)
            );
            served.keep(&format!("05-read-{key}-{name}"), &request, reply);
            corr += 1;
            made += 1;
        }
    }
    assert!(made > 0);
    for (writer, op, arguments) in reads.asked.lock().unwrap().iter() {
        assert_eq!(writer, WRITER);
        let key = arguments["call"]["call_key"].as_str().unwrap();
        let case = cases
            .iter()
            .find(|case| case.key.as_deref() == Some(key))
            .unwrap();
        assert_eq!(
            arguments["ids"], case.view["record"]["readIds"],
            "{key} {op}"
        );
    }

    // 07: the whole call, as a page reads it with the call's stored result,
    // for each keyed call: an exact read of the message that holds it. A read
    // answer whose item is gone leaves this stored result as the page's text.
    for case in &cases {
        let Some(key) = &case.key else {
            continue;
        };
        let ordinal = ordinal_of[&message_of[key]];
        let request = session(
            super::super::super::TRANSCRIPT_PAGE,
            json!({"messageOrdinal": ordinal}),
        );
        let reply = served.read(corr, &request).await;
        let part = decoded(&reply)["result"]["messages"][0]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["callKey"] == json!(key))
            .cloned()
            .unwrap_or_else(|| panic!("{key}: {}", String::from_utf8_lossy(&reply)));
        assert_eq!(part["content"], case.view["output"], "{key}: {part}");
        served.keep(&format!("07-call-{key}"), &request, reply);
        corr += 1;
    }

    // 06: each row and page template, by digest, once, named after the first
    // tool, version and slot that use it.
    let mut digests: BTreeMap<String, String> = BTreeMap::new();
    for pin in documents.keys() {
        let tool = pin.split(':').nth(1).unwrap();
        for slot in ["row", "page"] {
            let Some(digest) = answers[pin][slot].as_str().map(str::to_owned) else {
                continue;
            };
            digests
                .entry(digest)
                .or_insert_with(|| format!("{tool}-{slot}"));
        }
    }
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for (digest, name) in digests {
        let count = named.entry(name.clone()).or_default();
        *count += 1;
        let request = json!({"method": TEMPLATE, "params": {"digest": digest}});
        let reply = served.read(corr, &request).await;
        assert!(
            decoded(&reply)["result"]["template"]["source"].is_string(),
            "{name}"
        );
        served.keep(&format!("06-template-{name}-{count}"), &request, reply);
        corr += 1;
    }
    served.check();
}
