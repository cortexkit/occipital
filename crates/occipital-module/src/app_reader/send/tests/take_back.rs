//! The person takes messages back that wait (`send::take_back`).

use super::*;

/// The runner's queue holds the message and lets this module withdraw it.
async fn waiting(f: &Fixture, id: &str) -> Value {
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Ok(json!({"state": "pending", "submission_id": "sub-1"})));
    let receipt = f.sender.send(message(id, "hello")).await.unwrap();
    f.runner.sends.lock().unwrap().insert(
        receipt["effectId"].as_str().unwrap().into(),
        (json!({}), "pending".into()),
    );
    assert_eq!(listed(f).await, [id]);
    receipt
}

async fn listed(f: &Fixture) -> Vec<String> {
    let (list, _) = f.sender.queued("s").await.unwrap_or_default();
    let list = list.as_array().cloned().unwrap_or_default();
    let ids = list.iter().map(|entry| entry["clientMessageId"].as_str());
    ids.map(|id| id.unwrap().to_owned()).collect()
}

async fn take_back(f: &Fixture, ids: &[&str]) -> Value {
    f.sender
        .take_back(json!({"session": "s", "ids": ids}))
        .await
        .unwrap()
}

fn retracts(f: &Fixture) -> usize {
    let calls = f.runner.calls();
    calls
        .iter()
        .filter(|(method, _)| method == "session.retract")
        .count()
}

#[tokio::test(start_paused = true)]
async fn restored_send_cannot_be_confirmed_or_retracted() {
    let f = granted_fixture(Kind::Head);
    let receipt = waiting(&f, "m1").await;
    f.runner.captured.lock().unwrap().insert(
        SESSION_SEND_STATUS,
        json!({"code":"outcome_unknown","message":"the receipt is not available"}),
    );
    assert_eq!(
        take_back(&f, &["m1"]).await,
        json!({"gone":[],"stays":{"m1":"unknown"}})
    );
    assert_eq!(retracts(&f), 0);
    f.sender.nudge(receipt["effectId"].as_str().unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let (list, _) = f.sender.queued("s").await.unwrap();
            if list[0]["state"] == "unknown" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.receipts.followed(10).unwrap().is_empty());
}

/// The worker may have the message, though its answer was lost. Nobody is told
/// that it's gone.
#[tokio::test]
async fn a_message_whose_answer_was_lost_stays() {
    let f = granted_fixture(Kind::Worker);
    f.runner.lose_next_send_reply.store(true, Ordering::SeqCst);
    let lost = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(lost["ok"], false);
    let stays = json!({"gone": [], "stays": {"m1": "unknown"}});
    assert_eq!(take_back(&f, &["m1"]).await, stays);
    // The same send again is answered with the one the worker has.
    let again = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(again["ok"], true, "{again}");
}

/// The list is told of each message at once. A request that ends early, while
/// another of its messages still takes its time, leaves nothing untold.
#[tokio::test]
async fn each_message_taken_back_is_told_at_once() {
    let f = granted_fixture(Kind::Head);
    waiting(&f, "m1").await;
    let mut told = f.sender.queue_changes();
    let slow = f.sender.lock("s", "m2");
    let _held = slow.lock().await;
    // Cancel on the first write's notification, not after a guessed disk latency.
    // The second lock stays held, so the batch cannot finish before we hear it.
    tokio::select! {
        biased;
        reply = take_back(&f, &["m1", "m2"]) => panic!("batch finished with m2 locked: {reply}"),
        notice = told.recv() => assert_eq!(notice.unwrap(), "s"),
        _ = tokio::time::sleep(Duration::from_secs(30)) => panic!("no queue change while m2 is locked"),
    }
    assert!(listed(&f).await.is_empty());
}

#[tokio::test]
async fn a_waiting_message_is_withdrawn_at_its_runner() {
    let f = granted_fixture(Kind::Head);
    waiting(&f, "m1").await;
    let gone = json!({"gone": ["m1"], "stays": {}});
    assert_eq!(take_back(&f, &["m1"]).await, gone);
    assert_eq!(retracts(&f), 1);
    assert!(listed(&f).await.is_empty());
    // Pressed again after a lost answer.
    assert_eq!(take_back(&f, &["m1"]).await, gone);
    assert_eq!(retracts(&f), 1);
    // The same send, arriving late, isn't sent once more.
    let repeated = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(repeated["code"], "taken_back", "{repeated}");
    assert_eq!(repeated["ok"], false);
    assert!(listed(&f).await.is_empty());
}

/// Taken back before its send arrived here, on another device, for example.
#[tokio::test]
async fn a_message_taken_back_before_it_came_is_refused() {
    let f = granted_fixture(Kind::Head);
    let gone = json!({"gone": ["m1"], "stays": {}});
    assert_eq!(take_back(&f, &["m1"]).await, gone);
    let late = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(late["code"], "taken_back", "{late}");
    assert!(f.runner.written().is_empty());
}

