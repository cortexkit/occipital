use super::*;
use serde_json::json;

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn person(parts: Vec<Value>) -> Value {
    json!({"role": "user", "messageId": "m1", "text": "words", "parts": parts})
}

#[test]
fn the_persons_words_and_files_stay_and_host_parts_go() {
    let mut row = person(vec![
        json!({"type": "injected", "host": true, "text": "[Request interrupted by user]"}),
        text("Please check the build."),
        json!({"type": "file", "mime": "image/png"}),
    ]);
    assert!(admit(&mut row, false));
    assert_eq!(row["parts"].as_array().unwrap().len(), 2, "{row}");
    assert_eq!(row["text"], "words", "the person's text stays as served");

    let mut files_only = person(vec![json!({"type": "file", "mime": "image/png"})]);
    assert!(admit(&mut files_only, false));

    let mut host_only = person(vec![json!({"type": "injected", "host": true, "text": "x"})]);
    assert!(!admit(&mut host_only, false));
}

/// Text that is only balanced tagged spans is a host's block, not the
/// person's words; text that mixes them with words stays as served.
#[test]
fn text_made_only_of_tagged_spans_is_left_out() {
    let mut spans = person(vec![text(
        "<system-reminder>\nInbox: 2 notices.\n</system-reminder>\n<context kind=\"x\">a</context>",
    )]);
    assert!(!admit(&mut spans, false));

    let words = "<system-reminder>\nInbox: 1 notice.\n</system-reminder>\nWhat broke?";
    let mut mixed = person(vec![text(words)]);
    assert!(admit(&mut mixed, false));
    assert_eq!(mixed["parts"][0]["text"], words);

    // A block that starts with a reminder is served `injected` whole, the
    // person's words after it included; one with only the reminder goes.
    let injected = |text: &str| json!({"type": "injected", "text": text});
    let mut served = person(vec![
        injected("<system-reminder>\nInbox: 2 notices.\n</system-reminder>"),
        injected(words),
    ]);
    assert!(admit(&mut served, false));
    assert_eq!(served["parts"], json!([injected(words)]));
    let mut reminder = person(vec![injected("<system-reminder>x</system-reminder>")]);
    assert!(!admit(&mut reminder, false));

    // A `<` that opens no balanced span is the person's.
    let mut angle = person(vec![text("<b>bold")]);
    assert!(admit(&mut angle, false));
    let mut less = person(vec![text("a < b")]);
    assert!(admit(&mut less, false));
}

#[test]
fn someone_elses_words_are_left_out() {
    for mark in ["speaksFor", "sentBy", "origin"] {
        let mut row = person(vec![text("Hello")]);
        row[mark] = json!({"module": "wernicke"});
        assert!(!admit(&mut row, false), "{mark}");
    }
    let mut unknown = json!({"role": "unknown", "unreadable": true,
        "parts": [text("[Unreadable transcript entry]")]});
    assert!(!admit(&mut unknown, false));
    let mut unreadable_part = person(vec![json!({"type": "unreadable", "partIndex": 0})]);
    assert!(admit(&mut unreadable_part, false));
}

#[test]
fn an_agent_row_keeps_only_its_say_messages_and_filed_asks() {
    let say = json!({"type": "message", "callId": "c1", "callKey": "k1", "partKey": "2",
        "text": "Build passed.", "level": "chat"});
    let ask = json!({"type": "tool", "tool": "ask", "callId": "c2", "callKey": "k2",
        "input": {"question": "Ship it?"}});
    let mut row = json!({"role": "assistant", "text": "prose",
    "blockSummaries": [{"kind": "tool"}], "files": [{"mime": "image/png"}], "parts": [
        {"type": "reasoning", "text": "thinking"},
        text("prose"),
        {"type": "tool", "tool": "bash", "input": {"command": "ls"}},
        say,
        ask,
        {"type": "tool", "tool": "ask", "input": {"action": "dismiss", "id": "ask_1"}},
    ]});
    assert!(admit(&mut row, false));
    assert_eq!(row["parts"], json!([say, ask]));
    assert_eq!(
        (&row["text"], &row["blockSummaries"], &row["files"]),
        (&json!(""), &json!([]), &json!([])),
        "{row}"
    );

    let mut created = json!({"role": "assistant", "parts": [
        {"type": "tool", "tool": "ask", "input": {"action": "create", "question": "?"}}]});
    assert!(admit(&mut created, false));
    let mut prose = json!({"role": "assistant", "parts": [text("Done."),
        {"type": "tool", "tool": "ask", "input": {"action": "append", "id": "ask_1"}}]});
    assert!(!admit(&mut prose, false));
}

#[test]
fn a_wake_shows_only_when_it_answers_an_ask() {
    let wake = || {
        json!({"role": "user", "notice": {"sender": "prefrontal"}, "text": "<system-reminder>",
            "parts": [text("<system-reminder>Inbox</system-reminder>")]})
    };
    assert!(!admit(&mut wake(), false));
    let mut answered = wake();
    assert!(admit(&mut answered, true));
    assert_eq!(answered["parts"], json!([]));
    assert_eq!(answered["text"], "");
}

#[test]
fn a_simple_version_names_its_rule() {
    let version = version("history:7:incarnation:abc");
    assert_eq!(version, "history:7:incarnation:abc:simple:5");
    assert!(is_version(&version));
    assert!(!is_version("history:7:incarnation:abc"));
}

