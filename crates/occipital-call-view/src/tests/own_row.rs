//! A bash call's own command row, from the shell module (AFT), says how the
//! command went, whatever the runner says of the call; while that row is
//! still awaited, the call shows no ending of the runner's at all.

use super::*;

const CALL: &str = "toolu_Example0000000000COUNTIN";
const COUNTING: &str = "bash-000000000000001c";
const COUNT: &str = r#"for i in $(seq 1 30); do echo "count $i"; sleep 1; done"#;
const STARTED: u64 = 1_796_748_465_401;
const ENDED: u64 = 1_796_748_495_982;
/// The hand-off AFT gives a foreground command that a person's message
/// detached, as the call's result.
const HANDED: &str = "Foreground bash is running in background as bash-000000000000001c. A completion reminder will be delivered automatically.\nDetached because a user message arrived.";

/// The call as the runner ended it: failed, with the hand-off as its result.
fn detached() -> Stored {
    tool(json!({
        "arguments":{"command":COUNT,"description":"Count to thirty"},
        "callId":CALL, "status":"error", "isError":true, "content":HANDED,
        "startedAtMs":STARTED, "finishedAtMs":STARTED + 2_000,
    }))
}

/// The record AFT writes when a command starts. A hand-off adds its phase;
/// this one has none, as AFT left it when the person's message detached it.
fn started() -> Record {
    Record {
        record: Some(json!({"command":COUNT, "description":"Count to thirty", "workdir":"/work"})),
        completion: None,
    }
}

/// The call's row as AFT lists it: the first row of its recorded list, with the
/// task and times of the command that counted to thirty.
fn row(state: &str) -> CommandRow {
    recorded_row(|row| {
        row["task_id"] = json!(COUNTING);
        row["state"] = json!(state);
        row["started_at_ms"] = json!(STARTED);
    })
}

fn ended(exit: Option<i64>, reason: &str) -> CommandRow {
    recorded_row(|row| {
        row["task_id"] = json!(COUNTING);
        row["state"] = json!("ended");
        row["started_at_ms"] = json!(STARTED);
        row["ended_at_ms"] = json!(ENDED);
        row["exit"] = json!({ "code": exit });
        row["end_reason"] = json!(reason);
    })
}

fn view_of(part: &Stored, shell: Option<ShellRow<'_>>) -> View {
    let record = started();
    let Shown::Built { view } = choose(&Call {
        shell,
        ..call(part, Some(&record), None)
    }) else {
        panic!("a command did not build a view");
    };
    view
}

fn held<'a>(row: &'a CommandRow, printed: &'a Text) -> Option<ShellRow<'a>> {
    Some(ShellRow::Held(LiveShell { row, text: printed }))
}

fn says_failed(view: &View) -> bool {
    view.head
        .as_ref()
        .and_then(|head| head.outcome.as_ref())
        .is_some_and(|outcome| outcome.label == "Failed" || outcome.tone == Tone::Danger)
        || view.parts.iter().any(|part| {
            matches!(part, Part::State { kind: StateKind::Failed, .. })
                || matches!(part, Part::State { words, .. } if words.contains("failed") || words.contains("Failed"))
        })
}

#[test]
fn with_no_row_a_detached_call_keeps_what_the_runner_says() {
    let view = view_of(&detached(), None);
    assert_eq!(ending(&view), ("Failed", Tone::Danger, false));
    assert!(says_failed(&view));
}

#[test]
fn while_its_row_is_awaited_a_call_says_neither_failed_nor_done() {
    let view = view_of(&detached(), Some(ShellRow::Awaited));
    assert!(
        view.head.as_ref().unwrap().outcome.is_none(),
        "the head shows no ending until the row says one"
    );
    assert!(!says_failed(&view), "{view:?}");
    assert!(
        !view
            .parts
            .iter()
            .any(|part| matches!(part, Part::State { .. }))
    );
    assert_eq!(
        outputs(&view),
        [COUNT, HANDED],
        "the command and the result still show"
    );

    let running = tool(json!({
        "arguments":{"command":COUNT}, "callId":CALL, "status":"running", "startedAtMs":STARTED,
    }));
    let view = view_of(&running, Some(ShellRow::Awaited));
    assert!(
        ending(&view).2,
        "a running call still runs while its row is awaited"
    );
}

#[test]
fn the_row_of_the_calls_own_command_says_how_it_ended() {
    for (row, badge, tone) in [
        (ended(Some(0), "exited"), "Exit 0", Tone::Muted),
        (ended(Some(2), "exited"), "Exit 2", Tone::Danger),
        (ended(None, "killed"), "Stopped", Tone::Danger),
        (ended(None, "timed_out"), "Timed out", Tone::Danger),
    ] {
        let view = view_of(&detached(), held(&row, &Text::default()));
        assert_eq!(ending(&view), (badge, tone, false), "{row:?}");
        assert_eq!(
            outputs(&view),
            [COUNT, HANDED],
            "an ended call's own result stays its output"
        );
    }
    let done = view_of(
        &detached(),
        held(&ended(Some(0), "exited"), &Text::default()),
    );
    assert!(!says_failed(&done), "{done:?}");
}

#[test]
fn a_running_row_shows_what_the_command_printed_not_the_hand_off() {
    let row = row("running");
    let printed = "count 1\ncount 2\n";
    let view = view_of(&detached(), held(&row, &printed.into()));
    assert!(ending(&view).2, "the command still runs");
    assert!(!says_failed(&view), "{view:?}");
    assert_eq!(outputs(&view), [COUNT, printed]);
    assert!(view.parts.iter().any(
        |part| matches!(part, Part::Caption { label, facts, .. } if label == "OUTPUT" && facts.iter().any(|fact| fact == "2 lines so far"))
    ));
}

#[test]
fn a_row_with_another_task_than_the_hand_off_named_does_not_decide() {
    // With no record, the hand-off's first line names the task the call
    // moved to; a row of another task is not that command's.
    let part = detached();
    let mut other = ended(Some(2), "exited");
    other.task_id = "bash-0000000000000001".into();
    let Shown::Built { view } = choose(&Call {
        shell: held(&other, &Text::default()),
        ..call(&part, None, None)
    }) else {
        panic!("a command did not build a view");
    };
    assert_eq!(ending(&view), ("Running", Tone::Muted, true));
}