/// The runner withdrew it and its answer got lost: the list says so once the
/// message's follower has asked, and never that it wasn't delivered.
#[tokio::test(start_paused = true)]
async fn a_lost_answer_is_unknown_until_the_follower_asks() {
    let mut f = granted_fixture(Kind::Head);
    let receipt = waiting(&f, "m1").await;
    let lost = RunnerError::Unreachable("route lost".into());
    *f.runner.retract_race.lock().unwrap() = Some((Err(lost), "retracted".into()));
    let unknown = json!({"gone": [], "stays": {"m1": "unknown"}});
    assert_eq!(take_back(&f, &["m1"]).await, unknown);
    // Also across a restart.
    f.restart();
    let _tasks = f.sender.start();
    f.sender.nudge(receipt["effectId"].as_str().unwrap());
    let begun = tokio::time::Instant::now();
    while !listed(&f).await.is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(120), "still listed");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let gone = json!({"gone": ["m1"], "stays": {}});
    assert_eq!(take_back(&f, &["m1"]).await, gone);
}

#[tokio::test]
async fn a_message_the_agent_has_stays() {
    let f = granted_fixture(Kind::Head);
    let receipt = waiting(&f, "m1").await;
    f.runner.set_state(&receipt["effectId"], "delivered");
    let late = json!({"gone": [], "stays": {"m1": "delivered"}});
    assert_eq!(take_back(&f, &["m1"]).await, late);
    assert_eq!(retracts(&f), 0);

    // It started between the runner's two answers.
    f.runner.set_state(&receipt["effectId"], "pending");
    *f.runner.retract_race.lock().unwrap() =
        Some((Ok(json!("already_started")), "delivered".into()));
    assert_eq!(take_back(&f, &["m1"]).await, late);
    f.runner.set_state(&receipt["effectId"], "pending");
    *f.runner.retract_race.lock().unwrap() = Some((Ok(json!("not_pending")), "delivered".into()));
    assert_eq!(take_back(&f, &["m1"]).await, late);

    // And one that was never on the list, since it began a turn at once.
    let g = granted_fixture(Kind::Head);
    g.runner.scripted.lock().unwrap().push_back(Ok(
        json!({"state": "active", "run_id": "r1", "delivered": {"as": "turn", "ref": "r1"}}),
    ));
    g.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(take_back(&g, &["m1"]).await, late);
}

#[tokio::test]
async fn a_runner_that_cant_or_doesnt_answer_keeps_the_message() {
    let f = granted_fixture(Kind::Head);
    waiting(&f, "m1").await;
    *f.runner.retract_race.lock().unwrap() = Some((
        FakeRunner::refuse("scope_owner_mismatch", None),
        "pending".into(),
    ));
    let stays = |why: &str| json!({"gone": [], "stays": {"m1": why}});
    assert_eq!(take_back(&f, &["m1"]).await, stays("unsupported"));
    f.runner.unreachable.store(true, Ordering::SeqCst);
    assert_eq!(take_back(&f, &["m1"]).await, stays("unavailable"));
    assert_eq!(listed(&f).await, ["m1"]);
}

/// A message the runner never got is gone at once, though the runner is away,
/// and isn't resent when it is back.
#[tokio::test]
async fn a_message_that_never_left_is_gone_without_its_runner() {
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "first")).await.unwrap();
    f.sender.send(message("m2", "second")).await.unwrap();
    let gone = json!({"gone": ["m1"], "stays": {}});
    assert_eq!(take_back(&f, &["m1"]).await, gone);
    assert_eq!(listed(&f).await, ["m2"]);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert!(f.sender.resend_kept_now("s").await);
    assert!(!f.sender.resend_kept_now("s").await, "nothing left");
    let written = f.runner.written();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["prompt"], "second");
}

/// A send whose answer was lost may be on its way: the runner is asked, and
/// one that doesn't know it yet isn't believed at once.
#[tokio::test(start_paused = true)]
async fn a_message_that_may_be_on_its_way_isnt_said_to_be_gone() {
    let f = granted_fixture(Kind::Head);
    f.runner.stalls.lock().unwrap().insert("session.send", 1);
    let kept = f.sender.send(message("m1", "hello")).await.unwrap();
    assert_eq!(kept["held"], true);
    let stays = json!({"gone": [], "stays": {"m1": "unavailable"}});
    assert_eq!(take_back(&f, &["m1"]).await, stays);
    tokio::time::advance(Duration::from_secs(61)).await;
    let gone = json!({"gone": ["m1"], "stays": {}});
    assert_eq!(take_back(&f, &["m1"]).await, gone);
    assert!(!f.sender.resend_kept_now("s").await, "nothing left");
    // The answer can get lost, too, and the app asks again.
    assert_eq!(take_back(&f, &["m1"]).await, gone);

    // After a restart nobody remembers whether it was sent, so the runner
    // decides.
    let mut f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    f.sender.send(message("m1", "hello")).await.unwrap();
    f.now.fetch_add(1, Ordering::SeqCst);
    f.restart();
    assert_eq!(take_back(&f, &["m1"]).await, stays);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    assert_eq!(take_back(&f, &["m1"]).await, gone);
}
