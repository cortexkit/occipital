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
