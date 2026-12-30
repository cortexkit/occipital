//! AFT's read-side tool views (`aft-provider-views-read-side-v1`, copied
//! unchanged from AFT's re-recording whose SHA256SUMS digest starts
//! `de8312388328c876`): app rows and pages for `read`, `grep`, `search`,
//! `glob`, `outline`, `zoom` and the bash task tools, with one recorded call
//! per case. Each view goes through Chat Views' real view checks, each call's
//! records through `display.write` and the apps' record read, and each row and
//! page is evaluated with the language library. A row must draw the title,
//! second part and right end AFT's case names. The newest page,
//! `display.views`, the calls' records and each template's
//! `display.template` replies are the sample set `phone-reader-aft-read-side-v2`.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::reserved;
use super::*;
use crate::display::app::{ToolDisplay, TEMPLATE, VIEWS};
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;
use occipital_lang::{
    CatalogVersion, CheckContext, HostProjection, HostValues, Profile, ToolInputs, TreeNode,
    TreeValue,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-aft-read-side-v2";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/aft-provider-views-read-side-v1")
}

#[test]
fn the_aft_read_side_samples_keep_their_checksums() {
    check_files(&root(), "de8312388328c876", 143);
    check_files(&pictures(), "499ad7fa7ea3f215", 13);
}

fn pictures() -> PathBuf {
    root().with_file_name("aft-provider-views-read-picture-v1")
}

fn check_files(folder: &Path, digest: &str, expected_count: usize) {
    let sums = std::fs::read(folder.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with(digest));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(folder.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, expected_count);
}

fn json_file(path: PathBuf) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

struct Aft(HashMap<String, ViewEntry>);

#[async_trait]
impl Providers for Aft {
    async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String> {
        Ok([(
            "aft".to_owned(),
            ModuleFacts {
                version: "0.1.0+f1e74a286a".into(),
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

struct Case {
    name: String,
    input: Value,
    case: Value,
    reply: String,
    frames: Vec<Value>,
    pin: String,
}

fn cases(folder: &Path) -> Vec<Case> {
    let mut names: Vec<String> = std::fs::read_dir(folder.join("calls"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let dir = folder.join("calls").join(&name);
            let mut frames: Vec<PathBuf> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.file_name().unwrap().as_encoded_bytes()[0].is_ascii_digit())
                .collect();
            frames.sort();
            let frames: Vec<Value> = frames.into_iter().map(json_file).collect();
            let pin = frames[0]["arguments"]["schema_pin"]
                .as_str()
                .unwrap()
                .to_owned();
            Case {
                input: json_file(dir.join("input.json")),
                case: json_file(dir.join("case.json")),
                reply: std::fs::read_to_string(dir.join("reply.txt")).unwrap(),
                frames,
                pin,
                name,
            }
        })
        .collect()
}

fn header(nodes: &[TreeNode]) -> Option<&TreeNode> {
    component(nodes, "ToolHeader")
}

fn component<'a>(nodes: &'a [TreeNode], wanted: &str) -> Option<&'a TreeNode> {
    for node in nodes {
        if let TreeNode::Component { name, children, .. } = node {
            if name.as_str() == wanted {
                return Some(node);
            }
            if let Some(found) = component(children, wanted) {
                return Some(found);
            }
        }
        if let TreeNode::Markdown { children, .. } = node {
            if let Some(found) = component(children, wanted) {
                return Some(found);
            }
        }
    }
    None
}

fn string_prop<'a>(
    props: &'a [(occipital_lang::DisplayText, TreeValue)],
    key: &str,
) -> Option<&'a str> {
    props.iter().find_map(|(name, value)| match value {
        TreeValue::String(value) if name.as_str() == key => Some(value.as_str()),
        _ => None,
    })
}

#[tokio::test]
async fn aft_read_side_views_draw_each_recorded_call() {
    replay(&root(), 13, 32, true).await;
}

#[tokio::test]
async fn aft_read_picture_uses_media_or_the_older_text_reply() {
    replay(&pictures(), 1, 2, false).await;
}

async fn replay(folder: &Path, pins_expected: usize, calls_expected: usize, compare_app_set: bool) {
    let mut served_views = HashMap::new();
    let mut documents: HashMap<String, Value> = HashMap::new();
    for entry in std::fs::read_dir(folder.join("tool-views")).unwrap() {
        let path = entry.unwrap().path();
        let raw = json_file(path.clone());
        for (pin, view) in raw["views"].as_object().unwrap() {
            documents.insert(pin.clone(), view.clone());
        }
        let reply: ViewsReply = serde_json::from_value(raw).unwrap();
        served_views.extend(reply.views);
    }
    assert_eq!(documents.len(), pins_expected);

    let dir = ScratchDir::new("occipital-aft-read-side");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) = crate::display::views::start(
        store.clone(),
        Arc::new(Aft(served_views)),
        Some(hints.clone()),
    );
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let cases = cases(folder);
    assert_eq!(cases.len(), calls_expected);

