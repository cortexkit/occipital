use super::*;
use serde_json::json;

fn person(mid: &str, run: Option<&str>) -> Message {
    Message {
        mid: mid.into(),
        run: run.map(str::to_owned),
        ends_run: false,
        person: true,
        reply: false,
        said: false,
        asked: false,
        calls: false,
        sent: false,
    }
}

fn reply(mid: &str, run: Option<&str>, ends_run: bool, said: bool) -> Message {
    Message {
        mid: mid.into(),
        run: run.map(str::to_owned),
        ends_run,
        person: false,
        reply: true,
        said,
        asked: false,
        calls: said,
        sent: false,
    }
}

fn notice(mid: &str, run: Option<&str>) -> Message {
    Message {
        mid: mid.into(),
        run: run.map(str::to_owned),
        ends_run: false,
        person: false,
        reply: false,
        said: false,
        asked: false,
        calls: false,
        sent: true,
    }
}

fn end(mid: &str, run: Option<&str>, said: Option<bool>) -> End {
    End {
        mid: mid.into(),
        run: run.map(str::to_owned),
        said,
    }
}

/// A run read whole is decided by whether any of its messages sent a `say`
/// message, and only its marked last reply ends it.
#[test]
fn a_whole_run_is_decided_by_its_own_messages() {
    let messages = [
        person("p1", Some("r1")),
        reply("a1", Some("r1"), false, true),
        reply("a2", Some("r1"), true, false),
        person("p2", Some("r2")),
        reply("a3", Some("r2"), true, false),
    ];
    let scan = scan(&messages, true, false);
    assert_eq!(
        scan.ends,
        [
            end("a2", Some("r1"), Some(true)),
            end("a3", Some("r2"), Some(false))
        ]
    );
    assert!(!scan.open_at_start);
}

/// A run that reaches back past the stretch is undecided until earlier
/// history is read; at the history's start it is whole.
#[test]
fn a_run_crossing_the_start_needs_earlier_history() {
    let messages = [
        reply("a1", Some("r1"), false, false),
        reply("a2", Some("r1"), true, false),
        person("p2", Some("r2")),
        reply("a3", Some("r2"), true, true),
    ];
    let open = scan(&messages, false, false);
    assert_eq!(
        open.ends,
        [
            end("a2", Some("r1"), None),
            end("a3", Some("r2"), Some(true))
        ]
    );
    assert!(open.open_at_start);
    assert_eq!(scan(&messages, true, false).ends[0].said, Some(false));
}

/// A run still going has no end yet, so nothing is open.
#[test]
fn a_running_run_has_no_end() {
    let messages = [
        person("p1", Some("r1")),
        reply("a1", Some("r1"), false, true),
    ];
    let running = scan(&messages, false, false);
    assert_eq!((running.ends, running.open_at_start), (Vec::new(), false));
}

/// History with no run ids: a turn runs from a person's message to its last
/// reply, and ends only once the next person's message or run message is
/// read. A notice between doesn't end it.
#[test]
fn a_seed_turn_ends_at_the_next_person_or_run() {
    let messages = [
        person("p1", None),
        reply("a1", None, false, true),
        notice("n1", None),
        reply("a2", None, false, false),
        person("p2", None),
        reply("a3", None, false, false),
        person("p3", Some("r1")),
        reply("a4", None, false, false),
    ];
    let scan = scan(&messages, true, false);
    assert_eq!(
        scan.ends,
        [end("a2", None, Some(true)), end("a3", None, Some(false))]
    );
}

