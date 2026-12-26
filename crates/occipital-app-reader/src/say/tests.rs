use super::*;

/// A row with one `say` call as row building marks it, `outcome` merged into
/// its tool part, beside a plain `read` call.
fn row(outcome: Value) -> Value {
    let mut say = json!({"type": "tool", "tool": "say", "arguments": "{\"text\":\"Bu…",
        "argumentsTruncated": true, "partIndex": 1, "partKey": "1", "callId": "c1", "callKey": "ck_1"});
    mark(
        &mut say,
        "say",
        &json!({"text": "Build passed. <Badge tone=\"success\">ok</Badge>", "level": "attention",
            "key": "build", "done": true, "reply_to": "479640"}),
    );
    for (name, value) in outcome.as_object().unwrap() {
        say[name] = value.clone();
    }
    json!({"role": "assistant", "text": "Checking.", "blockSummaries": ["read", "say"],
        "toolCalls": [{"name": "read", "callId": "c0"}, {"name": "say", "callId": "c1"}],
        "parts": [{"type": "text", "text": "Checking.", "partIndex": 0, "partKey": "0"},
            say,
            {"type": "tool", "tool": "read", "partIndex": 2, "partKey": "2", "callId": "c0", "outputBytes": 3}]})
}

/// Whether any part of the rows' displays is marked.
fn any_marked<'a>(displays: impl IntoIterator<Item = &'a Value>) -> bool {
    displays.into_iter().any(|display| {
        display["parts"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|part| part.get(SAY_TEXT).is_some()))
    })
}

/// An answered `say` on a chat whose agent has prefrontal's `say` becomes the
/// message, with its whole text and settings, and leaves the row's tool calls.
#[test]
fn an_answered_say_becomes_the_message() {
    let mut display = row(json!({"outputBytes": 4}));
    display[crate::reply_method::REPLY_METHOD] = json!("say");
    resolve(&mut display, false);
    assert_eq!(
        display["parts"][1],
        json!({"type": "message", "partIndex": 1, "partKey": "1", "callId": "c1", "callKey": "ck_1",
            "text": "Build passed. <Badge tone=\"success\">ok</Badge>",
            "level": "attention", "key": "build", "done": true})
    );
    assert_eq!(
        display["toolCalls"],
        json!([{"name": "read", "callId": "c0"}])
    );
    assert_eq!(display["blockSummaries"], json!(["read"]));
    assert_eq!(display["parts"][2]["type"], "tool");
}

/// A reply stored from an ordered message keeps the call's order on the
/// message, so an app replaces the live message block at that order.
#[test]
fn the_message_keeps_its_order() {
    let mut display = row(json!({"outputBytes": 4}));
    display["parts"][1]["order"] = json!(3);
    display[crate::reply_method::REPLY_METHOD] = json!("say");
    resolve(&mut display, false);
    assert_eq!(display["parts"][1]["type"], "message");
    assert_eq!(display["parts"][1]["order"], 3);
}

/// The same call stays a plain tool card in a row whose method is unknown or
/// `text` and that has no message record from prefrontal, since nothing says
/// it was prefrontal's `say`. The mark never reaches the apps.
#[test]
fn without_the_method_or_a_record_a_say_stays_a_tool_card() {
    for method in [None, Some("text"), Some("a method added later")] {
        let mut display = row(json!({"outputBytes": 4}));
        if let Some(method) = method {
            display[crate::reply_method::REPLY_METHOD] = json!(method);
        }
        resolve(&mut display, false);
        assert_eq!(display["parts"][1]["type"], "tool", "{method:?}");
        assert!(!any_marked([&display]), "{method:?}");
        assert!(
            display["parts"][1].get("saySettings").is_none(),
            "{method:?}"
        );
        assert_eq!(
            display["toolCalls"].as_array().unwrap().len(),
            2,
            "{method:?}"
        );
    }
}

/// A failed or unanswered `say` sent no message: it stays a tool card.
#[test]
fn a_failed_say_stays_a_tool_card() {
    for outcome in [
        json!({"outputBytes": 40, "isError": true}),
        json!({"unanswered": "interrupted"}),
    ] {
        let mut display = row(outcome.clone());
        display[crate::reply_method::REPLY_METHOD] = json!("say");
        resolve(&mut display, false);
        assert_eq!(display["parts"][1]["type"], "tool", "{outcome}");
        assert!(!any_marked([&display]), "{outcome}");
    }
}

/// A `say` still running is already the message, at the call's place, marked
/// pending and holding only its text: none of the record's or the input's
/// settings join it until it's answered.
#[test]
fn a_running_say_is_a_pending_message() {
    let mut display = row(json!({"sayRecord": {"reply_to": "479640",
        "quote": "Did it pass?", "level": "attention"}}));
    display[crate::reply_method::REPLY_METHOD] = json!("say");
    resolve(&mut display, false);
    assert_eq!(
        display["parts"][1],
        json!({"type": "message", "partIndex": 1, "partKey": "1", "callId": "c1", "callKey": "ck_1",
            "text": "Build passed. <Badge tone=\"success\">ok</Badge>", "pending": true})
    );
    assert_eq!(
        display["toolCalls"],
        json!([{"name": "read", "callId": "c0"}])
    );
    assert!(!any_marked([&display]));

    // Its answer turns the same part into the sent message.
    let mut display = row(json!({"outputBytes": 4}));
    display[crate::reply_method::REPLY_METHOD] = json!("say");
    resolve(&mut display, false);
    assert_eq!(display["parts"][1]["callId"], "c1");
    assert!(display["parts"][1].get("pending").is_none());
}

