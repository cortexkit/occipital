use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use cortexkit_test_support::ScratchDir;
use rusqlite::types::Value as Sql;

use super::remote::{Receipt, Settled};
use super::*;
use crate::chat_calls::tests::Histories;
use crate::display::daemon::CallFailure;
use crate::moves::rows::tests::{opened, seed, Opened};

const COMPUTER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PROJECT: &str = "pj-1";

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(10) };
}

pub(super) fn now() -> i64 {
    NOW.with(Cell::get)
}

pub(super) fn at(ms: i64) {
    NOW.with(|now| now.set(ms));
}

#[derive(Default)]
pub(super) struct Fake {
    pub(super) computer: Mutex<Option<String>>,
    receipts: Mutex<Vec<Receipt>>,
    settled: Mutex<HashMap<String, Settled>>,
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl Remote for Fake {
    async fn computer(&self) -> Result<Option<String>, CallFailure> {
        Ok(self.computer.lock().unwrap().clone())
    }

    async fn receipts(&self) -> Result<Vec<Receipt>, CallFailure> {
        Ok(self.receipts.lock().unwrap().clone())
    }

    async fn deleted_chats(&self, removal_id: &str) -> Result<Settled, CallFailure> {
        self.asked.lock().unwrap().push(removal_id.into());
        self.settled
            .lock()
            .unwrap()
            .get(removal_id)
            .cloned()
            .ok_or(CallFailure {
                code: Some("not_found".into()),
                message: "no such removal".into(),
            })
    }
}

pub(super) struct Chats {
    _dir: ScratchDir,
    pub(super) opened: Opened,
    pub(super) fake: Arc<Fake>,
    histories: Arc<Histories>,
    pub(super) removal: Arc<Removal>,
}

/// Two chats on Model Runner, `ses-a` and `ses-b`, each with one call, its
/// output, three notices and a waiting-list line, all kept before 10.
pub(super) fn chats() -> Chats {
    at(10);
    let dir = ScratchDir::new("removal");
    let opened = opened(&dir);
    crate::app_reader::send_queue::SendQueue::open(opened.shared.clone()).unwrap();
    migrate(&opened.shared).unwrap();
    seed(&opened.files(), "ses-a", "broca", "call-a");
    seed(&opened.files(), "ses-b", "broca", "call-b");
    let histories = Arc::new(Histories::default());
    let fake = Arc::new(Fake::default());
    *fake.computer.lock().unwrap() = Some(COMPUTER.into());
    let removal = Removal::new(
        Arc::new(crate::moves::Stores {
            display: opened.display.clone(),
            notices: opened.notices.clone(),
            store: opened.shared.clone(),
        }),
        fake.clone(),
        ChatCalls::new(histories.clone(), opened.display.clone()),
        now,
    );
    Chats {
        _dir: dir,
        opened,
        fake,
        histories,
        removal,
    }
}

fn chat(session: &str) -> Value {
    json!({"runner": "broca", "harness": "broca", "sessionId": session})
}

impl Chats {
    async fn preview(&self, sessions: &[&str]) -> Value {
        let chats: Vec<Value> = sessions.iter().map(|session| chat(session)).collect();
        self.removal
            .serve(PREVIEW, json!({"projectId": PROJECT, "chats": chats}))
            .await
            .unwrap()
    }

    async fn status(&self, removal_id: &str) -> Value {
        self.removal
            .serve(STATUS, json!({"removalId": removal_id}))
            .await
            .unwrap()
    }

    pub(super) fn receipt(&self, removal_id: &str, digest: &str, selected: &[&str]) {
        self.fake.receipts.lock().unwrap().push(
            serde_json::from_value(json!({
                "removal_id": removal_id,
                "project_id": PROJECT,
                "removed_at_ms": 15,
                "owners": [{
                    "computer": COMPUTER, "module": "occipital", "scope": "this_computer",
                    "review_digest": digest, "selected": selected,
                }],
            }))
            .unwrap(),
        );
    }

