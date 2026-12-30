//! The sample sets `phone-reader-send-awaits-v1` and `-v2`: a message that
//! waits while its runner restarts, whose entry on the chat's waiting list says
//! so (`awaits`, from the runner's `send_awaits`). The runners' replies are
//! their recorded ones, copied unchanged: Model Runner's
//! (`tests/data/broca-send-awaits-v1/after/`) in both sets, and in v2 also
//! Thalamus's while it drains a harness server for an update
//! (`tests/data/thalamus-send-awaits-drain-v1/`). Each reply is what
//! Occipital's real request handling sends, byte for byte what a phone
//! receives:
//! - `01-send-restarting`: a send while Model Runner drains for a restart,
//!   accepted.
//! - `02-page-restarting`: the newest page, listing it `queued` with `awaits`
//!   (`party: "runner"`, `reason: "runner_restart"`, `sinceMs`, `deadlineMs`).
//! - `03-page-started`: the restarted runner has started its run and names no
//!   wait: still `queued` until its message is stored, with no `awaits`.
//! - v2 only, `04-send-updating-thalamus`, `05-page-updating-thalamus`: the
//!   same on a Thalamus chat while Thalamus swaps its harness server.

use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;
use std::path::PathBuf;

const V1: &str = "phone-reader-send-awaits-v1";
const V2: &str = "phone-reader-send-awaits-v2";
/// When the samples' send is accepted, so `acceptedAtMs` never moves.
const NOW: i64 = 1_797_191_954_000;

/// One of Model Runner's recorded replies, its `result`.
fn recorded(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-send-awaits-v1/after")
        .join(name);
    serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap()["result"].clone()
}

fn thalamus_data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-send-awaits-drain-v1")
}

/// One of Thalamus's recorded bodies, which it records without a `result`
/// wrapper.
fn thalamus(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(thalamus_data().join(name)).unwrap()).unwrap()
}

/// One of Model Runner's recorded replies about a message that waits while the
/// credential vault restarts (`tests/data/broca-vault-wait-v1/`), its `result`.
fn vault_wait(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-vault-wait-v1")
        .join(name);
    serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap()["result"].clone()
}

/// A runner that answers each send with its recorded reply, each status
/// check with whatever `status` holds, and says how the one recorded run that
/// never started ended.
struct Recorded {
    reference: SessionRef,
    send: Value,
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
            "session.send" => Ok(self.send.clone()),
            "session.send_status" => Ok(self.status.lock().unwrap().clone()),
            "run.status" => Ok(vault_wait("ended.run_status.json")),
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

/// A chat on `runner` whose sends go to `recorded`, answered at [`NOW`].
fn chat(
    runner: &'static str,
    harness: &'static str,
    recorded: Arc<Recorded>,
    dir: &std::path::Path,
) -> (Arc<super::super::super::AppReader>, Arc<Sender>) {
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = Value::Null;
    chat_on(&route, runner, harness, recorded, dir)
}

/// The same with the chat's messages and head from `route`.
fn chat_on(
    route: &Arc<FakeRoute>,
    runner: &'static str,
    harness: &'static str,
    recorded: Arc<Recorded>,
    dir: &std::path::Path,
) -> (Arc<super::super::super::AppReader>, Arc<Sender>) {
    let receipts = Receipts::open(crate::store::tests::shared(&dir.join("store.db"))).unwrap();
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(recorded)),
        Some(receipts),
        Arc::new(|| NOW),
    ));
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(runner, harness)))),
            Arc::new(AnyHarness(route.clone())),
        )),
        sender.clone(),
    ));
    (app, sender)
}

fn page(harness: &str) -> Value {
    json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": "ses_head", "harness": harness, "limit": 50}})
}

fn send(harness: &str) -> Value {
    json!({"method": super::super::super::SEND, "params": {"session": "ses_head",
        "harness": harness, "text": "Is the release ready?", "clientMessageId": "c-first",
        "mode": "queue"}})
}

/// The entry `awaits` a recorded `send_awaits` becomes.
fn expected_awaits(wait: &Value) -> Value {
    json!({"party": "runner", "reason": "runner_restart",
        "sinceMs": wait["since_ms"], "deadlineMs": wait["deadline_ms"]})
}

