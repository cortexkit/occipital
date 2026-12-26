//! The sample set `chat-list-kept-ends-v1`: a message that was accepted while its
//! runner couldn't take it, and that ended undelivered. Its entry in the chat says
//! what the last try met. Its README says what each file shows.

use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::event_cases::{App, HERE};
use crate::app_reader::chat_list;
use crate::app_reader::send::RunnerError;
use crate::app_reader::send_retry::RESEND_LIMIT_MS;

const SET: &str = "chat-list-kept-ends-v1";

fn refusal(code: &str, detail: Option<Value>) -> Option<RunnerError> {
    Some(RunnerError::Refused {
        code: code.into(),
        message: "Written for the person.".into(),
        detail,
    })
}

#[tokio::test(start_paused = true)]
async fn the_kept_ends_samples_are_what_the_reader_serves() {
    let gone = json!({"field": "scope", "problem": "workdir_missing",
        "path": "/home/mara/meadow"});
    let mut kept = App::new(SET);
    for (name, refuses, ends_at_once, told) in [
        (
            "nobody-there.json",
            None,
            false,
            json!({"reason": "runner_unavailable"}),
        ),
        (
            "moving.json",
            refusal("session_moving", None),
            false,
            json!({"reason": "session_moving"}),
        ),
        (
            "folder-gone.json",
            refusal("invalid_params", Some(gone)),
            true,
            json!({"reason": "runner_refused", "runnerCode": "invalid_params",
                "cause": "workdir_missing"}),
        ),
    ] {
        let mut app = App::new(SET);
        let here = app.places.here.clone();
        here.sends_here.store(true, Ordering::SeqCst);
        here.away(true);
        let (_, sent) = app.write("c-1", "And the hour before that?").await;
        assert_eq!(sent["result"]["held"], true, "{name}: {sent}");
        if refuses.is_some() {
            *here.refuses.lock().unwrap() = refuses;
            here.away(false);
            app.sender.resend_kept_now(HERE).await;
            here.away(true);
        }
        if !ends_at_once {
            app.now.fetch_add(RESEND_LIMIT_MS, Ordering::SeqCst);
            app.sender.resend_kept_now(HERE).await;
        }
        here.away(false);

        let ask = app.request(chat_list::READ, json!({}));
        let (_, reply) = app.ask(ask).await;
        let entries = reply["result"]["entries"].as_array().unwrap();
        let entry = entries.iter().find(|entry| entry["id"] == "c-1").unwrap();
        assert_eq!(entry["state"], "refused", "{name}: {entry}");
        for member in ["reason", "runnerCode", "cause", "retryAfterMs"] {
            assert_eq!(entry["content"][member], told[member], "{name}: {entry}");
        }
        let shown = super::chat_list_samples::steady(json!({ "entries": [entry] }));
        let shown = serde_json::to_vec_pretty(&shown).unwrap();
        kept.served.keep_file(name, shown);
    }
    kept.served.check();
}