    pub(super) fn settle(&self, removal_id: &str, groups: Value) {
        self.fake.settled.lock().unwrap().insert(
            removal_id.into(),
            serde_json::from_value(json!({
                "removal_id": removal_id, "project_id": PROJECT, "computer": COMPUTER,
                "review_id": "r-1", "review_digest": "f".repeat(64), "receipt": "known",
                "groups": groups,
            }))
            .unwrap(),
        );
    }

    pub(super) fn write(&self, file: &SqliteStore, sql: &str, values: Vec<Sql>) {
        file.with_conn_fenced(|tx| tx.execute(sql, rusqlite::params_from_iter(values)))
            .unwrap();
    }

    /// A message to `session` still being resent, kept at 6.
    pub(super) fn held(&self, session: &str, id: &str) {
        self.write(
            &self.opened.shared,
            "INSERT INTO harness_app_send_retry (session, client_message_id, device, params, kept_at, give_up_at) VALUES (?1, ?2, NULL, '{}', 6, 600006)",
            vec![Sql::Text(session.into()), Sql::Text(id.into())],
        );
    }

    /// How long reading the chats takes the next time.
    pub(super) fn reads_for(&self, takes: Duration) {
        *self.histories.takes.lock().unwrap() = takes;
    }

    /// What the person wrote in a message to `session`, kept at `at`.
    pub(super) fn words(&self, session: &str, id: &str, at: i64) {
        self.write(
            &self.opened.shared,
            "INSERT INTO harness_app_send_words (session, client_message_id, text, parts, sent_at) VALUES (?1, ?2, 'Hello.', '[]', ?3)",
            vec![Sql::Text(session.into()), Sql::Text(id.into()), Sql::Integer(at)],
        );
    }

    /// A delivered message's receipt for `session`, kept at `at`.
    pub(super) fn receipt_row(&self, session: &str, id: &str, at: i64) {
        self.write(
            &self.opened.shared,
            "INSERT INTO harness_app_send (session, client_message_id, content_digest, mode, send_id, receipt_json, follow_until, created_at) VALUES (?1, ?2, 'd', 'queue', ?3, '{}', NULL, ?4)",
            vec![Sql::Text(session.into()), Sql::Text(id.into()), Sql::Text(format!("{id}-send")), Sql::Integer(at)],
        );
    }

