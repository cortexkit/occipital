use super::*;
use crate::chat_list::stored::{self, Facts};
use crate::source::Row;
use occipital_chat_list::Kind;
use serde_json::json;

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn person(parts: Vec<Value>) -> Value {
    json!({"role": "user", "parts": parts})
}

fn agent(parts: Vec<Value>) -> Value {
    json!({"role": "assistant", "parts": parts})
}

/// What the view shows of a row: each entry's kind and words.
fn shown_as(display: Value, answers_ask: bool) -> Vec<(Kind, String)> {
    let row = Row {
        mid: "m1".into(),
        ordinal: Some(1),
        written_at: None,
        display,
        results: Vec::new(),
        run: None,
    };
    let facts = Facts {
        answers_ask,
        ..Facts::default()
    };
    let entries = stored::entries(&row, &facts).into_iter();
    entries
        .filter(|entry| entry.simple)
        .map(|entry| (entry.kind, entry.text().unwrap_or_default().to_owned()))
        .collect()
}

fn shown(display: Value) -> Vec<(Kind, String)> {
    shown_as(display, false)
}

fn one(kind: Kind, words: &str) -> Vec<(Kind, String)> {
    vec![(kind, words.to_owned())]
}

#[test]
fn the_persons_words_and_files_show_and_host_parts_dont() {
    let host = json!({"type": "injected", "host": true, "text": "[Request interrupted by user]"});
    let file = json!({"type": "file", "mime": "image/png"});
    let mixed = person(vec![
        host.clone(),
        text("Please check the build."),
        file.clone(),
    ]);
    assert_eq!(shown(mixed), one(Kind::Person, "Please check the build."));
    assert_eq!(shown(person(vec![file])), one(Kind::Person, ""));
    assert_eq!(shown(person(vec![host])), []);
}

/// Text that is only balanced tagged spans is a host's block, not the
/// person's words; text that mixes them with words stays as served.
#[test]
fn text_made_only_of_tagged_spans_isnt_the_persons() {
    let reminder = "<system-reminder>\nInbox: 2 notices.\n</system-reminder>";
    let spans = format!("{reminder}\n<context kind=\"x\">a</context>");
    assert_eq!(shown(person(vec![text(&spans)])), []);
    let words = format!("{reminder}\nWhat broke?");
    for parts in [
        vec![text(&words)],
        // A block that starts with a reminder is served `injected` whole, the
        // person's words after it included; one with only the reminder goes.
        vec![
            json!({"type": "injected", "text": reminder}),
            json!({"type": "injected", "text": words}),
        ],
    ] {
        assert_eq!(shown(person(parts)), one(Kind::Person, &words));
    }
    // A `<` that opens no balanced span is the person's.
    for words in ["<b>bold", "a < b"] {
        assert_eq!(shown(person(vec![text(words)])), one(Kind::Person, words));
    }
}

#[test]
fn someone_elses_words_dont_show() {
    for mark in ["speaksFor", "sentBy", "origin"] {
        let mut row = person(vec![text("Hello")]);
        row[mark] = json!({"module": "wernicke"});
        assert_eq!(shown(row), [], "{mark}");
    }
}

/// Nobody can say whose words an unreadable message holds, so it shows.
#[test]
fn what_cant_be_read_shows() {
    let unknown = json!({"role": "unknown", "unreadable": true,
        "parts": [text("[Unreadable transcript entry]")]});
    assert_eq!(shown(unknown), one(Kind::Unreadable, ""));
    let part = person(vec![json!({"type": "unreadable", "partIndex": 0})]);
    assert_eq!(shown(part), one(Kind::Person, ""));
}

