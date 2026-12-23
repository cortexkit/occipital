//! The sample set `phone-reader-send-runner-moving-v2`: what the apps receive
//! for a message sent while the runner holds the chat's session for a move, to
//! another computer or to another harness. The runner refuses the send
//! `session_moving`, and the app gets the same `session_moving` Occipital gives
//! for a send its own move holds, so it waits and sends the words again once
//! the move is done. A runner whose chat has already left the session for
//! another harness refuses it `session_left`, and the app gets `session_moving`
//! for that, too: the words belong in the agent's new chat.
//!
//! The runner's refusals are Thalamus's, recorded during harness switches
//! (`tests/data/thalamus-harness-move-forward-1203/` and
//! `tests/data/thalamus-switch-calls-v1/`, copied unchanged). Each
//! reply is the error frame Occipital's real request handling sends,
//! `{code, message}`, byte for byte what a phone receives:
//! - `01-send-runner-moving`: the refusal before the new host started.
//! - `02-send-runner-moving-host-started`: the same refusal after it started.
//! - `03-send-session-left`: the chat has left the session.

use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;

const SET: &str = "phone-reader-send-runner-moving-v2";
const NOW: i64 = 1_796_265_600_000;

/// The runner's answer to each send, in order.
struct Recorded {
    reference: SessionRef,
    sends: Mutex<std::collections::VecDeque<Result<Value, RunnerError>>>,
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

struct OneChat(Arc<Recorded>);

#[async_trait]
impl SendTargets for OneChat {
    async fn open(&self, _: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        Ok(self.0.clone())
    }
}

/// Thalamus's recorded refusal, as the runner's call returns it.
fn recorded(name: &str) -> Result<Value, RunnerError> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    let mut body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    // The switch's recording keeps each request with its answer.
    if let Some(error) = body.pointer_mut("/answer/error") {
        body = error.take();
    }
    Err(RunnerError::Refused {
        code: body["code"].as_str().unwrap().into(),
        message: body["message"].as_str().unwrap().into(),
        detail: body.get("detail").cloned(),
    })
}

#[tokio::test]
async fn the_send_runner_moving_samples_are_what_the_reader_serves() {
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
                recorded("thalamus-harness-move-forward-1203/send-before-host-start.json"),
                recorded("thalamus-harness-move-forward-1203/send-after-host-start.json"),
                recorded("thalamus-switch-calls-v1/there-and-back/010-session.send.json"),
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
                "opencode2",
            )))),
            Arc::new(AnyHarness(route)),
        )),
        sender,
    ));
    let mut served = super::served_samples::Served::new(SET, app);
    let send = |id: &str| {
        json!({"method": super::super::super::SEND, "params": {"session": "ses_head",
            "harness": "opencode2", "text": "Is the release ready?", "clientMessageId": id}})
    };
    // A refused send is the error frame the app receives.
    async fn refused(
        served: &mut super::served_samples::Served,
        corr: u64,
        request: &Value,
    ) -> (Value, Vec<u8>) {
        served.send(corr, request).await;
        let (ty, reply) = served
            .next(corr, std::time::Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            ty,
            subc_protocol::FrameType::Error,
            "{}",
            String::from_utf8_lossy(&reply)
        );
        (serde_json::from_slice(&reply).unwrap(), reply)
    }

    for (corr, id, name) in [
        (1, "c-moving", "01-send-runner-moving"),
        (2, "c-moving-started", "02-send-runner-moving-host-started"),
        (3, "c-left", "03-send-session-left"),
    ] {
        let request = send(id);
        let (answer, reply) = refused(&mut served, corr, &request).await;
        assert_eq!(answer["code"], crate::moves::SESSION_MOVING, "{answer}");
        // The runner's move id stays with the runner.
        assert!(answer.get("detail").is_none(), "{answer}");
        served.keep(name, &request, reply);
    }
    served.check();
}
