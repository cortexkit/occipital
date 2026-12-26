//! The sample set `chat-list-restoring-v1`: what the apps receive when they read
//! a chat, or send to it, while its data are missing on this computer and are
//! brought back from the backup, wait for something first, or aren't in the
//! backup.
//!
//! The refusals are written here in the shape of Third-Party Harnesses' module
//! reference (`session_restoring`, `session_not_backed_up`). Each reply is what
//! Occipital's real request handling sends, byte for byte what a phone receives.

use subc_protocol::{ErrorBody, FrameType};

use super::harness_not_installed_samples::{OneChat, Recorded};
use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::Sender;
use crate::app_reader::send_store::Receipts;
use crate::app_reader::{chat_list, SEND};

const SET: &str = "chat-list-restoring-v1";
const NOW: i64 = 1_796_265_600_000;

/// A chat's state, with its runner's refusal and what the app hears of it.
struct State {
    name: &'static str,
    refusal: ErrorBody,
    /// A read's code and detail. `None` when the chat can be read.
    read: Option<(&'static str, Option<Value>)>,
    /// A send's detail.
    send: Value,
}

fn refusal(code: &str, detail: Option<Value>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: "Written for the person.".into(),
        detail,
    }
}

/// A chat that comes back by itself once what it waits for is there.
fn waits(name: &'static str, reason: Option<&str>, folder: Option<&str>) -> State {
    let mut told = json!({"retry_after_ms": 5_000});
    let mut read = json!({"cause": "session_restoring"});
    let mut send = json!({"class": "transient", "runnerCode": "session_restoring",
        "retryAfterMs": 5_000});
    if let Some(reason) = reason {
        told["reason"] = json!(reason);
        read["reason"] = json!(reason);
        send["cause"] = json!(reason);
    }
    if let Some(folder) = folder {
        told["folder"] = json!(folder);
        read["path"] = json!(folder);
        send["path"] = json!(folder);
    }
    State {
        name,
        refusal: refusal("session_restoring", Some(told)),
        read: Some(("provider_unavailable", Some(read))),
        send,
    }
}

fn states() -> Vec<State> {
    vec![
        waits("restoring", Some("restoring"), None),
        waits(
            "needs-folder",
            Some("needs_folder"),
            Some("/home/mara/meadow"),
        ),
        waits("still-used", Some("still_used"), None),
        waits("failing", Some("failing"), None),
        waits("no-reason", None, None),
        State {
            name: "not-backed-up",
            refusal: refusal("session_not_backed_up", None),
            read: Some(("session_not_backed_up", None)),
            send: json!({"class": "final", "runnerCode": "session_not_backed_up"}),
        },
        State {
            name: "needs-owner",
            refusal: refusal("session_restoring", Some(json!({"reason": "needs_owner"}))),
            read: None,
            send: json!({"class": "final", "runnerCode": "session_restoring",
                "cause": "needs_owner"}),
        },
    ]
}

/// Entorhinal, which has a record of every chat here.
struct AnyChat;

#[async_trait]
impl Entorhinal for AnyChat {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result": {"agent_id": "agent-test", "ref_kind": "alfonso", "ref": "test-ref",
            "incarnation": "entorhinal-test", "ended_at_ms": null,
            "runner": "thalamus-harness", "session": params["session"],
            "harness": "claude-code",
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network": "unknown", "network_history": []}}),
        )
    }
}

/// The app's request gets its one answer, a refusal, which is kept as a sample.
async fn refused(
    served: &mut super::served_samples::Served,
    corr: u64,
    name: &str,
    request: Value,
) -> Value {
    served.send(corr, &request).await;
    let wait = std::time::Duration::from_secs(40);
    let (ty, reply) = served.next(corr, wait).await.unwrap();
    assert_eq!(ty, FrameType::Error, "{name}");
    let answer: Value = serde_json::from_slice(&reply).unwrap();
    served.keep(name, &request, reply);
    answer
}

#[tokio::test(start_paused = true)]
async fn the_restoring_samples_are_what_the_reader_serves() {
    check_samples(SET, states()).await;
}

#[tokio::test(start_paused = true)]
async fn the_missing_folder_refusal_names_the_path() {
    let refusal = serde_json::from_str(include_str!(
        "../../../../tests/data/thalamus-folder-gone-v1/refused-while-the-folder-is-gone.json"
    ))
    .unwrap();
    check_samples(
        "chat-list-folder-gone-v1",
        vec![State {
            name: "folder-gone",
            refusal,
            read: None,
            send: json!({"class":"final", "runnerCode":"invalid_params",
            "cause":"workdir_missing", "path":"/tmp/project"}),
        }],
    )
    .await;
}

async fn check_samples(set: &'static str, cases: Vec<State>) {
    let dir = tempfile::tempdir().unwrap();
    let receipts =
        Receipts::open(crate::store::tests::shared(&dir.path().join("store.db"))).unwrap();
    let refuses = |state: &State| {
        Err(RunnerError::Refused {
            code: state.refusal.code.clone(),
            message: state.refusal.message.clone(),
            detail: state.refusal.detail.clone(),
        })
    };
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: "thalamus-harness".into(),
            session: "ses_head".into(),
        },
        sends: Mutex::new(cases.iter().map(refuses).collect()),
    });
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(runner)),
        Some(receipts),
        Arc::new(|| NOW),
    ));
    let route = FakeRoute::new();
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(AnyChat))),
            Arc::new(AnyHarness(route.clone())),
        )),
        sender,
    ));
    let mut served = super::served_samples::Served::new(set, app);
    for (at, state) in (1..).zip(cases) {
        let name = state.name;
        if let Some((code, detail)) = state.read {
            *route.refusal.lock().unwrap() = Some(state.refusal);
            // A chat of its own, since the reader goes on trying a refused one.
            let request = json!({"method": chat_list::READ,
                "params": {"session": format!("ses_{name}"), "harness": "claude-code"}});
            let answer = refused(&mut served, at, &format!("read-{name}"), request).await;
            assert_eq!(answer["code"], code, "{name}: {answer}");
            assert_eq!(answer.get("detail"), detail.as_ref(), "{name}: {answer}");
        }
        let request = json!({"method": SEND, "params": {"session": "ses_head",
            "harness": "claude-code", "text": "Is the release ready?",
            "clientMessageId": format!("c-{at}")}});
        let answer = refused(&mut served, 100 + at, &format!("send-{name}"), request).await;
        assert_eq!(answer["code"], "runner_refused", "{name}: {answer}");
        assert_eq!(answer["detail"], state.send, "{name}: {answer}");
    }
    served.check();
}
