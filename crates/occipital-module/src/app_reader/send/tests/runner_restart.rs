//! Sends kept while the session's runner can't take them (`send::resend`):
//! kept in order, resent under their own send ids, never delivered twice, and
//! given up after the limit or on a final refusal.

use super::*;

/// The session's waiting list, as `(clientMessageId, state, held, reason)`.
async fn listed(f: &Fixture) -> Vec<(Value, Value, bool, Value)> {
    let (list, _) = f.sender.queued("s").await.unwrap_or_default();
    list.as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            (
                entry["clientMessageId"].clone(),
                entry["state"].clone(),
                entry.get("held").is_some(),
                entry.get("reason").cloned().unwrap_or(Value::Null),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_send_the_runner_cant_take_is_kept_and_resent_once() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    let kept = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!((&kept["ok"], &kept["held"]), (&json!(true), &json!(true)));
    assert!(f.runner.written().is_empty());
    assert_eq!(
        listed(&f).await,
        [(json!("m1"), json!("queued"), true, Value::Null)]
    );
    // Still down: the resend waits for a later try.
    assert!(!f.sender.resend_kept_now("s").await);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    let written = f.runner.written();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["send_id"], kept["effectId"]);
    // The runner holds it for the next turn; it is followed as any send.
    assert_eq!(
        listed(&f).await,
        [(json!("m1"), json!("queued"), false, Value::Null)]
    );
    assert!(!f.sender.resend_kept_now("s").await, "nothing left");
}

/// A runner that doesn't answer the app's send within `SEND_ANSWER_WAIT`, its
/// head or the send itself, is treated as one that can't be reached: the send
/// is kept and answered `held` then, not when the runner's own call deadline
/// runs out, and the resend delivers it once.
#[tokio::test(start_paused = true)]
async fn a_send_the_runner_is_slow_to_answer_is_held_at_the_wait() {
    for method in ["session.head", "session.send"] {
        let f = granted_fixture(Kind::Head);
        f.runner.stalls.lock().unwrap().insert(method, 1);
        let started = tokio::time::Instant::now();
        let kept = f.sender.send(message("m1", "hello")).await.unwrap();
        assert_eq!(
            started.elapsed(),
            crate::app_reader::send::SEND_ANSWER_WAIT,
            "{method}"
        );
        assert_eq!(
            (&kept["ok"], &kept["held"]),
            (&json!(true), &json!(true)),
            "{method}"
        );
        assert!(f.runner.written().is_empty(), "{method}");
        assert!(f.sender.resend_kept_now("s").await, "{method}");
        let written = f.runner.written();
        assert_eq!(written.len(), 1, "{method}");
        assert_eq!(written[0]["send_id"], kept["effectId"], "{method}");
    }
}

/// A runner that answers inside the wait is answered as before, with no hold.
#[tokio::test(start_paused = true)]
async fn a_send_answered_inside_the_wait_is_not_held() {
    let f = granted_fixture(Kind::Head);
    let receipt = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(receipt["ok"], true);
    assert!(receipt.get("held").is_none(), "{receipt}");
    assert_eq!(f.runner.written().len(), 1);
}

/// The runner took the send but its answer was lost: the resend, under the
/// same send id, gets that send back and writes nothing new.
#[tokio::test]
async fn a_send_whose_answer_was_lost_is_not_delivered_twice() {
    let f = granted_fixture(Kind::Head);
    f.runner.running.store(false, Ordering::SeqCst);
    f.runner.lose_next_send_reply.store(true, Ordering::SeqCst);
    let kept = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(kept["held"], true);
    assert_eq!(f.runner.written().len(), 1);
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(f.runner.written().len(), 1);
    assert_eq!(f.runner.written()[0]["send_id"], kept["effectId"]);
}

