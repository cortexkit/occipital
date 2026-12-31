use super::*;
use crate::app_reader::{
    broca::tests::served_samples::Served, send_queue::EndedRun, AppReader, RETRY_UNSENT,
};

const SET: &str = "chat-retry-unsent-v2";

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
async fn refused_file_entries_match_the_original_chat_list() {
    let p = Prompt::new();
    let image = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../occipital-app-reader/test-vectors/chat-list-refused-files-v1/pixel.jpg"
    ));
    let upload = p.upload_named("pixel.jpg", "image/jpeg", image).await;
    let mut photo = with_files("photo", "Describe the picture.", &[&upload]);
    photo["parts"][0]["mime"] = json!("image/jpeg");
    photo["parts"][0]["filename"] = json!("pixel.jpg");
    let text = json!({"session":"s","text":"Just text.","clientMessageId":"plain"});
    for request in [photo, text] {
        let id = request["clientMessageId"].as_str().unwrap().to_owned();
        p.runner
            .scripted
            .lock()
            .unwrap()
            .push_back(Ok(json!({"state":"pending","submission_id":id})));
        p.sender.send_from(Some(PHONE), request).await.unwrap();
        let end = EndedRun {
            runner_code: "account_limit_exhausted".into(),
            retry_after_ms: Some(120000),
            cause: None,
            path: None,
            pool_reset: None,
        };
        assert!(p
            .sender
            .receipts
            .as_ref()
            .unwrap()
            .queue()
            .unsent("s", &id, "error", Some(&end), START + 100)
            .unwrap());
    }
    let app = Arc::new(AppReader::with_sender(p.resolver.clone(), p.sender.clone()));
    let mut entries = crate::app_reader::chat_list::waiting(&app, "s")
        .await
        .unwrap();
    let mut kept = Served::new("chat-list-refused-files-v1", app);
    kept.keep_file("pixel.jpg", image.to_vec());
    kept.keep_file(
        "refused.json",
        serde_json::to_vec_pretty(&json!({"entries":entries})).unwrap(),
    );
    kept.check();

    // A cut changes the caption, never the evidence that the file belongs to it.
    let entry = entries.iter_mut().find(|e| e.id == "photo").unwrap();
    let parts = entry.content["parts"].clone();
    entry
        .content
        .insert("text".into(), json!("x".repeat(5_000_000)));
    occipital_app_reader::chat_list::fit_waiting(std::slice::from_mut(entry));
    assert_eq!(entry.content["length"], 5000000);
    assert_eq!(entry.content["parts"], parts);
}

#[tokio::test(start_paused = true)]
async fn retry_caption_and_picture_after_restart() {
    let p = Prompt::new();
    let mut image = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut image)
        .encode(&[10, 20, 30], 1, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    let id = p.upload_named("pixel.jpg", "image/jpeg", &image).await;
    let mut original = with_files("photo", "Describe the picture.", &[&id]);
    original["parts"][0]["mime"] = json!("image/jpeg");
    original["parts"][0]["filename"] = json!("pixel.jpg");
    p.sender.send_from(Some(PHONE), original).await.unwrap();
    quota(&p.sender, "photo");
    let first = p.runner.last_send();
    let retry = json!({"session":"s","harness":"broca","previousClientMessageId":"photo","clientMessageId":"again"});
    *p.runner.model.lock().unwrap() = Some(json!({"provider":"sample","model":"green"}));
    let receipt = p
        .sender
        .retry_unsent(Some(OTHER_PHONE), retry.clone())
        .await
        .unwrap();
    assert_eq!(receipt["held"], true);
    // Reopen only the durable queue, with no client upload store or app files.
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("store.db");
    rusqlite::Connection::open(p._dir.path().join("store.db"))
        .unwrap()
        .execute("vacuum into ?1", [copy.to_str().unwrap()])
        .unwrap();
    let receipts = Receipts::open(crate::store::tests::shared(&copy)).unwrap();
    let sender = Arc::new(Sender::with_clock(
        Arc::new(UploadTargets(p.runner.clone())),
        Some(receipts),
        Arc::new(|| START + 5000),
    ));
    let duplicate = sender.retry_unsent(Some(PHONE), retry).await.unwrap();
    assert_eq!(duplicate["effectId"], receipt["effectId"]);
    assert_eq!(duplicate["duplicate"], true);
    assert!(sender.resend_kept_now("s").await);
    let sent = p.runner.last_send();
    assert_eq!(sent["client_message_id"], "again");
    assert_eq!(sent["prompt"], "Describe the picture.");
    assert_eq!(sent["content"], first["content"]);
    assert_eq!(
        p.runner
            .received(sent["content"][0]["upload_id"].as_str().unwrap()),
        image
    );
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
    let mut retry = json!({"session":"s","clientMessageId":"retry"});
    *p.runner.model.lock().unwrap() = Some(json!({"provider":"sample","model":"green"}));
    let mut runner = Served::new(
        "chat-retry-runner-v2",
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
    record.served = record
        .served
        .on_route(crate::app_reader::tests::desktop_binding());
    let mut changed = retry.clone();
    changed["parts"] = with_files("retry", "", &[&b, &a])["parts"].clone();
    assert_eq!(
        record.keep("01-reordered", RETRY_UNSENT, changed).await["code"],
        "invalid_request"
    );
    let absent = p.runner.uploads.lock().unwrap().remove("ru-2").unwrap();
    let answer = record.keep("02-missing", RETRY_UNSENT, retry.clone()).await;
    assert_eq!(answer["code"], "retry_incomplete", "{answer}");
    assert_eq!(
        p.runner
            .methods()
            .iter()
            .filter(|m| *m == "session.send")
            .count(),
        1
    );
    assert_eq!(
        p.sender
            .receipts
            .as_ref()
            .unwrap()
            .queue()
            .all("s")
            .unwrap()[0]["clientMessageId"],
        "first"
    );
    p.runner
        .uploads
        .lock()
        .unwrap()
        .insert("ru-2".into(), absent);
    *p.runner.input.lock().unwrap() = Some(json!({"attachments":"yes","modalities":["text"]}));
    assert_eq!(
        p.sender
            .retry_unsent(Some(OTHER_PHONE), retry.clone())
            .await
            .unwrap_err()
            .code,
        MEDIA_UNSUPPORTED
    );
    *p.runner.input.lock().unwrap() = None;
    let mut invalid = retry.clone();
    invalid["model"] = json!({"provider":"sample","model":""});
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
    assert_eq!(lost["content"], original["content"]);
    assert_eq!(lost["content"].as_array().unwrap().len(), 2);
    assert_eq!(
        p.runner
            .methods()
            .iter()
            .filter(|m| *m == "session.upload_begin")
            .count(),
        2
    );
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
