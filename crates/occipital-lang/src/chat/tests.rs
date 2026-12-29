use serde_json::{json, Value};

use super::*;

fn row(role: &str, parts: Value) -> Value {
    json!({"messageId": "m1", "role": role, "parts": parts})
}

#[test]
fn who_said_what_follows_the_marks_and_the_parts() {
    use who::{speaker, Speaker};
    let person = row("user", json!([{"type": "text", "text": "Hi"}]));
    assert_eq!(speaker(&person, false), Speaker::Person);
    let mut relayed = person.clone();
    relayed["sentBy"] = json!({"agent": "agent_1"});
    assert_eq!(speaker(&relayed, false), Speaker::Other);
    // Only a host's reminder: nothing of the person's is left.
    let reminder = row(
        "user",
        json!([{"type": "text", "text": "<system-reminder>x</system-reminder>"}]),
    );
    assert_eq!(speaker(&reminder, false), Speaker::Other);
    let wake = json!({"messageId": "w", "role": "user", "notice": {}, "parts": []});
    assert_eq!(speaker(&wake, true), Speaker::AskAnswer);
    assert_eq!(speaker(&wake, false), Speaker::Other);
    let mut hand_off = person.clone();
    hand_off["handOff"] = json!(true);
    assert_eq!(speaker(&hand_off, false), Speaker::HandOff);
    assert_eq!(speaker(&row("assistant", json!([])), false), Speaker::Agent);
}

/// The recorded method decides for good; without one, only the end of a turn that
/// sent no `say` message counts as said to the person.
#[test]
fn a_rows_own_method_says_whether_its_text_is_for_the_person() {
    let mut reply = row("assistant", json!([{"type": "text", "text": "All done."}]));
    assert!(speaks_by_method(&reply, true));
    assert!(!speaks_by_method(&reply, false));
    reply["replyMethod"] = json!("text");
    assert!(speaks_by_method(&reply, false));
    reply["replyMethod"] = json!("say");
    assert!(!speaks_by_method(&reply, true));
}

fn summary() -> Value {
    json!([
        {"when": {"field": "action", "is": ["create", "update"]}, "verb": "Updated",
            "now": "Updating", "kind": "housekeeping"},
        {"verb": "Read", "now": "Reading", "one": "file", "many": "files",
            "same": "path", "what": {"field": "path", "form": "file_name"}, "kind": "read"},
    ])
}

#[test]
fn call_words_take_the_first_case_that_holds() {
    let read = call_words(
        "read",
        Some(&summary()),
        Some(&json!({"path": "src/chat/fold.rs"})),
        None,
    );
    assert_eq!(read.kind, WorkKind::Read);
    assert_eq!((read.verb.as_str(), read.now.as_str()), ("Read", "Reading"));
    assert_eq!(read.same, ["src/chat/fold.rs"]);
    assert_eq!(read.what.as_deref(), Some("fold.rs"));
    let updated = call_words(
        "board",
        Some(&summary()),
        Some(&json!({"action": "update"})),
        None,
    );
    assert_eq!(updated.kind, WorkKind::Housekeeping);
    assert!(updated.one.is_none());
    // While the call has no record, its start record decides.
    let running = call_words(
        "read",
        Some(&summary()),
        None,
        Some(&json!({"path": ["a/b", "c"]})),
    );
    assert_eq!(running.what.as_deref(), Some("b"));
    assert_eq!(running.what_more, 1);
    // No summary, or a kind this build doesn't know: other work, named by its tool.
    let plain = call_words("grep", None, None, None);
    assert_eq!(
        (plain.verb.as_str(), plain.kind),
        ("Used grep", WorkKind::Other)
    );
    let later = call_words(
        "x",
        Some(&json!([{"verb": "Did", "now": "Doing", "kind": "future"}])),
        None,
        None,
    );
    assert_eq!(later.kind, WorkKind::Other);
    assert_eq!(WorkKind::Message.level_kind(), "sent");
}

#[test]
fn work_notes_stay_in_place_when_shown() {
    let table = levels().unwrap();
    let notes = table.kinds.iter().find(|k| k.id == "commentary").unwrap();
    assert_eq!(notes.label, "Work notes");
    for level in table.levels {
        let notes = Settings::level(&level.id).unwrap().kind("commentary");
        assert!(!notes.group, "{}", level.id);
        assert_eq!(
            notes.show,
            matches!(level.id.as_str(), "work" | "everything")
        );
    }
}

#[test]
fn the_level_table_reads_and_each_level_has_every_kind() {
    let table = levels().unwrap();
    assert_eq!(table.levels.len(), 4);
    assert_eq!(table.default_level, "activity");
    for level in &table.levels {
        for kind in &table.kinds {
            assert!(
                level.defaults.contains_key(&kind.id),
                "{} {}",
                level.id,
                kind.id
            );
        }
    }
    let activity = Settings::level("activity").unwrap();
    assert_eq!(activity.stretches, Stretches::Collapsed);
    assert!(!activity.kind("thinking").show);
    assert!(Settings::level("nope").is_none());
}

fn words(verb: &str, one: Option<(&str, &str)>, same: &[&str], kind: WorkKind) -> Words {
    Words {
        kind,
        verb: verb.into(),
        now: format!("{verb}ing"),
        one: one.map(|(one, _)| one.into()),
        many: one.map(|(_, many)| many.into()),
        same: same.iter().map(|thing| (*thing).into()).collect(),
        what: None,
        what_more: 0,
    }
}

#[test]
fn the_moving_line_names_what_the_call_acts_on() {
    assert_eq!(moving_line(None).now, "Thinking");
    let mut reading = words("Read", Some(("file", "files")), &[], WorkKind::Read);
    reading.now = "Reading".into();
    reading.what = Some("display.rs".into());
    reading.what_more = 2;
    let line = moving_line(Some(&reading));
    assert_eq!(line.now, "Reading");
    assert_eq!(line.what.as_deref(), Some("display.rs and 2 more"));
    reading.what = Some(format!("{}\n", "x".repeat(80)));
    reading.what_more = 0;
    let long = moving_line(Some(&reading)).what.unwrap();
    assert_eq!(long.chars().count(), 60);
    assert!(long.ends_with('…'));
}

#[test]
fn a_lone_answer_to_the_latest_message_shows_no_quote() {
    let person = |id: &str| Quoting {
        id: id.into(),
        person: true,
        message_id: id.into(),
        quotes: None,
    };
    let say = |id: &str, quotes: &str| Quoting {
        id: id.into(),
        person: false,
        message_id: id.into(),
        quotes: Some(quotes.into()),
    };
    // The answer to the latest message hides its quote; an answer to an
    // earlier one shows it.
    assert_eq!(
        hidden_quotes(&[person("p1"), person("p2"), say("s1", "p2"), say("s2", "p1")]),
        ["s1"]
    );
    // Two answers to the same message each show which one they answer.
    assert!(hidden_quotes(&[person("p1"), say("s1", "p1"), say("s2", "p1")]).is_empty());
}