/// A send to a chat with kept sends waits behind them, even once the runner
/// is back, and they go out in the order the app sent them, also when all came
/// within the same millisecond.
#[tokio::test]
async fn later_sends_wait_behind_kept_ones_in_order() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("z", "first")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    let behind = f.sender.send(message("a", "second")).await.unwrap();
    assert_eq!(behind["held"], true);
    assert!(f.runner.written().is_empty());
    assert!(f.sender.resend_kept_now("s").await);
    assert!(f.sender.resend_kept_now("s").await);
    let sends = f.runner.calls();
    let texts: Vec<&Value> = sends
        .iter()
        .filter(|(method, _)| method == "session.send")
        .map(|(_, body)| &body["prompt"])
        .collect();
    assert_eq!(texts, [&json!("first"), &json!("second")]);
}

/// A steer kept during a restart goes out as the app asked: into the running
/// turn if one runs, else starting one.
#[tokio::test]
async fn a_kept_steer_is_resent_as_a_steer_that_may_start_a_turn() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    let mut steer = message("m1", "skip staging");
    steer["mode"] = json!("steer");
    f.sender.send(steer).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(
        f.runner.written()[0]["delivery"],
        json!(["steer", "idle_start"])
    );
}

#[tokio::test]
async fn a_kept_send_is_given_up_after_the_limit() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.now.fetch_add(
        crate::app_reader::send_retry::RESEND_LIMIT_MS - 1,
        Ordering::SeqCst,
    );
    assert!(!f.sender.resend_kept_now("s").await);
    f.now.fetch_add(1, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(
        listed(&f).await,
        [(
            json!("m1"),
            json!("unsent"),
            false,
            json!("runner_unavailable")
        )]
    );
    assert!(f.runner.written().is_empty());
}

/// The computer sleeps past the limit. Awake, it still sends the message, and
/// gives it up when the runner isn't there some seconds later either. One that
/// an earlier process kept, as in a store that was put back, isn't sent.
#[tokio::test(start_paused = true)]
async fn a_kept_send_goes_out_after_a_sleep() {
    const NIGHT: i64 = 8 * 60 * 60 * 1000;
    let mut f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.sender.send(message("m2", "again")).await.unwrap();
    f.now.fetch_add(NIGHT, Ordering::SeqCst);
    assert!(!f.sender.resend_kept_now("s").await);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(f.runner.written()[0]["prompt"], "hello");

    f.runner.unreachable.store(true, Ordering::SeqCst);
    assert!(!f.sender.resend_kept_now("s").await);
    tokio::time::advance(Duration::from_secs(31)).await;
    assert!(f.sender.resend_kept_now("s").await);
    let reasons: Vec<Value> = listed(&f).await.into_iter().map(|entry| entry.3).collect();
    // The runner has the first one now.
    assert_eq!(reasons, [Value::Null, json!("runner_unavailable")]);

    f.sender.send(message("m3", "later")).await.unwrap();
    f.now.fetch_add(NIGHT, Ordering::SeqCst);
    f.restart();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(f.runner.written().len(), 1);
}

/// The agent begins to move while a message waits for its runner. It goes on
/// waiting, and goes out when the move is broken off.
#[tokio::test]
async fn a_kept_send_waits_for_a_move() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    let moving = FakeRunner::refuse("session_moving", None);
    f.runner.scripted.lock().unwrap().push_back(moving);
    assert!(!f.sender.resend_kept_now("s").await);
    assert!(f.sender.resend_kept_now("s").await);
    let taken = (json!("m1"), json!("queued"), false, Value::Null);
    assert_eq!(listed(&f).await, [taken]);
}

