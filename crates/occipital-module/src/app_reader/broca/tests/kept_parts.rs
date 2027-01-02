//! Earlier messages of a chat that its computer keeps aside: counted, listed,
//! saved and deleted over the whole chat, whichever of its sessions holds them.
//! The runner's answers are the contract's own samples.

use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

use serde_json::{json, Value};
use subc_client_rs::CallError;
use subc_protocol::{BindIdentity, Principal, RouteTarget};

use super::describe_with;
use super::phone_app::{App, Place};
use super::served_samples::Served;
use crate::app_reader::{chat_list, KEPT_PARTS, KEPT_PART_DROP, KEPT_PART_FILE, KEPT_PART_READ};

fn samples() -> Value {
    let file = "tests/data/llm-runner-kept-parts-v1/kept-parts.json";
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

fn keeps(place: &Place, parts: &[Value]) {
    let groups = [
        "transcript_reads",
        "read_display_facts",
        "live_events",
        "kept_parts",
    ];
    *place.route.describe.lock().unwrap() = Some(describe_with(&groups));
    let answer = json!({ "parts": parts });
    let mut kept = place.route.kept.lock().unwrap();
    kept.insert("session.kept_parts", Ok(answer));
}

fn refuses(place: &Place, op: &'static str, refusal: &Value) {
    let mut body = subc_protocol::ErrorBody::new(refusal["code"].as_str().unwrap(), "no");
    body.detail = Some(refusal["detail"].clone());
    place.route.kept.lock().unwrap().insert(op, Err(body));
}

/// A chat that changed its harness: its earlier session holds two parts, which
/// the one it has now doesn't know of, and the one it has now holds another.
fn switched() -> (App, Arc<Place>, Arc<Place>) {
    let mut app = App::new("kept-parts");
    // A paired phone, by its fingerprint.
    let phone = (
        Some(Principal::Reserved {
            module_id: "callosum".into(),
        }),
        RouteTarget::ManagementSurface {
            module_id: crate::MODULE_ID.into(),
        },
        None,
        Some(BindIdentity::new("fed-phone:0123abcd", "caller")),
        None,
    );
    app.served = Served::new("kept-parts", app.reader.clone()).on_route(phone);
    let before = app.places.here.clone();
    let now = app.switches();
    let listed = samples()["list"]["answer"]["parts"].clone();
    keeps(&before, listed.as_array().unwrap());
    let own = json!({"part": "kp_own", "bytes": 10, "kept_since_ms": 1_789_992_000_000_u64,
        "readable": true});
    keeps(&now, &[own]);
    let mut extra = now.route.head_extra.lock().unwrap();
    extra.insert("kept_parts".into(), json!(1));
    drop(extra);
    (app, before, now)
}

async fn answer(app: &mut App, method: &str, extra: Value) -> Value {
    let (_, reply) = app.ask(app.request(method, extra)).await;
    reply.get("result").cloned().unwrap_or(reply)
}

async fn counted(app: &mut App) -> Value {
    let chat = answer(app, chat_list::READ, json!({})).await;
    let entries = chat["entries"].as_array().unwrap().iter();
    let chat = entries.clone().find(|entry| entry["id"] == "chat").unwrap();
    chat["content"]["keptParts"].clone()
}

/// The names an app gets for the parts, oldest first.
async fn names(app: &mut App) -> Vec<Value> {
    let listed = answer(app, KEPT_PARTS, json!({})).await;
    let parts = listed["parts"].as_array().unwrap().iter();
    parts.map(|part| part["part"].clone()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_chat_counts_what_its_earlier_sessions_keep() {
    let (mut app, _, _) = switched();
    // Its own head says what its own session keeps, and the rest is asked for
    // when an app opens the chat.
    app.send(app.request(chat_list::WATCH, json!({}))).await;
    app.settle().await;
    assert_eq!(counted(&mut app).await, 3);

    let mut plain = App::new("kept-parts");
    plain.send(plain.request(chat_list::WATCH, json!({}))).await;
    plain.settle().await;
    assert_eq!(counted(&mut plain).await, Value::Null);
}

#[tokio::test(start_paused = true)]
async fn all_parts_of_a_chat_are_listed_by_their_time() {
    let (mut app, _, _) = switched();
    let listed = answer(&mut app, KEPT_PARTS, json!({})).await;
    assert_eq!(listed["can_drop"], true, "{listed}");
    let parts = listed["parts"].as_array().unwrap();
    let told = samples()["list"]["answer"]["parts"].clone();
    assert_eq!(parts.len(), 3);
    for (part, (bytes, readable)) in
        parts
            .iter()
            .zip([(734_003, true), (10, true), (52_110, false)])
    {
        assert_eq!(
            (&part["bytes"], &part["readable"]),
            (&json!(bytes), &json!(readable))
        );
    }
    assert_eq!(parts[2]["code"], told[1]["code"]);

    // An older prefrontal deletes none, and then no app offers it.
    app.places.drops.store(false, Ordering::SeqCst);
    let listed = answer(&mut app, KEPT_PARTS, json!({})).await;
    assert_eq!(listed["can_drop"], false);
}

#[tokio::test(start_paused = true)]
async fn a_part_is_saved_from_the_session_that_holds_it() {
    let (mut app, before, now) = switched();
    let samples = samples();
    {
        let mut kept = before.route.kept.lock().unwrap();
        kept.insert(
            "session.kept_part_file",
            Ok(samples["file"]["ready"].clone()),
        );
        kept.insert(
            "session.kept_part_read",
            Ok(samples["read"]["answer"].clone()),
        );
    }
    let part = names(&mut app).await.remove(0);
    let file = answer(&mut app, KEPT_PART_FILE, json!({ "part": part })).await;
    assert_eq!(file, samples["file"]["ready"]);
    let mut ask = samples["read"]["request"].clone();
    ask["part"] = part.clone();
    let read = answer(&mut app, KEPT_PART_READ, ask).await;
    assert_eq!(read, samples["read"]["answer"]);
    let asked = |place: &Place, method: &str| -> Vec<Value> {
        let calls = place.route.calls.lock().unwrap();
        let calls = calls.iter().filter(|call| call["method"] == method);
        calls.map(|call| call["params"].clone()).collect()
    };
    assert_eq!(
        asked(&before, "session.kept_part_file"),
        [samples["file"]["request"].clone()]
    );
    assert_eq!(
        asked(&before, "session.kept_part_read"),
        [samples["read"]["request"].clone()]
    );
    assert!(asked(&now, "session.kept_part_file").is_empty());

    for refusal in samples["refusals"].as_array().unwrap() {
        refuses(&before, "session.kept_part_file", refusal);
        let refused = answer(&mut app, KEPT_PART_FILE, json!({ "part": part })).await;
        assert_eq!(refused["code"], refusal["code"], "{refused}");
        let mut detail = refusal["detail"].clone();
        if detail.get("part").is_some() {
            detail["part"] = part.clone();
        }
        assert_eq!(refused["detail"], detail);
    }
}

#[tokio::test(start_paused = true)]
async fn prefrontal_deletes_a_part_and_the_chat_counts_anew() {
    let (mut app, before, _) = switched();
    app.send(app.request(chat_list::WATCH, json!({}))).await;
    app.settle().await;
    let part = names(&mut app).await.remove(0);
    let listed = samples()["list"]["answer"]["parts"].clone();
    keeps(&before, &[listed[1].clone()]);
    let dropped = answer(&mut app, KEPT_PART_DROP, json!({ "part": part })).await;
    assert_eq!(dropped, json!({"dropped": true}));
    let asked = app.places.dropped.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["method"], "chat.kept_part_drop");
    let params = &asked[0]["params"];
    assert_eq!(
        params["session"],
        json!({"runner": "broca", "harness": "broca", "session": super::phone_app::HERE})
    );
    assert_eq!(params["part"], "kp_example_1");
    assert_eq!(params["caller"]["device"], "0123abcd");
    app.settle().await;
    assert_eq!(counted(&mut app).await, 2);

    let refusal = json!({"code": "kept_part_gone", "message": "no",
        "detail": {"part": "kp_example_1"}});
    *app.places.drop_answer.lock().unwrap() = refusal;
    let refused = answer(&mut app, KEPT_PART_DROP, json!({ "part": part })).await;
    assert_eq!(refused["code"], "kept_part_gone");
    assert_eq!(refused["detail"]["part"], part);
}

/// Prefrontal's own recordings: the request it takes, and its answers and
/// refusals as the app gets them.
#[tokio::test(start_paused = true)]
async fn prefrontals_recorded_deletions_are_read() {
    let file = "tests/data/prefrontal-kept-part-drop-v1/exchanges.json";
    let recorded: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let (mut app, _, _) = switched();
    let part = names(&mut app).await.remove(0);
    answer(&mut app, KEPT_PART_DROP, json!({ "part": part })).await;
    let sent = app.places.dropped.lock().unwrap()[0].clone();
    let members =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    let taken = &recorded["deleted"]["request"];
    assert_eq!(sent["method"], taken["method"]);
    for at in ["/params", "/params/session", "/params/caller"] {
        let (sent, taken) = (sent.pointer(at).unwrap(), taken.pointer(at).unwrap());
        assert_eq!(members(sent), members(taken), "{at}");
    }

    for (name, told) in [
        ("deleted", Ok(true)),
        ("deleted-before", Ok(false)),
        ("deleted-in-a-left-session", Ok(true)),
        ("refused-by-the-runner", Err("not_deleted")),
        ("refused-device", Err("not_deleted")),
        ("refused-empty-part", Err("not_deleted")),
        ("refused-no-answer", Err("provider_unavailable")),
    ] {
        let case = &recorded[name];
        assert!(case.is_object(), "{name}");
        let reply = case["reply"].clone();
        let answer = match case["frame"].as_str().unwrap() {
            "response" => Ok(reply.to_string().into_bytes()),
            _ => Err(CallError::Module(serde_json::from_value(reply).unwrap())),
        };
        let read = super::super::kept_parts::dropped(answer);
        let read = read.map(|value| value["dropped"].as_bool().unwrap());
        assert_eq!(read.map_err(|error| error.code), told, "{name}");
    }
}

/// An app can write any session into a part's name. Only the chat's own count.
#[tokio::test(start_paused = true)]
async fn a_part_of_another_chat_is_never_touched() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let (mut app, _, _) = switched();
    let names = |place: Value| URL_SAFE_NO_PAD.encode(place.to_string());
    for (part, code) in [
        (
            names(json!(["broca", "another chat", "kp_1"])),
            "kept_part_gone",
        ),
        (
            names(json!(["pi", super::phone_app::HERE, "kp_1"])),
            "kept_part_gone",
        ),
        ("kp_example_1".into(), "invalid_params"),
    ] {
        for method in [KEPT_PART_FILE, KEPT_PART_DROP] {
            let refused = answer(&mut app, method, json!({ "part": part })).await;
            assert_eq!(refused["code"], code, "{method} {refused}");
        }
    }
    assert!(app.places.dropped.lock().unwrap().is_empty());
}

/// "None" is only said when every session of the chat was asked.
#[tokio::test(start_paused = true)]
async fn what_nobody_can_say_is_not_told_as_none() {
    let (mut app, before, _) = switched();
    let away = json!({"code": "session_restoring", "detail": {"reason": "waiting"}});
    refuses(&before, "session.kept_parts", &away);
    app.send(app.request(chat_list::WATCH, json!({}))).await;
    app.settle().await;
    assert_eq!(counted(&mut app).await, 1);
    let refused = answer(&mut app, KEPT_PARTS, json!({})).await;
    assert_eq!(refused["code"], "provider_unavailable", "{refused}");

    // It is asked again.
    keeps(
        &before,
        samples()["list"]["answer"]["parts"].as_array().unwrap(),
    );
    app.quiet(Duration::from_secs(15)).await;
    assert_eq!(counted(&mut app).await, 3);
}

#[tokio::test(start_paused = true)]
async fn a_runner_that_keeps_none_is_not_asked() {
    let mut app = App::new("kept-parts");
    let listed = answer(&mut app, KEPT_PARTS, json!({})).await;
    assert_eq!(listed, json!({"parts": [], "can_drop": false}));
}

/// What an app gets, as the sample set `chat-list-kept-parts-v1`.
#[tokio::test(start_paused = true)]
async fn the_kept_parts_samples_are_what_the_reader_serves() {
    let (mut app, before, _) = switched();
    let samples = samples();
    {
        let mut kept = before.route.kept.lock().unwrap();
        kept.insert(
            "session.kept_part_file",
            Ok(samples["file"]["ready"].clone()),
        );
        kept.insert(
            "session.kept_part_read",
            Ok(samples["read"]["answer"].clone()),
        );
    }
    let mut kept = Served::new("chat-list-kept-parts-v1", app.reader.clone());
    let mut keep = |name: &str, value: Value| {
        kept.keep_file(name, serde_json::to_vec_pretty(&value).unwrap());
    };
    app.send(app.request(chat_list::WATCH, json!({}))).await;
    app.settle().await;
    let chat = answer(&mut app, chat_list::READ, json!({})).await;
    let chat = super::chat_list_samples::steady(chat);
    let entries = chat["entries"].as_array().unwrap().iter();
    let state = entries.clone().find(|entry| entry["id"] == "chat").unwrap();
    keep("chat.json", json!({ "entries": [state] }));
    let listed = answer(&mut app, KEPT_PARTS, json!({})).await;
    let part = listed["parts"][0]["part"].clone();
    let asked = app.request(KEPT_PARTS, json!({}));
    keep("list.json", json!({"request": asked, "result": listed}));
    let mut read = samples["read"]["request"].clone();
    read["part"] = part.clone();
    for (name, method, extra) in [
        ("file.json", KEPT_PART_FILE, json!({ "part": part })),
        ("read.json", KEPT_PART_READ, read),
        ("drop.json", KEPT_PART_DROP, json!({ "part": part })),
    ] {
        let result = answer(&mut app, method, extra.clone()).await;
        keep(
            name,
            json!({"request": app.request(method, extra), "result": result}),
        );
    }
    let mut refusals = Vec::new();
    for refusal in samples["refusals"].as_array().unwrap() {
        refuses(&before, "session.kept_part_file", refusal);
        refusals.push(answer(&mut app, KEPT_PART_FILE, json!({ "part": part })).await);
    }
    keep("refusals.json", json!(refusals));
    kept.check();
}
