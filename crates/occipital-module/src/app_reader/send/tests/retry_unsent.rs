use super::*;

pub(super) fn retry(id: &str) -> Value {
    json!({"session":"s","harness":"broca","clientMessageId":id,
        "previousClientMessageId":"first","model":{"provider":"sample","model":"green","variant":"high","serviceTier":"fast"}})
}

pub(super) async fn refused() -> (Fixture, Value) {
    let f = granted_fixture(Kind::Head);
    for method in ["session.send_status", "run.status"] {
        let path = format!("tests/data/broca-refused-start-v1/old/empty.{method}.json");
        let reply = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        f.runner.captured.lock().unwrap().insert(method, reply);
    }
    let original = f.sender.send(message("first", "hello")).await.unwrap();
    eventually(|| {
        f.receipts
            .queue()
            .list("s")
            .unwrap()
            .is_some_and(|(rows, _)| rows[0]["runnerCode"] == "account_limit_exhausted")
    })
    .await;
    let description =
        RoleDescribe::default().with_capabilities(vec!["queue".into(), "selected_turn".into()]);
    let mut captured = f.runner.captured.lock().unwrap();
    captured.clear();
    captured.insert("role.describe", json!({"result":description}));
    captured.insert("session.head",json!({"result":{"incarnation":"example","history_version":0,"sender":{"modes":["idle_start"],"interrupt":false,"owner":false}}}));
    drop(captured);
    (f, original)
}

#[tokio::test(start_paused = true)]
async fn one_replacement_across_devices_and_a_lost_receipt() {
    let (f, original) = refused().await;
    let (a, b) = tokio::join!(
        f.sender.retry_unsent(Some("desktop"), retry("a")),
        f.sender.retry_unsent(Some("phone"), retry("b"))
    );
    let (id, receipt, other) = if a.is_ok() {
        ("a", a.unwrap(), b.unwrap_err())
    } else {
        ("b", b.unwrap(), a.unwrap_err())
    };
    assert_eq!(other.code, "retry_claimed");
    assert_eq!(receipt["held"], true);
    assert_eq!(receipt["duplicate"], false);
    let (rows, _) = f.receipts.queue().list("s").unwrap().unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["clientMessageId"], id);
    let held = f.receipts.queue().first_kept("s").unwrap().unwrap();
    assert!(
        SendRequest::parse(&held.params).is_err(),
        "an older reader must refuse the envelope"
    );
    let readback = f
        .sender
        .retry_unsent(Some("phone"), retry(id))
        .await
        .unwrap();
    assert_eq!(readback["duplicate"], true);
    assert_eq!(readback["effectId"], receipt["effectId"]);
    let mut changed = retry(id);
    changed["model"]["variant"] = json!("low");
    assert_eq!(
        f.sender.retry_unsent(None, changed).await.unwrap_err().code,
        "client_message_id_conflict"
    );
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Err(RunnerError::Unreachable("lost".into())));
    f.sender.resend_kept_now("s").await;
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Ok(json!({"state":"pending","submission_id":"held"})));
    f.sender.resend_kept_now("s").await;
    let writes = sends(&f.runner);
    assert_eq!(writes.len(), 3);
    assert_eq!(writes[1], writes[2]);
    assert_eq!(writes[1]["delivery"], "selected_turn");
    assert_eq!(writes[1]["replaces"]["send_id"], original["effectId"]);
    assert_eq!(writes[1]["send_id"], receipt["effectId"]);
    assert_eq!(writes[1]["client_message_id"], id);
    assert_eq!(writes[1]["model"]["variant"], "high");
    assert_eq!(writes[1]["service_tier"], "fast");
    assert!(writes[1]["model"].get("service_tier").is_none());
    assert!(writes[1].get("delivery_order").is_none());
}

#[tokio::test(start_paused = true)]
async fn same_clock_retries_dispatch_in_claim_order() {
    let (f, _) = refused().await;
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Ok(json!({"state":"pending","submission_id":"other"})));
    f.sender.send(message("second", "another")).await.unwrap();
    let end = crate::app_reader::send_queue::EndedRun {
        runner_code: "account_limit_exhausted".into(),
        retry_after_ms: None,
        cause: None,
        path: None,
        pool_reset: None,
    };
    assert!(f
        .receipts
        .queue()
        .unsent("s", "second", "error", Some(&end), START)
        .unwrap());
    let mut second = retry("a");
    second["previousClientMessageId"] = json!("second");
    for request in [retry("z"), second] {
        let receipt = f.sender.retry_unsent(None, request).await.unwrap();
        assert_eq!(receipt["held"], true);
    }
    for id in ["z", "a"] {
        let kept = f.receipts.queue().first_kept("s").unwrap().unwrap();
        assert_eq!(kept.client_message_id, id);
        assert_eq!(kept.kept_at, f.now.load(Ordering::SeqCst));
        f.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Ok(json!({"state":"pending","submission_id":id})));
        f.sender.resend_kept_now("s").await;
        assert_eq!(sends(&f.runner).last().unwrap()["client_message_id"], id);
    }
}