/// Files 01 to 03: a Model Runner send through its restart drain, then its run
/// started.
async fn model_runner_case(served: &mut super::served_samples::Served) {
    let dir = tempfile::tempdir().unwrap();
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: BROCA_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        send: recorded("drain-send.json"),
        status: Mutex::new(recorded("recovered-send-status.json")),
    });
    let (app, sender) = chat(BROCA_RUNNER_MODULE_ID, "broca", runner.clone(), dir.path());
    served.serve_with(app);

    // 01, 02: sent while the runner drains for its restart.
    let request = send("broca");
    let reply = served.read(1, &request).await;
    let answer = super::served_samples::decoded(&reply)["result"].clone();
    assert_eq!(answer["ok"], true, "{answer}");
    let effect = answer["effectId"].as_str().unwrap().to_owned();
    served.keep("01-send-restarting", &request, reply);
    let reply = served.read(2, &page("broca")).await;
    let entry = first_listed(&reply);
    assert_eq!(entry["state"], "queued", "{entry}");
    assert_eq!(
        entry["awaits"],
        expected_awaits(&recorded("drain-send.json")["send_awaits"]),
        "{entry}"
    );
    served.keep("02-page-restarting", &page("broca"), reply);

    // 03: the restarted runner started the run and names no wait.
    *runner.status.lock().unwrap() = recorded("started-send-status.json");
    let mut changed = sender.queue_changes();
    assert!(sender.nudge(&effect));
    tokio::time::timeout(std::time::Duration::from_secs(10), changed.recv())
        .await
        .unwrap()
        .unwrap();
    let reply = served.read(3, &page("broca")).await;
    let entry = first_listed(&reply);
    assert_eq!(entry["state"], "queued", "{entry}");
    assert!(entry.get("awaits").is_none(), "{entry}");
    served.keep("03-page-started", &page("broca"), reply);
}

