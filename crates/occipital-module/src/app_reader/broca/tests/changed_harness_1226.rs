//! A chat whose Fonso changed from Claude Code to OpenCode 2, as Third-Party
//! Harnesses `09e2d8a9` served it before and after
//! (`tests/data/thalamus-changed-harness-1226/`, recorded on a test computer).
//! After the change its older messages name neither their run nor how the Fonso
//! answered, and each call has a new key, so prefrontal's record of a `say`
//! isn't found. What the Fonso said must still show.

use super::moved_chat_samples::Nothing;
use super::*;

fn recorded(harness: &str, op: &str) -> Value {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-changed-harness-1226")
        .join(format!("{harness}.session.{op}.json"));
    let body: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    body["result"].clone()
}

struct Recorded(&'static str);

#[async_trait]
impl BrocaRoute for Recorded {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        Ok(match op {
            ReadOp::Head => recorded(self.0, "head"),
            ReadOp::Read => {
                let from = params["from_ordinal"].as_u64().unwrap();
                let mut answer = recorded(self.0, "read");
                let messages = answer["messages"].as_array_mut().unwrap();
                messages.retain(|entry| entry["ordinal"].as_u64().unwrap() >= from);
                answer
            }
            ReadOp::Describe => describe_with(&[
                "attachments",
                "transcript_reads",
                "plans",
                "plan_view",
                "reply_method",
                "read_display_facts",
            ]),
            ReadOp::PlanView => json!({"generation": 4,
                "applied_at_ms": 1_794_400_000_000_u64,
                "system": {"text": "Talk to the person through say."},
                "tools": [{"name": "say", "description": "Send the person a message.",
                    "input_schema": {"type": "object"}, "provider": "prefrontal"}],
                "turn_end_word": "sent", "as_planned": true}),
            _ => panic!("unexpected read: {op:?}"),
        })
    }

    async fn subscribe(&self, _: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        Ok(Box::new(Nothing))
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

struct Route(&'static str);

#[async_trait]
impl BrocaRoutes for Route {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(Arc::new(Recorded(self.0)))
    }
}

/// What the simple view shows of the chat, by who said it.
async fn shown(harness: &'static str) -> Vec<(String, String)> {
    let app = Arc::new(crate::app_reader::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(Hosted(harness)))),
            Arc::new(Route(harness)),
        ),
    )));
    let ask = json!({"session": "ses_changed", "harness": harness, "view": "simple",
        "count": 100});
    let answer = crate::app_reader::chat_list::read(&app, &ask)
        .await
        .unwrap();
    let mut entries = answer["entries"].as_array().unwrap().clone();
    entries.sort_by_key(|entry| entry["place"].to_string());
    let said = entries.iter().filter_map(|entry| {
        let text = entry["content"]["text"].as_str()?;
        Some((entry["kind"].as_str()?.to_owned(), text.to_owned()))
    });
    said.collect()
}

#[tokio::test]
async fn a_fonso_s_answers_stay_after_it_changed_its_harness() {
    let after = shown("opencode2").await;
    let texts: Vec<&str> = after.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts.len(), 5, "{after:?}");
    assert_eq!(texts[0], "Hello.");
    assert_eq!(texts[1], "STEP-RUN cat README.md | wc -c");
    assert!(texts[2].starts_with("It answered: "), "{after:?}");
    assert_eq!(after[2].0, "say");
    assert_eq!(texts[3], "And a second message, please.");
    assert_eq!(texts[4], "Hello.");
}
