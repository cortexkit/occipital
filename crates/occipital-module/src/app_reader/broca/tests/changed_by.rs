//! A person's message that a module they allowed changed before the model got
//! it (llm-runner 0.10.71, `pre_user_replace`): the apps are told which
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