/// The time of a kept message is up. Its entry says what the last try met: a move
/// that took too long, or the runner's own refusal with the wait it named.
#[tokio::test]
async fn a_kept_send_ends_with_what_held_it_up() {
    let limit = crate::app_reader::send_retry::RESEND_LIMIT_MS;
    let refused = || {
        Err(RunnerError::Refused {
            code: "catalog_withdrawn".into(),
            message: "For the person.".into(),
            detail: Some(json!({"retry_after_ms": 900_000, "cause": "model_list_refresh_failed"})),
        })
    };
    for (answer, reason, code, cause) in [
        (
            FakeRunner::refuse("session_moving", None),
            "session_moving",
            Value::Null,
            Value::Null,
        ),
        (
            refused(),
            "runner_refused",
            json!("catalog_withdrawn"),
            json!("model_list_refresh_failed"),
        ),
    ] {
        let f = granted_fixture(Kind::Head);
        f.runner.unreachable.store(true, Ordering::SeqCst);
        f.sender.send(message("m1", "hello")).await.unwrap();
        f.now.fetch_add(limit - 1_000, Ordering::SeqCst);
        f.runner.unreachable.store(false, Ordering::SeqCst);
        f.runner.scripted.lock().unwrap().push_back(answer);
        assert!(!f.sender.resend_kept_now("s").await, "{reason}");
        f.now.fetch_add(1_000, Ordering::SeqCst);
        // Nothing tells that the runner has it.
        f.runner.unreachable.store(true, Ordering::SeqCst);
        assert!(f.sender.resend_kept_now("s").await, "{reason}");
        let (list, _) = f.sender.queued("s").await.unwrap();
        let entry = &list[0];
        assert_eq!(entry["state"], "unsent");
        assert_eq!(entry["reason"], reason, "{entry}");
        assert_eq!(entry["runnerCode"], code, "{entry}");
        assert_eq!(entry["cause"], cause, "{entry}");
        if code != Value::Null {
            assert_eq!(entry["retryAfterMs"], 899_000, "{entry}");
        }
    }
}

/// The person sends an undelivered message again, as a new one. The old one goes
/// from every list, also when the app doesn't take it back. Another one stays.
#[tokio::test]
async fn a_message_sent_again_replaces_the_undelivered_one() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    for (id, words) in [("m1", "hello"), ("m2", "something else")] {
        f.sender.send(message(id, words)).await.unwrap();
    }
    f.now.fetch_add(
        crate::app_reader::send_retry::RESEND_LIMIT_MS,
        Ordering::SeqCst,
    );
    assert!(f.sender.resend_kept_now("s").await);
    assert!(f.sender.resend_kept_now("s").await);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    f.sender.send(message("m3", "hello")).await.unwrap();
    let left: Vec<(Value, Value)> = listed(&f)
        .await
        .into_iter()
        .map(|(id, state, _, _)| (id, state))
        .collect();
    assert_eq!(
        left,
        [
            (json!("m2"), json!("unsent")),
            (json!("m3"), json!("queued"))
        ]
    );
}

/// A message that comes while the one before it is still handed over waits for
/// it, and never reaches the agent first.
#[tokio::test(start_paused = true)]
async fn a_second_message_doesnt_overtake_the_first() {
    let f = granted_fixture(Kind::Head);
    f.runner.stalls.lock().unwrap().insert("session.head", 1);
    let (first, second) = tokio::join!(
        f.sender.send(message("m1", "first")),
        f.sender.send(message("m2", "second"))
    );
    assert_eq!(
        (&first.unwrap()["held"], &second.unwrap()["held"]),
        (&json!(true), &json!(true))
    );
    assert!(f.sender.resend_kept_now("s").await);
    assert!(f.sender.resend_kept_now("s").await);
    let calls = f.runner.calls();
    let sends = calls.iter().filter(|(method, _)| method == "session.send");
    let prompts: Vec<&Value> = sends.map(|(_, send)| &send["prompt"]).collect();
    assert_eq!(prompts, [&json!("first"), &json!("second")]);
}

/// A refusal the runner says can't pass later ends the send at once, listed
/// unsent with its code; one it says may pass is tried again.
#[tokio::test]
async fn a_final_refusal_on_resend_ends_the_send() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(FakeRunner::refuse("transient", None));
    assert!(!f.sender.resend_kept_now("s").await);
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(FakeRunner::refuse("pre_user_unavailable", None));
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(
        listed(&f).await,
        [(json!("m1"), json!("unsent"), false, json!("runner_refused"))]
    );
}

