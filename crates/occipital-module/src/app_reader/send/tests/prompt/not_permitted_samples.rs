//! The sample set the apps pin for a file the computer won't let Chat Views
//! place, `phone-uploads-not-permitted-v1`: each request served through the
//! reader's frame loop on a paired phone's route. Its README says what each
//! file shows.
//!
//! A file headed for the project folder is refused for good when the folder
//! may not be written (one macOS guards until the person allows it, or one
//! this user can't write): `destination_unsafe` with `detail.cause`
//! `not_permitted`, never the storage failure an app retries. The upload stays
//! whole, so it finishes once the folder may be written.

use super::samples::{phone_route, Recorder};
use super::*;
use crate::app_reader::{broca::tests::served_samples::Served, AppReader};
use std::os::unix::fs::PermissionsExt;

const SET: &str = "phone-uploads-not-permitted-v2";
const RECORDING: &[u8] = b"a screen recording\n";

#[tokio::test]
async fn the_not_permitted_samples_are_what_the_reader_serves() {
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

    // The model takes no video, so the recording is headed for the folder.
    p.resolver.4.store(false, Ordering::SeqCst);
    let begun = r
        .keep(
            "01-begin",
            uploads::BEGIN,
            begin_params("recording.mov", "video/quicktime", RECORDING),
        )
        .await;
    assert_eq!(begun["destination"], "folder", "{begun}");
    let recording = begun["upload_id"].as_str().unwrap().to_owned();
    p.chunk(&recording, RECORDING).await;

    // The computer won't let this module write in the project folder.
    let project = p.resolver.0.clone();
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o555)).unwrap();
    // A user that writes past permissions (root) can't show the refusal.
    assert!(
        std::fs::create_dir(project.join("probe")).is_err(),
        "run these samples as a user that permissions bind"
    );
    let refused = r
        .keep(
            "02-finish-not-permitted",
            uploads::FINISH,
            json!({"upload_id": recording}),
        )
        .await;
    assert_eq!(refused["code"], "destination_unsafe", "{refused}");
    assert_eq!(refused["detail"]["cause"], "not_permitted", "{refused}");

    // Once the folder may be written, the same upload finishes.
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o755)).unwrap();
    let placed = r
        .keep(
            "03-finish-allowed",
            uploads::FINISH,
            json!({"upload_id": recording}),
        )
        .await;
    assert!(placed["path"].is_string(), "{placed}");

    r.served.check();
}

/// The sample set `phone-uploads-folder-gone-v1`: the project's folder was moved or
/// renamed. A file headed for it is refused as it begins, with the folder's name.
/// One for the model's prompt needs no folder.
#[tokio::test]
async fn the_folder_gone_samples_are_what_the_reader_serves() {
    let p = Prompt::new();
    *p.resolver.2.lock().unwrap() = Some(Arc::new(HeadSource(
        p.runner.clone(),
        tokio::sync::watch::channel(0).0,
    )));
    let app = Arc::new(
        AppReader::with_sender(p.resolver.clone(), p.sender.clone())
            .with_uploads(Some(p.uploads.clone())),
    );
    let project = p.resolver.0.clone();
    let mut r = Recorder {
        served: Served::new("phone-uploads-folder-gone-v1", app).on_route(phone_route()),
        root: project.to_string_lossy().into_owned(),
        corr: 0,
    };
    std::fs::rename(&project, project.with_extension("renamed")).unwrap();
    let photo = begin_params("photo.png", "image/png", b"a photo\n");
    let for_the_prompt = r.keep("01-for-the-prompt", uploads::BEGIN, photo).await;
    assert_eq!(for_the_prompt["destination"], "prompt", "{for_the_prompt}");

    // The model takes no video, so the recording is headed for the folder.
    p.resolver.4.store(false, Ordering::SeqCst);
    let recording = begin_params("recording.mov", "video/quicktime", RECORDING);
    let refused = r.keep("02-for-the-folder", uploads::BEGIN, recording).await;
    assert_eq!(refused["code"], "destination_unsafe", "{refused}");
    let detail = json!({"cause": "project_folder_missing", "path": project.to_string_lossy()});
    assert_eq!(refused["detail"], detail, "{refused}");
    std::fs::rename(project.with_extension("renamed"), &project).unwrap();

    r.served.check();
}
