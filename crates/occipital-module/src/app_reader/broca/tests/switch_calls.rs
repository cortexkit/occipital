//! A chat that switches its harness, as Third-Party Harnesses recorded it with
//! the real programs (`thalamus-switch-calls-v2`): before the switch, after it,
//! and back again. Its `session.read` pages are copied unchanged into
//! `tests/data/thalamus-switch-calls-v2/`, with the lines of its `SHA256SUMS`
//! for them.
//!
//! The apps must get the same messages at each stage. After a switch, older
//! ones come as closed rows and newer ones as the new harness's own.

use super::*;
use occipital_chat_list::{Answer, Held, Taken, View};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-switch-calls-v2")
}

/// One recorded `session.read` page.
fn recorded(name: &str) -> Value {
    let body = std::fs::read(root().join(format!("{name}-session.read.json"))).unwrap();
    let call: Value = serde_json::from_slice(&body).unwrap();
    call["answer"]["result"].clone()
}

/// A runner that answers with recorded pages. Each covers the messages it
/// holds, less those a later page of the list holds too.
struct Recorded {
    pages: Vec<Value>,
}

impl Recorded {
    fn new(names: &[&str]) -> Self {
        let mut pages: Vec<Value> = names.iter().map(|name| recorded(name)).collect();
        for at in 1..pages.len() {
            let first = pages[at]["messages"][0]["ordinal"].as_u64().unwrap();
            pages[at - 1]["messages"]
                .as_array_mut()
                .unwrap()
                .retain(|entry| entry["ordinal"].as_u64().unwrap() < first);
        }
        Self { pages }
    }
}

#[async_trait]
impl BrocaRoute for Recorded {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let newest = self.pages.last().unwrap();
        let last = newest["messages"].as_array().unwrap().last().unwrap()["ordinal"].clone();
        match op {
            ReadOp::Head => Ok(json!({"first_ordinal":1, "last_ordinal":last,
                "history_version":newest["history_version"],
                "incarnation":newest["incarnation"], "updated_at":5_000,
                "last_run_state":{"run_id":"fixture-run", "state":"completed"}})),
            ReadOp::Describe => {
                let mut describe = describe_with(&[
                    "host_history",
                    "read_display_facts",
                    "rich_ui_stamp",
                    "reply_method",
                    "sealed_history",
                ]);
                describe["sealed_history"] =
                    json!({"store":"thalamus-harness", "reads":["thalamus-harness", "broca"]});
                Ok(describe)
            }
            ReadOp::Read => {
                let from = params["from_ordinal"].as_u64().unwrap();
                let end = from + params["limit"].as_u64().unwrap();
                let mut page = self
                    .pages
                    .iter()
                    .rev()
                    .find(|page| page["messages"][0]["ordinal"].as_u64().unwrap() <= from)
                    .unwrap()
                    .clone();
                let entries = page["messages"].as_array_mut().unwrap();
                entries.retain(|entry| (from..end).contains(&entry["ordinal"].as_u64().unwrap()));
                let next = entries.last().unwrap()["ordinal"].as_u64().unwrap() + 1;
                page["next_from_ordinal"] = if next <= last.as_u64().unwrap() {
                    json!(next)
                } else {
                    Value::Null
                };
                Ok(page)
            }
            _ => panic!("unexpected read: {op:?}"),
        }
    }

    async fn subscribe(&self, _: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        // The recording has no live events.
        Ok(Box::new(super::moved_chat_samples::Nothing))
    }
}

struct Route(Arc<Recorded>);

#[async_trait]
impl BrocaRoutes for Route {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

struct Hosted(&'static str);

#[async_trait]
impl Entorhinal for Hosted {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":THALAMUS_RUNNER_MODULE_ID, "session":params["session"], "harness":self.0,
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

fn app(harness: &'static str, names: &[&str]) -> crate::app_reader::AppReader {
    crate::app_reader::AppReader::new(Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(Hosted(harness)))),
        Arc::new(Route(Arc::new(Recorded::new(names)))),
    )))
}

async fn page(harness: &'static str, names: &[&str], extra: Value) -> Value {
    let app = app(harness, names);
    let mut params = json!({"session":"ses_1", "harness":harness,
        "acceptTurnEnds":true, "acceptTurnSaid":true});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    app.read(crate::app_reader::TRANSCRIPT_PAGE, params)
        .await
        .unwrap()
}

