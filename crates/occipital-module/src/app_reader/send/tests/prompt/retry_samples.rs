use super::*;
use crate::app_reader::{
    broca::tests::served_samples::Served, send_queue::EndedRun, AppReader, RETRY_UNSENT,
};

const SET: &str = "chat-retry-unsent-v1";

fn quota(sender: &Sender, id: &str) {
    let end = EndedRun {
        pool_reset: None,
        runner_code: "account_limit_exhausted".into(),
        retry_after_ms: Some(900000),
        cause: None,
        path: None,
    };
    assert!(sender
        .receipts
        .as_ref()
        .unwrap()
        .queue()
        .unsent("s", id, "error", Some(&end), START)
        .unwrap());
}

#[tokio::test(start_paused = true)]
async fn retry_unsent_samples() {
    let p = Prompt::with_fit(crate::app_reader::PromptFit {
        media_only: true,
        ..Default::default()
    });
    let app = Arc::new(AppReader::with_sender(p.resolver.clone(), p.sender.clone()));
    let mut record = samples::Recorder {
        served: Served::new(SET, app).on_route(samples::phone_route()),
        root: p._dir.path().to_str().unwrap().into(),
        corr: 0,
    };
    let upload = |bytes| p.upload("image/png", bytes);
    let a = upload(b"first").await;
    let b = upload(b"second").await;
    p.sender
        .send_from(Some(PHONE), with_files("first", "", &[&a, &b]))
        .await
        .unwrap();
    quota(&p.sender, "first");
    let a = upload(b"first").await;
    let b = upload(b"second").await;
    let mut retry = with_files("retry", "", &[&a, &b]);
    let mut runner = Served::new(
        "chat-retry-runner-v1",
        Arc::new(AppReader::with_sender(p.resolver.clone(), p.sender.clone())),
    );
    let frame = |params: Value| {
        let fields = params.as_object().unwrap();
        let selected = cortexkit_role_llm_runner::selected_turn::decode(fields, true).unwrap();
        assert_eq!(selected.is_some(), params["delivery"] == "selected_turn");
        if selected.is_some() {
            assert!(cortexkit_role_llm_runner::selected_turn::decode(fields, false).is_err());
        }
        serde_json::to_vec_pretty(&json!({"method":"session.send","params":params})).unwrap()
    };
    let original = p.runner.last_send();
    runner.keep_file("file-original.json", frame(original.clone()));
    retry["previousClientMessageId"] = json!("first");
    retry["harness"] = json!("broca");
    retry["model"] = json!({"provider":"sample","model":"green"});
    let mut changed = retry.clone();
    changed["parts"].as_array_mut().unwrap().reverse();
    assert_eq!(
        record.keep("01-reordered", RETRY_UNSENT, changed).await["code"],
        "client_message_id_conflict"
    );
    let mut missing = retry.clone();
    missing["parts"][1]["attachment_id"] = json!("f".repeat(32));
    let answer = record.keep("02-missing", RETRY_UNSENT, missing).await;
    assert_eq!(answer["code"], "upload_unknown", "{answer}");
    let mut invalid = retry.clone();
    invalid["model"]["model"] = json!("");
    assert_eq!(
        record.keep("03-invalid-model", RETRY_UNSENT, invalid).await["code"],
        "invalid_request"
    );
    let mut stale = retry.clone();
    stale["previousClientMessageId"] = json!("gone");
    assert_eq!(
        record.keep("04-stale", RETRY_UNSENT, stale).await["code"],
        "retry_stale"
    );
    let accepted = record
        .keep("05-file-only", RETRY_UNSENT, retry.clone())
        .await;
    assert_eq!(accepted["held"], true, "{accepted}");
    let mut second = retry.clone();
    second["clientMessageId"] = json!("other");
    assert_eq!(
        record.keep("06-claimed", RETRY_UNSENT, second).await["code"],
        "retry_claimed"
    );
    p.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Err(RunnerError::Unreachable("lost answer".into())));
    p.sender.resend_kept_now("s").await;
    let lost = p.runner.last_send();
    assert_eq!(lost["delivery"], "selected_turn");
    assert_ne!(lost["content"], original["content"]);
    runner.keep_file("file-retry.json", frame(lost.clone()));
    p.runner.uploads.lock().unwrap().clear();
    p.sender.resend_kept_now("s").await;
    assert_eq!(lost, p.runner.last_send());
    runner.keep_file("file-repeated.json", frame(p.runner.last_send()));
    let readback = record.keep("07-lost-receipt", RETRY_UNSENT, retry).await;
    assert_eq!(readback["duplicate"], true);
    assert_eq!(readback["effectId"], accepted["effectId"]);
    assert!(readback.get("held").is_none(), "{readback}");
    record.served = record
        .served
        .on_route(crate::app_reader::tests::desktop_binding());
    let (f, _) = super::super::retry_unsent::refused().await;
    record.served.serve_with(Arc::new(AppReader::with_sender(
        p.resolver.clone(),
        f.sender.clone(),
    )));
    let request = super::super::retry_unsent::retry("replacement");
    let accepted = record.keep("08-desktop", RETRY_UNSENT, request).await;
    assert_eq!(accepted["held"], true, "{accepted}");
    f.runner
        .scripted
        .lock()
        .unwrap()
        .push_back(Ok(json!({"state":"pending","submission_id":"held"})));
    f.sender.resend_kept_now("s").await;
    let sent = sends(&f.runner);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["replaces"]["send_id"], sent[0]["send_id"]);
    runner.keep_file("desktop-original.json", frame(sent[0].clone()));
    runner.keep_file("desktop-retry.json", frame(sent[1].clone()));
    runner.check();
    record.served.check();
}
