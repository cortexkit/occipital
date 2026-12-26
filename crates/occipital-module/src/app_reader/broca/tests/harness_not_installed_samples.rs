//! The sample set `phone-reader-harness-not-installed-v1`: what the apps receive
//! for a message to a chat whose harness has no program that runs on the
//! computer, and for the same message once there is one. The app gets the
//! runner's code and the harness it names, so it can offer to install it.
//!
//! The refusals are Thalamus's
//! (`tests/data/thalamus-harness-not-installed-v1/`, copied unchanged). Each
//! reply is what Occipital's real request handling sends, byte for byte what a
//! phone receives.

use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;

const SET: &str = "phone-reader-harness-not-installed-v1";
const NOW: i64 = 1_796_265_600_000;

/// The runner's answer to each send, in order.
pub(super) struct Recorded {
    pub(super) reference: SessionRef,
    pub(super) sends: Mutex<std::collections::VecDeque<Result<Value, RunnerError>>>,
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
                "last_run_state": {"run_id": "run_prev", "state": "completed"},
                "sender": {"modes": ["steer", "idle_start"], "interrupt": true}})),
            "role.describe" => Ok(json!({"capabilities": ["send_status"]})),
            "session.send" => self.sends.lock().unwrap().pop_front().unwrap(),
            other => panic!("the sender called {other}"),
        }
    }
}

pub(super) struct OneChat(pub(super) Arc<Recorded>);

#[async_trait]
impl SendTargets for OneChat {
    async fn open(&self, _: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        Ok(self.0.clone())
    }
}

/// Thalamus's recorded refusal, as the runner's call returns it.
fn recorded(name: &str) -> Result<Value, RunnerError> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-harness-not-installed-v1");
    let bytes = std::fs::read(folder.join(name)).unwrap();
    let sums = std::fs::read_to_string(folder.join("SHA256SUMS")).unwrap();
    let sum = format!("{:x}  {name}", Sha256::digest(&bytes));
    assert!(sums.lines().any(|line| line == sum), "{name}");
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    Err(RunnerError::Refused {
        code: body["code"].as_str().unwrap().into(),
        message: body["message"].as_str().unwrap().into(),
        detail: body.get("detail").cloned(),
    })
}

#[tokio::test]
async fn the_harness_not_installed_samples_are_what_the_reader_serves() {
    let dir = tempfile::tempdir().unwrap();
    let receipts =
        Receipts::open(crate::store::tests::shared(&dir.path().join("store.db"))).unwrap();
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: "thalamus-harness".into(),
            session: "ses_head".into(),
        },
        sends: Mutex::new(
            [
                recorded("send-harness-not-installed.json"),
                recorded("send-harness-broken.json"),
                Ok(json!({"state": "pending", "submission_id": "sub-1"})),
            ]
            .into(),
        ),
    });
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(runner)),
        Some(receipts),
        Arc::new(|| NOW),
    ));
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(
                "thalamus-harness",
                "claude-code",
            )))),
            Arc::new(AnyHarness(route)),
        )),
        sender,
    ));
    let mut served = super::served_samples::Served::new(SET, app);
    let send = |id: &str| {
        json!({"method": super::super::super::SEND, "params": {"session": "ses_head",
            "harness": "claude-code", "text": "Is the release ready?", "clientMessageId": id}})
    };
    for (corr, id, name, code) in [
        (1, "c-1", "01-send-not-installed", "harness_not_installed"),
        (2, "c-2", "02-send-broken", "harness_broken"),
    ] {
        let request = send(id);
        served.send(corr, &request).await;
        let (ty, reply) = served
            .next(corr, std::time::Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(ty, subc_protocol::FrameType::Error, "{name}");
        let answer: Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(answer["code"], "runner_refused", "{answer}");
        assert_eq!(
            answer["detail"],
            json!({"class": "final", "runnerCode": code, "harness": "claude-code"})
        );
        served.keep(name, &request, reply);
    }
    // Once a program is there, the same message goes through.
    let request = send("c-1");
    let reply = served.read(3, &request).await;
    let answer: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(answer["result"]["ok"], true, "{answer}");
    served.keep("03-send-again-after-install", &request, reply);
    served.check();
}
