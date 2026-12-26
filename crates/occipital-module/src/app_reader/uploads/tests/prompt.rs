//! Uploads bound for the model's prompt: the app opts in at begin, the module
//! picks the destination, finish names the upload instead of placing it, a send
//! takes it as a [`PromptFile`], and `upload.place` puts it in the project after
//! all.

use super::*;

const DAY: i64 = 24 * 60 * 60 * 1000;

fn prompt_begin(name: &str, mime: &str, content: &[u8]) -> Value {
    json!({"session": SESSION, "name": name, "mime": mime, "size": content.len(),
        "sha256": sha(content), "prompt": true})
}

/// Begin with the prompt opt-in and send every piece: the begin reply.
async fn begin_whole(wire: &mut Wire, mime: &str, data: &[u8]) -> Value {
    let begun = wire
        .call(PHONE_ROUTE, BEGIN, prompt_begin("shot.png", mime, data))
        .await
        .ok();
    let id = begun["upload_id"].as_str().unwrap().to_owned();
    for (index, piece) in data.chunks(1024).enumerate() {
        wire.chunk(&id, (index * 1024) as u64, piece).await.ok();
    }
    begun
}

/// A finished prompt upload: its id.
async fn ready(wire: &mut Wire, data: &[u8]) -> String {
    let begun = begin_whole(wire, "image/png", data).await;
    let id = begun["upload_id"].as_str().unwrap().to_owned();
    wire.id_call(FINISH, &id).await.ok();
    id
}

#[tokio::test]
async fn a_prompt_upload_is_named_not_placed_until_placed() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let data = content(3000);
    let begun = begin_whole(&mut wire, "image/png", &data).await;
    assert_eq!(begun["destination"], "prompt");
    let id = begun["upload_id"].as_str().unwrap().to_owned();

    let finished = wire.id_call(FINISH, &id).await.ok();
    assert_eq!(
        finished,
        json!({"attachment_id": id, "size": 3000, "expires_at": START + DAY})
    );
    assert!(f.blob(&id).exists(), "the bytes wait for a send");
    assert!(!f.date_dir().exists(), "nothing lands in the project");
    assert_eq!(wire.id_call(FINISH, &id).await.ok(), finished);
    let file = f.uploads.prompt_file(PHONE, SESSION, &id).unwrap();
    assert_eq!(
        (file.mime.as_str(), file.size, file.sha256.as_str()),
        ("image/png", 3000, sha(&data).as_str())
    );
    assert_eq!(std::fs::read(&file.blob).unwrap(), data);

    // A refused send's fallback: the same upload placed in the project.
    let placed = wire.id_call(PLACE, &id).await.ok();
    let path = PathBuf::from(placed["path"].as_str().unwrap());
    assert!(path.starts_with(f.date_dir()), "{}", path.display());
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert!(!f.blob(&id).exists());
    assert_eq!(wire.id_call(PLACE, &id).await.ok(), placed);
    assert_eq!(wire.id_call(FINISH, &id).await.ok(), placed);
    assert_eq!(
        f.uploads.prompt_file(PHONE, SESSION, &id).unwrap_err().code,
        codes::UPLOAD_NOT_FOR_PROMPT
    );
}

#[tokio::test]
async fn without_the_opt_in_or_a_taker_the_file_goes_to_the_folder() {
    let f = Fixture::new();
    let data = content(100);

    // An app that predates prompt uploads gets today's reply and a path.
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let begun = wire
        .call(PHONE_ROUTE, BEGIN, begin_params("a.png", &data))
        .await
        .ok();
    assert!(begun.get("destination").is_none(), "{begun}");
    let id = begun["upload_id"].as_str().unwrap().to_owned();
    wire.chunk(&id, 0, &data).await.ok();
    assert!(wire.id_call(FINISH, &id).await.ok()["path"].is_string());

    // The session's runner or model doesn't take the file.
    let mut refusing = f.prompt_wire(false);
    refusing.bind_all().await;
    let begun = begin_whole(&mut refusing, "image/png", &data).await;
    assert_eq!(begun["destination"], "folder");
    let id = begun["upload_id"].as_str().unwrap().to_owned();
    assert!(refusing.id_call(FINISH, &id).await.ok()["path"].is_string());

    // Too large to copy within a send.
    let large = json!({"session": SESSION, "name": "big.png", "mime": "image/png",
        "size": PROMPT_MAX_BYTES + 1, "sha256": sha(b""), "prompt": true});
    let begun = wire.call(PHONE_ROUTE, BEGIN, large).await.ok();
    assert_eq!(begun["destination"], "folder");
}