/// The chat's folder is gone: the app gets the cause and the folder, and a kept
/// send that ends on it is listed with the same code and cause.
#[tokio::test]
async fn a_missing_folder_is_named() {
    let gone = || {
        let detail = json!({"field": "scope", "problem": "workdir_missing",
            "path": "/work/meadow"});
        Err(RunnerError::Refused {
            code: "invalid_params".into(),
            message: "the chat's folder is gone".into(),
            detail: Some(detail),
        })
    };
    let f = granted_fixture(Kind::Head);
    f.runner.scripted.lock().unwrap().push_back(gone());
    let refusal = f.sender.send(message("m1", "hello")).await.unwrap_err();
    assert_eq!(refusal.code, "runner_refused");
    assert_eq!(
        refusal.detail,
        Some(json!({"class": "final", "runnerCode": "invalid_params",
            "cause": "workdir_missing", "path": "/work/meadow"}))
    );

    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m2", "hello")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    f.runner.scripted.lock().unwrap().push_back(gone());
    assert!(f.sender.resend_kept_now("s").await);
    let (entries, _) = f.sender.queued("s").await.unwrap();
    assert_eq!(entries[0]["clientMessageId"], "m2");
    assert_eq!(entries[0]["state"], "unsent");
    assert_eq!(entries[0]["reason"], "runner_refused");
    assert_eq!(entries[0]["runnerCode"], "invalid_params");
    assert_eq!(entries[0]["cause"], "workdir_missing");
}

/// "Send now" on a kept send is answered `not_queued`, without the runner.
#[tokio::test]
async fn send_now_on_a_kept_send_is_not_queued() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    let calls = f.runner.calls().len();
    let answer = f
        .sender
        .promote(json!({"session": "s", "clientMessageId": "m1", "clientRequestId": "p1"}))
        .await
        .unwrap();
    assert_eq!(answer, json!({"outcome": "not_queued"}));
    assert_eq!(f.runner.calls().len(), calls);
}

/// A restart of this module keeps the kept sends, and the started sender
/// resends them on its own.
#[tokio::test]
async fn kept_sends_survive_a_restart_and_resend_themselves() {
    let mut f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.restart();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    let _background = f.sender.start();
    eventually(|| f.runner.written().len() == 1).await;
}

/// Nobody could say yet that the chat is a worker's when its message was kept.
/// The run it was written into may have ended since, so it joins no other one,
/// and the messages behind it go on.
#[tokio::test]
async fn a_kept_message_never_joins_a_workers_later_run() {
    let f = granted_fixture(Kind::Worker);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert!(f.runner.written().is_empty());
    assert_eq!(
        listed(&f).await,
        [(json!("m1"), json!("unsent"), false, json!("not_sent"))]
    );
    assert!(!f.sender.resend_kept_now("s").await, "nothing left");
}

/// A worker's steer is not kept: it may only join the run it was sent into,
/// which a restart ends, so it is answered `not_sent` as before.
#[tokio::test]
async fn a_worker_steer_is_not_kept() {
    let f = granted_fixture(Kind::Worker);
    f.runner.lose_next_send_reply.store(true, Ordering::SeqCst);
    let reply = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(reply["code"], "not_sent");
    assert!(listed(&f).await.is_empty());
}

/// The chat isn't back from the backup yet: the app hears what it waits for, and
/// may send the same message again. With no owner on this computer it may not.
#[tokio::test]
async fn a_chat_that_comes_back_from_the_backup_takes_the_message_later() {
    let refused = |detail: Value| {
        Err(RunnerError::Refused {
            code: "session_restoring".into(),
            message: "For the person.".into(),
            detail: Some(detail),
        })
    };
    let f = granted_fixture(Kind::Head);
    for (detail, told) in [
        (
            json!({"retry_after_ms": 5_000, "reason": "needs_folder", "folder": "/work/meadow"}),
            json!({"class": "transient", "runnerCode": "session_restoring",
                "cause": "needs_folder", "path": "/work/meadow", "retryAfterMs": 5_000}),
        ),
        (
            json!({"retry_after_ms": 5_000}),
            json!({"class": "transient", "runnerCode": "session_restoring",
                "retryAfterMs": 5_000}),
        ),
        (
            json!({"reason": "needs_owner"}),
            json!({"class": "final", "runnerCode": "session_restoring",
                "cause": "needs_owner"}),
        ),
    ] {
        f.runner.scripted.lock().unwrap().push_back(refused(detail));
        let refusal = f.sender.send(message("m1", "hello")).await.unwrap_err();
        assert_eq!(refusal.code, "runner_refused");
        assert_eq!(refusal.detail, Some(told));
    }
}

