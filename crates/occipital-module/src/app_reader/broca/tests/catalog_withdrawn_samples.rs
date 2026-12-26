//! The sample set `phone-reader-catalog-withdrawn-v1`: what the apps receive
//! while the computer's model list isn't trusted (runner contract §14.8,
//! `catalog_withdrawn`). The runner's answers are the contract's own vectors
//! (`catalog-withdrawn.json`), and every reply is served through Occipital's
//! real request handling. The set's README says what each file shows.
//!
//! `cause` tells the cases apart, so it reaches the apps on all three paths:
//! a refused send, a message listed `unsent`, and the last run's error.

use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::{SendTarget, SendTargets, Sender};
use crate::app_reader::send_store::Receipts;

const SET: &str = "phone-reader-catalog-withdrawn-v1";
/// When the sends are made and the pages are read.
const NOW: i64 = 1_797_900_000_000;

/// The contract's vectors: `refused_sends` and `runs`.
fn vectors() -> Value {
    let (_, body) = cortexkit_role_llm_runner::vectors::FILES
        .iter()
        .find(|(file, _)| *file == "catalog-withdrawn.json")
        .unwrap();
    serde_json::from_str(body).unwrap()
}

/// The case of `list` whose name contains `name`.
fn case(list: &str, name: &str) -> Value {
    vectors()[list]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"].as_str().unwrap().contains(name))
        .unwrap_or_else(|| panic!("no {list} case {name}"))
        .clone()
}

/// The chat's runner: it refuses the send with `refusal`, or takes it and
/// then answers its status and its run from `run`.
struct Recorded {
    reference: SessionRef,
    refusal: Option<Value>,
    run: Value,
}

#[async_trait]
impl SendTarget for Recorded {
    fn reference(&self) -> &SessionRef {
        &self.reference
    }

    async fn call(&self, method: &'static str, _: Value) -> Result<Value, RunnerError> {
        Ok(match method {
            "session.head" => json!({"incarnation": "inc-a", "first_ordinal": 1,
                "history_version": 1, "updated_at": 1,
                "last_run_state": {"run_id": "run_prev", "state": "completed"},
                "sender": {"modes": ["steer", "idle_start"], "interrupt": true}}),
            "role.describe" => json!({"capabilities": ["send_status"]}),
            "session.send" => match &self.refusal {
                Some(refusal) => {
                    return Err(RunnerError::Refused {
                        code: refusal["code"].as_str().unwrap().into(),
                        message: "The model list was withdrawn.".into(),
                        detail: Some(refusal["detail"].clone()),
                    })
                }
                None => {
                    json!({"state": "pending", "submission_id": self.run["send_status"]["submission_id"]})
                }
            },
            "session.send_status" => self.run["send_status"].clone(),
            "run.status" => self.run["status"].clone(),
            other => panic!("the sender called {other}"),
        })
    }
}

struct OneChat(Arc<Recorded>);

#[async_trait]
impl SendTargets for OneChat {
    async fn open(&self, _: &str, _: Option<&str>) -> Result<Arc<dyn SendTarget>, ReadError> {
        Ok(self.0.clone())
    }
}

/// The chat on `runner`, whose head reads as `route` holds it.
fn chat(
    runner: Recorded,
    route: Arc<FakeRoute>,
    receipts: &Arc<Receipts>,
) -> (Arc<super::super::super::AppReader>, Arc<Sender>) {
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(Arc::new(runner))),
        Some(receipts.clone()),
        Arc::new(|| NOW),
    ));
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(
                THALAMUS_RUNNER_MODULE_ID,
                "opencode2",
            )))),
            Arc::new(AnyHarness(route)),
        )),
        sender.clone(),
    ));
    (app, sender)
}

