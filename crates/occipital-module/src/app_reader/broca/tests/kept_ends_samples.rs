//! The sample set `chat-list-kept-ends-v2`: a message that was accepted while its
//! runner couldn't take it, and that ended undelivered. Its entry in the chat says
//! what the last try met. Its README says what each file shows.

use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::phone_app::{App, HERE};
use crate::app_reader::chat_list;
use crate::app_reader::send::RunnerError;
use crate::app_reader::send_retry::RESEND_LIMIT_MS;

const SET: &str = "chat-list-kept-ends-v2";

#[tokio::test(start_paused = true)]
async fn folder_refusal_entries() {
    let set = "chat-list-folder-gone-v3";
    let read = |name: &str| -> Value {
        let file = format!("tests/data/broca-folder-missing-v1/{name}.json");
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    };
    let direct = read("session.send");
    let status = read("session.send_status");
    let run = read("run.status");
    let result = read("run.result");
    assert_eq!(result["run_id"], status["run_id"]);
    assert_eq!(result["error"], run["error"]);
    assert_eq!(run["error"]["detail"], direct["detail"]);
    let mut kept = App::new(set);
    for name in ["direct", "queued", "without-path"] {
        let mut app = App::new(set);
        let here = app.places.here.clone();
        here.sends_here.store(true, Ordering::SeqCst);
        let mut run = run.clone();
        if name == "without-path" {
            run["error"]["detail"]
                .as_object_mut()
                .unwrap()
                .remove("path");
        }
        if name == "direct" {
            *here.refuses.lock().unwrap() = Some(RunnerError::Refused {
                code: direct["code"].as_str().unwrap().into(),
                message: direct["message"].as_str().unwrap().into(),
                detail: Some(direct["detail"].clone()),
            });
        }
        let (_, reply) = app.write("c-1", "Please check the logs.").await;
        let shown = if name == "direct" {
            assert_eq!(reply["code"], "runner_refused", "{reply}");
            assert_eq!(reply["detail"]["path"], direct["detail"]["path"]);
            reply
        } else {
            *here.run_status.lock().unwrap() = Some(run.clone());
            *here.status.lock().unwrap() = status.clone();
            assert!(app
                .sender
                .nudge(reply["result"]["effectId"].as_str().unwrap()));
            app.settle().await;
            let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
            let shown = super::chat_list_samples::steady(reply["result"].clone());
            let entry = shown["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == "c-1")
                .unwrap();
            assert_eq!(entry["state"], "refused", "{entry}");
            let content = &entry["content"];
            assert_eq!(content["reason"], "start_refused");
            assert_eq!(content["runnerCode"], "invalid_params");
            assert_eq!(content["cause"], "workdir_missing");
            assert_eq!(content.get("path"), run["error"]["detail"].get("path"));
            shown
        };
        kept.served.keep_file(
            &format!("{name}.json"),
            serde_json::to_vec_pretty(&shown).unwrap(),
        );
    }
    kept.served.check();
}

/// Each file is a fresh read of the same example chat. The runner's send
/// answers are recorded; the chat and its stored message are invented.
#[tokio::test(start_paused = true)]
async fn account_wait_entries() {
    let data: Value = serde_json::from_slice(include_bytes!(
        "../../../../tests/data/thalamus-wait-for-account-v1/cases.json"
    ))
    .unwrap();
    let set = "chat-list-account-wait-v2";
    let mut kept = App::new(set);
    for (name, case) in [
        ("limit.json", "limit"),
        ("sign-in.json", "sign_in"),
        ("delivered.json", "delivered"),
    ] {
        let mut app = App::new(set);
        let here = app.places.here.clone();
        here.sends_here.store(true, Ordering::SeqCst);
        let sent = if case == "delivered" { "limit" } else { case };
        *here.accepted.lock().unwrap() = Some(data[sent]["send"].clone());
        *here.status.lock().unwrap() = data[sent]["status"].clone();
        let words = "And the hour before that?";
        let (_, receipt) = app.write("c-1", words).await;
        assert_eq!(receipt["result"]["ok"], true, "{receipt}");
        if case == "delivered" {
            let mut row = super::phone_app::message(4, "user", words);
            row["client_message_id"] = json!("c-1");
            here.route.entries.lock().unwrap().push(row);
            *here.status.lock().unwrap() = data[case].clone();
        }
        let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
        let shown = super::chat_list_samples::steady(reply["result"].clone());
        let entries = shown["entries"].as_array().unwrap();
        let mut matches = entries.iter().filter(|e| e["id"] == "c-1");
        let entry = matches.next().unwrap();
        assert!(matches.next().is_none());
        let wait = &entry["content"]["awaits"];
        match case {
            "limit" => assert_eq!(wait["nextMs"], 2_000_000, "{entry}"),
            "sign_in" => assert_eq!(wait["person"]["action"], "sign_in", "{entry}"),
            _ => {
                assert!(wait.is_null());
                assert_eq!(entry["ordinal"], 4, "{entry}");
            }
        }
        kept.served
            .keep_file(name, serde_json::to_vec_pretty(&shown).unwrap());
    }
    kept.served.check();
}

/// A new send has a deadline. An ordinary turn that has already started
/// instead waits for the check without opening a spending approval card.
#[tokio::test(start_paused = true)]
async fn spend_check_wait_entries() {
    let set = "chat-list-spend-check-v2";
    let mut kept = App::new(set);
    for (name, send, bounded) in [
        ("queued.json", true, true),
        ("paused.json", false, false),
        ("bounded.json", false, true),
    ] {
        let mut app = App::new(set);
        let here = app.places.here.clone();
        let since = 1_797_940_800_000_u64;
        let mut wait = json!({"party":"runner","reason":"spend_check","since_ms":since});
        if bounded {
            wait["deadline_ms"] = json!(since + 60_000);
        }
        if send {
            here.sends_here.store(true, Ordering::SeqCst);
            let pending = json!({"state":"pending","submission_id":"sub-1","send_awaits":wait});
            *here.accepted.lock().unwrap() = Some(pending.clone());
            *here.status.lock().unwrap() = pending;
            let (_, receipt) = app.write("c-1", "Please check the logs.").await;
            assert_eq!(receipt["result"]["ok"], true, "{receipt}");
        } else {
            *here.route.run_state.lock().unwrap() =
                json!({"run_id":"r0","state":"paused","reason":"spend_check","awaits":wait});
        }
        let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
        let shown = super::chat_list_samples::steady(reply["result"].clone());
        let id = if send { "c-1" } else { "chat" };
        let entry = shown["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .unwrap();
        let content = &entry["content"];
        let status = if send {
            assert_eq!(entry["state"], "waiting");
            content
        } else {
            let run = &content["lastRun"];
            assert_eq!(run["state"], "paused");
            assert_eq!(run["reason"], "spend_check");
            assert!(run.get("spendLimit").is_none());
            run
        };
        let wait = &status["awaits"];
        assert_eq!(wait["reason"], "spend_check");
        assert_eq!(wait["sinceMs"], since);
        assert_eq!(
            wait["deadlineMs"].as_u64(),
            bounded.then_some(since + 60_000)
        );
        kept.served
            .keep_file(name, serde_json::to_vec_pretty(&shown).unwrap());
    }
    kept.served.check();
}

/// A pending total isn't a spending limit. The runner owns the deadline;
/// opening the chat must not start another thirty seconds.
#[tokio::test(start_paused = true)]
async fn spending_unsettled_entries() {
    let set = "chat-list-spending-unsettled-v2";
    let sample: Value = serde_json::from_str(
        cortexkit_role_llm_runner::vectors::file("spending-unsettled.json").unwrap(),
    )
    .unwrap();
    let code = "spending_unsettled";
    let mut kept = App::new(set);
    for case in ["paused", "queued", "unsent", "stored"] {
        let mut app = App::new(set);
        let here = app.places.here.clone();
        let run = &sample["run_result"];
        if case == "paused" {
            *here.route.run_state.lock().unwrap() = sample["head"]["last_run_state"].clone();
        } else {
            here.sends_here.store(true, Ordering::SeqCst);
            let pending = &sample["pending_send"];
            *here.accepted.lock().unwrap() = Some(pending.clone());
            *here.status.lock().unwrap() = pending.clone();
            let text = "Please check the logs.";
            let (_, receipt) = app.write("c-1", text).await;
            assert_eq!(receipt["result"]["ok"], true);
            if case != "queued" {
                *here.route.run_state.lock().unwrap() = json!({"run_id":run["run_id"],"state":"error","reason":"error","awaits":run["awaits"]});
                super::session_facts::set_head(&here.route, "last_run_error", run["error"].clone());
                *here.run_status.lock().unwrap() = Some(run.clone());
                if case == "stored" {
                    let mut row = super::phone_app::message(4, "user", text);
                    row["client_message_id"] = json!("c-1");
                    here.route.entries.lock().unwrap().push(row);
                    *here.status.lock().unwrap() = json!({"state":"finished","run_id":run["run_id"],"delivered":{"as":"turn","ref":run["run_id"]}});
                } else {
                    *here.status.lock().unwrap() = sample["send_status"].clone();
                }
                assert!(app
                    .sender
                    .nudge(receipt["result"]["effectId"].as_str().unwrap()));
                app.settle().await;
            }
        }
        let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
        let shown = super::chat_list_samples::steady(reply["result"].clone());
        let entries = shown["entries"].as_array().unwrap();
        let chat = &entries.iter().find(|e| e["id"] == "chat").unwrap()["content"]["lastRun"];
        assert!(chat.get("spendLimit").is_none());
        let person = || entries.iter().find(|e| e["id"] == "c-1").unwrap();
        if case == "paused" || case == "queued" {
            let wait = if case == "paused" {
                assert_eq!(chat["reason"], code);
                &chat["awaits"]
            } else {
                assert_eq!(person()["state"], "waiting");
                &person()["content"]["awaits"]
            };
            assert_eq!(wait["reason"], code);
            assert_eq!(wait["sinceMs"], 1_900_000_000_000_u64);
            assert_eq!(wait["deadlineMs"], 1_900_000_030_000_u64);
        } else {
            assert_eq!(chat["error"]["providerCode"], code);
            if case == "stored" {
                assert_eq!(person()["ordinal"], 4);
                assert_ne!(person()["state"], "refused");
            } else {
                assert_eq!(person()["state"], "refused");
                assert_eq!(person()["content"]["runnerCode"], code);
            }
        }
        kept.served.keep_file(
            &format!("{case}.json"),
            serde_json::to_vec_pretty(&shown).unwrap(),
        );
    }
    kept.served.check();
}

/// A timeout ends the run either way. Only the receipt tells whether the
/// person's words still need sending. The final `session.head` replies are assembled
/// from the recorded run status; the stored message is invented.
#[tokio::test]
async fn spend_check_end_entries() {
    let set = "chat-list-spend-check-end-v2";
    let read = |file: &str| -> Value {
        let path = format!("tests/data/broca-spend-check-v1/{file}.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let mut kept = App::new(set);
    for case in ["started", "unstarted"] {
        let mut app = App::new(set);
        let here = app.places.here.clone();
        here.sends_here.store(true, Ordering::SeqCst);
        let end = read(&format!("{case}.session.send_status"));
        let run = read(&format!("{case}.run.status"));
        *here.accepted.lock().unwrap() = Some(read("queued.session.send"));
        *here.status.lock().unwrap() = read("queued.session.send_status");
        *here.run_status.lock().unwrap() = Some(run.clone());
        let words = "Please check the logs.";
        let (_, receipt) = app.write("c-1", words).await;
        assert_eq!(receipt["result"]["ok"], true);
        if case == "started" {
            let mut row = super::phone_app::message(4, "user", words);
            row["client_message_id"] = json!("c-1");
            here.route.entries.lock().unwrap().push(row);
        }
        *here.route.run_state.lock().unwrap() = json!({"run_id":end["run_id"],"state":run["state"],"reason":"error","awaits":run["awaits"]});
        super::session_facts::set_head(&here.route, "last_run_error", run["error"].clone());
        *here.status.lock().unwrap() = end;
        assert!(app
            .sender
            .nudge(receipt["result"]["effectId"].as_str().unwrap()));
        let shown = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
                let shown = super::chat_list_samples::steady(reply["result"].clone());
                if shown["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["id"] == "c-1" && e["state"] != "waiting")
                {
                    break shown;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let entries = shown["entries"].as_array().unwrap();
        let chat = entries.iter().find(|e| e["id"] == "chat").unwrap();
        let code = "spend_check_unavailable";
        assert_eq!(
            chat["content"]["lastRun"]["error"]["providerCode"], code,
            "{chat}"
        );
        let mut person = entries.iter().filter(|e| e["id"] == "c-1");
        let entry = person.next().unwrap();
        assert!(person.next().is_none());
        if case == "started" {
            assert_eq!(entry["ordinal"], 4);
            assert_ne!(entry["state"], "refused");
        } else {
            assert_eq!(entry["state"], "refused");
            assert_eq!(entry["content"]["runnerCode"], code);
            assert_eq!(entry["content"]["reason"], code);
        }
        kept.served.keep_file(
            &format!("{case}.json"),
            serde_json::to_vec_pretty(&shown).unwrap(),
        );
    }
    kept.served.check();
}

#[tokio::test(start_paused = true)]
async fn pool_reset_entries() {
    let set = "chat-list-pool-reset-v2";
    let mut kept = App::new(set);
    let examples: Value =
        serde_json::from_str(cortexkit_role_llm_runner::vectors::file("pool-reset.json").unwrap())
            .unwrap();
    let cases = examples["answers"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let expected = match name {
            "first_known_reset" => {
                json!({"accounts":2,"resetsAtMs":1900000300000_i64,"limitWindow":"five_hour"})
            }
            "multiple_accounts_no_time" => json!({"accounts":2}),
            "one_account_no_time" => json!({"accounts":1}),
            _ => Value::Null,
        };
        let raw = &case["refusal"];
        let refusal = crate::app_reader::send::refused(
            raw["code"].as_str().unwrap(),
            raw["message"].as_str().unwrap(),
            raw.get("detail"),
        );
        let direct = json!({"code":refusal.code,"detail":refusal.detail,"message":refusal.message});
        assert_eq!(direct["detail"]["poolReset"], expected);
        assert_eq!(
            direct["detail"]["retryAfterMs"].as_u64(),
            (name == "first_known_reset").then_some(5000)
        );
        let mut sample = json!({"direct":direct});
        for paused in [true, false] {
            let mut app = App::new(set);
            let here = app.places.here.clone();
            here.sends_here.store(true, Ordering::SeqCst);
            app.now.store(1900000000000, Ordering::SeqCst);
            let pending = json!({"state":"pending","submission_id":"sub-1","send_awaits":case["send_awaits"]});
            *here.accepted.lock().unwrap() = Some(pending.clone());
            *here.status.lock().unwrap() = pending;
            let (_, receipt) = app.write("c-1", "Please check the logs.").await;
            assert_eq!(receipt["result"]["ok"], true);
            if paused {
                *here.route.run_state.lock().unwrap() = json!({"run_id":"r0","state":"paused","reason":"account_limit","awaits":case["awaits"]});
            } else {
                *here.route.run_state.lock().unwrap() =
                    json!({"run_id":"r1","state":"error","reason":"error"});
                super::session_facts::set_head(
                    &here.route,
                    "last_run_error",
                    case["last_run_error"].clone(),
                );
                *here.run_status.lock().unwrap() =
                    Some(json!({"state":"error","error":case["error"]}));
                *here.status.lock().unwrap() =
                    json!({"state":"not_delivered","reason":"routing_refused","run_id":"r1"});
                assert!(app
                    .sender
                    .nudge(receipt["result"]["effectId"].as_str().unwrap()));
            }
            let shown = tokio::time::timeout(std::time::Duration::from_secs(30), async {
                loop {
                    let (_, reply) = app.ask(app.request(chat_list::READ, json!({}))).await;
                    let shown = super::chat_list_samples::steady(reply["result"].clone());
                    if shown["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|e| e["id"] == "c-1" && (paused || e["state"] == "refused"))
                    {
                        break shown;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let content = |id: &str| {
                &shown["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["id"] == id)
                    .unwrap()["content"]
            };
            let run = &content("chat")["lastRun"];
            let send = content("c-1");
            if paused {
                for wait in [&run["awaits"], &send["awaits"]] {
                    assert_eq!(wait["poolReset"], expected, "{name}: {shown}");
                    assert_eq!(wait["nextMs"], case["awaits"]["next_ms"]);
                }
            } else {
                assert_eq!(run["error"]["poolReset"], expected, "{name}: {shown}");
                assert_eq!(run["error"]["resetsAtMs"], case["error"]["resets_at_ms"]);
                assert_eq!(send["poolReset"], expected);
                assert_eq!(send["retryAfterMs"], 86400000);
            }
            sample[if paused { "waiting" } else { "ended" }] = shown;
        }
        kept.served.keep_file(
            &format!("{name}.json"),
            serde_json::to_vec_pretty(&sample).unwrap(),
        );
    }
    kept.served.check();
}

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
                "cause": "workdir_missing", "path":"/home/mara/meadow"}),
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
        for member in ["reason", "runnerCode", "cause", "retryAfterMs", "path"] {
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