#[test]
fn an_agent_shows_its_messages_and_filed_asks() {
    let ask = |input: Value| {
        let id = format!("c-{}", input["action"].as_str().unwrap_or("none"));
        json!({"type": "tool", "tool": "ask", "callId": id, "input": input})
    };
    let row = agent(vec![
        json!({"type": "reasoning", "text": "thinking"}),
        text("prose"),
        json!({"type": "tool", "tool": "bash", "callId": "c1", "input": {"command": "ls"}}),
        json!({"type": "message", "callId": "c2", "text": "Build passed."}),
        ask(json!({"question": "Ship it?"})),
        ask(json!({"action": "create", "question": "Now?"})),
        ask(json!({"action": "dismiss", "id": "ask_1"})),
        ask(json!({"action": "append", "id": "ask_1"})),
    ]);
    let expected = [
        (Kind::Say, "Build passed.".to_owned()),
        (Kind::Call, String::new()),
        (Kind::Call, String::new()),
    ];
    assert_eq!(shown(row), expected);
}

#[test]
fn a_wake_shows_only_when_it_answers_an_ask() {
    let wake = json!({"role": "user", "notice": {"sender": "prefrontal"},
        "parts": [text("<system-reminder>Inbox</system-reminder>")]});
    assert_eq!(shown(wake.clone()), []);
    assert_eq!(shown_as(wake, true)[0].0, Kind::AskAnswer);
}

#[test]
fn an_ask_is_told_by_its_whole_call_even_when_its_arguments_are_cut() {
    for (action, visible) in [("dismiss", false), ("create", true)] {
        let e = json!({"mid":"m","ordinal":1,"message":{"role":"assistant","content":[{"type":"tool_call","tool_call_id":"c","name":"ask","input":{"a":"x".repeat(3000),"action":action}}]}});
        let row = crate::broca_entries::rows(&[e], false).unwrap().remove(0);
        assert_eq!(row.display["parts"][0]["argumentsTruncated"], true);
        assert_eq!(!shown(row.display).is_empty(), visible);
    }
}

/// A message from a call with the agent shows as the hand-off it is. The same
/// one from a module that doesn't front calls has no such mark.
#[test]
fn a_hand_off_from_a_call_shows_as_one() {
    let said = "<call>\nIs the release ready to tag?\n</call>";
    let mut other = person(vec![text(said)]);
    other["sentBy"] = json!({"module": "basal"});
    assert_eq!(shown(other), []);
    let mut hand_off = person(vec![text(said)]);
    hand_off["sentBy"] = json!({"module": "colliculus"});
    hand_off["handOff"] = json!(true);
    assert_eq!(shown(hand_off), one(Kind::HandOff, said));
}

/// Every text part with words of a row that speaks in text shows: its method is
/// `text`, or with none it ends a turn with no `say` message. A part that only
/// closed the turn has no words.
#[test]
fn a_row_that_speaks_in_text_shows_every_text_part() {
    let end = |method: Option<&str>, said: Option<bool>| {
        let mut row = agent(vec![
            json!({"type": "reasoning", "text": "Done."}),
            text("Checking."),
            json!({"type": "tool", "tool": "read", "callId": "c"}),
            text(" "),
            text("Two files changed."),
            json!({"type": "text", "text": "", "closingRemoved": true}),
        ]);
        if let Some(method) = method {
            row[crate::reply_method::REPLY_METHOD] = json!(method);
        }
        crate::turns::mark(&mut row, said);
        row
    };
    for (method, said) in [(Some("text"), None), (None, Some(false))] {
        let words = shown(end(method, said)).into_iter().map(|(_, text)| text);
        let words: Vec<String> = words.collect();
        assert_eq!(words, ["Checking.", "Two files changed."], "{method:?}");
    }
    // A turn that sent a message, one not decided, and one answering through
    // `say` show no text.
    for (method, said) in [(None, Some(true)), (None, None), (Some("say"), None)] {
        assert_eq!(shown(end(method, said)), [], "{method:?} {said:?}");
    }
    // A row written under `text` shows its words before its turn ends; one
    // with no method doesn't, since its way of answering isn't known yet.
    let mut going = agent(vec![text("Two files.")]);
    assert_eq!(shown(going.clone()), []);
    going["replyMethod"] = json!("text");
    assert_eq!(shown(going), one(Kind::Passage, "Two files."));
}
