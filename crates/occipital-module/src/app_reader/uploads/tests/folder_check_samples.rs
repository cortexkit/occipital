//! The sample set the apps pin for a placement that reads the chat's project
//! folder again, `phone-uploads-folder-check-v1`: each request served through
//! the reader's frame loop on a paired phone's route. Its README says what
//! each file shows.

use super::*;
use crate::app_reader::broca::tests::served_samples::Served;
use crate::app_reader::send::tests::prompt::samples::normal;

const SET: &str = "phone-uploads-folder-check-v1";
const NOTES: &[u8] = b"meeting notes\n";
const SHOT: &[u8] = b"a screenshot\n";

/// `request` for the operation `method`.
fn request(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

/// Serve `params` to `method`, keep the exchange as `name`, and return the
/// reply's result, or its refusal.
async fn keep(
    served: &mut Served,
    corr: u64,
    name: &str,
    method: &str,
    params: Value,
    root: &Path,
) -> Value {
    let request = request(method, params);
    served.send(corr, &request).await;
    let (_, reply) = served
        .next(corr, std::time::Duration::from_secs(30))
        .await
        .unwrap_or_else(|| panic!("the module answers {name}"));
    let root = root.to_string_lossy();
    let reply = normal(&String::from_utf8(reply).unwrap(), &root);
    served.keep(name, &request, reply.clone());
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    reply.get("result").cloned().unwrap_or(reply)
}

#[tokio::test]
async fn the_folder_check_samples_are_what_the_reader_serves() {
    let f = Fixture::new();
    let root = f.project.clone();
    let mut wire = f.wire();
    wire.bind_all().await;
    let mut served = Served::new(SET, f.app()).on_route(device(PHONE));

    // A file for the project folder: begin says placements check the folder.
    let begun = keep(
        &mut served,
        1,
        "01-begin",
        BEGIN,
        begin_params("notes.txt", NOTES),
        &root,
    )
    .await;
    assert_eq!(begun["placement_checks_folder"], true, "{begun}");
    let notes = begun["upload_id"].as_str().unwrap().to_owned();
    wire.chunk(&notes, 0, NOTES).await.ok();

    // Agents and Projects can't say where the chat's folder is now: nothing is
    // written, and the same finish may pass later.
    f.entorhinal_down.store(true, Ordering::SeqCst);
    let unknown = keep(
        &mut served,
        2,
        "02-finish-folder-unknown",
        FINISH,
        json!({"upload_id": notes}),
        &root,
    )
    .await;
    assert_eq!(unknown["code"], "provider_unavailable", "{unknown}");
    f.entorhinal_down.store(false, Ordering::SeqCst);

    // The project moved to another folder since the upload began: refused for
    // good, nothing written anywhere.
    let moved = f.dir.path().join("moved");
    std::fs::create_dir(&moved).unwrap();
    *f.folder.lock().unwrap() = moved;
    let changed = keep(
        &mut served,
        3,
        "03-finish-folder-changed",
        FINISH,
        json!({"upload_id": notes}),
        &root,
    )
    .await;
    assert_eq!(
        changed["detail"]["cause"], "project_folder_changed",
        "{changed}"
    );
    assert!(!f.date_dir().exists());

    // A picture for the prompt: its finish names when it expires unless a
    // send carries it.
    *f.folder.lock().unwrap() = f.project.clone();
    let mut prompt = f.prompt_wire(true);
    prompt.bind_all().await;
    let mut served_prompt = served;
    served_prompt.serve_with(f.prompt_app(Fit::Takes));
    let begun = keep(
        &mut served_prompt,
        4,
        "04-begin-prompt",
        BEGIN,
        json!({"session": SESSION, "name": "shot.png", "mime": "image/png",
            "size": SHOT.len(), "sha256": sha(SHOT), "prompt": true}),
        &root,
    )
    .await;
    assert_eq!(begun["destination"], "prompt", "{begun}");
    let shot = begun["upload_id"].as_str().unwrap().to_owned();
    prompt.chunk(&shot, 0, SHOT).await.ok();
    let ready = keep(
        &mut served_prompt,
        5,
        "05-finish-prompt",
        FINISH,
        json!({"upload_id": shot}),
        &root,
    )
    .await;
    assert_eq!(ready["expires_at"], START + 24 * 60 * 60 * 1000, "{ready}");

    // The send was refused, and the app places the picture in the project:
    // the folder is read again there too.
    *f.folder.lock().unwrap() = f.dir.path().join("moved");
    let refused = keep(
        &mut served_prompt,
        6,
        "06-place-folder-changed",
        PLACE,
        json!({"upload_id": shot}),
        &root,
    )
    .await;
    assert_eq!(
        refused["detail"]["cause"], "project_folder_changed",
        "{refused}"
    );
    *f.folder.lock().unwrap() = f.project.clone();
    let placed = keep(
        &mut served_prompt,
        7,
        "07-place",
        PLACE,
        json!({"upload_id": shot}),
        &root,
    )
    .await;
    assert!(placed["path"].is_string(), "{placed}");

    served_prompt.check();
}
