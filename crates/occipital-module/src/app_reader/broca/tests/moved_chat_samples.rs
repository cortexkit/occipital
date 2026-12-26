//! One chat's life as Model Runner recorded it (`moved-chat-v1.2`): taken in from
//! another runner, moved to another session, handed to another runner and back,
//! with a turn at each place. Its heads and `session.read` pages are copied
//! unchanged into `tests/data/broca-moved-chat-v1.2/`, with the lines of its
//! `SHA256SUMS` for them.

use super::*;
use std::path::{Path, PathBuf};

/// The steps at which the session has the chat, and those at which it was left.
const HERE: [&str; 6] = [
    "01-taken-in-from-another-runner",
    "02-after-its-first-turn",
    "03-moved-to-another-session",
    "05-after-a-turn-there",
    "07-back-from-the-other-runner",
    "08-after-a-turn-back-here",
];
const LEFT: [&str; 2] = [
    "04-the-session-it-left",
    "06-the-session-left-for-another-runner",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-moved-chat-v1.2")
}

fn recorded(step: &str, op: &str) -> Value {
    let file = root().join(step).join(format!("session.{op}.reply.json"));
    let body: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

/// Model Runner as it answered at one step.
struct Recorded(&'static str);

#[async_trait]
impl BrocaRoute for Recorded {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let op = match op {
            ReadOp::Head => "head",
            ReadOp::Read => "read",
            ReadOp::Describe => {
                let mut describe = describe_with(&["read_display_facts", "sealed_history"]);
                describe["sealed_history"] = json!({"store":"broca", "reads":["broca"]});
                return Ok(describe);
            }
            _ => panic!("unexpected read: {op:?}"),
        };
        let mut answer = recorded(self.0, op);
        if let Some(code) = answer["code"].as_str() {
            let body = subc_protocol::ErrorBody::new(code, answer["message"].as_str().unwrap());
            return Err(super::super::read_call_error(
                if op == "head" {
                    ReadOp::Head
                } else {
                    ReadOp::Read
                },
                BROCA_RUNNER_MODULE_ID,
                CallError::Module(body),
            ));
        }
        if op == "read" {
            let from = params["from_ordinal"].as_u64().unwrap();
            let first = answer["messages"][0]["ordinal"].as_u64().unwrap();
            if from < first {
                // The recording has no older page; these stand for it.
                let older = (from..first).map(|at| super::simple_samples::person(at, "Before."));
                answer["messages"] = older.collect();
                answer["next_from_ordinal"] = json!(first);
                return Ok(answer);
            }
            let messages = answer["messages"].as_array_mut().unwrap();
            messages.retain(|entry| entry["ordinal"].as_u64().unwrap() >= from);
        }
        Ok(answer)
    }

    async fn subscribe(&self, _: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        Ok(Box::new(Nothing))
    }
}

/// The recording has no live events.
pub(super) struct Nothing;

#[async_trait]
impl EventStream for Nothing {
    async fn next(&mut self) -> Result<Option<Value>, ReadError> {
        std::future::pending().await
    }
}

struct Hosted;

#[async_trait]
impl Entorhinal for Hosted {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":BROCA_RUNNER_MODULE_ID, "session":params["session"], "harness":"broca",
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

struct Route(&'static str);

#[async_trait]
impl BrocaRoutes for Route {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(Arc::new(Recorded(self.0)))
    }
}

fn app(step: &'static str) -> Arc<crate::app_reader::AppReader> {
    Arc::new(crate::app_reader::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(Hosted))),
            Arc::new(Route(step)),
        ),
    )))
}

/// The entries of the chat's list at `step`, from message 20 on.
async fn entries(step: &'static str) -> Vec<Value> {
    let ask = json!({"session": "alfonso:s1", "harness": "broca", "count": 200});
    let answer = crate::app_reader::chat_list::read(&app(step), &ask)
        .await
        .unwrap_or_else(|error| panic!("{step}: {error:?}"));
    let mut entries = answer["entries"].as_array().unwrap().clone();
    entries.retain(|entry| entry["ordinal"].as_u64().is_some_and(|at| at >= 20));
    for entry in &mut entries {
        entry.as_object_mut().unwrap().remove("rev");
    }
    entries.sort_by_key(|entry| entry["place"].to_string());
    entries
}

/// The apps' page at `step`, from message 20 on, which every session of the
/// chat has itself.
async fn page(step: &'static str) -> Result<Value, ReadError> {
    let last = recorded(step, "head")["last_ordinal"].as_u64();
    let params = json!({"session":"alfonso:s1", "limit": last.map_or(10, |last| last - 19)});
    app(step)
        .read(crate::app_reader::TRANSCRIPT_PAGE, params)
        .await
}

#[test]
fn the_moved_chat_s_recordings_keep_their_checksums() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), 2 * (HERE.len() + LEFT.len()));
    for line in sums.lines() {
        let (expected, file) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(file)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{file}");
    }
}