#[test]
fn an_unpinned_ask_uses_its_actual_action_even_when_arguments_are_cut() {
    for (action, visible) in [("dismiss", false), ("create", true)] {
        let e = json!({"mid":"m","ordinal":1,"message":{"role":"assistant","content":[{"type":"tool_call","tool_call_id":"c","name":"ask","input":{"a":"x".repeat(3000),"action":action}}]}});
        let mut row = crate::broca_entries::rows(&[e], false).unwrap().remove(0);
        assert_eq!(row.display["parts"][0]["argumentsTruncated"], true);
        assert_eq!(admit(&mut row.display, false), visible);
    }
}

#[test]
fn simple_tool_summaries_describe_only_the_retained_calls() {
    let mut row = json!({"role":"assistant","parts":[{"type":"tool","tool":"bash","callId":"x"},{"type":"tool","tool":"ask","input":{"action":"create"}},{"type":"tool","tool":"ask","input":{"action":"dismiss"}}],"toolCalls":[{"name":"bash","callId":"x"},{"name":"ask","arguments":"create"},{"name":"ask","arguments":"dismiss"}]});
    assert!(admit(&mut row, false));
    assert_eq!(
        row["toolCalls"],
        json!([{"name":"ask","arguments":"create"}])
    );
}

/// A row the module marked `handOff` keeps its text parts as served, tagged
/// spans included. The same message from a module that doesn't front calls,
/// which carries no mark, stays out, and a hand-off with no text left is not
/// shown.
#[test]
fn a_hand_off_from_a_call_is_shown_as_one() {
    let from = |module: &str, parts: Vec<Value>| {
        let mut row = person(parts);
        row["sentBy"] = json!({"module": module});
        if module == "colliculus" {
            row["handOff"] = json!(true);
        }
        row
    };
    let said = "<call>\nIs the release ready to tag?\n</call>";
    let mut hand_off = from(
        "colliculus",
        vec![
            text(said),
            json!({"type": "injected", "host": true, "text": "a host note"}),
            json!({"type": "file", "name": "screen.png"}),
        ],
    );
    assert!(admit(&mut hand_off, false));
    assert_eq!(hand_off["handOff"], json!(true));
    assert_eq!(hand_off["parts"], json!([text(said)]));
    assert_eq!(hand_off["text"], json!("words"));

    let mut other = from("basal", vec![text(said)]);
    assert!(!admit(&mut other, false));
    let mut empty = from("colliculus", vec![text("  ")]);
    assert!(!admit(&mut empty, false));
}

/// A turn's last row as the module marks it, with `parts`.
fn turn_end(method: Option<&str>, said: Option<bool>, parts: Vec<Value>) -> Value {
    let mut row = json!({"role": "assistant", "text": "", "blockSummaries": [], "parts": parts});
    if let Some(method) = method {
        row[crate::reply_method::REPLY_METHOD] = json!(method);
    }
    crate::turns::mark(&mut row, said);
    row
}

/// The view shows every text part with words of a row that speaks in text:
/// its method is `text`, or with none it ends a turn with no `say` message.
/// It keeps them in order, between the calls it drops.
#[test]
fn a_row_that_speaks_in_text_keeps_every_text_part() {
    let parts = || {
        vec![
            json!({"type": "reasoning", "text": "Done."}),
            text("Checking."),
            json!({"type": "tool", "tool": "read", "callId": "c"}),
            text(" "),
            text("Two files changed."),
            json!({"type": "reasoning", "text": "That's all."}),
        ]
    };
    for (method, said) in [(Some("text"), None), (None, Some(false))] {
        let mut row = turn_end(method, said, parts());
        assert!(admit(&mut row, false), "{method:?}");
        assert_eq!(
            row["parts"],
            json!([text("Checking."), text("Two files changed.")]),
            "{method:?}"
        );
        clear_ask_marks(&mut row);
        assert!(row.get(crate::turns::TURN_FINAL).is_none());
    }
    // A turn that sent a message, one not decided, and one answering through
    // `say` show no text.
    for (method, said) in [(None, Some(true)), (None, None), (Some("say"), None)] {
        let mut row = turn_end(method, said, parts());
        assert!(!admit(&mut row, false), "{method:?} {said:?}");
    }
    // A row written under `text` shows its words before its turn ends; one
    // with no method doesn't, since its way of answering isn't known yet.
    let mut mid_turn =
        json!({"role": "assistant", "replyMethod": "text", "parts": [text("Two files.")]});
    assert!(admit(&mut mid_turn, false));
    assert_eq!(mid_turn["parts"], json!([text("Two files.")]));
    let mut unknown = json!({"role": "assistant", "parts": [text("Two files.")]});
    assert!(!admit(&mut unknown, false));
}

/// A part that only closed the turn, left empty once its closing line is
/// out, isn't the answer: the text before it is.
#[test]
fn the_answer_is_found_past_a_part_that_only_closed_the_turn() {
    let mut row = turn_end(
        Some("text"),
        None,
        vec![
            text("It passed."),
            json!({"type": "reasoning", "text": "y"}),
            json!({"type": "text", "text": "", "closingRemoved": true}),
        ],
    );
    assert!(admit(&mut row, false));
    assert_eq!(row["parts"], json!([text("It passed.")]));
}

/// A row written under `text` keeps its text parts and its `say` messages, in
/// order.
#[test]
fn a_text_turns_answer_keeps_its_messages() {
    let mut row = turn_end(
        Some("text"),
        None,
        vec![
            text("Noting."),
            json!({"type": "message", "text": "Merged."}),
            text("Done."),
        ],
    );
    assert!(admit(&mut row, false));
    assert_eq!(
        row["parts"],
        json!([text("Noting."), {"type": "message", "text": "Merged."}, text("Done.")])
    );
}