/// The conversation every page shows: the person's question and a reply.
fn conversation() -> Arc<FakeRoute> {
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = vec![
        json!({"mid": "msg_a", "ordinal": 1, "written_at": NOW - 600_000,
            "message": {"id": "msg_a", "type": "user", "time": {"created": NOW - 600_000},
                "text": "Summarize the report."}}),
        json!({"mid": "msg_b", "ordinal": 2, "written_at": NOW - 540_000,
            "message": {"id": "msg_b", "type": "assistant",
                "time": {"created": NOW - 590_000, "completed": NOW - 540_000},
                "content": [{"type": "text", "text": "Reading it now."}]}}),
    ];
    *route.run_state.lock().unwrap() = Value::Null;
    route
}

#[tokio::test]
async fn the_catalog_withdrawn_samples_are_what_the_reader_serves() {
    let dir = tempfile::tempdir().unwrap();
    // Each case has its own store, in its own folder: a folder's stores share
    // one writer.
    let store = |name: &str| {
        let folder = dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Receipts::open(crate::store::tests::shared(&folder.join("store.db"))).unwrap()
    };
    let reference = || SessionRef {
        runner: THALAMUS_RUNNER_MODULE_ID.into(),
        session: "ses_head".into(),
    };
    let send = |id: &str| {
        json!({"method": super::super::super::SEND, "params": {"session": "ses_head",
            "harness": "opencode2", "text": "And the appendix?", "clientMessageId": id}})
    };
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": "ses_head", "harness": "opencode2", "limit": 50}});
    let mut set: Option<super::served_samples::Served> = None;

    // A send refused at once: the app may send it again, so it keeps it.
    for (name, vector, cause) in [
        ("01-send-refused-withdrawn", "nothing was recorded", None),
        (
            "02-send-refused-unreadable",
            "neither the trust record",
            Some("trust_record_unreadable"),
        ),
        (
            "03-send-refused-refresh-failed",
            "could not be read yet",
            Some("model_list_refresh_failed"),
        ),
    ] {
        let runner = Recorded {
            reference: reference(),
            refusal: Some(case("refused_sends", vector)),
            run: Value::Null,
        };
        let (app, _) = chat(runner, conversation(), &store(name));
        let served = match &mut set {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => set.insert(super::served_samples::Served::new(SET, app)),
        };
        let request = send(name);
        served.send(1, &request).await;
        let (_, reply) = served.next(1, Duration::from_secs(5)).await.unwrap();
        let body = super::served_samples::decoded(&reply);
        assert_eq!(body["code"], "runner_refused", "{body}");
        assert_eq!(body["detail"]["class"], "transient", "{body}");
        assert_eq!(body["detail"]["runnerCode"], "catalog_withdrawn", "{body}");
        assert_eq!(body["detail"]["cause"].as_str(), cause, "{body}");
        assert!(body["detail"].get("retryAfterMs").is_none(), "{body}");
        served.keep(name, &request, reply);
    }
    let served = set.as_mut().unwrap();

    // A message that waited until the list was withdrawn: it never ran, so
    // it's listed unsent and its words may be sent again.
    for (name, vector, cause) in [
        ("04-page-unsent-withdrawn", "due while the list was", None),
        (
            "05-page-unsent-refresh-failed",
            "due while the newly trusted",
            Some("model_list_refresh_failed"),
        ),
    ] {
        let run = case("runs", vector);
        let receipts = store(name);
        let (app, sender) = chat(
            Recorded {
                reference: reference(),
                refusal: None,
                run,
            },
            conversation(),
            &receipts,
        );
        served.serve_with(app);
        let held = served.read(1, &send(name)).await;
        let held = super::served_samples::decoded(&held)["result"].clone();
        assert_eq!(held["ok"], true, "{held}");
        assert!(sender.nudge(held["effectId"].as_str().unwrap()));
        let listed = || {
            receipts
                .queue()
                .list("ses_head")
                .unwrap()
                .is_some_and(|(entries, _)| entries[0]["state"] == "unsent")
        };
        for _ in 0..500 {
            if listed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(listed(), "the follower never listed the send unsent");
        let reply = served.read(2, &page).await;
        let entry = super::served_samples::decoded(&reply)["result"]["queuedSends"][0].clone();
        assert_eq!(entry["reason"], "catalog_withdrawn", "{entry}");
        assert_eq!(entry["runnerCode"], "catalog_withdrawn", "{entry}");
        assert_eq!(entry["cause"].as_str(), cause, "{entry}");
        assert!(entry.get("retryAfterMs").is_none(), "{entry}");
        served.keep(name, &page, reply);
    }

    // A reply that stopped between two steps.
    for (name, vector, cause) in [
        (
            "06-page-run-stopped-withdrawn",
            "after one finished step",
            None,
        ),
        (
            "07-page-run-stopped-replaced",
            "a new send works at once",
            Some("model_list_replaced"),
        ),
        (
            "08-page-run-stopped-unreadable",
            "answers during a run",
            Some("trust_record_unreadable"),
        ),
    ] {
        let run = case("runs", vector);
        let route = conversation();
        *route.run_state.lock().unwrap() = run["head"].clone();
        route
            .head_extra
            .lock()
            .unwrap()
            .insert("last_run_error".into(), run["last_run_error"].clone());
        let (app, _) = chat(
            Recorded {
                reference: reference(),
                refusal: None,
                run,
            },
            route,
            &store(name),
        );
        served.serve_with(app);
        let reply = served.read(1, &page).await;
        let last = super::served_samples::decoded(&reply)["result"]["lastRun"].clone();
        assert_eq!(last["state"], "error", "{last}");
        assert_eq!(last["error"]["class"], "transient", "{last}");
        assert_eq!(last["error"]["providerCode"], "catalog_withdrawn", "{last}");
        assert_eq!(last["error"]["cause"].as_str(), cause, "{last}");
        served.keep(name, &page, reply);
    }
    set.unwrap().check();
}

/// Model Runner's own recordings of the same three paths
/// (`broca-catalog-withdrawn-v1`). The cause reaches the apps on each.
#[tokio::test]
async fn model_runners_withdrawn_list_reads_the_same() {
    super::antigravity_samples::keeps_checksums(
        "broca-catalog-withdrawn-v1",
        "0d09a13a1abb3937",
        12,
    );
    let recorded = |name: &str| -> Value {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/broca-catalog-withdrawn-v1")
            .join(format!("{name}.json"));
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let store = |name: &str| {
        let folder = dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Receipts::open(crate::store::tests::shared(&folder.join("store.db"))).unwrap()
    };
    let runner = |refusal: Option<Value>, run: Value| Recorded {
        reference: SessionRef {
            runner: THALAMUS_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        refusal,
        run,
    };
    let chat_params = json!({"session": "ses_head", "harness": "opencode2", "limit": 50});
    let message = json!({"session": "ses_head", "harness": "opencode2",
        "text": "And the appendix?", "clientMessageId": "c1"});
    use crate::app_reader::tests::{serve, serve_frame};
    let decoded = |bytes: Vec<u8>| -> Value {
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        body.get("result").cloned().unwrap_or(body)
    };

    // A turn that had already sent a request.
    for (name, cause) in [
        ("started-withdrawn", None),
        ("started-replaced", Some("model_list_replaced")),
        ("started-unreadable", Some("trust_record_unreadable")),
    ] {
        let told = recorded(name);
        let route = conversation();
        *route.run_state.lock().unwrap() = told["last_run_state"].clone();
        super::session_facts::set_head(&route, "last_run_error", told["last_run_error"].clone());
        let (app, _) = chat(runner(None, Value::Null), route, &store(name));
        let page = decoded(serve(&app, crate::app_reader::TRANSCRIPT_PAGE, &chat_params).await);
        let error = &page["lastRun"]["error"];
        assert_eq!(error["providerCode"], "catalog_withdrawn", "{name}: {page}");
        assert_eq!(error["cause"].as_str(), cause, "{name}: {page}");
        assert_eq!(page["lastRun"]["awaits"]["party"], "caller", "{name}");
    }

    // A waiting message whose turn came.
    let frozen = recorded("pending-frozen-due");
    let due = recorded("queued-refresh-failed");
    for (name, send, status, cause) in [
        (
            "queued",
            &due["send"],
            &due["status"],
            "model_list_refresh_failed",
        ),
        (
            "frozen",
            &frozen["send"],
            &frozen["run"]["status"],
            "model_list_replaced",
        ),
    ] {
        let receipts = store(name);
        let run = json!({"send_status": send, "status": status});
        let (app, sender) = chat(runner(None, run), conversation(), &receipts);
        let held = decoded(serve(&app, crate::app_reader::SEND, &message).await);
        assert!(sender.nudge(held["effectId"].as_str().unwrap()), "{held}");
        let mut listed = Value::Null;
        for _ in 0..500 {
            let queue = receipts.queue().list("ses_head").unwrap();
            listed = queue.map_or(Value::Null, |(entries, _)| entries[0].clone());
            if listed["state"] == "unsent" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(listed["reason"], "catalog_withdrawn", "{name}: {listed}");
        assert_eq!(listed["cause"], cause, "{name}: {listed}");
    }

    // A new message is refused, and may be sent again.
    let refusal = recorded("withdrawn-new-send");
    let (app, _) = chat(
        runner(Some(refusal), Value::Null),
        conversation(),
        &store("new"),
    );
    let refused = serve_frame(
        &app,
        crate::app_reader::SEND,
        &message,
        1,
        Duration::from_secs(5),
    );
    let refused: Value = serde_json::from_slice(&refused.await.body).unwrap();
    assert_eq!(refused["detail"]["runnerCode"], "catalog_withdrawn");
    assert!(refused["detail"].get("cause").is_none(), "{refused}");
}

/// A message whose model can't be used, in Model Runner's own recordings
/// (`broca-model-refused-v1`): the provider has no sign-in left, or there is no such
/// model. Sending it again changes nothing, so each is final, refused at once as
/// well as after a wait, and names its code.
#[tokio::test]
async fn a_message_whose_model_cant_be_used_says_why() {
    super::antigravity_samples::keeps_checksums("broca-model-refused-v1", "a8a5be6dec7a366d", 13);
    let recorded = |name: String| -> Value {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/broca-model-refused-v1")
            .join(format!("{name}.reply.json"));
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    for code in ["provider_not_signed_in", "model_unknown"] {
        let reference = || SessionRef {
            runner: THALAMUS_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        };
        let send = |id: &str| {
            json!({"session": "ses_head", "harness": "opencode2", "text": "And the appendix?",
                "clientMessageId": id})
        };
        let folder = dir.path().join(code);
        std::fs::create_dir_all(&folder).unwrap();
        let receipts =
            Receipts::open(crate::store::tests::shared(&folder.join("store.db"))).unwrap();
        let answer = recorded(format!("{code}.session.send"));
        let refused = Recorded {
            reference: reference(),
            refusal: Some(answer.clone()),
            run: Value::Null,
        };
        let (_, sender) = chat(refused, conversation(), &receipts);
        let refusal = sender.send(send("at-once")).await.unwrap_err();
        let detail = json!({"class": "final", "runnerCode": code,
            "provider": answer["detail"]["provider"], "model": answer["detail"]["model"]});
        assert_eq!(
            (refusal.code, refusal.detail),
            ("runner_refused", Some(detail))
        );

        let waited = Recorded {
            reference: reference(),
            refusal: None,
            run: json!({
                "send_status": recorded(format!("{code}.session.send_status"))["result"],
                "status": recorded(format!("{code}.run.status"))["result"],
            }),
        };
        let (_, sender) = chat(waited, conversation(), &receipts);
        let taken = sender.send(send("waited")).await.unwrap();
        assert_eq!(taken["ok"], true, "{taken}");
        assert!(sender.nudge(taken["effectId"].as_str().unwrap()));
        let mut entry = Value::Null;
        for _ in 0..500 {
            let (listed, _) = receipts.queue().list("ses_head").unwrap().unwrap();
            entry = listed[0].clone();
            if entry["state"] == "unsent" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(entry["state"], "unsent", "{entry}");
        assert_eq!(entry["runnerCode"], code, "{entry}");
    }
}
