use super::*;

fn reply(parts: Value) -> Value {
    json!({"role": "assistant", "parts": parts})
}

fn marked(display: &Value) -> Vec<usize> {
    display["parts"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, part)| part[ENDS_TURN] == true)
        .map(|(index, _)| index)
        .collect()
}

#[test]
fn a_reply_that_is_only_the_word_ends_the_turn() {
    let mut display = reply(json!([{"type": "text", "text": "sent"}]));
    mark(&mut display, "sent");
    assert_eq!(marked(&display), [0]);
}

#[test]
fn the_word_is_matched_whole_after_trimming() {
    let mut display = reply(json!([{"type": "text", "text": "  sent\n"}]));
    mark(&mut display, "sent");
    assert_eq!(marked(&display), [0]);
    for text in ["sent.", "Sent", "sent it", "I sent it"] {
        let mut display = reply(json!([{"type": "text", "text": text}]));
        mark(&mut display, "sent");
        assert!(marked(&display).is_empty(), "{text}");
    }
}

#[test]
fn reasoning_and_blank_text_after_the_word_are_passed_over() {
    let mut display = reply(json!([
        {"type": "reasoning", "text": "done"},
        {"type": "text", "text": "sent"},
        {"type": "reasoning", "text": "nothing more"},
        {"type": "text", "text": "  "},
    ]));
    mark(&mut display, "sent");
    assert_eq!(marked(&display), [1]);
}

#[test]
fn a_reply_that_calls_a_tool_after_the_word_goes_on() {
    let mut display = reply(json!([
        {"type": "text", "text": "sent"},
        {"type": "tool", "tool": "read", "callId": "c1"},
    ]));
    assert!(!could_end_turn(&display));
    mark(&mut display, "sent");
    assert!(marked(&display).is_empty());
}

#[test]
fn a_message_before_the_word_leaves_the_word_last() {
    let mut display = reply(json!([
        {"type": "message", "text": "Done, the build passed.", "callId": "c1"},
        {"type": "text", "text": "sent"},
    ]));
    mark(&mut display, "sent");
    assert_eq!(marked(&display), [1]);
}

#[test]
fn only_replies_are_marked() {
    let mut display = json!({"role": "user", "parts": [{"type": "text", "text": "sent"}]});
    assert!(!could_end_turn(&display));
    mark(&mut display, "sent");
    assert!(marked(&display).is_empty());
}

#[test]
fn a_long_last_text_needs_no_word() {
    let display =
        reply(json!([{"type": "text", "text": "a reply longer than any word a plan may carry"}]));
    assert!(!could_end_turn(&display));
    assert!(could_end_turn(&reply(
        json!([{"type": "text", "text": "sent"}])
    )));
}
