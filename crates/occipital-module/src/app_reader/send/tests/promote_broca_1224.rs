//! Model Runner's recorded answers about a waiting message that is moved into
//! the running turn (`broca-send-promote-v1`, from its real serving code). The
//! replies of `session.promote`, `session.send` and `session.send_status` are
//! copied unchanged into `tests/data/broca-send-promote-v1/`, with the lines of
//! its `SHA256SUMS` for them. A file is named
//! `<scenario>.<step>.<operation>.reply.json`.

use super::*;

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-send-promote-v1")
}

/// A recorded reply: `{"result": …}`, or the refusal's code and message.
fn sample(name: &str) -> Value {
    let file = data().join(format!("{name}.reply.json"));
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

#[test]
fn the_model_runner_promote_samples_keep_their_checksums() {
    let sums = std::fs::read_to_string(data().join("SHA256SUMS")).unwrap();
    let files = std::fs::read_dir(data()).unwrap().count();
    assert_eq!(sums.lines().count(), files - 1);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Answers `method` with a recorded reply from now on.
fn answers(f: &Fixture, method: &'static str, reply: Value) {
    f.runner.captured.lock().unwrap().insert(method, reply);
}

/// What the app gets for each answer to "Send now": an outcome as it came,
/// a refusal under the app's own code.
#[tokio::test]
async fn model_runners_answers_to_send_now_reach_the_app() {
    let f = granted_fixture(Kind::Head);
    let sent = f.sender.send(message("msg-1", "words")).await.unwrap();
    assert_eq!(sent["ok"], true, "{sent}");
    let describe = json!({"capabilities": ["send_status", "send_promote"]});
    answers(&f, "role.describe", json!({"result": describe}));
    let cases: [(&str, Result<Value, &str>); 13] = [
        ("next-step.2-promoted", Ok(json!({"outcome": "promoted"}))),
        ("next-turn.2-promoted", Ok(json!({"outcome": "promoted"}))),
        ("repeat.3-again", Ok(json!({"outcome": "promoted"}))),
        ("repeat.4-after-restart", Ok(json!({"outcome": "promoted"}))),
        (
            "repeat.5-after-delivery",
            Ok(json!({"outcome": "promoted"})),
        ),
        ("repeat.6-new-request", Ok(json!({"outcome": "delivered"}))),
        (
            "not-moved.2-no-turn",
            Ok(json!({"outcome": "not_promoted", "reason": "no_active_run"})),
        ),
        ("not-moved.3-unknown", Ok(json!({"outcome": "not_queued"}))),
        (
            "not-moved.4-withdrawn",
            Ok(json!({"outcome": "not_queued"})),
        ),
        ("not-moved.6-delivered", Ok(json!({"outcome": "delivered"}))),
        ("refused.5-another-caller", Err("enqueue_not_authorized")),
        (
            "refused.7-request-id-of-another-send",
            Err("client_request_id_conflict"),
        ),
        ("refused.8-moving", Err("session_moving")),
    ];
    for (name, expected) in cases {
        answers(
            &f,
            "session.promote",
            sample(&format!("{name}.session.promote")),
        );
        let press = json!({"session": "s", "clientMessageId": "msg-1",
            "clientRequestId": "press-1"});
        let got = f
            .sender
            .promote(press)
            .await
            .map_err(|refusal| refusal.code);
        assert_eq!(got, expected, "{name}");
    }
}

/// A promoted message stays on the waiting list until a step or, when the turn
/// ended first, a turn of its own has it. Then it's gone, never undelivered.
#[tokio::test]
async fn a_promoted_message_waits_until_a_step_or_a_turn_has_it() {
    for (scenario, delivered) in [
        ("next-step", "3-delivered"),
        ("next-turn", "4-delivered"),
        ("repeat", "6-new-request"),
    ] {
        let f = granted_fixture(Kind::Head);
        let status = |step: &str| sample(&format!("{scenario}.{step}.session.send_status"));
        let queued = sample(&format!("{scenario}.1-queued.session.send"));
        let queued = Ok(queued["result"].clone());
        f.runner.scripted.lock().unwrap().push_back(queued);
        let pending = match scenario {
            "repeat" => "3-again",
            _ => "2-promoted",
        };
        answers(&f, "session.send_status", status(pending));
        let sent = f.sender.send(message("held", "words")).await.unwrap();
        assert_eq!(sent["ok"], true, "{scenario}: {sent}");
        let listed = || f.receipts.queue().list("s", START).unwrap();
        let nudge = || assert!(f.sender.nudge(sent["effectId"].as_str().unwrap()));
        let asked = || {
            let calls = f.runner.calls();
            calls
                .iter()
                .filter(|(method, _)| method == "session.send_status")
                .count()
        };
        let before = asked();
        nudge();
        eventually(|| asked() > before).await;
        assert_eq!(listed().unwrap().0[0]["state"], "queued", "{scenario}");
        answers(&f, "session.send_status", status(delivered));
        nudge();
        eventually(|| listed().is_none()).await;
    }
}