/// Wherever the chat is, it opens, and every message it had before looks as it
/// did.
#[tokio::test]
async fn a_chat_keeps_its_messages_wherever_it_moves() {
    let mut before: Vec<Value> = Vec::new();
    for step in HERE {
        let page = page(step)
            .await
            .unwrap_or_else(|error| panic!("{step}: {error:?}"));
        let rows = page["messages"].as_array().unwrap().clone();
        assert!(rows.len() >= before.len(), "{step}");
        for (row, before) in rows.iter().zip(&before) {
            assert_eq!(row, before, "{step}");
        }
        let words = rows
            .iter()
            .filter(|row| row["text"].as_str().is_some_and(|text| !text.is_empty()));
        assert!(words.count() >= 3, "{step}: {rows:?}");
        before = rows;
    }
    assert_eq!(before.last().unwrap()["ordinal"], 31);
}

/// A session the chat left has no chat any more.
#[tokio::test]
async fn the_session_a_chat_left_is_refused_as_unknown() {
    for step in LEFT {
        assert_eq!(
            page(step).await.unwrap_err().code,
            "session_unknown",
            "{step}"
        );
    }
}

/// In the list, every entry keeps its name, its place and what it says, so an
/// app that has the chat open sees nothing change as it moves.
#[tokio::test]
async fn a_moved_chat_s_list_says_the_same() {
    let mut before: Vec<Value> = Vec::new();
    for step in HERE {
        let entries = entries(step).await;
        for was in &before {
            let is = entries.iter().find(|entry| entry["id"] == was["id"]);
            assert_eq!(is, Some(was), "{step}");
        }
        assert!(entries.len() >= before.len(), "{step}");
        before = entries;
    }
    // A reply keeps the name of the model that wrote it wherever the chat moves.
    // Replies written at the runner that isn't Model Runner have none.
    let written: Vec<_> = before
        .iter()
        .filter(|entry| entry["content"]["step"]["model"].is_object())
        .map(|entry| {
            let model = json!({"provider": "anthropic", "model": "claude-opus-4-8"});
            assert_eq!(entry["content"]["step"]["model"], model);
            &entry["ordinal"]
        })
        .collect();
    assert_eq!(written, [&json!(25), &json!(27), &json!(31)], "{before:?}");
    let mut messages: Vec<_> = before.iter().map(|entry| &entry["ordinal"]).collect();
    messages.dedup();
    // Message 22 holds only a call's result, which stands in the call's entry.
    let has = [20, 21, 23, 24, 25, 26, 27, 28, 29, 30, 31];
    assert_eq!(messages, has.map(|at| json!(at)).iter().collect::<Vec<_>>());
}

/// A chat that moved between computers with Third-Party Harnesses, before the
/// move and after it (`thalamus-moved-chat-read-v1`). The new computer has no
/// record of the runs, and still says which message ended each: without that,
/// every earlier answer would count as a working note and not be shown.
#[tokio::test]
async fn a_moved_chats_answers_are_shown_as_before() {
    super::antigravity_samples::keeps_checksums(
        "thalamus-moved-chat-read-v1",
        "dad3484d907137aa",
        3,
    );
    let mut seen = Vec::new();
    for computer in ["old", "new"] {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/thalamus-moved-chat-read-v1")
            .join(format!("{computer}-computer.json"));
        let read: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let read = read.get("result").unwrap_or(&read);
        let (app, route) = super::ordered_samples::plain_chat("claude-code");
        super::ordered_samples::store(&route, read);
        let session = super::say_samples::SESSION;
        let ask = json!({"session": session, "harness": "claude-code", "view": "simple"});
        let list = crate::app_reader::chat_list::read(&app, &ask)
            .await
            .unwrap();
        let entries = list["entries"].as_array().unwrap();
        let mut answers = entries.iter().filter(|entry| entry["kind"] == "passage");
        // The agent has no `say`, so everything it wrote speaks to the person.
        for text in ["Final, slowly.", "Calling echo.", "Echo said hi."] {
            let answer = answers.next().unwrap_or_else(|| panic!("{list}"));
            assert_eq!(answer["content"]["text"], text, "{computer}: {list}");
            assert_eq!(answer["content"]["final"], true, "{computer}: {list}");
        }
        assert_eq!(answers.next(), None, "{computer}");
        let page = json!({"session": session, "harness": "claude-code", "limit": 50,
            "acceptTurnSaid": true, "acceptTurnEnds": true});
        let page =
            crate::app_reader::tests::serve(&app, crate::app_reader::TRANSCRIPT_PAGE, &page).await;
        let page: Value = serde_json::from_slice(&page).unwrap();
        let page = page.get("result").unwrap_or(&page).clone();
        assert_eq!(page["turnEnds"].as_array().unwrap().len(), 2, "{page}");
        let said = page["turnSaid"].as_object().unwrap();
        assert!(said.values().all(|said| *said == false) && said.len() == 2);
        seen.push(json!([page["turnEnds"], page["turnSaid"]]));
    }
    assert_eq!(seen[0], seen[1]);
}