#[tokio::test(start_paused = true)]
async fn restored_send_is_terminal_unknown() {
    let error = || FakeRunner::refuse("outcome_unknown", None);
    assert_eq!(head_fate(error().as_ref()), Fate::Unconfirmed);
    for past in [true, false] {
        assert_eq!(steer_fate(error(), past), Fate::Unconfirmed);
    }
    let f = granted_fixture(Kind::Head);
    f.runner.scripted.lock().unwrap().push_back(error());
    let direct = f.sender.send(message("direct", "words")).await.unwrap_err();
    assert_eq!(direct.code, "runner_refused");
    assert_eq!(
        direct.detail.unwrap(),
        json!({"runnerCode":"outcome_unknown","class":"final"})
    );
    for stage in ["send", "expired", "sleeping"] {
        let f = granted_fixture(Kind::Head);
        f.runner.unreachable.store(true, Ordering::SeqCst);
        assert_eq!(
            f.sender.send(message("held", "words")).await.unwrap()["held"],
            true
        );
        f.runner.unreachable.store(false, Ordering::SeqCst);
        if stage == "expired" {
            f.now.fetch_add(
                crate::app_reader::send_retry::RESEND_LIMIT_MS,
                Ordering::SeqCst,
            );
        }
        if stage == "sleeping" {
            f.sender
                .note_unanswered(&SendRequest::parse(&message("held", "words")).unwrap());
            *f.runner.sleep.lock().unwrap() = Ok(Some(crate::app_reader::sleep::Sleep {
                asleep: true,
                since_ms: Some(START + 10),
            }));
        }
        f.runner.captured.lock().unwrap().insert(
            SESSION_SEND_STATUS,
            json!({"code":"outcome_unknown","message":"the receipt is not available"}),
        );
        f.runner.scripted.lock().unwrap().push_back(error());
        assert!(f.sender.resend_kept_now("s").await, "{stage}");
        let (list, _) = f.sender.queued("s").await.unwrap();
        assert_eq!(list[0]["state"], "unknown", "{stage}: {list}");
        assert!(f.receipts.followed(10).unwrap().is_empty());
        assert_eq!(
            f.runner
                .calls()
                .iter()
                .filter(|(method, _)| method == "session.send")
                .count(),
            usize::from(stage == "send")
        );
    }
}

/// The runner took the message, its answer was lost, and then it went away for good.
/// Nobody can say whether the agent got it, so the person decides about sending it
/// again. The same after a restart of this module, which forgot how far it had come.
#[tokio::test]
async fn a_kept_send_that_may_have_arrived_is_unknown() {
    for restarted in [false, true] {
        let mut f = granted_fixture(Kind::Head);
        f.runner
            .lose_next_send_reply
            .store(!restarted, Ordering::SeqCst);
        f.runner.unreachable.store(restarted, Ordering::SeqCst);
        f.sender.send(message("m1", "hello")).await.unwrap();
        f.runner.unreachable.store(true, Ordering::SeqCst);
        f.now.fetch_add(
            crate::app_reader::send_retry::RESEND_LIMIT_MS,
            Ordering::SeqCst,
        );
        if restarted {
            f.restart();
        }
        assert!(f.sender.resend_kept_now("s").await);
        let (list, _) = f.sender.queued("s").await.unwrap();
        assert_eq!(list[0]["state"], "unknown", "{restarted}: {list}");
    }
}