#[tokio::test]
async fn the_send_awaits_samples_are_what_the_reader_serves() {
    let dir = tempfile::tempdir().unwrap();
    let placeholder = Arc::new(Recorded {
        reference: SessionRef {
            runner: BROCA_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        send: Value::Null,
        status: Mutex::new(Value::Null),
    });
    let (app, _) = chat(BROCA_RUNNER_MODULE_ID, "broca", placeholder, dir.path());
    let mut served = super::served_samples::Served::new(V1, app);
    model_runner_case(&mut served).await;
    served.check();
}

#[test]
fn the_thalamus_drain_samples_keep_their_checksums() {
    let sums = std::fs::read(thalamus_data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("28228e5a"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(thalamus_data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// v2: Model Runner's case as in v1, then a Thalamus chat whose send waits
/// while Thalamus swaps its harness server, listed with the same `awaits`.
#[tokio::test]
async fn the_send_awaits_v2_samples_are_what_the_reader_serves() {
    let dir = tempfile::tempdir().unwrap();
    let placeholder = Arc::new(Recorded {
        reference: SessionRef {
            runner: BROCA_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        send: Value::Null,
        status: Mutex::new(Value::Null),
    });
    let (app, _) = chat(BROCA_RUNNER_MODULE_ID, "broca", placeholder, dir.path());
    let mut served = super::served_samples::Served::new(V2, app);
    model_runner_case(&mut served).await;

    // 04, 05: sent while Thalamus drains a harness server for an update.
    let thalamus_runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: "thalamus-harness".into(),
            session: "ses_head".into(),
        },
        send: thalamus("session-send.json"),
        status: Mutex::new(thalamus("session-send-status.json")),
    });
    let thalamus_dir = tempfile::tempdir().unwrap();
    let (app, _) = chat(
        "thalamus-harness",
        "opencode2",
        thalamus_runner,
        thalamus_dir.path(),
    );
    served.serve_with(app);
    let request = send("opencode2");
    let reply = served.read(4, &request).await;
    let answer = super::served_samples::decoded(&reply)["result"].clone();
    assert_eq!(answer["ok"], true, "{answer}");
    served.keep("04-send-updating-thalamus", &request, reply);
    let reply = served.read(5, &page("opencode2")).await;
    let entry = first_listed(&reply);
    assert_eq!(entry["state"], "queued", "{entry}");
    assert_eq!(
        entry["awaits"],
        expected_awaits(&thalamus("session-send.json")["send_awaits"]),
        "{entry}"
    );
    served.keep("05-page-updating-thalamus", &page("opencode2"), reply);
    served.check();
}

/// A message that waits while the credential vault restarts says so on the
/// chat's list, with the time at which its runner gives up. After that it's
/// listed unsent with the reason, and its chat's last run says the same. The
/// two answers are the sample set `chat-list-vault-wait-v3`.
#[tokio::test]
async fn a_message_that_waits_for_the_credential_vault_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: BROCA_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        send: vault_wait("waiting.session_send.json"),
        status: Mutex::new(vault_wait("waiting.session_send_status.json")),
    });
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = Value::Null;
    super::say_samples::talks_by_say(&route);
    let (app, sender) = chat_on(
        &route,
        BROCA_RUNNER_MODULE_ID,
        "broca",
        runner.clone(),
        dir.path(),
    );
    let sent =
        crate::app_reader::tests::serve(&app, crate::app_reader::SEND, &send("broca")["params"])
            .await;
    let sent = super::served_samples::decoded(&sent)["result"].clone();
    assert_eq!(sent["ok"], true, "{sent}");

    let ask = json!({"session": "ses_head", "harness": "broca"});
    let list = || async {
        let answer = crate::app_reader::chat_list::read(&app, &ask).await;
        super::chat_list_samples::steady(answer.unwrap())
    };
    let in_list = |list: &Value, id: &str| {
        let entries = list["entries"].as_array().unwrap();
        let entry = entries.iter().find(|entry| entry["id"] == id);
        entry.cloned().unwrap_or(Value::Null)
    };
    let waiting = list().await;
    let entry = in_list(&waiting, "c-first");
    assert_eq!(entry["state"], "waiting", "{entry}");
    let wait = json!({"party": "runner", "reason": "credential_vault_unavailable",
        "sinceMs": 1_800_000_000_000_u64, "deadlineMs": 1_800_000_300_000_u64});
    assert_eq!(entry["content"]["awaits"], wait, "{entry}");

    let head = vault_wait("ended.session_head.json");
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    super::session_facts::set_head(&route, "last_run_error", head["last_run_error"].clone());
    *runner.status.lock().unwrap() = vault_wait("ended.session_send_status.json");
    assert!(sender.nudge(sent["effectId"].as_str().unwrap()));
    let mut refused = list().await;
    for _ in 0..1_000 {
        let run = &in_list(&refused, "chat")["content"]["lastRun"];
        if in_list(&refused, "c-first")["state"] != "waiting" && run["state"] == "error" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        refused = list().await;
    }
    let entry = in_list(&refused, "c-first");
    assert_eq!(entry["state"], "refused", "{entry}");
    let why = &entry["content"];
    assert_eq!(why["reason"], "credential_vault_unavailable", "{entry}");
    assert_eq!(why["runnerCode"], "credential_vault_unavailable", "{entry}");
    assert!(why.get("awaits").is_none(), "{entry}");

    let run = &in_list(&refused, "chat")["content"]["lastRun"];
    let code = &run["error"]["providerCode"];
    assert_eq!(code, "credential_vault_unavailable", "{run}");
    super::chat_list_samples::keep_in(
        "chat-list-vault-wait-v3",
        "vault-wait",
        &json!({"waiting": waiting, "refused": refused}),
    );
    super::session_facts::assert_last_run_phone_bytes(
        head["last_run_state"].clone(),
        Some(head["last_run_error"].clone()),
        r#"{"awaits":{"party":"caller","sinceMs":1800000300000},"error":{"class":"credential_vault_unavailable","providerCode":"credential_vault_unavailable"},"reason":"error","runId":"sample-waiting-run","state":"error"}"#,
    )
    .await;
}

#[test]
fn the_vault_wait_samples_keep_their_checksums() {
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-vault-wait-v1");
    let sums = std::fs::read_to_string(data.join("SHA256SUMS")).unwrap();
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}