/// A chat Entorhinal has no record of, such as a quick session, has no project
/// folder: its files go only into the prompt. One the model takes begins headed
/// there and finishes ready for a send, and placing it in a folder is refused;
/// one the model refuses, or one too large for a send, is refused at begin.
#[tokio::test]
async fn a_chat_with_no_project_folder_takes_files_only_into_the_prompt() {
    let f = Fixture::new();
    let data = content(100);
    let quick = |name: &str| {
        json!({"session": "nobody", "name": name, "mime": "image/png",
            "size": data.len(), "sha256": sha(&data), "prompt": true})
    };
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let begun = wire.call(PHONE_ROUTE, BEGIN, quick("a.png")).await.ok();
    assert_eq!(begun["destination"], "prompt", "{begun}");
    let id = begun["upload_id"].as_str().unwrap().to_owned();
    wire.chunk(&id, 0, &data).await.ok();
    assert_eq!(
        wire.id_call(FINISH, &id).await.ok(),
        json!({"attachment_id": id, "size": 100, "expires_at": START + DAY})
    );
    assert_eq!(wire.id_call(PLACE, &id).await.code(), "media_unsupported");
    assert!(f.blob(&id).exists(), "the bytes still wait for a send");

    let mut refusing = f.prompt_wire(false);
    refusing.bind_all().await;
    assert_eq!(
        refusing
            .call(PHONE_ROUTE, BEGIN, quick("b.png"))
            .await
            .code(),
        "media_unsupported"
    );
    let large = json!({"session": "nobody", "name": "big.png", "mime": "image/png",
        "size": PROMPT_MAX_BYTES + 1, "sha256": sha(b""), "prompt": true});
    assert_eq!(
        wire.call(PHONE_ROUTE, BEGIN, large).await.code(),
        "media_unsupported"
    );
}

/// Not knowing isn't a no. With nothing held for the session, the file stays
/// headed for the prompt, and the reply carries none of the model's facts.
#[tokio::test]
async fn with_nothing_held_the_file_stays_headed_for_the_prompt() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire_answering(Fit::Unknown);
    wire.bind_all().await;
    let data = content(100);
    let begun = begin_whole(&mut wire, "image/png", &data).await;
    assert_eq!(begun["destination"], "prompt");
    for fact in ["media_only", "max_image_bytes", "max_image_dimension"] {
        assert!(begun.get(fact).is_none(), "{begun}");
    }
    let id = begun["upload_id"].as_str().unwrap().to_owned();
    assert_eq!(
        wire.id_call(FINISH, &id).await.ok(),
        json!({"attachment_id": id, "size": 100, "expires_at": START + DAY})
    );
}

/// A session that can't be found in time doesn't hold the begin past its
/// bound, and doesn't send the file to the folder either: the send decides.
#[tokio::test]
async fn a_slow_session_lookup_leaves_the_file_headed_for_the_prompt() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire_answering(Fit::Stalls);
    wire.bind_all().await;
    let data = content(100);
    let started = std::time::Instant::now();
    let begun = begin_whole(&mut wire, "image/png", &data).await;
    let waited = started.elapsed();
    assert_eq!(begun["destination"], "prompt");
    assert!(
        waited >= PROMPT_ANSWER_WAIT && waited < PROMPT_ANSWER_WAIT * 3,
        "{waited:?}"
    );
}

#[tokio::test]
async fn a_prompt_upload_whose_bytes_differ_is_refused_at_finish() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let data = content(500);
    let mut params = prompt_begin("shot.png", "image/png", &data);
    params["sha256"] = json!(sha(b"something else"));
    let id = wire.call(PHONE_ROUTE, BEGIN, params).await.ok()["upload_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wire.chunk(&id, 0, &data).await.ok();
    assert_eq!(
        wire.id_call(FINISH, &id).await.code(),
        codes::CHECKSUM_MISMATCH
    );
    assert_eq!(
        f.uploads.prompt_file(PHONE, SESSION, &id).unwrap_err().code,
        codes::UPLOAD_NOT_FINISHED
    );
}

#[tokio::test]
async fn a_send_takes_only_a_ready_upload_of_its_own_device_and_session() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let data = content(64);
    let open = begin_whole(&mut wire, "image/png", &data).await["upload_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        f.uploads
            .prompt_file(PHONE, SESSION, &open)
            .unwrap_err()
            .code,
        codes::UPLOAD_NOT_FINISHED
    );
    let id = ready(&mut wire, &data).await;
    for (device, session, code) in [
        (OTHER_PHONE, SESSION, codes::UPLOAD_NOT_YOURS),
        (PHONE, "another-session", codes::UPLOAD_UNKNOWN),
    ] {
        assert_eq!(
            f.uploads
                .prompt_file(device, session, &id)
                .unwrap_err()
                .code,
            code
        );
    }

    // Once a send carried it, the runner holds the bytes, and no second send or
    // placement can take it.
    let runner = RunnerUpload {
        runner: "broca/phone-target".into(),
        upload_id: "up-1".into(),
    };
    f.uploads.record_runner_upload(&id, Some(&runner)).unwrap();
    assert_eq!(
        f.uploads
            .prompt_file(PHONE, SESSION, &id)
            .unwrap()
            .runner_upload,
        Some(runner)
    );
    f.uploads.mark_sent(&id).unwrap();
    assert!(!f.blob(&id).exists());
    assert_eq!(
        f.uploads.prompt_file(PHONE, SESSION, &id).unwrap_err().code,
        codes::UPLOAD_SENT
    );
    assert_eq!(wire.id_call(PLACE, &id).await.code(), codes::UPLOAD_SENT);
    // Too late, and a repeat of the send still needs the file's digest.
    assert_eq!(
        wire.id_call(ABORT, &id).await.ok(),
        json!({"aborted": false})
    );
    assert_eq!(
        wire.id_call(FINISH, &id).await.ok(),
        json!({"attachment_id": id, "size": 64, "expires_at": START + DAY})
    );
}

