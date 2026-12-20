//! `phone-reader-request-context-v2`: what the apps get from
//! `session.request_context`, served through the app reader's own path from
//! runners' recorded plan views: Thalamus's from real OpenCode 2 and Claude Code
//! hosts (`tests/data/thalamus-plan-view-v1/`), a real Pi host
//! (`tests/data/thalamus-plan-view-pi-v1/`), and Broca's from its real
//! serializer (`tests/data/broca-plan-view-1112/`), all copied unchanged and
//! holding fixture text only. `v2` keeps `v1`'s ten files byte for byte and
//! adds a Pi plan in force and the two ways a plan is refused `too_large`. Each recorded reply is the runner's wire body:
//! `{"result": …}` for an answer, the refusal object for an ERROR frame. A
//! refusal goes through the same mapping the live route uses for a refused call
//! ([`super::super::read_call_error`]), so the app's error is the one a live
//! refusal gives. Broca's README speaks of its "new storage", the session store
//! every head lives in and the only one that serves plan views, and of
//! `on_prefix_rebuild`, a plan accepted to take effect the next time the
//! request's opening is rebuilt, so it shows as pending until then.

use super::served_samples::{decoded, Served};
use super::*;

/// Routes to the test session, whatever harness the request names.
struct AnyHarness(Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for AnyHarness {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// A recorded plan view: the folder under `tests/data/` and the file.
fn recorded(folder: &str, name: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(folder)
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// What `runner`'s route answers for one recorded reply: the answer, or the
/// refusal as the live route maps it.
fn runner_reply(runner: &str, body: Value) -> Result<Value, ReadError> {
    match body.get("result") {
        Some(result) => Ok(result.clone()),
        None => Err(super::super::read_call_error(
            ReadOp::PlanView,
            runner,
            CallError::Module(subc_protocol::ErrorBody {
                code: body["code"].as_str().unwrap().into(),
                message: body["message"].as_str().unwrap().into(),
                detail: body.get("detail").cloned(),
            }),
        )),
    }
}

/// Entorhinal's answer for the test session: a head of `harness` hosted by
/// `runner`.
struct Head {
    runner: &'static str,
    harness: &'static str,
}

#[async_trait]
impl Entorhinal for Head {
    async fn request(&self, method: &str, _: Value) -> Result<Value, ReadError> {
        assert!(
            matches!(
                method,
                "agent.session_for_harness" | "agent.session_for_runner"
            ),
            "unexpected Entorhinal call {method}"
        );
        Ok(
            json!({"result": {"agent_id": "agent-test", "ref_kind": "alfonso", "ref": "test-ref",
            "incarnation": "entorhinal-test", "ended_at_ms": null,
            "runner": self.runner, "session": "ses_head", "harness": self.harness,
            "project_root": crate::test_paths::absolute("/workspace/head"), "network": "unknown", "network_history": []}}),
        )
    }
}

/// The runner hosting `harness`: Broca for `broca`, Thalamus's for the rest.
fn runner_of(harness: &str) -> &'static str {
    if harness == "broca" {
        BROCA_RUNNER_MODULE_ID
    } else {
        THALAMUS_RUNNER_MODULE_ID
    }
}

fn app(route: &Arc<FakeRoute>, harness: &'static str) -> Arc<super::super::super::AppReader> {
    Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(Head {
                runner: runner_of(harness),
                harness,
            }))),
            Arc::new(AnyHarness(route.clone())),
        ),
    )))
}

fn request(harness: &str) -> Value {
    json!({"method": "session.request_context",
        "params": {"session": "ses_head", "harness": harness}})
}

