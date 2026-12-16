use super::*;

fn reply(parts: Value) -> Value {
    json!({"role": "assistant", "parts": parts})
}

/// The parts' texts after removing the closing line, with the marked ones.
fn removed(mut display: Value, word: &str) -> (Vec<String>, Vec<usize>) {
    remove(&mut display, word);
    let parts = display["parts"].as_array().unwrap();
    let texts = parts
        .iter()
        .map(|part| part["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    let marked = parts
        .iter()
        .enumerate()
        .filter(|(_, part)| part[CLOSING_REMOVED] == true)
        .map(|(index, _)| index)
        .collect();
    (texts, marked)
}

#[test]
fn a_closing_line_is_the_word_in_any_case_with_a_number_and_one_period() {
    for line in [
        "sent",
        "  Sent  ",
        "SENT.",
        "§12§ sent",
        "§12§sent.",
        "  §7§   Sent",
    ] {
        assert_eq!(form(line, "sent"), Form::Full, "{line:?}");
    }
    for line in [
        "sent..",
        "sent it",
        "I sent it.",
        "§§ sent",
        "§x§ sent",
        "#12 sent",
        "12. sent",
        "**sent**",
        "§12 sent",
    ] {
        assert_eq!(form(line, "sent"), Form::No, "{line:?}");
    }
    for line in ["", "  ", "s", "SE", "§", "§12", "§12§", "§12§ ", "§12§ se"] {
        assert_eq!(form(line, "sent"), Form::Prefix, "{line:?}");
    }
}

#[test]
fn a_word_with_spaces_inside_is_matched_whole() {
    assert_eq!(form("All done.", "all done"), Form::Full);
    assert_eq!(form("all", "all done"), Form::Prefix);
    assert_eq!(form("all  done", "all done"), Form::No);
}

#[test]
fn a_reply_that_is_only_the_closing_line_keeps_an_empty_marked_part() {
    let (texts, marked) = removed(
        reply(json!([{"type": "text", "text": "  Sent.\n"}])),
        "sent",
    );
    assert_eq!(texts, [""]);
    assert_eq!(marked, [0]);
}

#[test]
fn a_closing_line_after_prose_is_cut_with_the_blank_lines_around_it() {
    let (texts, marked) = removed(
        reply(json!([{"type": "text", "text": "The build passed.\n\n§41§ sent\n  "}])),
        "sent",
    );
    assert_eq!(texts, ["The build passed."]);
    assert_eq!(marked, [0]);
}

#[test]
fn the_word_among_other_words_or_not_last_is_ordinary_text() {
    for text in [
        "I sent it.",
        "sent it",
        "sent\nand then more",
        "Done. sent",
        "sentence",
    ] {
        let (texts, marked) = removed(reply(json!([{"type": "text", "text": text}])), "sent");
        assert_eq!(texts, [text], "{text:?}");
        assert!(marked.is_empty(), "{text:?}");
    }
}

#[test]
fn reasoning_and_blank_text_after_the_closing_part_are_passed_over() {
    let (texts, marked) = removed(
        reply(json!([
            {"type": "reasoning", "text": "done"},
            {"type": "text", "text": "sent"},
            {"type": "reasoning", "text": "nothing more"},
            {"type": "text", "text": "  "},
        ])),
        "sent",
    );
    assert_eq!(texts, ["done", "", "nothing more", "  "]);
    assert_eq!(marked, [1]);
}

#[test]
fn a_call_or_a_message_after_the_word_means_the_turn_went_on() {
    for after in [
        json!({"type": "tool", "tool": "read", "callId": "c1"}),
        json!({"type": "message", "text": "sent", "callId": "c2"}),
    ] {
        let display = reply(json!([{"type": "text", "text": "sent"}, after]));
        assert!(!could_close(&display));
        let (_, marked) = removed(display, "sent");
        assert!(marked.is_empty());
    }
}

#[test]
fn a_say_message_is_never_cut() {
    let (texts, marked) = removed(
        reply(json!([{"type": "message", "text": "sent", "callId": "c1"}])),
        "sent",
    );
    assert_eq!(texts, ["sent"]);
    assert!(marked.is_empty());
}

#[test]
fn a_message_before_the_word_leaves_the_word_last() {
    let (texts, marked) = removed(
        reply(json!([
            {"type": "message", "text": "Done, the build passed.", "callId": "c1"},
            {"type": "text", "text": "sent"},
        ])),
        "sent",
    );
    assert_eq!(texts, ["Done, the build passed.", ""]);
    assert_eq!(marked, [1]);
}

#[test]
fn only_replies_are_cut() {
    let display = json!({"role": "user", "parts": [{"type": "text", "text": "sent"}]});
    assert!(!could_close(&display));
    let (texts, marked) = removed(display, "sent");
    assert_eq!(texts, ["sent"]);
    assert!(marked.is_empty());
}

#[test]
fn only_a_short_last_line_needs_the_word() {
    let long =
        "a last line longer than any closing line could be, word, number and period together";
    assert!(!could_close(&reply(
        json!([{"type": "text", "text": long}])
    )));
    let prose = format!("{long}\nsent");
    assert!(could_close(&reply(
        json!([{"type": "text", "text": prose}])
    )));
}

#[test]
fn the_rows_text_is_cut_as_its_last_part_is() {
    let mut display = reply(json!([
        {"type": "text", "text": "Reading."},
        {"type": "tool", "tool": "read", "callId": "c1"},
        {"type": "text", "text": "Done.\n§3§ Sent.\n"},
    ]));
    display["text"] = json!("Reading.Done.\n§3§ Sent.\n");
    remove(&mut display, "sent");
    assert_eq!(display["parts"][2]["text"], "Done.");
    assert_eq!(display["text"], "Reading.Done.");
}