/// The person puts the agent to sleep while a message of theirs still waits for the
/// runner. The message starts no turn then, however long that is, says why it
/// waits, and goes out when the agent wakes.
#[tokio::test]
async fn a_kept_send_waits_until_its_sleeping_agent_wakes() {
    use crate::app_reader::sleep::Sleep;
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.sender.send(message("m2", "and this")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    *f.runner.sleep.lock().unwrap() = Ok(Some(Sleep {
        asleep: true,
        since_ms: Some(START + 1_000),
    }));
    for hour in 1..4 {
        f.now.store(START + hour * 3_600_000, Ordering::SeqCst);
        assert!(!f.sender.resend_kept_now("s").await);
        let (list, _) = f.sender.queued("s").await.unwrap();
        for entry in list.as_array().unwrap() {
            assert_eq!(entry["state"], "queued", "{entry}");
            let wait = json!({"party": "person", "reason": "agent_asleep",
                "sinceMs": START + 1_000});
            assert_eq!(entry["awaits"], wait);
        }
    }
    assert!(f.runner.written().is_empty());
    *f.runner.sleep.lock().unwrap() = Ok(Some(Sleep {
        asleep: false,
        since_ms: None,
    }));
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(f.runner.written().len(), 1);
    let (list, _) = f.sender.queued("s").await.unwrap();
    let still_waits = |entry: &Value| entry["awaits"]["reason"] == "agent_asleep";
    assert!(!list.as_array().unwrap().iter().any(still_waits), "{list}");
}

/// A message sent to an agent that sleeps already is meant to wake it, so it is
/// only the runner that this one waits for.
#[tokio::test]
async fn a_send_to_a_sleeping_agent_goes_out() {
    let f = granted_fixture(Kind::Head);
    *f.runner.sleep.lock().unwrap() = Ok(Some(crate::app_reader::sleep::Sleep {
        asleep: true,
        since_ms: Some(START - 1),
    }));
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert_eq!(f.runner.written().len(), 1);
}

/// While nobody can say whether the agent sleeps, a kept message waits a little and
/// then goes out all the same.
#[tokio::test(start_paused = true)]
async fn a_kept_send_waits_only_shortly_for_an_unknown_sleep() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    *f.runner.sleep.lock().unwrap() = Err(());
    assert!(!f.sender.resend_kept_now("s").await);
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(!f.sender.resend_kept_now("s").await);
    assert!(f.runner.written().is_empty());
    // The resender of its own accord, or this call: whichever comes first.
    tokio::time::advance(Duration::from_secs(1)).await;
    f.sender.resend_kept_now("s").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(f.runner.written().len(), 1);
}