#[test]
fn the_switch_recordings_keep_their_checksums() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), 14);
    for line in sums.lines() {
        let (expected, file) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(file)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{file}");
    }
}

/// One stage of a chat: its harness and its recorded pages.
struct Stage {
    harness: &'static str,
    pages: &'static [&'static str],
}

const THERE_AND_BACK: [Stage; 3] = [
    Stage {
        harness: "opencode2",
        pages: &[
            "there-and-back/000",
            "there-and-back/001",
            "there-and-back/002",
        ],
    },
    Stage {
        harness: "claude-code",
        pages: &[
            "there-and-back/016",
            "there-and-back/017",
            "there-and-back/014",
        ],
    },
    Stage {
        harness: "opencode2",
        pages: &[
            "there-and-back/040",
            "there-and-back/041",
            "there-and-back/033",
            "there-and-back/034",
        ],
    },
];

const FROM_CLAUDE_CODE: [Stage; 3] = [
    Stage {
        harness: "claude-code",
        pages: &["from-claude-code/000"],
    },
    Stage {
        harness: "opencode2",
        pages: &["from-claude-code/015"],
    },
    Stage {
        harness: "claude-code",
        pages: &["from-claude-code/028"],
    },
];

/// The rows the apps draw at `stage`: every one but a tool's answer in a row of
/// its own, which its call shows. Two harnesses keep answers differently.
async fn rows(stage: &Stage, extra: Value) -> Vec<Value> {
    let page = page(stage.harness, stage.pages, extra).await;
    let rows = page["messages"].as_array().unwrap();
    rows.iter()
        .filter(|row| row["role"] != "tool")
        .cloned()
        .collect()
}

/// `row` without what a switch may change: its id and number, and what the
/// known differences touch.
fn kept(mut row: Value, from_claude_code: bool) -> Value {
    for name in ["messageId", "ordinal"] {
        row[name] = Value::Null;
    }
    // Claude Code's message has no time of its own, so the switch passes on the
    // time its journal has, some milliseconds before the runner saw it.
    if from_claude_code {
        row["createdAtMs"] = Value::Null;
    }
    // Claude Code stores only reasoning it signed itself. The runner will serve
    // the rest beside the message (`display_reasoning`).
    let parts = row["parts"].as_array_mut().unwrap();
    let reasoned = parts.len();
    parts.retain(|part| part["type"] != "reasoning");
    if parts.len() < reasoned
        || parts
            .iter()
            .any(|part| part["text"] == "Thought it through.")
    {
        for part in parts.iter_mut() {
            part["partIndex"] = Value::Null;
            part["partKey"] = Value::Null;
        }
    }
    // Claude Code writes a notice that went out with a tool's answer into the
    // answer itself, and it stays there.
    for list in ["parts", "toolCalls"] {
        for call in row[list].as_array_mut().into_iter().flatten() {
            if call["outputBytes"].is_u64() {
                call["outputBytes"] = json!("known");
            }
            if let Some(output) = call["content"].as_str() {
                call["content"] = json!(output.trim_end_matches("\n\nSOURCE-NOTE"));
            }
        }
    }
    row
}

/// Every message reaches the apps as before the switch: on a page, in the
/// Simple view, and read by itself, with its times, its run, its sender and
/// the id the app gave it, its picture, and its calls' cards and outcomes.
#[tokio::test]
async fn a_chat_reads_the_same_after_a_switch_and_back() {
    for (chat, from_claude_code) in [(THERE_AND_BACK, false), (FROM_CLAUDE_CODE, true)] {
        let [before, after @ ..] = &chat;
        for stage in after {
            for extra in [json!({"limit":100}), json!({"limit":100, "view":"simple"})] {
                let old = rows(before, extra.clone()).await;
                let new = rows(stage, extra.clone()).await;
                let shared = old.len().min(new.len());
                assert!(shared >= 3, "{} {extra}", stage.pages[0]);
                for (old, new) in old.iter().zip(&new) {
                    assert_eq!(
                        kept(old.clone(), from_claude_code),
                        kept(new.clone(), from_claude_code),
                        "{} {extra}",
                        stage.pages[0]
                    );
                }
                if extra.get("view").is_some() {
                    continue;
                }
                for (old, new) in old.iter().zip(&new) {
                    let alone = |row: &Value| json!({"messageOrdinal": row["ordinal"]});
                    let old = rows(before, alone(old)).await.remove(0);
                    let new = rows(stage, alone(new)).await.remove(0);
                    assert_eq!(
                        kept(old, from_claude_code),
                        kept(new, from_claude_code),
                        "{} alone",
                        stage.pages[0]
                    );
                }
            }
        }
    }
    // What the last turns have beside them is really there to compare.
    let last = rows(&THERE_AND_BACK[2], json!({"limit":100})).await;
    let typed = last
        .iter()
        .find(|row| row["clientMessageId"] == "typed-1")
        .unwrap();
    assert_eq!(typed["files"][0]["mime"], "image/png", "{typed}");
    let calls: Vec<&Value> = last
        .iter()
        .flat_map(|row| row["parts"].as_array().unwrap())
        .filter(|part| part["type"] == "tool")
        .collect();
    assert!(
        calls.iter().any(|call| call["isError"] == true),
        "{calls:?}"
    );
    assert!(calls.iter().any(|call| call["schemaPin"].is_string()));
    assert!(last
        .iter()
        .any(|row| row["notice"]["sender"] == "report-module"));
}

