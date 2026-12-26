use super::*;
use crate::tests::Stored;

fn work_reply(reply: &str) -> View {
    let part = Stored::of(serde_json::json!({
        "type": "tool", "tool": "work", "status": "completed",
        "arguments": {"action": "show", "id": "wi_aabbccdd", "transcript_message": 24},
        "content": reply,
    }));
    let Shown::Built { view } = choose(&part.call()) else {
        panic!("a work read should have a view");
    };
    view
}

fn full(body: &str) -> String {
    let n = body.chars().count();
    format!("[24] assistant · characters 0-{n} of {n}\n{body}")
}

#[test]
fn complete_tool_part_uses_its_own_adapter() {
    let input = r#"{"notes":["See `station.rs`."],"status":"completed","changed_files":[]}"#;
    let answer = full(&format!(
        "T: functions.submit_result\ninput: {input}\noutput: The station report was recorded."
    ));
    let message = parse(&answer).unwrap();
    assert_eq!(
        message.parts,
        [MessagePart::Tool {
            name: "functions.submit_result",
            input,
            output: "The station report was recorded.",
            shortened: false
        }]
    );
    let view = work_reply(&answer);
    assert_eq!(view.head.unwrap().title, "Read the work");
    assert!(view.parts.iter().any(|part| matches!(part, Part::Hint { text, style: HintStyle::Quiet } if text == "Message 24 · assistant")));
    assert!(view.parts.iter().any(
        |part| matches!(part, Part::Caption { label, .. } if label == "Submitted the result")
    ));
    assert!(
        view.parts
            .iter()
            .any(|part| matches!(part, Part::Outcome(outcome) if outcome.label == "Completed"))
    );
    assert!(
        view.parts
            .iter()
            .any(|part| matches!(part, Part::Words { text, .. } if text == "See `station.rs`."))
    );
    assert!(
        view.parts
            .iter()
            .all(|part| !part.copy_text().contains("[]"))
    );
}

#[test]
fn text_part_stays_markdown_without_a_marker() {
    let text = "**The gauge replied.**\n\nSee `station.rs`.";
    let answer = full(text);
    assert_eq!(parse(&answer).unwrap().parts, [MessagePart::Text(text)]);
    assert!(
        work_reply(&answer)
            .parts
            .iter()
            .any(|part| matches!(part, Part::Words { text: words, .. } if words == text))
    );
}

#[test]
fn two_tool_parts_keep_multiline_output_and_choose_separately() {
    let body = concat!(
        "T: notify\ninput: {\"action\":\"send\",\"title\":\"Gauge report\",\"body\":\"Bring a log book.\"}\n",
        "output: Notice 27 sent as attention.\n\nA second line.\n",
        "T: station_read\ninput: {\"site\":\"coast\"}\noutput: 17 mm\nCheck again tomorrow."
    );
    let answer = full(body);
    let message = parse(&answer).unwrap();
    assert!(matches!(
        message.parts.as_slice(),
        [
            MessagePart::Tool {
                name: "notify",
                output: "Notice 27 sent as attention.\n\nA second line.",
                ..
            },
            MessagePart::Tool {
                name: "station_read",
                output: "17 mm\nCheck again tomorrow.",
                ..
            }
        ]
    ));
    let view = work_reply(&answer);
    assert!(
        view.parts
            .iter()
            .any(|part| matches!(part, Part::Words { text, .. } if text == "Gauge report\n\nBring a log book."))
    );
    assert!(view.parts.windows(3).any(|parts| matches!(parts, [Part::Caption { label, .. }, Part::Output { text: input, format: Format::Json, .. }, Part::Output { text: output, format: Format::Literal, .. }] if label == "station_read" && input == r#"{"site":"coast"}"# && output == "17 mm\nCheck again tomorrow.")));
}

#[test]
fn cut_json_is_literal_and_keeps_the_character_window() {
    let cut = "T: submit_result\ninput: {\"notes\":[\"Read the gauge";
    let answer = format!("[24] assistant · characters 0-48 of 87\n{cut}");
    assert_eq!(parse(&answer).unwrap().parts, [MessagePart::Literal(cut)]);
    let view = work_reply(&answer);
    assert!(view.parts.iter().any(|part| matches!(part, Part::Hint { text, .. } if text == "Message 24 · assistant · characters 0–48 of 87")));
    assert!(view.parts.iter().any(
        |part| matches!(part, Part::Output { text, format: Format::Literal, .. } if text == cut)
    ));
}

#[test]
fn unrecognized_answer_keeps_the_work_fallback() {
    let answer = "There was no station report.\nT: This is not a transcript header.";
    assert!(parse(answer).is_none());
    assert!(parse("[24] assistant · characters 40-30 of 40\nReport").is_none());
    assert!(work_reply(answer).parts.windows(2).any(|parts| matches!(parts, [Part::Caption { label, .. }, Part::Output { text, format: Format::Literal, .. }] if label == "Answer" && text == answer)));
}

#[test]
fn tool_role_result_without_input_is_plain_text() {
    let answer = "[23] tool · characters 0-29 of 29\nT: result\noutput: `raw` words";
    assert_eq!(
        parse(answer).unwrap().parts,
        [MessagePart::Literal("`raw` words")]
    );
    assert!(work_reply(answer).parts.iter().any(|part| matches!(part, Part::Output { text, format: Format::Literal, .. } if text == "`raw` words")));
}
