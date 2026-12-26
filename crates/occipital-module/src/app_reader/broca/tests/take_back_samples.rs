//! The sample set for taking back a message that waits,
//! `phone-chat-take-back-v2`: the chat that offers it, and each answer of
//! `session.chat_take_back`, served through the reader's frame loop on a
//! paired phone's route. Its README says what each file shows.

use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::event_cases::App;
use crate::app_reader::send::RunnerError;
use crate::app_reader::{chat_list, TAKE_BACK};

async fn keep(app: &mut App, name: &str, request: Value) -> Value {
    let (_, reply) = app.ask(request.clone()).await;
    let bytes = reply.to_string().into_bytes();
    app.served.keep(name, &request, bytes);
    reply
}

#[tokio::test(start_paused = true)]
async fn the_take_back_samples_are_what_the_reader_serves() {
    let mut app = App::new("phone-chat-take-back-v2");
    let here = app.places.here.clone();
    here.sends_here.store(true, Ordering::SeqCst);
    let grant = json!({"sender": {"modes": ["steer", "idle_start"], "interrupt": true,
        "owner": false}});
    *here.route.head_extra.lock().unwrap() = grant.as_object().unwrap().clone();
    let offers = |groups: &[&str]| {
        let mut all = vec!["transcript_reads", "read_display_facts", "live_events"];
        all.extend(groups);
        *here.route.describe.lock().unwrap() = Some(super::describe_with(&all));
    };
    offers(&["retract", "retract_own_send"]);
    for id in ["c-1", "c-2"] {
        app.write(id, "And the hour before that?").await;
    }

    let ask = app.request(chat_list::READ, json!({"count": 2}));
    let (_, reply) = app.ask(ask).await;
    let entries = reply["result"]["entries"].as_array().unwrap();
    let of = |id: &str| entries.iter().find(|entry| entry["id"] == id).unwrap();
    assert_eq!(of("c-1")["state"], "waiting", "{reply}");
    let chat = entries
        .iter()
        .find(|entry| entry["kind"] == "chat")
        .unwrap();
    assert_eq!(chat["content"]["sender"]["takeBack"], true, "{chat}");
    // The two entries alone, with the numbers that differ in every run set.
    let shown = super::chat_list_samples::steady(json!({"entries": [of("c-1"), chat]}));
    let shown = serde_json::to_vec_pretty(&shown).unwrap();
    app.served.keep_file("01-chat.json", shown);

    let take = |app: &App, id: &str| app.request(TAKE_BACK, json!({ "ids": [id] }));
    let request = take(&app, "c-1");
    let gone = json!({"gone": ["c-1"], "stays": {}});
    let reply = keep(&mut app, "02-gone", request.clone()).await;
    assert_eq!(reply["result"], gone);
    let reply = keep(&mut app, "03-asked-again", request).await;
    assert_eq!(reply["result"], gone);
    let late = app.request(
        crate::app_reader::SEND,
        json!({"clientMessageId": "c-1", "text": "And the hour before that?", "mode": "queue"}),
    );
    let reply = keep(&mut app, "04-its-send-comes-late", late).await;
    assert_eq!(reply["result"]["code"], "taken_back", "{reply}");

    let request = take(&app, "c-2");
    let stays = |why: &str| json!({"gone": [], "stays": {"c-2": why}});
    here.away(true);
    let reply = keep(&mut app, "05-unavailable", request.clone()).await;
    assert_eq!(reply["result"], stays("unavailable"));
    here.away(false);
    *here.withdraws.lock().unwrap() = Err(RunnerError::Refused {
        code: "scope_owner_mismatch".into(),
        message: "only the session's owner".into(),
        detail: None,
    });
    let reply = keep(&mut app, "06-unsupported", request.clone()).await;
    assert_eq!(reply["result"], stays("unsupported"));
    *here.withdraws.lock().unwrap() = Err(RunnerError::Unreachable("route lost".into()));
    let reply = keep(&mut app, "07-unknown", request.clone()).await;
    assert_eq!(reply["result"], stays("unknown"));
    *here.withdraws.lock().unwrap() = Ok(json!("already_started"));
    let reply = keep(&mut app, "08-delivered", request).await;
    assert_eq!(reply["result"], stays("delivered"));

    // A runner that can't isn't offered.
    let mut other = App::new("phone-chat-take-back-v2");
    let there = other.places.here.clone();
    there.sends_here.store(true, Ordering::SeqCst);
    *there.route.head_extra.lock().unwrap() = grant.as_object().unwrap().clone();
    let ask = other.request(chat_list::READ, json!({}));
    let (_, reply) = other.ask(ask).await;
    let entries = reply["result"]["entries"].as_array().unwrap();
    let chat = entries
        .iter()
        .find(|entry| entry["kind"] == "chat")
        .unwrap();
    assert!(chat["content"]["sender"].is_object(), "{chat}");
    assert!(
        chat["content"]["sender"].get("takeBack").is_none(),
        "{chat}"
    );

    app.served.check();
}

/// The chat says whether "Stop everything" can be offered: its runner serves it,
/// and the session's plan lets the app stop a turn. The three answers are the
/// sample set `chat-list-stop-all-v1`.
#[tokio::test(start_paused = true)]
async fn a_chat_offers_stop_everything_only_where_its_runner_can() {
    const SET: &str = "chat-list-stop-all-v1";
    let mut kept = App::new(SET);
    for (name, served, granted) in [
        ("offered.json", true, true),
        ("not-offered.json", false, true),
        ("not-allowed.json", true, false),
    ] {
        let mut app = App::new(SET);
        let here = app.places.here.clone();
        here.sends_here.store(true, Ordering::SeqCst);
        let head = json!({"sender": {"modes": ["idle_start"], "interrupt": granted,
            "owner": false}});
        *here.route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
        let mut groups = vec!["transcript_reads", "read_display_facts", "live_events"];
        if served {
            groups.extend([
                "run_cancel",
                "delivery_order",
                "run_cancel_by_interrupt",
                "stop_all",
            ]);
        }
        *here.route.describe.lock().unwrap() = Some(super::describe_with(&groups));
        let ask = app.request(chat_list::READ, json!({}));
        let (_, reply) = app.ask(ask).await;
        let entries = reply["result"]["entries"].as_array().unwrap();
        let mut chat = entries.iter().filter(|entry| entry["kind"] == "chat");
        let chat = chat.next().unwrap();
        let sender = &chat["content"]["sender"];
        assert_eq!(sender["stopAll"], served && granted, "{name}: {sender}");
        let shown = super::chat_list_samples::steady(json!({ "entries": [chat] }));
        let shown = serde_json::to_vec_pretty(&shown).unwrap();
        kept.served.keep_file(name, shown);
    }
    kept.served.check();
}