#[tokio::test(start_paused = true)]
async fn refused_before_runner_acceptance_keeps_the_original() {
    use crate::app_reader::broca::tests::served_samples::Served;
    use crate::app_reader::{chat_list, AppReader, UnwiredResolver};
    let f = granted_fixture(Kind::Head);
    f.runner.unreachable.store(true, Ordering::SeqCst);
    let held = f.sender.send(message("first", "hello")).await.unwrap();
    assert_eq!(held["held"], true);
    f.runner.unreachable.store(false, Ordering::SeqCst);
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(FakeRunner::refuse("pre_user_unavailable", None));
    assert!(f.sender.resend_kept_now("s").await);
    let app = Arc::new(AppReader::with_sender(
        Arc::new(UnwiredResolver),
        f.sender.clone(),
    ));
    let before = chat_list::waiting(&app, "s").await.unwrap();
    assert_eq!(before[0].content["reason"], "runner_refused");
    let description =
        RoleDescribe::default().with_capabilities(vec!["queue".into(), "selected_turn".into()]);
    f.runner
        .captured
        .lock()
        .unwrap()
        .insert("role.describe", json!({"result":description}));
    let mut params = retry("next");
    params.as_object_mut().unwrap().remove("model");
    let count = sends(&f.runner).len();
    let err = f
        .sender
        .retry_unsent(None, params.clone())
        .await
        .unwrap_err();
    assert_eq!(err.code, "retry_stale");
    assert_eq!(count, sends(&f.runner).len());
    assert_eq!(
        json!(before),
        json!(chat_list::waiting(&app, "s").await.unwrap())
    );
    let mut kept = Served::new("chat-retry-before-acceptance-v1", app);
    kept.keep_file("before.json",serde_json::to_vec_pretty(&json!({"entries":before,"params":params,"refusal":{"code":err.code,"message":err.message}})).unwrap());
    kept.check();
}

#[tokio::test(start_paused = true)]
async fn no_plain_send_after_a_refusal_or_downgrade() {
    for (code, state) in [
        ("replaced_send_unproven", "unknown"),
        ("selection_changed", "unsent"),
        ("send_id_reuse", "unknown"),
        ("downgrade", "unsent"),
    ] {
        let (f, _) = refused().await;
        let mut changed = retry("next");
        changed["text"] = json!("other");
        assert_eq!(
            f.sender.retry_unsent(None, changed).await.unwrap_err().code,
            "invalid_request"
        );
        f.sender.retry_unsent(None, retry("next")).await.unwrap();
        if code == "downgrade" {
            f.runner.captured.lock().unwrap().remove("role.describe");
        } else {
            f.runner
                .scripted
                .lock()
                .unwrap()
                .push_back(Err(RunnerError::Refused {
                    code: code.into(),
                    message: "no".into(),
                    detail: None,
                }));
        }
        f.sender.resend_kept_now("s").await;
        let (rows, _) = f.receipts.queue().list("s").unwrap().unwrap();
        assert_eq!(rows[0]["state"], state, "{code}: {rows}");
        assert_eq!(
            sends(&f.runner).len(),
            if code == "downgrade" { 1 } else { 2 }
        );
    }
}

/// Without a picked model the retry takes the chat's own, as the runner's head
/// names it. That names more than a selection: the effort the runner sends by
/// default, which no send may name as chosen, and later perhaps others.
#[tokio::test(start_paused = true)]
async fn a_retry_without_a_model_takes_the_chats_own() {
    let recorded = "tests/data/broca-persistent-reasoning-v1.2/chatgpt.session_head.json";
    let recorded: Value = serde_json::from_slice(&std::fs::read(recorded).unwrap()).unwrap();
    let recorded = recorded.get("result").unwrap_or(&recorded)["model"].clone();
    assert!(recorded["default_variant"].is_string(), "{recorded}");
    let own = json!({"provider": recorded["provider"], "model": recorded["model"]});
    let with = |name: &str, value: &str| {
        let mut model = own.clone();
        model[name] = json!(value);
        model
    };
    for (model, tier, sent, sent_tier) in [
        (own.clone(), None, own.clone(), None),
        (recorded.clone(), None, own.clone(), None),
        (recorded.clone(), Some("fast"), own.clone(), Some("fast")),
        (recorded.clone(), Some("standard"), own.clone(), None),
        (with("variant", "high"), None, with("variant", "high"), None),
        (with("added_later", "x"), None, own.clone(), None),
    ] {
        let (f, _) = refused().await;
        {
            let mut captured = f.runner.captured.lock().unwrap();
            let head = captured.get_mut("session.head").unwrap();
            head["result"]["model"] = model.clone();
            if let Some(tier) = tier {
                head["result"]["service_tier"] = json!(tier);
            }
        }
        let mut params = retry("next");
        params.as_object_mut().unwrap().remove("model");
        let receipt = f.sender.retry_unsent(None, params).await;
        assert_eq!(receipt.unwrap()["held"], true, "{model}");
        f.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Ok(json!({"state": "pending", "submission_id": "held"})));
        f.sender.resend_kept_now("s").await;
        let writes = sends(&f.runner);
        let write = writes.last().unwrap();
        assert_eq!(write["client_message_id"], "next", "{model}");
        assert_eq!(write["model"], sent, "{model}");
        assert_eq!(write["service_tier"].as_str(), sent_tier, "{model}");
    }
}