/// A message waits for its runner when the person puts the agent to sleep. With the
/// runner back it waits on, an hour later as well, until the agent wakes. The
/// answers are the sample set `chat-list-asleep-v1`.
#[tokio::test(start_paused = true)]
async fn the_asleep_samples_are_what_the_reader_serves() {
    use crate::app_reader::sleep::Sleep;
    let mut app = App::new("chat-list-asleep-v1");
    let here = app.places.here.clone();
    here.sends_here.store(true, Ordering::SeqCst);
    here.away(true);
    app.write("c-1", "And the hour before that?").await;
    let slept = app.now.fetch_add(60_000, Ordering::SeqCst) + 60_000;
    *here.sleep.lock().unwrap() = Some(Sleep {
        asleep: true,
        since_ms: Some(slept),
    });
    here.away(false);
    for (name, later, wakes) in [
        ("asleep.json", 0, false),
        ("an-hour-later.json", 3_600_000, false),
        ("awake.json", 0, true),
    ] {
        app.now.fetch_add(later, Ordering::SeqCst);
        if wakes {
            *here.sleep.lock().unwrap() = Some(Sleep {
                asleep: false,
                since_ms: None,
            });
        }
        app.sender.resend_kept_now(HERE).await;
        assert_eq!(here.got(), usize::from(wakes), "{name}");
        app.settle().await;
        let ask = app.request(chat_list::READ, json!({}));
        let (_, reply) = app.ask(ask).await;
        let entries = reply["result"]["entries"].as_array().unwrap();
        let entry = entries.iter().find(|entry| entry["id"] == "c-1").unwrap();
        assert_eq!(entry["state"], "waiting", "{name}: {entry}");
        let content = &entry["content"];
        let reason = &content["awaits"]["reason"];
        assert_eq!(*reason == "agent_asleep", !wakes, "{name}: {entry}");
        assert_eq!(content["held"].is_object(), !wakes, "{name}: {entry}");
        let shown = super::chat_list_samples::steady(json!({ "entries": [entry] }));
        let shown = serde_json::to_vec_pretty(&shown).unwrap();
        app.served.keep_file(name, shown);
    }
    app.served.check();
}

/// A message that waits as long as it takes, because the person, an account or the
/// backup ends what the runner refused it for. An hour later it still waits, and it
/// goes out when the runner takes it. The entries are the sample set
/// `chat-list-holds-v1`.
#[tokio::test(start_paused = true)]
async fn the_holds_samples_are_what_the_reader_serves() {
    const SET: &str = "chat-list-holds-v1";
    let folder = json!({"reason": "needs_folder", "folder": "/home/mara/meadow"});
    let paused = |reason: &str| refusal("run_paused", Some(json!({"reason": reason})));
    let mut kept = App::new(SET);
    for (name, refuses, wait) in [
        (
            "from-the-backup.json",
            refusal("session_restoring", Some(folder)),
            json!({"party": "person", "reason": "session_restoring", "cause": "needs_folder",
                "path": "/home/mara/meadow"}),
        ),
        (
            "paused-for-a-sign-in.json",
            paused("auth_required"),
            json!({"party": "person", "reason": "run_paused", "cause": "auth_required"}),
        ),
        (
            "paused-at-a-limit.json",
            paused("account_limit"),
            json!({"party": "runner", "reason": "run_paused", "cause": "account_limit"}),
        ),
        (
            "locked-vault.json",
            refusal("transient", Some(json!({"cause": "key_unavailable"}))),
            json!({"party": "person", "reason": "key_unavailable"}),
        ),
    ] {
        let mut app = App::new(SET);
        let here = app.places.here.clone();
        here.sends_here.store(true, Ordering::SeqCst);
        here.away(true);
        app.write("c-1", "And the hour before that?").await;
        *here.refuses.lock().unwrap() = refuses;
        here.away(false);
        for later in [0, 3_600_000] {
            app.now.fetch_add(later, Ordering::SeqCst);
            app.sender.resend_kept_now(HERE).await;
            app.settle().await;
        }
        let ask = app.request(chat_list::READ, json!({}));
        let (_, reply) = app.ask(ask).await;
        let entries = reply["result"]["entries"].as_array().unwrap();
        let entry = entries.iter().find(|entry| entry["id"] == "c-1").unwrap();
        assert_eq!(entry["state"], "waiting", "{name}: {entry}");
        let mut told = entry["content"]["awaits"].clone();
        let since = told.as_object_mut().unwrap().remove("sinceMs");
        assert!(since.is_some(), "{name}: {entry}");
        assert_eq!(told, wait, "{name}: {entry}");
        let shown = super::chat_list_samples::steady(json!({ "entries": [entry] }));
        kept.served
            .keep_file(name, serde_json::to_vec_pretty(&shown).unwrap());

        *here.refuses.lock().unwrap() = None;
        app.sender.resend_kept_now(HERE).await;
        app.quiet(std::time::Duration::from_secs(1)).await;
        assert_eq!(here.got(), 1, "{name}");
    }
    kept.served.check();
}