/// The person's message wakes a sleeping agent: whoever keeps the Sleep hears when it
/// was written, once, however often the app repeats it. A failed call is repeated with
/// the same time, and so is one that a restart cut off.
#[tokio::test(start_paused = true)]
async fn whoever_keeps_the_sleep_hears_that_the_person_wrote() {
    let mut f = granted_fixture(Kind::Head);
    f.runner.deaf.store(3, Ordering::SeqCst);
    let mut aged = message("m1", "hello");
    aged["ageMs"] = json!(5_000);
    f.sender.send(aged.clone()).await.unwrap();
    aged["ageMs"] = json!(9_000);
    let again = f.sender.send(aged.clone()).await.unwrap();
    assert_eq!(again["duplicate"], true);
    f.now.fetch_add(60_000, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(*f.runner.wrote.lock().unwrap(), [START - 5_000]);

    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.runner.deaf.store(1, Ordering::SeqCst);
    f.sender.send(message("m2", "and this")).await.unwrap();
    tokio::task::yield_now().await;
    f.runner.wrote.lock().unwrap().clear();
    f.now.fetch_add(1, Ordering::SeqCst);
    f.restart();
    f.runner.unreachable.store(false, Ordering::SeqCst);
    f.sender.resend_kept_now("s").await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(*f.runner.wrote.lock().unwrap(), [START + 60_000]);

    aged["ageMs"] = json!(-1);
    assert_eq!(
        f.sender.send(aged).await.unwrap_err().code,
        "invalid_request"
    );
}

/// A message out of an app's outbox, written before the person put the agent to
/// sleep, doesn't wake it: it waits, and goes out when the agent wakes. One written
/// afterwards goes out at once.
#[tokio::test]
async fn a_message_from_before_the_sleep_waits_for_the_agent() {
    use crate::app_reader::sleep::Sleep;
    for (age, waits) in [(3_600_000, true), (60_000, false)] {
        let f = granted_fixture(Kind::Head);
        *f.runner.sleep.lock().unwrap() = Ok(Some(Sleep {
            asleep: true,
            since_ms: Some(START - 1_800_000),
        }));
        let mut aged = message("m1", "hello");
        aged["ageMs"] = json!(age);
        let receipt = f.sender.send(aged).await.unwrap();
        assert_eq!(receipt["ok"], true);
        assert_eq!(receipt["held"] == true, waits, "{age}: {receipt}");
        assert_eq!(f.runner.written().is_empty(), waits, "{age}");
        if !waits {
            continue;
        }
        assert!(!f.sender.resend_kept_now("s").await);
        let (list, _) = f.sender.queued("s").await.unwrap();
        assert_eq!(list[0]["awaits"]["reason"], "agent_asleep", "{list}");
        *f.runner.sleep.lock().unwrap() = Ok(Some(Sleep {
            asleep: false,
            since_ms: None,
        }));
        assert!(f.sender.resend_kept_now("s").await);
        assert_eq!(f.runner.written().len(), 1);
    }
}

/// What a message waited for decides after a restart, however long the computer was
/// off: one that waited for its sleeping agent goes on waiting. One whose time was up
/// is over, although the agent sleeps now. It can come from a store that was brought
/// back from a backup, and the person sent it long ago.
#[tokio::test]
async fn after_a_restart_only_a_held_message_goes_on_waiting() {
    use crate::app_reader::sleep::Sleep;
    for was_held in [true, false] {
        let mut f = granted_fixture(Kind::Head);
        f.runner.unreachable.store(true, Ordering::SeqCst);
        f.sender.send(message("m1", "hello")).await.unwrap();
        let asleep = Ok(Some(Sleep {
            asleep: true,
            since_ms: Some(START + 1_000),
        }));
        if was_held {
            *f.runner.sleep.lock().unwrap() = asleep;
        }
        f.now.fetch_add(2_000, Ordering::SeqCst);
        assert!(!f.sender.resend_kept_now("s").await);
        *f.runner.sleep.lock().unwrap() = asleep;
        f.now.fetch_add(3 * 24 * 60 * 60 * 1000, Ordering::SeqCst);
        f.runner.unreachable.store(false, Ordering::SeqCst);
        f.restart();
        assert_eq!(f.sender.resend_kept_now("s").await, !was_held);
        let (list, _) = f.sender.queued("s").await.unwrap();
        let state = if was_held { "queued" } else { "unsent" };
        assert_eq!(list[0]["state"], state, "{list}");
        assert!(f.runner.written().is_empty());
        if !was_held {
            continue;
        }
        // The agent wakes while the runner is away: from here on the ten minutes run.
        *f.runner.sleep.lock().unwrap() = Ok(None);
        f.runner.unreachable.store(true, Ordering::SeqCst);
        assert!(!f.sender.resend_kept_now("s").await);
        let limit = crate::app_reader::send_retry::RESEND_LIMIT_MS;
        f.now.fetch_add(limit - 1, Ordering::SeqCst);
        assert!(!f.sender.resend_kept_now("s").await);
        f.now.fetch_add(1, Ordering::SeqCst);
        assert!(f.sender.resend_kept_now("s").await);
    }
}

/// While nobody can be told that the person wrote, each new message doesn't add a call
/// of its own: the newest one's time is told once somebody hears it.
#[tokio::test(start_paused = true)]
async fn a_chats_messages_are_announced_together() {
    let f = granted_fixture(Kind::Head);
    f.runner.deaf.store(5, Ordering::SeqCst);
    for (at, id) in ["m1", "m2", "m3"].into_iter().enumerate() {
        f.sender.send(message(id, id)).await.unwrap();
        tokio::task::yield_now().await;
        if at < 2 {
            f.now.fetch_add(1_000, Ordering::SeqCst);
        }
    }
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(*f.runner.wrote.lock().unwrap(), [START + 2_000]);
}