/// Every file of each recorded set matches its `SHA256SUMS`, which lists
/// `files` of them.
#[test]
fn the_recorded_plan_views_keep_their_checksums() {
    for (folder, files) in [
        ("thalamus-plan-view-v1", 13),
        ("broca-plan-view-1112", 5),
        ("thalamus-plan-view-pi-v1", 3),
    ] {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(folder);
        let sums = std::fs::read_to_string(root.join("SHA256SUMS")).unwrap();
        assert_eq!(sums.lines().count(), files, "{folder}");
        for line in sums.lines() {
            let (expected, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(root.join(name)).unwrap();
            assert_eq!(
                format!("{:x}", Sha256::digest(bytes)),
                expected,
                "{folder}/{name}"
            );
        }
    }
}

/// Each recorded answer reaches the app in the apps' spelling with its text,
/// item ranges, schemas, tool order, estimates and pending notes unchanged.
/// The refusals keep their own codes, `no_plan` and `context_not_ready`; a
/// session whose runner route doesn't list the read is answered `unsupported`
/// without asking; and a plan too large for one reply is `too_large`, whether
/// the runner or this module finds it so.
#[tokio::test]
async fn the_request_context_samples_are_what_the_reader_serves() {
    let mut served = Served::new(
        "phone-reader-request-context-v2",
        app(&FakeRoute::new(), "opencode2"),
    );
    let thalamus = "thalamus-plan-view-v1";
    let broca = "broca-plan-view-1112";
    let mut corr = 1;
    for (name, folder, file, harness, app_code) in [
        (
            "01-opencode2-in-force",
            thalamus,
            "01-opencode2-in-force.reply.json",
            "opencode2",
            None,
        ),
        (
            "02-opencode2-pending",
            thalamus,
            "02-opencode2-pending.reply.json",
            "opencode2",
            None,
        ),
        (
            "03-opencode2-applied",
            thalamus,
            "03-opencode2-applied.reply.json",
            "opencode2",
            None,
        ),
        (
            "04-claude-code-in-force",
            thalamus,
            "04-claude-code-in-force.reply.json",
            "claude-code",
            None,
        ),
        (
            "05-no-plan",
            thalamus,
            "05-no-plan.reply.json",
            "opencode2",
            Some("no_plan"),
        ),
        (
            "06-awaiting-plan-applied",
            thalamus,
            "06-awaiting-plan-applied.reply.json",
            "opencode2",
            Some("context_not_ready"),
        ),
        ("08-broca-applied", broca, "applied.json", "broca", None),
        ("09-broca-pending", broca, "pending.json", "broca", None),
        (
            "10-broca-no-plan",
            broca,
            "no-plan.json",
            "broca",
            Some("no_plan"),
        ),
    ] {
        let route = FakeRoute::new();
        *route.describe.lock().unwrap() = Some(describe_with(&["plan_view"]));
        let body = recorded(folder, file);
        *route.plan_view.lock().unwrap() = Some(runner_reply(runner_of(harness), body.clone()));
        served.serve_with(app(&route, harness));
        let request = request(harness);
        served.send(corr, &request).await;
        let (_, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
        let answer = decoded(&reply);
        match app_code {
            Some(code) => assert_eq!(answer["code"], code, "{name}: {answer}"),
            None => {
                let result = &answer["result"];
                let view = &body["result"];
                assert_eq!(result["generation"], view["generation"], "{name}");
                assert_eq!(result["system"]["text"], view["system"]["text"], "{name}");
                assert_eq!(result["system"]["items"], view["system"]["items"], "{name}");
                assert_eq!(result["appliedAtMs"], view["applied_at_ms"], "{name}");
                assert_eq!(
                    result["newestStep"]["replyMessageId"], view["newest_step"]["reply_mid"],
                    "{name}"
                );
                assert_eq!(result["asPlanned"], true, "{name}");
                let names = |tools: &Value| -> Vec<Value> {
                    tools
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|tool| tool["name"].clone())
                        .collect()
                };
                assert_eq!(names(&result["tools"]), names(&view["tools"]), "{name}");
                for (tool, planned) in result["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(view["tools"].as_array().unwrap())
                {
                    assert_eq!(tool["inputSchema"], planned["input_schema"], "{name}");
                    assert_eq!(tool["provider"], planned["provider"], "{name}");
                    assert_eq!(tool["tokens"], planned["tokens"], "{name}");
                }
                assert_eq!(result["pending"], view["pending"], "{name}");
            }
        }
        served.keep(name, &request, reply);
        corr += 1;
    }
    // A session whose route's `role.describe` doesn't list the read. `v1`
    // recorded it as Pi's, before Pi served plan views, so the name stays.
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&[]));
    served.serve_with(app(&route, "pi"));
    let request = request("pi");
    served.send(corr, &request).await;
    let (_, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&reply)["code"], "unsupported");
    assert!(route
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|call| call["method"] != "session.plan_view"));
    served.keep("07-pi-unsupported", &request, reply);
    corr += 1;

    // A Pi session now that its runner serves the read, with Pi's own describe.
    let pi = "thalamus-plan-view-pi-v1";
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(recorded(pi, "role-describe.json")["result"].clone());
    *route.plan_view.lock().unwrap() = Some(runner_reply(
        THALAMUS_RUNNER_MODULE_ID,
        recorded(pi, "plan-view.reply.json"),
    ));
    served.serve_with(app(&route, "pi"));
    let request = self::request("pi");
    let reply = served.read(corr, &request).await;
    assert_eq!(decoded(&reply)["result"]["asPlanned"], true);
    served.keep("11-pi-in-force", &request, reply);
    corr += 1;

    // The runner refuses a plan above its 4 MiB frame. No runner has been
    // recorded refusing one, so the body is the contract's code with this
    // test's message.
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&["plan_view"]));
    *route.plan_view.lock().unwrap() = Some(runner_reply(
        THALAMUS_RUNNER_MODULE_ID,
        json!({"code": "too_large", "message": "the plan view is above the reply frame"}),
    ));
    served.serve_with(app(&route, "opencode2"));
    let request = self::request("opencode2");
    served.send(corr, &request).await;
    let (_, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&reply)["code"], "too_large");
    served.keep("12-too-large-runner", &request, reply);
    corr += 1;

    // A plan the runner can send but whose app reply would be above the app
    // reply limit: Pi's recorded view with one tool's description grown past
    // it. This module refuses it `too_large` rather than cut it.
    let mut large = recorded(pi, "plan-view.reply.json");
    large["result"]["tools"][0]["description"] =
        json!("x".repeat(occipital_app_reader::page::MAX_REPLY_BODY_BYTES));
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(recorded(pi, "role-describe.json")["result"].clone());
    *route.plan_view.lock().unwrap() = Some(runner_reply(THALAMUS_RUNNER_MODULE_ID, large));
    served.serve_with(app(&route, "pi"));
    let request = self::request("pi");
    served.send(corr, &request).await;
    let (_, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
    assert_eq!(
        decoded(&reply)["code"],
        "too_large",
        "{}",
        String::from_utf8_lossy(&reply)
    );
    served.keep("13-too-large-reply", &request, reply);
    served.check();
}

