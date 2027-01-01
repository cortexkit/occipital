//! Model Runner's recorded answers for a message that waits for an account, or
//! whose own start was refused after it had waited in the queue
//! (`tests/data/broca-wait-for-account-v1/`; its README says what each file is).
//! Nothing here may send the person's words a second time by itself.

use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

use serde_json::{json, Value};

use super::phone_app::{App, Place, HERE};
use crate::app_reader::chat_list;

fn recorded(name: &str) -> Value {
    let file = format!("tests/data/broca-wait-for-account-v1/{name}.json");
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

/// An app whose runner here takes sends, and that runner.
fn app() -> (App, Arc<Place>) {
    let app = App::new("broca-waits");
    let here = app.places.here.clone();
    here.sends_here.store(true, Ordering::SeqCst);
    (app, here)
}

/// An hour passes, for the waits and for the sends' own clock. A kept message is
/// tried again all the time.
async fn an_hour(app: &App) {
    for _ in 0..360 {
        app.now.fetch_add(10_000, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(10)).await;
        app.sender.resend_kept_now(HERE).await;
    }
}

/// The one entry of the message `c-1`.
async fn entry(app: &mut App) -> Value {
    let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
    let entries = reply["result"]["entries"].as_array().unwrap();
    let mut own = entries.iter().filter(|entry| entry["id"] == "c-1");
    let entry = own.next().expect("the message shows").clone();
    assert!(own.next().is_none(), "it shows once");
    entry
}

#[tokio::test(start_paused = true)]
async fn a_waiting_message_says_what_it_waits_for() {
    for reason in [
        "account_limit",
        "account_free",
        "concurrency_full",
        "routing_hold",
        "auth_required",
    ] {
        let (mut app, here) = app();
        let pending = recorded(&format!("send-pending-{reason}"));
        *here.accepted.lock().unwrap() = Some(pending.clone());
        *here.status.lock().unwrap() = pending.clone();
        let (_, receipt) = app.write("c-1", "Please check the logs.").await;
        assert_eq!(receipt["result"]["ok"], true, "{receipt}");
        an_hour(&app).await;
        let entry = entry(&mut app).await;
        assert_eq!(entry["state"], "waiting", "{entry}");
        let wait = &entry["content"]["awaits"];
        let told = &pending["send_awaits"];
        assert_eq!(wait["reason"], reason);
        assert_eq!(wait["party"], told["party"]);
        assert_eq!(wait.get("nextMs"), told.get("next_ms"));
        assert_eq!(wait.get("person"), told.get("person"));
        assert_eq!(here.got(), 1, "{reason}: sent again by itself");
    }
}

/// How the message ends after its own start was refused: undelivered, with the
/// run's reason, and only the person sends it again.
fn is_refused(entry: &Value, kind: &str) {
    assert_eq!(entry["state"], "refused", "{entry}");
    let content = &entry["content"];
    assert_eq!(content["reason"], "start_refused");
    let wait = content["retryAfterMs"].as_u64();
    if kind == "transient" {
        assert_eq!(content["runnerCode"], "account_selection_refused");
        assert!(wait.is_some(), "{content}");
    } else {
        assert_eq!(content["runnerCode"], "account_selection_final");
        assert_eq!(wait, None);
    }
}

#[tokio::test(start_paused = true)]
async fn a_refused_start_ends_the_message_and_sends_nothing_again() {
    for kind in ["transient", "permanent"] {
        // While its send is followed.
        let (mut app, here) = app();
        let (_, receipt) = app.write("c-1", "Please check the logs.").await;
        *here.run_status.lock().unwrap() = Some(recorded(&format!("ordinary-{kind}-run-result")));
        *here.status.lock().unwrap() = recorded(&format!("ordinary-{kind}-send-status"));
        let id = receipt["result"]["effectId"].as_str().unwrap();
        assert!(app.sender.nudge(id));
        an_hour(&app).await;
        is_refused(&entry(&mut app).await, kind);
        // The app asks again under the same id, as after a lost answer.
        app.write("c-1", "Please check the logs.").await;
        an_hour(&app).await;
        is_refused(&entry(&mut app).await, kind);
        assert_eq!(here.got(), 1, "{kind}: sent again by itself");
    }
}

/// The answer to the first try got lost, so the same send is asked again and
/// answered with its final record.
#[tokio::test(start_paused = true)]
async fn a_repeat_that_names_the_refused_start_ends_the_message() {
    for kind in ["transient", "permanent"] {
        let (mut app, here) = app();
        here.away(true);
        let (_, receipt) = app.write("c-1", "Please check the logs.").await;
        assert_eq!(receipt["result"]["held"], true, "{receipt}");
        *here.run_status.lock().unwrap() = Some(recorded(&format!("ordinary-{kind}-run-result")));
        *here.accepted.lock().unwrap() = Some(recorded(&format!("ordinary-{kind}-send-repeat")));
        *here.status.lock().unwrap() = recorded(&format!("ordinary-{kind}-send-status"));
        here.away(false);
        an_hour(&app).await;
        is_refused(&entry(&mut app).await, kind);
        assert_eq!(here.got(), 1, "{kind}: sent again after its final answer");
    }
}

/// The head that names the oldest waiting message reads, and so does the one
/// after the wait.
#[test]
fn heads_around_a_wait_read() {
    for name in ["head-waiting", "head-after-wait"] {
        let head = recorded(name);
        assert_eq!(head.get("waiting_send").is_some(), name == "head-waiting");
        let kept = super::super::without_malformed_facts(&head);
        assert_eq!(*kept, head, "nothing of it is left out");
        super::super::head_meta(&head).unwrap();
    }
}
