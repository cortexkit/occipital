//! A chat whose agent changed from Claude Code to OpenCode 2, as Third-Party
//! Harnesses served it before and after
//! (`tests/data/thalamus-changed-harness-1226/`, recorded on a test computer).
//! After the change its older messages name neither their run nor how the agent
//! answered, and each call has a new key, so prefrontal's record of a `say`
//! isn't found. What the agent said must still show. `broca.session.read.json`
//! is another such chat, as Model Runner 0.4.288 served it after a change from
//! Claude Code, without the list of tools it also named.

use super::moved_chat_samples::Nothing;
use super::*;
use crate::display::store::DisplayStore;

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
            // Only the page of the chat on Model Runner was recorded.
            ReadOp::Head if self.0 == "broca" => {
                let page = recorded("broca", "read");
                json!({"first_ordinal": 1, "last_ordinal": 83, "head": page["head"],
                    "history_version": page["history_version"],
                    "incarnation": page["incarnation"],
                    "updated_at": 1_798_210_500_000_u64,
                    "model": {"provider": "anthropic", "model": "claude-fable-5-2"},
                    "last_run_state": {"state": "completed", "run_id": "run-test"}})
            }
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
            "runner":if self.0 == "broca" { BROCA_RUNNER_MODULE_ID } else { THALAMUS_RUNNER_MODULE_ID }, "session":params["session"], "harness":self.0,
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

    async fn switches(
        &self,
        _: &str,
    ) -> Result<Vec<crate::app_reader::switches::Switch>, ReadError> {
        let place = |harness: &str, session: &str| json!({"harness": harness, "session": session});
        let switch = json!({"from": place("claude-code", "ses_first"),
            "to": place("opencode2", "ses_changed")});
        Ok(vec![serde_json::from_value(switch).unwrap()])
    }
}

/// The calls of the chat `session`, as its rows name them to the apps.
async fn calls(
    harness: &'static str,
    session: &str,
    pins: &CallPinSlot,
) -> Vec<(String, String, Option<String>)> {
    let app = Arc::new(crate::app_reader::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(Hosted(harness)))),
            Arc::new(Route(harness)),
        )
        .with_call_pins(pins.clone()),
    )));
    let ask = json!({"session": session, "harness": harness, "count": 100});
    let answer = crate::app_reader::chat_list::read(&app, &ask)
        .await
        .unwrap();
    let mut entries = answer["entries"].as_array().unwrap().clone();
    entries.sort_by_key(|entry| entry["place"].to_string());
    let calls = entries.iter().filter_map(|entry| {
        let content = &entry["content"];
        let key = content["callKey"].as_str()?.to_owned();
        let pin = content["schemaPin"].as_str().map(str::to_owned);
        Some((content["callId"].as_str()?.to_owned(), key, pin))
    });
    calls.collect()
}

/// After the change this version of the runner gives each older call a new key,
/// under which no tool ever wrote anything. Chat Views serves it as it saw it in
/// the chat before, so its card is found. It does so again after a restart.
#[tokio::test]
async fn calls_from_before_the_change_keep_their_cards() {
    let dir = cortexkit_test_support::ScratchDir::new("occipital-old-calls");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let slot = || {
        let slot = CallPinSlot::default();
        let _ = slot.set(crate::display::call_pins::start(store.clone(), None).0);
        slot
    };
    let pins = slot();
    let first = calls("claude-code", "ses_first", &pins).await;
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(first.iter().all(|(_, _, pin)| pin.is_some()), "{first:?}");
    pins.get().unwrap().kept().await;

    for restarted in [false, true] {
        let pins = if restarted { slot() } else { pins.clone() };
        let after = calls("opencode2", "ses_changed", &pins).await;
        // The second call is a `say`, which the new chat shows as a message.
        assert_eq!(after[0], first[0], "{restarted}");
        let keys = |calls: &[(String, String, Option<String>)]| -> Vec<String> {
            calls.iter().map(|(_, key, _)| key.clone()).collect()
        };
        assert_eq!(keys(&after), keys(&first), "{restarted}");
        pins.get().unwrap().kept().await;
        // The app asks for a call's card with its chat and its key.
        let (_, key, pin) = &first[0];
        let filed = store.session_call_pin(THALAMUS_RUNNER_MODULE_ID, "ses_changed", key);
        let (runner, filed) = filed.unwrap().unwrap();
        assert_eq!(
            (runner.as_str(), &Some(filed)),
            (THALAMUS_RUNNER_MODULE_ID, pin)
        );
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

/// The same on Model Runner, after many changes back and forth between
/// computers and one from Claude Code: each question still has its answer.
#[tokio::test]
async fn a_fonso_s_answers_stay_after_it_changed_to_model_runner() {
    let after = shown("broca").await;
    let said = after.iter().filter(|(kind, _)| kind == "say");
    assert_eq!(said.count(), 3, "{after:?}");
    let answers = after.iter().filter(|(kind, _)| kind == "passage");
    assert_eq!(answers.count(), 27, "{after:?}");
}
