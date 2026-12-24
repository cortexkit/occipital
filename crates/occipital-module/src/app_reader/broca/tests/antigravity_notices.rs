//! Notices that rode a tool's result on Antigravity, and a call handed back
//! when a person writes: `tests/data/thalamus-antigravity-notices-v1`, copied
//! unchanged from Thalamus's recording of agent 1.6.1. Antigravity stores a
//! call's result as a message of its own, so the notice stands on that message
//! and not on the reply that made the call.

use super::host_chat::HostChat;
use super::say_samples::{OneRoute, SESSION};
use super::*;
use cortexkit_test_support::ScratchDir;

fn recorded(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-notices-v1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The app's page of the recorded read, and the notices of all its calls.
async fn read(name: &str) -> (Vec<Value>, Value) {
    let dir = ScratchDir::new("occipital-antigravity-notices");
    let descriptor = crate::store::tests::descriptor(&dir);
    let main = crate::store::open(&descriptor).unwrap();
    let file = crate::notices::NoticeStore::open(&descriptor, main.data_root()).unwrap();
    let (notices, _task) = crate::notices::Notices::start(Arc::new(file));
    let slot = crate::notices::NoticeSlot::default();
    let _ = slot.set(notices.clone());
    let route = FakeRoute::new();
    let page = recorded(name)["result"].clone();
    *route.entries.lock().unwrap() = page["messages"].as_array().unwrap().clone();
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(recorded("role-describe.reply.json")["result"].clone());
    let app = super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(HostChat("antigravity")))),
            Arc::new(OneRoute(route)),
        )
        .with_notices(slot),
    ));
    app.set_notices(notices);
    let params = json!({"session": SESSION, "harness": "antigravity", "limit": 20});
    let page = app
        .read(super::super::super::TRANSCRIPT_PAGE, params)
        .await
        .unwrap();
    let rows = page["messages"].as_array().unwrap().clone();
    let keys: Vec<&str> = rows
        .iter()
        .filter_map(|row| row["parts"].as_array())
        .flatten()
        .filter_map(|part| part["callKey"].as_str())
        .collect();
    let params = json!({"session": SESSION, "harness": "antigravity", "callKeys": keys});
    let mut told = json!({"calls": {}});
    for _ in 0..200 {
        told = app
            .read(crate::app_reader::broca::tests::NOTICES, params.clone())
            .await
            .unwrap();
        if told["calls"]
            .as_object()
            .is_some_and(|calls| !calls.is_empty())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    (rows, told["calls"].clone())
}

fn call(row: &Value) -> &Value {
    let mut parts = row["parts"].as_array().unwrap().iter();
    parts.find(|part| part["type"] == "tool").expect("a call")
}

#[tokio::test]
async fn a_reminder_stands_under_the_call_that_carried_it() {
    let (rows, notices) = read("session-read.reply.json").await;
    let echo = call(&rows[1]);
    // The call counts and shows only the tool's own words.
    assert_eq!(echo["outputBytes"], "ECHO_RECOVERED".len(), "{echo}");
    let rode = &notices[echo["callKey"].as_str().unwrap()];
    assert_eq!(rode.as_array().unwrap().len(), 1, "{notices}");
    assert_eq!(rode[0]["sender"], "magic-context");
    assert_eq!(rode[0]["text"], "Reminder 3: the list is still open.");
    assert!(!json!(rows).to_string().contains("Reminder 3"), "{rows:?}");
}

/// The person's message follows the interim answer, as a message of the
/// person, and the late result rides the next call.
#[tokio::test]
async fn a_call_handed_back_reads_in_order() {
    let (rows, notices) = read("handed-back-session-read-late.reply.json").await;
    let roles: Vec<&str> = rows.iter().filter_map(|row| row["role"].as_str()).collect();
    assert_eq!(
        roles[..5],
        ["user", "assistant", "tool", "user", "assistant"]
    );
    assert_eq!(rows[3]["text"], "Please also count the words.");
    assert_eq!(call(&rows[1])["outputBytes"], "HANDED_BACK_INTERIM".len());
    let later = rows[4..]
        .iter()
        .find(|row| row["parts"].to_string().contains("callKey"));
    let later = call(later.unwrap())["callKey"].as_str().unwrap();
    assert_eq!(notices.as_object().unwrap().len(), 1, "{notices}");
    assert_eq!(notices[later][0]["sender"], "aft", "{notices}");
}
