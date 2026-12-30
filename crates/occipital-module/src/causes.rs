//! Chat reads and watches only. The same outer code on a send can mean the
//! message already left this computer, so read advice must not follow it.

use cortexkit_causes::{Cause, CauseList, Causes};
use occipital_app_reader::source::ReadError;
use serde_json::Value;
use std::sync::OnceLock;

pub(crate) const LIST: &str = include_str!("../causes-occipital.json");

pub(crate) fn chat_detail(error: &ReadError) -> Option<Value> {
    static DEFINITIONS: OnceLock<Option<CauseList>> = OnceLock::new();
    let detail = error.detail.clone();
    if detail
        .as_ref()
        .is_some_and(|d| !d.is_object() || d.get("causes").is_some())
    {
        return detail;
    }
    // Keep an existing specific cause, such as a missing folder on restore,
    // rather than hiding it behind a more general connection message.
    let code = match error.code {
        "provider_unavailable" if detail.is_none() => "chat_unavailable",
        other => other,
    };
    let list = DEFINITIONS.get_or_init(|| CauseList::parse(LIST).ok());
    let Some(def) = list
        .as_ref()
        .and_then(|list| list.causes.iter().find(|c| c.code == code))
    else {
        return detail;
    };
    Some(Causes::from(Cause::new(code, def.group.clone())).add_to_detail(detail))
}

#[test]
fn chat_causes_match_the_released_list_and_keep_existing_facts() {
    let list = CauseList::parse(LIST).unwrap();
    assert_eq!(list.to_json(), LIST);
    assert_eq!(list.owner, crate::manifest::MODULE_ID);
    for def in &list.causes {
        let code = match def.code.as_str() {
            "chat_unavailable" => "provider_unavailable",
            "session_unknown" => "session_unknown",
            "chat_not_readable" => "chat_not_readable",
            "watch_capacity" => "watch_capacity",
            "module_stopping" => "module_stopping",
            other => panic!("missing case for {other}"),
        };
        let detail = chat_detail(&ReadError::new(code, "diagnostic")).unwrap();
        let cause: Cause = serde_json::from_value(detail["causes"][0].clone()).unwrap();
        assert_eq!(cause.code, def.code);
        list.allows(&cause).unwrap();
    }
    let original = serde_json::json!({"cause":"session_restoring","reason":"needs_folder"});
    let error = ReadError::new("provider_unavailable", "diagnostic").with_detail(original.clone());
    assert_eq!(chat_detail(&error), Some(original));
    let error = ReadError::new("session_unknown", "diagnostic")
        .with_detail(serde_json::json!({"runner":"example"}));
    assert_eq!(chat_detail(&error).unwrap()["runner"], "example");
    assert!(chat_detail(&ReadError::new("invalid_params", "diagnostic")).is_none());
}