/// After an agent changed to another harness its older messages name no run.
/// A module's message starts a turn there as one of a person does: at the
/// history's start, and after a reply that called no tool. One that arrives
/// while the agent works joins that turn.
#[test]
fn a_module_s_message_starts_a_seed_turn_when_none_goes_on() {
    let messages = [
        notice("n1", None),
        reply("a1", None, false, false),
        person("p1", None),
        reply("a2", None, false, true),
        notice("n2", None),
        reply("a3", None, false, false),
        notice("n3", None),
        reply("a4", None, false, false),
        person("p2", Some("r1")),
    ];
    assert_eq!(
        scan(&messages, true, false).ends,
        [
            end("a1", None, Some(false)),
            end("a3", None, Some(true)),
            end("a4", None, Some(false))
        ]
    );
    // Read from the middle, the first message can belong to a turn before it.
    assert_eq!(
        scan(&messages[4..], false, false).ends[0],
        end("a3", None, None)
    );
}

/// The newest turn with no run ids hasn't ended while nothing follows it and
/// the history may still grow; once the stretch ends the history settled, with
/// no run going, nothing can join it, so its last reply ends it.
#[test]
fn a_trailing_seed_turn_ends_once_the_history_is_settled() {
    let messages = [
        person("p1", None),
        reply("a1", None, false, true),
        notice("n1", None),
        reply("a2", None, false, false),
    ];
    assert!(scan(&messages, true, false).ends.is_empty());
    assert_eq!(
        scan(&messages, true, true).ends,
        [end("a2", None, Some(true))]
    );
    // A turn still waiting on its first reply has nothing to end it.
    assert_eq!(scan(&[person("p1", None)], true, true), Scan::default());
}

/// Replies with no run id after a run, before any person's message, belong to
/// no turn anything names.
#[test]
fn replies_after_a_run_with_no_person_start_end_nothing() {
    let messages = [
        person("p1", Some("r1")),
        reply("a1", Some("r1"), true, false),
        reply("a2", None, false, false),
        person("p2", None),
    ];
    assert_eq!(
        scan(&messages, true, false).ends,
        [end("a1", Some("r1"), Some(false))]
    );
}

/// Replies with no run id before the stretch's first person's message
/// belong to a turn that started earlier.
#[test]
fn a_leading_seed_turn_needs_earlier_history() {
    let messages = [
        reply("a1", None, false, true),
        reply("a2", None, false, false),
        person("p2", None),
    ];
    let open = scan(&messages, false, false);
    assert_eq!(open.ends, [end("a2", None, None)]);
    assert!(open.open_at_start);
    // At the history's start nothing started it, so it ends nothing.
    assert!(scan(&messages, true, false).ends.is_empty());
}

/// The row of a turn whose method is unknown is decided; one with a known
/// method gets only the turn's end mark. An undecided turn is never `false`.
#[test]
fn only_an_unknown_method_row_is_decided() {
    let mut unknown = json!({"role": "assistant"});
    mark(&mut unknown, Some(false));
    assert_eq!(unknown[SAID], false);
    assert_eq!(unknown[TURN_FINAL], true);
    let mut undecided = json!({"role": "assistant"});
    mark(&mut undecided, None);
    assert!(undecided.get(SAID).is_none());
    let mut text = json!({"role": "assistant", "replyMethod": "text"});
    mark(&mut text, Some(false));
    assert!(text.get(SAID).is_none());
    assert_eq!(text[TURN_FINAL], true);
    // The marks never reach the apps.
    crate::simple::clear_ask_marks(&mut unknown);
    assert_eq!(unknown, json!({"role": "assistant"}));
}

/// Each reply of a turn that sent a `say` message is named, also while the turn goes
/// on or began before the stretch, so its work notes are never taken for an answer.
#[test]
fn the_replies_of_turns_with_a_say_message_are_named() {
    let messages = [
        reply("a0", Some("r1"), false, false),
        reply("a1", Some("r1"), false, true),
        person("p2", Some("r2")),
        reply("a2", Some("r2"), true, false),
        person("p3", None),
        reply("a3", None, false, false),
        reply("a4", None, false, true),
    ];
    assert_eq!(scan(&messages, false, false).said, ["a0", "a1", "a3", "a4"]);
}