    fn count(&self, file: &SqliteStore, sql: &str) -> i64 {
        file.with_conn(|conn| conn.query_row(sql, [], |row| row.get(0)))
            .unwrap()
    }
}

pub(super) fn done_chats(sessions: &[&str]) -> Value {
    json!([{
        "group": "quick_sessions", "status": "done",
        "chats": sessions.iter().map(|session| json!({
            "runner": "broca", "harness": "broca", "session_id": session,
            "incarnation": "inc-1", "outcome": "deleted",
        })).collect::<Vec<_>>(),
    }])
}

#[tokio::test]
async fn a_preview_counts_each_group_and_answers_its_review() {
    let c = chats();
    c.held("ses-a", "msg-held");
    c.receipt_row("ses-a", "msg-done", 8);
    let answer = c.preview(&["ses-a", "ses-b"]).await;
    let digest = answer["reviewDigest"].as_str().unwrap();
    assert_eq!(digest.len(), 64);
    assert_eq!(answer["computer"], COMPUTER);
    assert_eq!(answer["projectId"], PROJECT);
    assert_eq!(
        answer["groups"],
        json!([
            {"group": "display", "chats": 2, "cards": 2, "outputs": 2, "outputBytes": 22, "notices": 6},
            {"group": "send_records", "chats": 2, "held": 1, "records": 3},
        ])
    );
    // A second preview a moment later is another review.
    at(11);
    let again = c.preview(&["ses-a", "ses-b"]).await;
    assert_ne!(again["reviewDigest"], answer["reviewDigest"]);
}

/// No app ever read the only call of `ses-a`, so nothing here says yet whose
/// its card is. The preview reads the chat, counts the card and its output,
/// and the removal deletes both.
#[tokio::test]
async fn a_chat_no_app_read_loses_its_cards_too() {
    let chats = chats();
    let known = chats.preview(&["ses-a"]).await;
    let files = chats.opened.files();
    let pin: String = files
        .records
        .with_conn_fenced(|tx| {
            let pin = tx.query_row(
                "SELECT pin FROM display_call_pins WHERE call_key = 'call-a'",
                [],
                |row| row.get(0),
            )?;
            tx.execute(
                "DELETE FROM display_call_pins WHERE call_key = 'call-a'",
                [],
            )?;
            Ok(pin)
        })
        .unwrap();
    chats
        .histories
        .calls
        .lock()
        .unwrap()
        .insert("ses-a".into(), vec![("broca".into(), "call-a".into(), pin)]);
    let preview = chats.preview(&["ses-a"]).await;
    assert_eq!(preview["groups"], known["groups"]);
    let digest = preview["reviewDigest"].as_str().unwrap();
    chats.receipt("rm-1", digest, &[DISPLAY]);
    chats.settle("rm-1", done_chats(&["ses-a"]));
    chats.removal.pass().await.unwrap();
    let left = "SELECT count(*) FROM display_writes WHERE call_key = 'call-a'";
    assert_eq!(chats.count(files.records, left), 0);
    assert_eq!(chats.count(files.details, left), 0);
}

/// Chats that can't all be read yet aren't counted yet either: a number that
/// leaves cards out would be confirmed as the whole.
#[tokio::test(start_paused = true)]
async fn a_preview_waits_until_its_chats_are_read() {
    let chats = chats();
    *chats.histories.takes.lock().unwrap() = Duration::from_secs(70);
    let ask = json!({"projectId": PROJECT, "chats": [chat("ses-a")]});
    let refused = chats.removal.serve(PREVIEW, ask.clone()).await.unwrap_err();
    assert_eq!(refused.code, "provider_unavailable");
    tokio::time::sleep(Duration::from_secs(30)).await;
    chats.removal.serve(PREVIEW, ask).await.unwrap();
}

#[tokio::test]
async fn a_preview_refuses_a_bad_list_and_an_unknown_computer() {
    let c = chats();
    for params in [
        json!({"projectId": PROJECT, "chats": []}),
        json!({"projectId": PROJECT, "chats": [chat("ses-a"), chat("ses-a")]}),
        json!({"projectId": PROJECT, "chats": [chat("ses-a")], "all": true}),
        json!({"chats": [chat("ses-a")]}),
        json!({"projectId": PROJECT, "chats": [{"runner": "broca", "harness": "broca", "session": "ses-a"}]}),
    ] {
        let error = c.removal.serve(PREVIEW, params.clone()).await.unwrap_err();
        assert_eq!(error.code, "invalid_params", "{params}");
    }
    let too_many: Vec<Value> = (0..=MAX_CHATS).map(|n| chat(&format!("s-{n}"))).collect();
    let error = c
        .removal
        .serve(PREVIEW, json!({"projectId": PROJECT, "chats": too_many}))
        .await
        .unwrap_err();
    assert_eq!(error.code, "invalid_params");
    *c.fake.computer.lock().unwrap() = None;
    let error = c
        .removal
        .serve(
            PREVIEW,
            json!({"projectId": PROJECT, "chats": [chat("ses-a")]}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "computer_unknown");
}

/// Only the reviewed rows of the chats Agent Coordination deleted go: a row
/// written after the review stays, the kept chat keeps everything, and a
/// message still being resent is never touched.
#[tokio::test]
async fn a_removal_deletes_only_what_was_reviewed_of_the_deleted_chats() {
    let c = chats();
    c.held("ses-a", "msg-held");
    c.words("ses-a", "msg-held", 6);
    // Refused at once, so it has no receipt.
    c.words("ses-a", "msg-refused", 6);
    let digest = c.preview(&["ses-a", "ses-b"]).await["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(c.status("rm-1").await["state"], "no_receipt");
    c.words("ses-a", "msg-late", 20);
    // A call of ses-a seen after the review.
    at(20);
    c.write(
        c.opened.files().records,
        "INSERT INTO display_call_pins (runner, call_key, session, pin, seen_at_ms) VALUES ('broca', 'call-late', 'ses-a', 'tp1:bash:0123:1', 20)",
        vec![],
    );
    c.receipt("rm-1", &digest, &[DISPLAY, SEND_RECORDS]);
    c.settle(
        "rm-1",
        json!([{"group": "quick_sessions", "status": "pending"}]),
    );
    c.removal.pass().await.unwrap();
    let status = c.status("rm-1").await;
    assert_eq!(status["state"], "waiting", "{status}");
    assert_eq!(status["groups"][0]["state"], "waiting");

    c.settle("rm-1", done_chats(&["ses-a"]));
    c.removal.pass().await.unwrap();
    let status = c.status("rm-1").await;
    assert_eq!(
        status,
        json!({
            "removalId": "rm-1",
            "state": "done",
            "groups": [
                {"group": "display", "selected": true, "state": "done",
                 "deleted": 5, "alreadyGone": 0, "changed": 0, "kept": 5},
                {"group": "send_records", "selected": true, "state": "done",
                 "deleted": 1, "alreadyGone": 0, "changed": 0, "kept": 1},
            ],
        })
    );
    let records = c.opened.files().records;
    let pins = |session: &str| {
        c.count(
            records,
            &format!("SELECT count(*) FROM display_call_pins WHERE session = '{session}'"),
        )
    };
    assert_eq!((pins("ses-a"), pins("ses-b")), (1, 1));
    let notices = c.opened.files().notices;
    assert_eq!(
        c.count(
            notices,
            "SELECT count(*) FROM notices WHERE session = 'ses-a'"
        ),
        0
    );
    assert_eq!(
        c.count(
            &c.opened.shared,
            "SELECT count(*) FROM harness_app_send_retry WHERE session = 'ses-a'"
        ),
        1
    );
    assert_eq!(
        c.count(
            &c.opened.shared,
            "SELECT count(*) FROM harness_app_send_queue WHERE session = 'ses-b'"
        ),
        1
    );
    // The words go too, except those of a message still being resent, of one
    // sent after the review, and of the chat that stays.
    let kept: Vec<String> = c
        .opened
        .shared
        .with_conn(|conn| {
            conn.prepare("SELECT client_message_id FROM harness_app_send_words ORDER BY 1")?
                .query_map([], |row| row.get(0))?
                .collect()
        })
        .unwrap();
    assert_eq!(kept, ["msg-held", "msg-late", "ses-b-msg"]);
    // A finished removal isn't asked about again.
    let asked = c.fake.asked.lock().unwrap().len();
    c.removal.pass().await.unwrap();
    assert_eq!(c.fake.asked.lock().unwrap().len(), asked);
}

/// Two runners can each have a chat of one name, and the rows name only the
/// session. When one of them stays, everything under the name stays.
#[tokio::test]
async fn a_kept_chat_of_the_same_name_keeps_everything() {
    let c = chats();
    let mut other = chat("ses-a");
    other["runner"] = json!("thalamus-harness");
    other["harness"] = json!("pi");
    let ask = json!({"projectId": PROJECT, "chats": [chat("ses-a"), other]});
    let preview = c.removal.serve(PREVIEW, ask).await.unwrap();
    let digest = preview["reviewDigest"].as_str().unwrap();
    c.receipt("rm-1", digest, &[DISPLAY, SEND_RECORDS]);
    c.settle("rm-1", done_chats(&["ses-a"]));
    c.removal.pass().await.unwrap();
    let status = c.status("rm-1").await;
    assert_eq!(status["state"], "done", "{status}");
    for group in status["groups"].as_array().unwrap() {
        assert_eq!(group["deleted"], 0, "{status}");
    }
    let pins = "SELECT count(*) FROM display_call_pins WHERE session = 'ses-a'";
    assert_eq!(c.count(c.opened.files().records, pins), 1);
}

/// A waiting-list line whose state moved after the review stays with its
/// message; an unselected group is untouched.
#[tokio::test]
async fn a_changed_line_and_an_unselected_group_are_kept() {
    let c = chats();
    let digest = c.preview(&["ses-a"]).await["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    c.write(
        &c.opened.shared,
        "UPDATE harness_app_send_queue SET state = 'unknown' WHERE session = 'ses-a'",
        vec![],
    );
    c.receipt("rm-2", &digest, &[SEND_RECORDS]);
    c.settle("rm-2", done_chats(&["ses-a"]));
    c.removal.pass().await.unwrap();
    let status = c.status("rm-2").await;
    assert_eq!(
        status["groups"],
        json!([
            {"group": "display", "selected": false, "state": "none_removed",
             "deleted": 0, "alreadyGone": 0, "changed": 0, "kept": 5},
            {"group": "send_records", "selected": true, "state": "done",
             "deleted": 0, "alreadyGone": 0, "changed": 1, "kept": 0},
        ])
    );
    assert_eq!(
        c.count(
            c.opened.files().records,
            "SELECT count(*) FROM display_call_pins WHERE session = 'ses-a'"
        ),
        1
    );
}

/// A verdict deletes nothing; a receipt naming a review this computer no
/// longer holds is answered `review_expired`.
#[tokio::test]
async fn a_verdict_and_an_unknown_review_delete_nothing() {
    let c = chats();
    let digest = c.preview(&["ses-a"]).await["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    c.receipt("rm-3", &digest, &[DISPLAY, SEND_RECORDS]);
    // A verdict, and a group whose record couldn't prove the review: done,
    // but with no chats.
    c.settle(
        "rm-3",
        json!([
            {"group": "quick_sessions", "status": "review_mismatch"},
            {"group": "worker_chats", "status": "done"},
        ]),
    );
    c.receipt("rm-4", &"e".repeat(64), &[DISPLAY]);
    c.removal.pass().await.unwrap();
    let status = c.status("rm-3").await;
    assert_eq!(status["state"], "done", "{status}");
    for group in status["groups"].as_array().unwrap() {
        assert_eq!(group["state"], "none_removed", "{group}");
        assert_eq!(group["deleted"], 0, "{group}");
    }
    assert_eq!(
        c.status("rm-4").await,
        json!({"removalId": "rm-4", "state": "review_expired", "groups": []})
    );
    assert_eq!(
        c.count(
            c.opened.files().records,
            "SELECT count(*) FROM display_call_pins"
        ),
        2
    );
}

/// A review no receipt names is dropped after its lifetime, and then the
/// pass has nothing to ask.
#[tokio::test]
async fn an_unused_review_expires() {
    let c = chats();
    c.preview(&["ses-a"]).await;
    at(10 + REVIEW_LIFETIME_MS + 1);
    c.removal.pass().await.unwrap();
    assert_eq!(
        c.count(&c.opened.shared, "SELECT count(*) FROM chat_removal_review"),
        0
    );
}

/// The computer was switched off right after the person confirmed, and for more
/// than a week. What was confirmed still happens, also when Agent Coordination
/// has yet to delete the chats itself.
#[tokio::test(start_paused = true)]
async fn a_removal_confirmed_before_a_week_off_still_happens() {
    let c = chats();
    let digest = c.preview(&["ses-a"]).await["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    c.receipt("rm-9", &digest, &[DISPLAY]);
    let pending = json!([{"group": "quick_sessions", "status": "pending"}]);
    c.settle("rm-9", pending);
    at(20 + REVIEW_LIFETIME_MS);
    c.removal.pass().await.unwrap();
    assert_eq!(c.status("rm-9").await["state"], "waiting");

    // And off again, while a group is still pending.
    at(20 + 3 * REVIEW_LIFETIME_MS);
    c.removal.pass().await.unwrap();
    assert_eq!(c.status("rm-9").await["state"], "waiting");
    c.settle("rm-9", done_chats(&["ses-a"]));
    c.removal.pass().await.unwrap();
    let status = c.status("rm-9").await;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["groups"][0]["deleted"], 5, "{status}");
}

/// Agent Coordination's recorded answers (`prefrontal-project-removal-v1.2`,
/// copied byte for byte): the `result` of `deleted-chats-<name>.json`.
fn recorded(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/prefrontal-project-removal-v1.2-pretag")
        .join(format!("deleted-chats-{name}.json"));
    let body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    body["reply"]["result"].clone()
}

#[test]
fn agent_coordination_s_samples_keep_their_checksums() {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/prefrontal-project-removal-v1.2-pretag");
    let sums = std::fs::read(data.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("06baa8db50c1"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Each recorded answer decodes and is read as Agent Coordination means it:
/// no receipt and a pending group wait; a `done` group's `deleted` and
/// `already_gone` chats are removed and a chat it doesn't list is kept; a
/// verdict removes nothing.
#[tokio::test]
async fn agent_coordination_s_recorded_answers_drive_the_removal() {
    let c = chats();
    for session in ["quick-idle", "quick-gone", "quick-kept"] {
        seed(
            &c.opened.files(),
            session,
            "broca",
            &format!("call-{session}"),
        );
    }
    let preview = |c: &Chats| {
        let removal = c.removal.clone();
        async move {
            removal
                .serve(
                    PREVIEW,
                    json!({"projectId": "pj-review-example", "chats": [
                        chat("quick-idle"), chat("quick-gone"), chat("quick-kept"),
                    ]}),
                )
                .await
                .unwrap()["reviewDigest"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let receipt = |c: &Chats, removal_id: &str, digest: &str| {
        c.fake.receipts.lock().unwrap().push(
            serde_json::from_value(json!({
                "removal_id": removal_id, "project_id": "pj-review-example",
                "owners": [{
                    "computer": COMPUTER, "module": "occipital", "scope": "this_computer",
                    "review_digest": digest, "selected": [DISPLAY, SEND_RECORDS],
                }],
            }))
            .unwrap(),
        );
    };
    let answer = |c: &Chats, removal_id: &str, result: Value| {
        c.fake
            .settled
            .lock()
            .unwrap()
            .insert(removal_id.into(), serde_json::from_value(result).unwrap());
    };
    let pins = |c: &Chats, session: &str| {
        c.count(
            c.opened.files().records,
            &format!("SELECT count(*) FROM display_call_pins WHERE session = '{session}'"),
        )
    };

    // No receipt yet at Agent Coordination: wait.
    let known = "08080808080808080808080808080808";
    let digest = preview(&c).await;
    receipt(&c, known, &digest);
    let mut none = recorded("no-receipt");
    none["removal_id"] = json!(known);
    answer(&c, known, none);
    c.removal.pass().await.unwrap();
    assert_eq!(c.status(known).await["state"], "waiting");

    // Its quick sessions are done, its worker chats pending: wait.
    answer(&c, known, recorded("known"));
    c.removal.pass().await.unwrap();
    assert_eq!(c.status(known).await["state"], "waiting");
    assert_eq!(pins(&c, "quick-idle"), 1);

    // Once the worker chats are done too, the listed chats lose their rows
    // and the unlisted one keeps everything.
    let mut done = recorded("known");
    done["groups"][1]["status"] = json!("done");
    answer(&c, known, done);
    c.removal.pass().await.unwrap();
    let status = c.status(known).await;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["groups"][0]["deleted"], 10, "{status}");
    assert_eq!(status["groups"][0]["kept"], 5, "{status}");
    assert_eq!(
        (
            pins(&c, "quick-idle"),
            pins(&c, "quick-gone"),
            pins(&c, "quick-kept")
        ),
        (0, 0, 1)
    );

    // A verdict removes nothing.
    at(20);
    let verdict = "09090909090909090909090909090909";
    let digest = preview(&c).await;
    receipt(&c, verdict, &digest);
    answer(&c, verdict, recorded("verdict"));
    c.removal.pass().await.unwrap();
    let status = c.status(verdict).await;
    assert_eq!(status["state"], "done", "{status}");
    for group in status["groups"].as_array().unwrap() {
        assert_eq!(group["state"], "none_removed", "{group}");
    }
    assert_eq!(pins(&c, "quick-kept"), 1);
}

/// Agent Coordination deletes a quick session. Everything kept for it goes, also
/// what no app read and a message that still waits for its runner. Another chat
/// keeps all, and asked again, there is nothing more.
#[tokio::test(start_paused = true)]
async fn a_forgotten_chat_leaves_nothing_behind() {
    let c = chats();
    c.held("ses-a", "waits");
    c.words("ses-a", "waits", 6);
    c.receipt_row("ses-a", "sent", 6);
    let files = c.opened.files();
    // A call that only the chat itself says is its own.
    seed(&files, "elsewhere", "broca", "call-unread");
    files
        .records
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM display_call_pins WHERE call_key = 'call-unread'",
                [],
            )
        })
        .unwrap();
    let unread = (
        "broca".into(),
        "call-unread".into(),
        "tp1:bash:0123:1".into(),
    );
    let mut calls = c.histories.calls.lock().unwrap();
    calls.insert("ses-a".into(), vec![unread]);
    drop(calls);

    let ask = json!({"chats": [{"runner": "broca", "harness": "broca", "session": "ses-a"}]});
    // Its messages are long to read. The caller asks again.
    *c.histories.takes.lock().unwrap() = Duration::from_secs(30);
    let refused = c.removal.serve(FORGET, ask.clone()).await.unwrap_err();
    assert_eq!(refused.code, "provider_unavailable");
    let told = |outcome: &str| {
        json!({"forgotten": [{"runner": "broca", "harness": "broca", "session": "ses-a",
            "outcome": outcome}]})
    };
    let forgot = c.removal.serve(FORGET, ask.clone()).await.unwrap();
    assert_eq!(forgot, told("deleted"));

    let left = |file: &SqliteStore, table: &str, rows: &str| {
        c.count(file, &format!("SELECT count(*) FROM {table} WHERE {rows}"))
    };
    let its_calls = "call_key IN ('call-a', 'call-unread')";
    for (file, table) in [
        (files.records, "display_call_pins"),
        (files.records, "display_writes"),
        (files.details, "display_writes"),
    ] {
        assert_eq!(left(file, table, its_calls), 0, "{table}");
        assert!(left(file, table, "call_key = 'call-b'") > 0, "{table}");
    }
    for (file, table) in [
        (files.notices, "notices"),
        (files.notices, "wake_records"),
        (files.notices, "notice_records"),
        (files.notices, "sends"),
        (files.store, "harness_app_send"),
        (files.store, "harness_app_send_queue"),
        (files.store, "harness_app_send_retry"),
        (files.store, "harness_app_send_words"),
    ] {
        assert_eq!(left(file, table, "session = 'ses-a'"), 0, "{table}");
    }
    assert!(left(files.notices, "wake_records", "session = 'ses-b'") > 0);
    c.histories.calls.lock().unwrap().clear();
    let again = c.removal.serve(FORGET, ask).await.unwrap();
    assert_eq!(again, told("already_gone"));
}

#[tokio::test]
async fn forgetting_refuses_a_bad_list() {
    let c = chats();
    let chat = json!({"runner": "broca", "harness": "broca", "session": "ses-a"});
    let many: Vec<Value> = (0..51)
        .map(|n| json!({"runner": "broca", "harness": "broca", "session": format!("s-{n}")}))
        .collect();
    for params in [
        json!({}),
        json!({"chats": []}),
        json!({"chats": [chat, chat]}),
        json!({"chats": [chat], "all": true}),
        json!({"chats": [{"runner": "broca", "harness": "broca", "sessionId": "ses-a"}]}),
        json!({"chats": [{"runner": "", "harness": "broca", "session": "ses-a"}]}),
        json!({ "chats": many }),
    ] {
        let error = c.removal.serve(FORGET, params.clone()).await.unwrap_err();
        assert_eq!(error.code, "invalid_params", "{params}");
    }
}