/// An exact read's answered call (with `content`) becomes the message too.
#[test]
fn an_exact_read_s_answered_say_becomes_the_message() {
    let mut display = row(json!({"content": "sent", "isError": false}));
    display[crate::reply_method::REPLY_METHOD] = json!("say");
    resolve(&mut display, false);
    assert_eq!(display["parts"][1]["type"], "message");
}

/// Settings that aren't what `say` takes are left out, and `done` counts
/// only with a key.
#[test]
fn bad_settings_are_left_out() {
    let mut part = json!({"type": "tool", "tool": "say", "outputBytes": 1, "callId": "c"});
    mark(
        &mut part,
        "say",
        &json!({"text": "hi", "level": "loud", "key": "k".repeat(65), "done": true}),
    );
    let mut display = json!({"parts": [part]});
    display[crate::reply_method::REPLY_METHOD] = json!("say");
    resolve(&mut display, false);
    assert_eq!(
        display["parts"][0],
        json!({"type": "message", "callId": "c", "text": "hi"})
    );
}

/// Prefrontal's record decides the reply, quote, media and alert, in place of
/// the call's own settings, and is removed either way.
#[test]
fn the_record_joins_the_message() {
    let mut display = row(json!({"outputBytes": 4}));
    assert_eq!(marked_calls(&display), [("ck_1".to_owned(), None)]);
    attach_record(
        &mut display,
        "ck_1",
        json!({"v": 1, "reply_to": "m1", "quote": "Did it pass?", "media": [],
            "level": "chat"}),
    );
    let message = json!({"type": "message", "partIndex": 1, "partKey": "1", "callId": "c1",
        "callKey": "ck_1", "text": "Build passed. <Badge tone=\"success\">ok</Badge>",
        "replyTo": {"messageId": "m1", "quote": "Did it pass?", "verified": true},
        "level": "chat"});
    // Only prefrontal's `say` writes a message record, so the record alone
    // makes the call a message, in a row of any method: an agent's messages
    // stay messages after its persona drops `say`.
    for method in [Some("say"), Some("text"), None] {
        let mut display = display.clone();
        if let Some(method) = method {
            display[crate::reply_method::REPLY_METHOD] = json!(method);
        }
        resolve(&mut display, false);
        assert_eq!(display["parts"][1], message, "{method:?}");
        assert!(display["parts"][1].get(SAY_RECORD).is_none(), "{method:?}");
    }
}

/// Only a call named `say` with a string `text` is marked.
#[test]
fn only_a_say_with_text_is_marked() {
    for (name, input) in [
        ("say", json!({"text": 3})),
        ("say", json!("not an object")),
        ("write", json!({"text": "x"})),
    ] {
        let mut part = json!({"type": "tool"});
        mark(&mut part, name, &input);
        assert!(!any_marked([&json!({"parts": [part]})]), "{name} {input}");
    }
}

/// A row that records no reply method, or `text`, says nothing about its `say`
/// call until prefrontal's record is there. While the call runs, the plan in
/// force does; once it ended, the plan never decides.
#[test]
fn the_plan_decides_only_a_call_that_still_runs() {
    let running = json!({"role": "assistant", "replyMethod": "text", "parts": [
        {"type": "tool", "name": "say", "callId": "c1", "sayText": "On it."}]});
    assert!(needs_plan(&running));
    let kind = |mut display: serde_json::Value, planned: bool| {
        resolve(&mut display, planned);
        let part = &display["parts"][0];
        (part["type"].clone(), part["pending"].clone())
    };
    assert_eq!(kind(running.clone(), true), (json!("message"), json!(true)));
    assert_eq!(kind(running.clone(), false), (json!("tool"), json!(null)));
    for end in [
        json!({"outputBytes": 4}),
        json!({"content": "sent"}),
        json!({"unanswered": "interrupted"}),
        json!({"outputBytes": 4, "isError": true}),
    ] {
        let mut ended = running.clone();
        for (name, value) in end.as_object().unwrap() {
            ended["parts"][0][name] = value.clone();
        }
        assert!(!needs_plan(&ended), "{ended}");
        assert_eq!(kind(ended, true).0, json!("tool"));
    }
    let mut stamped = running;
    stamped["replyMethod"] = json!("say");
    assert!(!needs_plan(&stamped));
}

/// A row that came from another harness names no run, and its call has another
/// key than the one prefrontal filed the record under. The plan of the same
/// agent tells for it, unless the row names its method.
#[test]
fn the_plan_decides_an_old_call_from_another_harness() {
    let old = json!({"role": "assistant", "parts": [{"type": "tool", "name": "say",
        "callId": "c1", "content": "sent", "sayText": "It works."}]});
    let mut brought = old.clone();
    brought_over(&mut brought);
    assert!(needs_plan(&brought) && !needs_plan(&old));
    for (display, planned, kind) in [
        (&brought, true, "message"),
        (&brought, false, "tool"),
        (&old, true, "tool"),
    ] {
        let mut display = display.clone();
        resolve(&mut display, planned);
        assert_eq!(display["parts"][0]["type"], kind);
        assert_eq!(display.as_object().unwrap().len(), 2, "{display}");
    }
    let mut named = old;
    named["replyMethod"] = json!("text");
    brought_over(&mut named);
    assert!(!needs_plan(&named));
}