#[tokio::test]
async fn an_unsent_prompt_upload_expires_with_its_blob() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let id = ready(&mut wire, &content(64)).await;
    // A send has a day from the finish, however long the pieces took.
    f.advance(OPEN_LIFE_MS - 1);
    assert_eq!(f.uploads.cleanup_pass().unwrap(), Swept::default());
    assert!(f.uploads.prompt_file(PHONE, SESSION, &id).is_ok());
    f.advance(1);
    assert_eq!(
        f.uploads.prompt_file(PHONE, SESSION, &id).unwrap_err().code,
        codes::UPLOAD_EXPIRED
    );
    // Also before cleanup has come by.
    assert_eq!(wire.id_call(PLACE, &id).await.code(), codes::UPLOAD_EXPIRED);
    assert_eq!(f.uploads.cleanup_pass().unwrap().expired, 1);
    assert!(!f.blob(&id).exists());
    assert_eq!(wire.id_call(PLACE, &id).await.code(), codes::UPLOAD_EXPIRED);
}

/// A finish that got the upload's lock first may answer the app after cleanup has
/// listed the upload as overdue. Its file stays.
#[tokio::test]
async fn cleanup_leaves_an_upload_finished_while_it_waited() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let id = ready(&mut wire, &content(64)).await;
    f.advance(OPEN_LIFE_MS);
    let lock = f.uploads.lock(&id);
    let held = lock.lock().unwrap();
    let uploads = f.uploads.clone();
    let cleanup = std::thread::spawn(move || uploads.cleanup_pass().unwrap());
    // Long enough for the pass to list the upload and wait for its lock.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let now = f.now.load(Ordering::SeqCst);
    let extend = "UPDATE harness_app_upload SET expires_at=?1";
    let extended = f
        .store
        .with_conn(|conn| conn.execute(extend, [now + OPEN_LIFE_MS]));
    assert_eq!(extended.unwrap(), 1);
    drop(held);
    assert_eq!(cleanup.join().unwrap(), Swept::default());
    assert!(f.uploads.prompt_file(PHONE, SESSION, &id).is_ok());
}

/// A store written before prompt uploads existed keeps its uploads, each read as
/// a folder upload.
#[test]
fn rows_written_before_prompt_uploads_read_as_folder_uploads() {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::store::tests::shared(&dir.path().join("store.db"));
    store
        .migrate(store::NAMESPACE, &store::MIGRATIONS[..1])
        .unwrap();
    store
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO harness_app_upload(upload_id,device,session,project_root,name,mime,\
                 size,sha256,committed,state,created_at,expires_at) \
                 VALUES('u1','d','s','/p','a.png','image/png',3,'x',3,'open',1,2)",
                [],
            )
        })
        .unwrap();
    let rows = store::Rows::open(store).unwrap();
    let row = rows.get("u1").unwrap().unwrap();
    assert_eq!(row.destination, store::Destination::Folder);
    assert_eq!(row.runner_upload, None);
}

#[tokio::test]
async fn sent_upload_status_and_late_chunks_never_recreate_the_blob() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let id = ready(&mut wire, b"done").await;
    f.uploads.mark_sent(&id).unwrap();
    assert_eq!(wire.id_call(STATUS, &id).await.ok()["committed"], 4);
    assert_eq!(wire.chunk(&id, 0, b"done").await.ok()["committed"], 4);
    assert!(!f.blob(&id).exists());
}

/// Placing a prompt upload after a refused send reads the chat's project
/// folder again, as a folder upload's finish does.
#[tokio::test]
async fn placing_a_prompt_upload_checks_the_chat_folder_again() {
    let f = Fixture::new();
    let mut wire = f.prompt_wire(true);
    wire.bind_all().await;
    let data = content(64);
    let id = ready(&mut wire, &data).await;
    *f.folder.lock().unwrap() = f.dir.path().join("moved");
    let changed = wire.id_call(PLACE, &id).await;
    assert_eq!(changed.code(), codes::DESTINATION_UNSAFE);
    assert_eq!(
        changed.body()["detail"],
        json!({"cause": "project_folder_changed"})
    );
    assert!(!f.date_dir().exists());
    assert!(f.blob(&id).exists(), "the upload stays ready");
}
