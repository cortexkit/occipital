//! The sample set the apps pin for prompt files when the runner is slow or
//! nothing is known yet, `phone-uploads-held-v1`: each request served through
//! the reader's frame loop on a paired phone's route. Its README says what each
//! file shows.
//!
//! `upload.begin` decides from what is already held about the session, and
//! not knowing isn't a no: the file stays headed for the prompt. A send whose
//! runner can't say whether it takes files is held and sent again. If the
//! runner then refuses, the send is listed unsent with the refusal's code and
//! never sent again; the person retries by placing the files and sending their
//! paths. The pieces of each file are sent outside this set.

use super::samples::{file_part, phone_route, Recorder, PROJECT};
use super::*;
use crate::app_reader::{broca::tests::served_samples::Served, AppReader};

const SET: &str = "phone-uploads-held-v2";
const PHOTO: &[u8] = b"a photo, as a phone would send its bytes\n";
const NOTES: &[u8] = b"notes from the meeting\n";
const SECOND: &[u8] = b"a second photo\n";
const THIRD: &[u8] = b"a third photo\n";
const RECORDING: &[u8] = b"a screen recording\n";

#[tokio::test]
async fn the_held_upload_samples_are_what_the_reader_serves() {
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
    let details = json!({"session": "s", "harness": "broca"});

    // Nothing held yet: the photo stays headed for the prompt, with none of the
    // model's facts. Held facts that refuse a type still send it to the folder.
    p.resolver.4.store(true, Ordering::SeqCst);
    let begun = r
        .keep(
            "01-begin-nothing-held",
            uploads::BEGIN,
            begin_params("photo.jpg", "image/jpeg", PHOTO),
        )
        .await;
    assert_eq!(begun["destination"], "prompt", "{begun}");
    assert!(begun.get("max_image_bytes").is_none(), "{begun}");
    let photo = begun["upload_id"].as_str().unwrap().to_owned();
    p.chunk(&photo, PHOTO).await;
    r.keep("02-finish", uploads::FINISH, json!({"upload_id": photo}))
        .await;
    p.resolver.4.store(false, Ordering::SeqCst);
    let folder = r
        .keep(
            "03-begin-type-refused",
            uploads::BEGIN,
            begin_params("recording.mov", "video/quicktime", RECORDING),
        )
        .await;
    assert_eq!(folder["destination"], "folder", "{folder}");

    // The runner can't say now whether it takes files: the send is held.
    p.runner.describe_offline.store(true, Ordering::SeqCst);
    let send = json!({"session": "s", "harness": "broca", "text": "What is this?",
        "clientMessageId": "3c4f1a2e-6b7d-4e8f-9a0b-1c2d3e4f5a01",
        "parts": [file_part(&photo, "image/jpeg", "photo.jpg")]});
    let held = r
        .keep("04-send-held", "session.enqueue_user_message", send.clone())
        .await;
    assert_eq!(held["held"], true, "{held}");
    let listed = r
        .keep("05-details-held", "session.details", details.clone())
        .await;
    assert_eq!(
        listed["queuedSends"][0]["held"]["sinceMs"], START,
        "{listed}"
    );

    // The runner answers: the kept send goes out once, and the app's own
    // repeat is answered from it.
    p.runner.describe_offline.store(false, Ordering::SeqCst);
    assert!(p.sender.resend_kept_now("s").await);
    let repeat = r
        .keep("06-send-repeat", "session.enqueue_user_message", send)
        .await;
    assert_eq!(repeat["duplicate"], true, "{repeat}");
    let sends = |p: &Prompt| {
        p.runner
            .methods()
            .iter()
            .filter(|method| *method == "session.send")
            .count()
    };
    assert_eq!(sends(&p), 1);

    // A photo and a text file, the notes begun with nothing held, held again;
    // the runner then answers that it takes no files.
    p.resolver.4.store(true, Ordering::SeqCst);
    let begun = r
        .keep(
            "07-begin-notes-nothing-held",
            uploads::BEGIN,
            begin_params("notes.txt", "text/plain", NOTES),
        )
        .await;
    assert_eq!(begun["destination"], "prompt", "{begun}");
    let notes = begun["upload_id"].as_str().unwrap().to_owned();
    p.chunk(&notes, NOTES).await;
    p.serve(uploads::FINISH, json!({"upload_id": notes}), None)
        .await;
    p.resolver.4.store(false, Ordering::SeqCst);
    let second = p.upload_named("second.jpg", "image/jpeg", SECOND).await;
    p.runner.describe_offline.store(true, Ordering::SeqCst);
    let held = r
        .keep(
            "08-send-mixed-held",
            "session.enqueue_user_message",
            json!({"session": "s", "harness": "broca", "text": "The notes and the photo",
                "clientMessageId": "3c4f1a2e-6b7d-4e8f-9a0b-1c2d3e4f5a02",
                "parts": [file_part(&notes, "text/plain", "notes.txt"),
                    file_part(&second, "image/jpeg", "second.jpg")]}),
        )
        .await;
    assert_eq!(held["held"], true, "{held}");
    p.runner.describe_offline.store(false, Ordering::SeqCst);
    p.runner.attachments.store(false, Ordering::SeqCst);
    assert!(p.sender.resend_kept_now("s").await, "given up");
    assert!(!p.sender.resend_kept_now("s").await, "never resent");
    assert_eq!(sends(&p), 1);
    let listed = r
        .keep("09-details-unsent", "session.details", details)
        .await;
    let entry = listed["queuedSends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["clientMessageId"] == "3c4f1a2e-6b7d-4e8f-9a0b-1c2d3e4f5a02")
        .unwrap()
        .clone();
    assert_eq!(
        (&entry["state"], &entry["reason"]),
        (&json!("unsent"), &json!(MEDIA_UNSUPPORTED)),
        "{listed}"
    );

    // The person's own retry: both files placed, their paths sent as a new
    // message.
    let placed_notes = r
        .keep(
            "10-place-notes",
            uploads::PLACE,
            json!({"upload_id": notes}),
        )
        .await;
    let placed_photo = r
        .keep(
            "11-place-photo",
            uploads::PLACE,
            json!({"upload_id": second}),
        )
        .await;
    let text = format!(
        "The notes and the photo\n\nUploaded file: {}\nUploaded file: {}",
        placed_notes["path"]
            .as_str()
            .unwrap()
            .replace(PROJECT, &r.root),
        placed_photo["path"]
            .as_str()
            .unwrap()
            .replace(PROJECT, &r.root),
    );
    let retried = r
        .keep(
            "12-send-paths",
            "session.enqueue_user_message",
            json!({"session": "s", "harness": "broca", "text": text,
                "clientMessageId": "3c4f1a2e-6b7d-4e8f-9a0b-1c2d3e4f5a03"}),
        )
        .await;
    assert_eq!(retried["ok"], true, "{retried}");
    assert_eq!(sends(&p), 2);

    // A runner that answers at once that it takes no files refuses the send at
    // once, and the app places the file as before.
    let third = p.upload_named("third.jpg", "image/jpeg", THIRD).await;
    let refused = r
        .keep(
            "13-send-refused-at-once",
            "session.enqueue_user_message",
            json!({"session": "s", "harness": "broca", "text": "And this one",
                "clientMessageId": "3c4f1a2e-6b7d-4e8f-9a0b-1c2d3e4f5a04",
                "parts": [file_part(&third, "image/jpeg", "third.jpg")]}),
        )
        .await;
    assert_eq!(refused["code"], MEDIA_UNSUPPORTED, "{refused}");
    assert_eq!(sends(&p), 2);

    r.served.check();
}