/// A Pi session once its runner declares the read (`thalamus-plan-view-pi-v1`,
/// recorded from a real Pi host): Pi's own describe passes the reader's check,
/// so the read is asked, and its view reaches the app with the tools in the
/// order Pi offers them to the model, which isn't the plan's order.
#[tokio::test]
async fn a_pi_plan_view_reaches_the_app_in_pi_s_tool_order() {
    let folder = "thalamus-plan-view-pi-v1";
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() =
        Some(recorded(folder, "role-describe.json")["result"].clone());
    let body = recorded(folder, "plan-view.reply.json");
    *route.plan_view.lock().unwrap() = Some(runner_reply(THALAMUS_RUNNER_MODULE_ID, body.clone()));
    let app = app(&route, "pi");
    let reply = app
        .read(
            super::super::super::REQUEST_CONTEXT,
            json!({"session": "ses_head", "harness": "pi"}),
        )
        .await
        .unwrap();
    let view = &body["result"];
    assert_eq!(reply["generation"], view["generation"], "{reply}");
    assert_eq!(reply["system"]["text"], view["system"]["text"], "{reply}");
    assert_eq!(reply["asPlanned"], true, "{reply}");
    let tools = |tools: &Value, schema: &str| -> Vec<Value> {
        tools
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| json!([tool["name"], tool["provider"], tool[schema]]))
            .collect()
    };
    assert_eq!(
        tools(&reply["tools"], "inputSchema"),
        tools(&view["tools"], "input_schema"),
        "{reply}"
    );
    assert!(route
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call["method"] == "session.plan_view"));
}

