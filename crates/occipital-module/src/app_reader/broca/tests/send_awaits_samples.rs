//! The sample set `phone-reader-send-awaits-v1`: a message that waits while its
//! runner restarts, whose entry on the chat's waiting list says so (`awaits`,
//! from the runner's `send_awaits`). The runner's replies are Model Runner's
//! recorded ones (`tests/data/broca-send-awaits-v1/after/`, copied unchanged).
//! Each reply is what Occipital's real request handling sends, byte for byte
//! what a phone receives:
//! - `01-send-restarting`: a send while Model Runner drains for a restart,
//!   accepted.
//! - `02-page-restarting`: the newest page, listing it `queued` with `awaits`
//!   (`party: "runner"`, `reason: "runner_restart"`, `sinceMs`, `deadlineMs`).
//! - `03-page-started`: the restarted runner has started its run and names no
//!   wait: still `queued` until its message is stored, with no `awaits`.

use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;
use std::path::PathBuf;

const SET: &str = "phone-reader-send-awaits-v1";
/// When the samples' send is accepted, so `acceptedAtMs` never moves.
const NOW: i64 = 1_797_191_954_000;

/// One of Model Runner's recorded replies, its `result`.
fn recorded(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-send-awaits-v1/after")
        .join(name);
    serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap()["result"].clone()
}

/// A runner that answers each send with its recorded drain reply, and each
/// status check with whatever `status` holds.
struct Recorded {
    reference: SessionRef,
    status: Mutex<Value>,
}

#[async_trait]
impl SendTarget for Recorded {
    fn reference(&self) -> &SessionRef {
        &self.reference
    }

    async fn call(&self, method: &'static str, _: Value) -> Result<Value, RunnerError> {
        match method {
            "session.head" => Ok(json!({"incarnation": "inc-a", "first_ordinal": 1,
                "history_version": 1, "updated_at": 1,
                "last_run_state": {"run_id": "run_1", "state": "idle"},
                "sender": {"modes": ["idle_start"], "interrupt": true}})),
            "role.describe" => Ok(json!({"capabilities": ["send_status"]})),
            "session.send" => Ok(recorded("drain-send.json")),
            "session.send_status" => Ok(self.status.lock().unwrap().clone()),
            other => Err(RunnerError::Unreachable(format!(
                "not in this test: {other}"
            ))),
        }
    }
}

struct OneChat(Arc<Recorded>);

#[async_trait]
impl SendTargets for OneChat {
    async fn open(&self, _: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        Ok(self.0.clone())
    }
}

/// The first entry of a served page's waiting list.
fn first_listed(reply: &[u8]) -> Value {
    super::served_samples::decoded(reply)["result"]["queuedSends"][0].clone()
}

#[tokio::test]
async fn the_send_awaits_samples_are_what_the_reader_serves() {
    let dir = tempfile::tempdir().unwrap();
    let receipts =
        Receipts::open(crate::store::tests::shared(&dir.path().join("store.db"))).unwrap();
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: BROCA_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        status: Mutex::new(recorded("recovered-send-status.json")),
    });
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(runner.clone())),
        Some(receipts),
        Arc::new(|| NOW),
    ));
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(
                BROCA_RUNNER_MODULE_ID,
                "broca",
            )))),
            Arc::new(AnyHarness(route)),
        )),
        sender.clone(),
    ));
    let mut served = super::served_samples::Served::new(SET, app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": "ses_head", "harness": "broca", "limit": 50}});

    // 01, 02: sent while the runner drains for its restart.
    let request = json!({"method": super::super::super::SEND, "params": {"session": "ses_head",
        "harness": "broca", "text": "Is the release ready?", "clientMessageId": "c-first",
        "mode": "queue"}});
    let reply = served.read(1, &request).await;
    let answer = super::served_samples::decoded(&reply)["result"].clone();
    assert_eq!(answer["ok"], true, "{answer}");
    let effect = answer["effectId"].as_str().unwrap().to_owned();
    served.keep("01-send-restarting", &request, reply);
    let wait = recorded("drain-send.json")["send_awaits"].clone();
    let reply = served.read(2, &page).await;
    let entry = first_listed(&reply);
    assert_eq!(entry["state"], "queued", "{entry}");
    assert_eq!(
        entry["awaits"],
        json!({"party": "runner", "reason": "runner_restart",
            "sinceMs": wait["since_ms"], "deadlineMs": wait["deadline_ms"]}),
        "{entry}"
    );
    served.keep("02-page-restarting", &page, reply);

    // 03: the restarted runner started the run and names no wait.
    *runner.status.lock().unwrap() = recorded("started-send-status.json");
    let mut changed = sender.queue_changes();
    assert!(sender.nudge(&effect));
    tokio::time::timeout(std::time::Duration::from_secs(10), changed.recv())
        .await
        .unwrap()
        .unwrap();
    let reply = served.read(3, &page).await;
    let entry = first_listed(&reply);
    assert_eq!(entry["state"], "queued", "{entry}");
    assert!(entry.get("awaits").is_none(), "{entry}");
    served.keep("03-page-started", &page, reply);
    served.check();
}
