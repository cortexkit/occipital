//! A person's message that a module they allowed changed before the model got
//! it (llm-runner 0.10.72, `pre_user_replace`): the apps are told which
//! modules did, on the message itself.

use super::*;

#[tokio::test]
async fn a_message_names_the_modules_that_changed_it() {
    let route = FakeRoute::new();
    let said = |ordinal: u64, role: &str, text: &str| {
        json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
            "message": {"role": role, "content": [{"type": "text", "text": text}]}})
    };
    let mut changed = said(1, "user", "Look at [name removed]'s contract.");
    changed["changed_by"] = json!(["redactor", "glossary"]);
    changed["client_message_id"] = json!("app-1");
    // Only a message of the person's can carry it.
    let mut reply = said(2, "assistant", "I have read it.");
    reply["changed_by"] = json!(["redactor"]);
    let mut none = said(3, "user", "Thanks.");
    none["changed_by"] = json!([]);
    *route.entries.lock().unwrap() = vec![changed, reply, none];
    *route.run_state.lock().unwrap() = Value::Null;
    let (_, app) = serving(route);
    let ask = json!({"session": "alfonso:s1", "harness": "broca"});
    let list = crate::app_reader::chat_list::read(&app, &ask)
        .await
        .unwrap();
    let named: Vec<(&Value, &Value)> = list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["message"].is_string())
        .map(|entry| (&entry["id"], &entry["content"]["changedBy"]))
        .collect();
    let modules = json!(["redactor", "glossary"]);
    let (first, second, third) = (json!("app-1"), json!("m2#k0"), json!("m3"));
    let none = Value::Null;
    assert_eq!(
        named,
        [(&first, &modules), (&second, &none), (&third, &none)],
        "{list}"
    );
}

/// Model Runner's recording of a chat whose person allowed two modules to change
/// their messages (`broca-changed-by-v1`): one module changed the first message,
/// both the second, none the third. What the chat list answers is the apps'
/// sample set `chat-list-changed-by-v1`.
#[tokio::test]
async fn the_recorded_changed_messages_name_their_modules() {
    super::antigravity_samples::keeps_checksums("broca-changed-by-v1", "e4b83a00eacc8eaa", 3);
    let recorded = |op: &str| -> Value {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/broca-changed-by-v1")
            .join(format!("session.{op}.reply.json"));
        let body: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        body["result"].clone()
    };
    let route = FakeRoute::new();
    let mut messages = recorded("read")["messages"].as_array().unwrap().clone();
    // The recording's messages came straight from the chat's owner; the apps'
    // come from this module.
    for message in &mut messages {
        if message["sender"] == "owner" {
            message["sender"] = json!("occipital");
        }
    }
    *route.entries.lock().unwrap() = messages;
    *route.run_state.lock().unwrap() = recorded("head")["last_run_state"].clone();
    let (_, app) = serving(route);
    for view in ["full", "simple"] {
        let ask = json!({"session": "alfonso:s1", "harness": "broca", "view": view});
        let list = crate::app_reader::chat_list::read(&app, &ask)
            .await
            .unwrap();
        let entries = list["entries"].as_array().unwrap();
        let told: Vec<(&str, &str, &Value)> = entries
            .iter()
            .filter(|entry| entry["kind"] == "person")
            .map(|entry| {
                let content = &entry["content"];
                let text = content["text"].as_str().unwrap();
                (entry["id"].as_str().unwrap(), text, &content["changedBy"])
            })
            .collect();
        let (one, two) = (json!(["hide-phones"]), json!(["hide-phones", "translate"]));
        let expected = [
            ("app-one", "Please call [phone].", &one),
            ("app-two", "Say guten Morgen to [phone].", &two),
            ("app-none", "Thank you.", &Value::Null),
        ];
        assert_eq!(told, expected, "{view}");
        let replies = entries.iter().filter(|entry| entry["kind"] != "person");
        assert!(
            replies.clone().count() > 0
                && replies
                    .into_iter()
                    .all(|entry| entry["content"].get("changedBy").is_none()),
            "{list}"
        );
        let kept = super::chat_list_samples::steady(list.clone());
        super::chat_list_samples::keep_in("chat-list-changed-by-v1", view, &kept);
    }
}

/// The same on Third-Party Harnesses' real hosts (`thalamus-changed-by-v1.1`,
/// without its move packages): the page and the live feed name the module on
/// the same message, and every frame around it is read.
#[tokio::test(start_paused = true)]
async fn the_hosts_changed_messages_name_their_module() {
    super::antigravity_samples::keeps_checksums("thalamus-changed-by-v1.1", "1e55cadfbd625dce", 33);
    for host in ["opencode2", "pi", "claude-code", "antigravity"] {
        let recorded = |op: &str| -> Value {
            let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/thalamus-changed-by-v1.1")
                .join(host)
                .join(format!("{op}.reply.json"));
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
        };
        let mut read = recorded("session-read");
        let mut events: Vec<Value> = serde_json::from_value(recorded("session-subscribe")).unwrap();
        // A frame with `"event": null` has no event, like one without it.
        for frame in &mut events {
            if frame.get("event").is_none() {
                frame["event"] = Value::Null;
            }
        }
        let changed: Vec<Value> = events
            .iter()
            .filter(|frame| frame["event"]["changed_by"].is_array())
            .map(|frame| frame["event"]["mid"].clone())
            .collect();
        let messages = read["messages"].as_array_mut().unwrap();
        let (one, others) = messages
            .iter_mut()
            .partition::<Vec<_>, _>(|message| message["changed_by"].is_array());
        let [message] = one.try_into().unwrap();
        assert!(others.len() > 1);
        assert_eq!(changed, [message["mid"].clone(), message["mid"].clone()]);
        // The recording's message came from another module; the apps' come
        // from this one.
        message["sender"] = json!("occipital");
        let mid = message["mid"].clone();

        let (app, route) = super::ordered_samples::plain_chat(host);
        super::ordered_samples::store(&route, &read);
        let session = super::say_samples::SESSION;
        let ask = json!({"session": session, "harness": host, "count": 50});
        let list = crate::app_reader::chat_list::read(&app, &ask)
            .await
            .unwrap();
        let named: Vec<(&Value, &Value)> = list["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["content"]["changedBy"].is_array())
            .map(|entry| (&entry["message"], &entry["content"]["changedBy"]))
            .collect();
        assert_eq!(named, [(&mid, &json!(["key-guard"]))], "{host}: {list}");

        let (app, route) = super::ordered_samples::plain_chat(host);
        let mut served = super::served_samples::Served::new("unused", app);
        let watched =
            super::ordered_samples::watch_case_on(&mut served, &route, host, host, 1, &events)
                .await;
        let frames: Vec<Value> = watched
            .iter()
            .flat_map(|body| {
                let frames = super::served_samples::decoded(body)["frames"].clone();
                frames.as_array().cloned().unwrap_or_default()
            })
            .collect();
        let count = |kind: &str, phase: &Value| {
            let frames = frames.iter().map(|sequenced| &sequenced["frame"]);
            frames
                .filter(|frame| frame["kind"] == kind && frame["phase"] == *phase)
                .count()
        };
        assert_eq!(count("display_gap", &Value::Null), 0, "{host}: {frames:?}");
        for phase in ["running", "answered"] {
            assert_eq!(count("tool", &json!(phase)), 1, "{host}: {frames:?}");
        }
    }
}
