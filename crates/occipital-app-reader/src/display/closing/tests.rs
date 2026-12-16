use super::*;

fn chunk(text: &str, order: Option<u32>) -> DisplayChunk {
    DisplayChunk {
        session_id: "ses".into(),
        message_id: "m1".into(),
        chunk: text.into(),
        part_type: DisplayPartType::Text,
        order,
    }
}

/// What each piece shows, in turn, with the word `sent`.
fn shown(pieces: &[&str]) -> Vec<String> {
    let mut holds = Holds::default();
    pieces
        .iter()
        .map(|piece| {
            holds
                .take(chunk(piece, None), Some("sent"))
                .map(|chunk| chunk.chunk)
                .unwrap_or_default()
        })
        .collect()
}

#[test]
fn a_closing_line_is_held_until_its_message_is_stored() {
    assert_eq!(
        shown(&["Done.\n", "Se", "nt", "."]),
        ["Done.\n", "", "", ""]
    );
    assert_eq!(shown(&["§12§", " sent", "\n"]), ["", "", ""]);
}

#[test]
fn a_held_line_goes_out_once_the_next_words_rule_it_out() {
    assert_eq!(shown(&["se", "nt it"]), ["", "sent it"]);
    assert_eq!(shown(&["Done.\nsent", "ence"]), ["Done.\n", "sentence"]);
    assert_eq!(shown(&["sent\n", "More"]), ["", "sent\nMore"]);
    assert_eq!(shown(&["sent", ".."]), ["", "sent.."]);
}

#[test]
fn only_a_line_start_can_begin_a_closing_line() {
    assert_eq!(shown(&["I have ", "sent"]), ["I have ", "sent"]);
    assert_eq!(shown(&["Done.\n  ", "sent"]), ["Done.\n  ", ""]);
}

#[test]
fn ordinary_words_go_out_as_they_come() {
    assert_eq!(shown(&["Hello", " there"]), ["Hello", " there"]);
}

#[test]
fn reasoning_and_unknown_words_are_never_held() {
    let mut holds = Holds::default();
    let mut thinking = chunk("sent", None);
    thinking.part_type = DisplayPartType::Reasoning;
    assert_eq!(holds.take(thinking, Some("sent")).unwrap().chunk, "sent");
    assert_eq!(holds.take(chunk("sent", None), None).unwrap().chunk, "sent");
}

#[test]
fn a_call_releases_what_its_message_holds_and_starts_a_new_part() {
    let mut holds = Holds::default();
    assert!(holds.take(chunk("sent", None), Some("sent")).is_none());
    let released = holds.release("m1", None);
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].chunk, "sent");
    // Words after the call start a part, whose closing line is held again.
    assert!(holds.take(chunk("Sent", None), Some("sent")).is_none());
}

#[test]
fn a_block_releases_only_the_blocks_before_it() {
    let mut holds = Holds::default();
    assert!(holds.take(chunk("sent", Some(0)), Some("sent")).is_none());
    assert!(holds.take(chunk("sent", Some(2)), Some("sent")).is_none());
    let released = holds.release("m1", Some(1));
    assert_eq!(
        released.iter().map(|chunk| chunk.order).collect::<Vec<_>>(),
        [Some(0)]
    );
    holds.drop_message("m1");
    assert!(holds.release("m1", None).is_empty());
}