    let mut entries = vec![json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
        "message": {"role": "user", "content": [{"type": "text", "text": "Look around."}]}})];
    for (index, case) in cases.iter().enumerate() {
        let id = format!("call_{index}");
        let ordinal = entries.len() as u64 + 1;
        entries.push(json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal, "tool_times": [{"tool_call_id": id,
                "started_at": 1_000 * ordinal, "finished_at": 1_000 * ordinal + 400,
                "call_key": case.name, "schema_pin": case.pin}],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": case.case["tool"], "input": case.input}]}}));
        entries.push(
            json!({"mid": format!("m{}", ordinal + 1), "ordinal": ordinal + 1,
            "written_at": 1_000 * ordinal + 500,
            "message": {"role": "tool", "content": [{"type": "tool_result",
                "tool_call_id": id, "output": {"kind": "text", "text": case.reply},
                "is_error": case.case["isError"]}]}}),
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
    app.set_tool_display(Arc::new(ToolDisplay::new(
        store.clone(),
        Some(views.clone()),
        hints.clone(),
    )));
    let mut served = Served::new(SET, app);
    let session = json!({"session": SESSION, "harness": "broca"});
    let mut page_params = session.clone();
    page_params["limit"] = json!(100);
    let page_request =
        json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": page_params});
    let page = served.read(1, &page_request).await;
    let tools = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .count();
    assert_eq!(tools, calls_expected);
    served.keep("01-page", &page_request, page);
    for case in &cases {
        for _ in 0..1_000 {
            if store.call_pin("broca", &case.name).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    let mut problems = Vec::new();
    for case in &cases {
        for frame in &case.frames {
            let outcome = crate::display::write(
                Some(&crate::display::State::Open(store.clone())),
                Some(&views),
                Some(&hints),
                Some(reserved("aft")),
                &frame["arguments"],
            )
            .await;
            match outcome {
                subc_client_rs::HandlerOutcome::Response(reply) => {
                    let reply: Value = serde_json::from_slice(&reply).unwrap();
                    if reply.get("error").is_some() {
                        problems.push(format!("{}: write refused: {reply}", case.name));
                    }
                }
                other => problems.push(format!(
                    "{}: write refused: {}",
                    case.name,
                    format!("{other:?}").chars().take(300).collect::<String>()
                )),
            }
        }
    }
    for pin in documents.keys() {
        views.want("aft", pin);
        for _ in 0..2_000 {
            if store.view("aft", pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    let mut params = session.clone();
    let mut pins: Vec<_> = documents.keys().collect();
    pins.sort();
    params["pins"] = json!(pins);
    let views_request = json!({"method": VIEWS, "params": params});
    let reply = served.read(2, &views_request).await;
    let answers = decoded(&reply)["result"]["views"].clone();
    for pin in documents.keys() {
        let view = &answers[pin];
        if !(view["row"].is_string() && view["page"].is_string() && view["provider"] == "aft") {
            problems.push(format!("{pin}: not served with row and page: {view}"));
        }
        if view["summary"] != documents[pin]["summary"] {
            problems.push(format!("{pin}: summary differs: {}", view["summary"]));
        }
    }
    served.keep("02-views", &views_request, reply);
    let mut params = session.clone();
    params["callKeys"] = json!(cases.iter().map(|case| &case.name).collect::<Vec<_>>());
    let records_request = json!({"method": RECORDS, "params": params});
    let reply = served.read(3, &records_request).await;
    let records = decoded(&reply)["result"]["calls"].clone();
    served.keep("03-records", &records_request, reply);

    let mut evaluations = 0;
    for case in &cases {
        let served = &records[&case.name];
        for frame in &case.frames {
            let kind = frame["arguments"]["kind"].as_str().unwrap();
            if served[kind] != frame["arguments"]["body"] {
                problems.push(format!(
                    "{}: {kind} served {} but written {}",
                    case.name, served[kind], frame["arguments"]["body"]
                ));
            }
        }
        let document = &documents[&case.pin];
        let schema: cortexkit_role_tool_display::RecordSchema =
            serde_json::from_value(document["record_schema"].clone()).unwrap();
        let input_schema = &document["tool"]["input_schema"];
        for (slot, profile) in [("row", Profile::ToolRow), ("page", Profile::ToolPage)] {
            let template = occipital_registry::Template::parse(
                &serde_json::to_vec(&document["template"][slot]).unwrap(),
            )
            .unwrap();
            let mut context = CheckContext::new(profile);
            context.catalog = CatalogVersion::Tool1_1;
            context.execution_dialect = template.execution_dialect.clone();
            let mut view = json!({
                "call": {"phase": "answered", "startedAtMs": null, "finishedAtMs": null,
                    "isError": case.case["isError"], "outputBytes": null, "unanswered": null},
                "record": served["record"], "completion": served["completion"], "start": null
            });
            if profile == Profile::ToolPage {
                // `detail` in the records reply says whether a detail is stored; AFT writes none.
                assert_eq!(served["detail"], json!(false), "{}", case.name);
                view["detail"] = Value::Null;
                view["output"] = json!(case.reply);
                view["live"] = Value::Null;
                view["reads"] = Value::Null;
                view["media"] = if compare_app_set {
                    json!([])
                } else {
                    json_file(folder.join("calls").join(&case.name).join("media.json"))
                };
            }
            context.tool = Some(ToolInputs {
                input: HostProjection {
                    value: case.input.clone(),
                    schema: occipital_registry::view::input(input_schema),
                },
                view: HostProjection {
                    value: view,
                    schema: occipital_registry::view::view(&schema, profile),
                },
                truncated: false,
                truncated_fields: Vec::new(),
            });
            evaluations += 1;
            let evaluated = match occipital_lang::evaluate_template(
                template.source.as_bytes(),
                &context,
                &HostValues::default(),
            ) {
                Ok(evaluated) => evaluated,
                Err(error) => {
                    problems.push(format!("{}: {slot}: {error:?}", case.name));
                    continue;
                }
            };
            if let Some(abort) = &evaluated.abort {
                problems.push(format!("{}: {slot}: aborted {abort:?}", case.name));
                continue;
            }
            let Some(tree) = evaluated.tree else {
                problems.push(format!("{}: {slot}: no tree", case.name));
                continue;
            };
            if profile != Profile::ToolRow {
                if !compare_app_set {
                    let picture = component(&tree.blocks, "Picture");
                    let code = component(&tree.blocks, "CodeBlock");
                    match case.name.as_str() {
                        "read-picture" => {
                            let Some(TreeNode::Component { props, .. }) = picture else {
                                panic!("missing picture")
                            };
                            let png = std::fs::read(folder.join("calls/read-picture/picture.png"))
                                .unwrap();
                            let digest = format!("{:x}", Sha256::digest(png));
                            assert_eq!(string_prop(props, "media"), Some(digest.as_str()));
                            assert!(code.is_none());
                        }
                        "read-picture-without-media" => {
                            assert!(picture.is_none());
                            let Some(TreeNode::Component { props, .. }) = code else {
                                panic!("missing text fallback")
                            };
                            assert_eq!(string_prop(props, "codeString"), Some(case.reply.as_str()));
                        }
                        other => panic!("unexpected picture case: {other}"),
                    }
                }
                continue;
            }
            let Some(TreeNode::Component {
                props, children, ..
            }) = header(&tree.blocks)
            else {
                problems.push(format!("{}: row has no ToolHeader", case.name));
                continue;
            };
            let ended = children.iter().find_map(|slot| match slot {
                TreeNode::Component { children, .. } => {
                    children.iter().find_map(|node| match node {
                        TreeNode::Component { props, .. } => string_prop(props, "text"),
                        _ => None,
                    })
                }
                _ => None,
            });
            let drew = (
                string_prop(props, "title").map(str::to_owned),
                string_prop(props, "subtitle").map(str::to_owned),
                ended.map(str::to_owned),
            );
            let expected = (
                case.case["title"].as_str().map(str::to_owned),
                case.case["second"].as_str().map(str::to_owned),
                case.case["ended"].as_str().map(str::to_owned),
            );
            if drew != expected {
                problems.push(format!(
                    "{}: drew {drew:?}, expected {expected:?}",
                    case.name
                ));
            }
        }
    }
    // A row and a page per case.
    assert_eq!(evaluations, calls_expected * 2);
    assert!(problems.is_empty(), "{problems:#?}");

    // Each row and page template the views name, by digest, once, named after
    // the first tool and slot that use it.
    let mut digests: BTreeMap<String, String> = BTreeMap::new();
    let mut pins: Vec<_> = documents.keys().collect();
    pins.sort();
    for pin in pins {
        let tool = pin.split(':').nth(1).unwrap();
        for slot in ["row", "page"] {
            let digest = answers[pin][slot].as_str().unwrap().to_owned();
            digests
                .entry(digest)
                .or_insert_with(|| format!("{tool}-{slot}"));
        }
    }
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for (corr, (digest, name)) in (4..).zip(digests) {
        let count = named.entry(name.clone()).or_default();
        *count += 1;
        let template_request = json!({"method": TEMPLATE, "params": {"digest": digest}});
        let reply = served.read(corr, &template_request).await;
        assert!(
            decoded(&reply)["result"]["template"]["source"].is_string(),
            "{name}"
        );
        served.keep(
            &format!("04-template-{name}-{count}"),
            &template_request,
            reply,
        );
    }
    if compare_app_set {
        served.check();
    }
}
