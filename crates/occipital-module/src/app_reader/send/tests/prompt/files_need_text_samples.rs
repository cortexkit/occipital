//! The sample set the apps pin for a message of files with no text,
//! `phone-uploads-files-need-text-v1`: each request served through the
//! reader's frame loop on a paired phone's route. Its README says what each
//! file shows.
//!
//! A runner that doesn't store a message of files alone refuses it with its
//! own code, `files_need_text`, both at once and when a held message is
//! checked again, so an app can tell it from a request it built wrong
//! (`invalid_request`). The pieces of each file are sent outside this set.

use super::samples::{file_part, phone_route, Recorder};
use super::*;
use crate::app_reader::{broca::tests::served_samples::Served, AppReader};

const SET: &str = "phone-uploads-files-need-text-v1";
const PHOTO: &[u8] = b"a photo sent with no words\n";
const SECOND: &[u8] = b"a second photo sent with no words\n";

#[tokio::test]
async fn the_files_need_text_samples_are_what_the_reader_serves() {
    let p = Prompt::new();
    *p.resolver.2.lock().unwrap() = Some(Arc::new(HeadSource(
        p.runner.clone(),
        tokio::sync::watch::channel(0).0,
    )));
    let app = Arc::new(
        AppReader::with_sender(p.resolver.clone(), p.sender.clone())
            .with_uploads(Some(p.uploads.clone())),
    );
    let mut r = Recorder {
        served: Served::new(SET, app).on_route(phone_route()),
        root: p.resolver.0.to_string_lossy().into_owned(),
        corr: 0,
    };

    // Nothing held yet, so the begin reply can't say whether a message of
    // files alone is stored: no `media_only`. The app sends the photo with no
    // words, and the runner, which stores no such message, refuses it at once.
    p.resolver.4.store(true, Ordering::SeqCst);
    let begun = r
        .keep(
            "01-begin-media_only-unknown",
            uploads::BEGIN,
            begin_params("photo.jpg", "image/jpeg", PHOTO),
        )
        .await;
    assert_eq!(begun["destination"], "prompt", "{begun}");
    assert!(begun.get("media_only").is_none(), "{begun}");
    let photo = begun["upload_id"].as_str().unwrap().to_owned();
    p.chunk(&photo, PHOTO).await;
    p.serve(uploads::FINISH, json!({"upload_id": photo}), None)
        .await;
    p.resolver.4.store(false, Ordering::SeqCst);
    let refused = r
        .keep(
            "02-send-no-text-refused",
            "session.enqueue_user_message",
            json!({"session": "s", "harness": "broca", "text": "",
                "clientMessageId": "5d2e9f10-7a3b-4c6d-8e9f-0a1b2c3d4e01",
                "parts": [file_part(&photo, "image/jpeg", "photo.jpg")]}),
        )
        .await;
    assert_eq!(refused["code"], FILES_NEED_TEXT, "{refused}");

    // The same while the runner can't say whether it takes files: held, then
    // given up with the same code once the runner answers, and never resent.
    let second = p.upload_named("second.jpg", "image/jpeg", SECOND).await;
    p.runner.describe_offline.store(true, Ordering::SeqCst);
    let held = r
        .keep(
            "03-send-no-text-held",
            "session.enqueue_user_message",
            json!({"session": "s", "harness": "broca", "text": "",
                "clientMessageId": "5d2e9f10-7a3b-4c6d-8e9f-0a1b2c3d4e02",
                "parts": [file_part(&second, "image/jpeg", "second.jpg")]}),
        )
        .await;
    assert_eq!(held["held"], true, "{held}");
    p.runner.describe_offline.store(false, Ordering::SeqCst);
    assert!(p.sender.resend_kept_now("s").await, "given up");
    assert!(!p.sender.resend_kept_now("s").await, "never resent");
    let listed = r
        .keep(
            "04-details-unsent",
            "session.details",
            json!({"session": "s", "harness": "broca"}),
        )
        .await;
    let entry = &listed["queuedSends"][0];
    assert_eq!(
        (&entry["state"], &entry["reason"]),
        (&json!("unsent"), &json!(FILES_NEED_TEXT)),
        "{listed}"
    );
    assert!(!p
        .runner
        .methods()
        .iter()
        .any(|m| m.starts_with("session.upload") || m == "session.send"));

    // The control: a request built wrong is still `invalid_request`.
    let malformed = r
        .keep(
            "05-send-malformed-control",
            "session.enqueue_user_message",
            json!({"session": "s", "harness": "broca", "text": "With a broken part",
                "clientMessageId": "5d2e9f10-7a3b-4c6d-8e9f-0a1b2c3d4e03",
                "parts": [{"type": "file", "mime": "image/jpeg"}]}),
        )
        .await;
    assert_eq!(malformed["code"], "invalid_request", "{malformed}");

    r.served.check();
}