/// Antigravity once its chats take plan changes
/// (`thalamus-antigravity-plan-changes-v1`, recorded from the real
/// Antigravity 1.5.29 agent, copied unchanged with its checksums): its describe
/// passes the reader's check and declares the plan view and reply methods, and
/// each recorded view (before a change, with the change waiting, and after it
/// applies) reaches the app as served, its tools in the view's order.
#[tokio::test]
async fn an_antigravity_plan_view_reaches_the_app_before_and_after_a_change() {
    let folder = "thalamus-antigravity-plan-changes-v1";
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(folder);
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("91b27796957f"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let describe = recorded(folder, "role-describe.json");
    let checked = check_describe(&describe).unwrap();
    for group in ["plan_view", "reply_method", "session_change"] {
        assert!(checked.declares(group), "{group}");
    }
    assert!(!checked.declares("turn_end_word"));
    for (file, generation, tools, pending) in [
        ("session-plan-view.json", 0, ["gone", "echo"], false),
        ("session-plan-view-pending.json", 0, ["gone", "echo"], true),
        ("session-plan-view-applied.json", 1, ["echo", "gone"], false),
    ] {
        let view = recorded(folder, file);
        let route = FakeRoute::new();
        *route.describe.lock().unwrap() = Some(describe.clone());
        *route.plan_view.lock().unwrap() = Some(Ok(view.clone()));
        let reply = app(&route, "antigravity")
            .read(
                super::super::super::REQUEST_CONTEXT,
                json!({"session": "ses_head", "harness": "antigravity"}),
            )
            .await
            .unwrap();
        assert_eq!(reply["generation"], generation, "{file}: {reply}");
        assert_eq!(reply["system"]["text"], view["system"]["text"], "{file}");
        let names: Vec<&str> = reply["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, tools, "{file}");
        assert_eq!(reply.get("pending").is_some(), pending, "{file}: {reply}");
    }
}

/// Third-Party Harnesses' Antigravity update declares `turn_end_word` and its
/// applied plan names `sent`: Chat Views reads the describe, serves the plan,
/// and takes the word for closing lines from it.
#[tokio::test]
async fn an_antigravity_plan_names_its_turn_end_word() {
    let folder = "thalamus-antigravity-turn-end-word-v1";
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(folder);
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("d625db773f699852"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let describe = recorded(folder, "role-describe-antigravity.json");
    let checked = check_describe(&describe).unwrap();
    for group in ["plan_view", "turn_end_word"] {
        assert!(checked.declares(group), "{group}");
    }
    let view = recorded(folder, "plan-view-applied-antigravity.json");
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe.clone());
    *route.plan_view.lock().unwrap() = Some(Ok(view.clone()));
    let reply = app(&route, "antigravity")
        .read(
            super::super::super::REQUEST_CONTEXT,
            json!({"session": "ses_head", "harness": "antigravity"}),
        )
        .await
        .unwrap();
    assert_eq!(reply["generation"], view["generation"], "{reply}");

    let mut chat = resolved();
    chat.reference.session = "antigravity-turn-end".into();
    let source = BrocaSource::new(chat, route.clone());
    assert!(source.describe().await.is_some());
    let facts = source.read_plan_facts(None).await.unwrap();
    assert_eq!(facts.turn_end_word.as_deref(), Some("sent"));
}