/// An app's reads of the chat's list in `view`, a few entries at a time: the
/// newest ones, page by page back to the chat's beginning, then a jump to its
/// first message in an app that holds only the end. What the app holds
/// afterwards is the whole chat, each entry once.
async fn read_back(stage: &Stage, view: &str) -> Vec<Value> {
    let app = Arc::new(app(stage.harness, stage.pages));
    let seen = match view {
        "simple" => View::Simple,
        _ => View::Full,
    };
    let count = match view {
        "simple" => 4,
        _ => 12,
    };
    let mut told = Vec::new();
    let mut read = async |more: Value| {
        let mut ask = json!({"session": "ses_1", "harness": stage.harness, "view": view,
            "count": count});
        for (name, value) in more.as_object().unwrap() {
            ask[name] = value.clone();
        }
        let answer = crate::app_reader::chat_list::read(&app, &ask)
            .await
            .unwrap();
        told.push(json!({"params": ask, "answer": answer}));
        serde_json::from_value::<Answer>(answer).unwrap()
    };
    let mut held = Held::new();
    let newest = read(json!({})).await;
    assert_eq!(held.opened(&newest), Taken::Done);
    let mut end = Held::new();
    end.opened(&newest);
    loop {
        let runs = held.runs(seen);
        assert_eq!(runs.len(), 1, "{view}");
        let Some(from) = runs[0].stretch.from.clone() else {
            break;
        };
        let older = read(json!({"before": from})).await;
        assert_eq!(held.read(&older, held.openings()), Taken::Done);
    }
    let whole = read(json!({"count": 200})).await;
    assert!(whole.stretches[0].from.is_none(), "{view}");
    let runs = held.runs(seen);
    let mut shown: Vec<&str> = whole
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    shown.retain(|id| *id != "chat");
    let paged: Vec<&str> = runs[0]
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(paged, shown, "{view}");

    let first = &whole.entries[0];
    let jump = read(json!({"around": first.id})).await;
    assert_eq!(end.read(&jump, end.openings()), Taken::Done);
    assert!(end.runs(seen)[0]
        .entries
        .iter()
        .any(|entry| entry.id == first.id));
    told
}

/// The sample set `chat-list-switched-v2`: how the list answers an app that
/// reads one chat before its harness changed, after it, and once it's back.
#[tokio::test]
async fn an_app_reads_a_switched_chat_back_to_its_beginning() {
    let names = ["1-before", "2-switched", "3-back"];
    for (stage, name) in THERE_AND_BACK.iter().zip(names) {
        let mut kept = json!({"full": read_back(stage, "full").await,
            "simple": read_back(stage, "simple").await});
        for view in ["full", "simple"] {
            let told = kept[view].as_array_mut().unwrap();
            let versions = told.iter().flat_map(|one| {
                one["answer"]["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|entry| &entry["rev"])
            });
            let least = versions.filter_map(Value::as_u64).min().unwrap();
            for one in told {
                let answer = &mut one["answer"];
                let from_one = |n: &Value| json!(n.as_u64().unwrap() - least + 1);
                answer["asOf"] = from_one(&answer["asOf"]);
                answer["atMs"] = json!(1_797_940_800_000_u64);
                for entry in answer["entries"].as_array_mut().unwrap() {
                    entry["rev"] = from_one(&entry["rev"]);
                }
            }
        }
        super::chat_list_samples::keep_in("chat-list-switched-v2", name, &kept);
    }
}
