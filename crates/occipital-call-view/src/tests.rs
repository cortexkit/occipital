//! The builders, each on calls in the shape a transcript stores them.

use serde_json::{Value, json};

use crate::{
    choose::BUILDERS,
    fields::{field, fields, table},
    view::TableRow,
    words::{laid_out, running_since},
    *,
};

mod code_tools;
mod fonsos;
mod memory;
mod other;
mod own_row;
mod page;
mod readable;
mod submitted;

const COMMAND: &str = "cd /workspace/demo && printf hello";
const TASK: &str = "bash-0123456789abcdef";
const LAUNCH: &str = "Background task started: bash-0123456789abcdef. A completion reminder will be delivered automatically; don't poll bash_status.";

/// A call as a transcript stores it, with the members of an app beside it at
/// what most tests need.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stored {
    tool: String,
    pub(crate) input: RawValue,
    pub(crate) output: RawValue,
    status: Option<String>,
    is_error: Option<bool>,
    unanswered: Option<String>,
    started_at_ms: Option<u64>,
    finished_at_ms: Option<u64>,
    media: Vec<Media>,
}

impl Stored {
    /// Read a stored part. `arguments` is the whole input; `input` with
    /// `inputTruncatedFields` is what a chat's page keeps of a long one.
    pub(crate) fn of(part: Value) -> Self {
        let text = |name: &str| part[name].as_str().map(str::to_owned);
        let whole = match &part["arguments"] {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            value => Some(value.to_string()),
        };
        let cut = part["inputTruncatedFields"]
            .as_array()
            .is_some_and(|fields| !fields.is_empty());
        let input = whole
            .clone()
            .or_else(|| part["input"].as_object().map(|_| part["input"].to_string()));
        Self {
            tool: text("tool").unwrap(),
            input: RawValue {
                text: input.map(Text::from),
                bytes: None,
                shortened: whole.is_none() && cut,
            },
            output: RawValue {
                text: text("content").map(Text::from),
                bytes: part["outputBytes"].as_u64(),
                shortened: false,
            },
            status: text("status"),
            is_error: part["isError"].as_bool(),
            unanswered: text("unanswered"),
            started_at_ms: part["startedAtMs"].as_u64(),
            finished_at_ms: part["finishedAtMs"].as_u64(),
            media: part["media"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|file| Media {
                    name: None,
                    mime: file["mime"].as_str().map(str::to_owned),
                    bytes: file["byteCount"].as_u64(),
                    sha256: file["sha256"].as_str().map(str::to_owned),
                    width: file["width"].as_u64().and_then(|n| u32::try_from(n).ok()),
                    height: file["height"].as_u64().and_then(|n| u32::try_from(n).ok()),
                })
                .collect(),
        }
    }

    /// Whether what is stored says that the call has ended.
    pub(crate) fn has_ended(&self) -> bool {
        outcome(
            Ended {
                status: self.status.as_deref(),
                is_error: self.is_error,
                unanswered: self.unanswered.as_deref(),
                finished_at_ms: self.finished_at_ms,
            },
            false,
        )
        .is_some()
    }

    pub(crate) fn call(&self) -> Call<'_> {
        Call {
            status: self.status.as_deref(),
            is_error: self.is_error,
            unanswered: self.unanswered.as_deref(),
            started_at_ms: self.started_at_ms,
            finished_at_ms: self.finished_at_ms,
            media: &self.media,
            runs: !self.has_ended(),
            ..Call::new(&self.tool, &self.input, &self.output)
        }
    }
}

/// What a tool's module keeps of a call.
#[derive(Clone, Default)]
struct Record {
    record: Option<Value>,
    completion: Option<Value>,
}

/// Whether the call ended at its plain fields, which have no head.
fn is_plain(shown: &Shown) -> bool {
    matches!(shown, Shown::Built { view } if view.head.is_none())
}

fn tool(extra: Value) -> Stored {
    let mut base = json!({"type":"tool", "tool":"bash"});
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    Stored::of(base)
}

/// Whether the call of this part runs, for the parts here, which say in one way
/// or another when it doesn't.
fn runs(part: &Stored) -> bool {
    part.output.text.is_none() && !part.has_ended()
}

fn call<'a>(part: &'a Stored, record: Option<&'a Record>, detail: Option<&'a Value>) -> Call<'a> {
    Call {
        record: record.and_then(|held| held.record.as_ref()),
        completion: record.and_then(|held| held.completion.as_ref()),
        detail,
        now: 300_000,
        runs: runs(part),
        ..part.call()
    }
}

fn built(part: &Stored, record: Option<&Record>, detail: Option<&Value>) -> View {
    let Shown::Built { view } = choose(&call(part, record, detail)) else {
        panic!("call did not build a view")
    };
    readable::check(part, &view);
    view
}

fn outputs(view: &View) -> Vec<&str> {
    view.parts
        .iter()
        .filter_map(|part| match part {
            Part::Output { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn ending(view: &View) -> (&str, Tone, bool) {
    let outcome = view.head.as_ref().unwrap().outcome.as_ref().unwrap();
    (&outcome.label, outcome.tone, outcome.running)
}

/// The first row of AFT's recorded list of commands, with the facts a page
/// words read out of it as an app reads them.
fn recorded_row(edit: impl FnOnce(&mut Value)) -> CommandRow {
    let capture: Value = serde_json::from_str(include_str!(
        "../tests/recordings/shells-running-watch.json"
    ))
    .unwrap();
    let mut row = capture["reply"][0]["rows"][0].clone();
    edit(&mut row);
    let ended = row["state"] == "ended";
    let ending = match (row["exit"]["code"].as_i64(), row["end_reason"].as_str()) {
        (Some(code), _) => Ending::Code(code),
        (None, Some("killed")) => Ending::Stopped,
        (None, Some("timed_out")) => Ending::TimedOut,
        _ => Ending::Unknown,
    };
    CommandRow {
        task_id: row["task_id"].as_str().unwrap().into(),
        background: row["kind"] == "background",
        running: row["state"] == "running",
        ending: ended.then_some(ending),
        stopped_by_person: row["stopped_by"] == "person",
        started_at_ms: row["started_at_ms"].as_u64(),
        ended_at_ms: row["ended_at_ms"].as_u64(),
    }
}

#[test]
fn shell_time_limit_does_not_claim_a_running_command_was_stopped() {
    for (status, expected) in [
        ("running", "Stops after 30 min at most"),
        ("completed", "Time limit: 30 min"),
    ] {
        let part = tool(
            json!({"arguments": {"command": COMMAND, "timeout": 1_800_000}, "status": status}),
        );
        let view = built(&part, None, None);
        assert!(view.parts.iter().any(|part| matches!(part, Part::Facts(facts) if facts.iter().any(|fact| fact.text == expected))), "expected the time limit to read {expected:?}; parts were {:?}", view.parts);
    }
}

#[test]
fn sparse_lines_copy_and_speak_the_original_positions() {
    let part = Part::LinesAt {
        path: "src/station.rs".into(),
        label: "Outline".into(),
        rows: vec![
            (4, "struct Station".into()),
            (200_012, "fn record()".into()),
        ],
        more: Some("More symbols were not shown.".into()),
    };
    let expected = "src/station.rs\nOutline\n4: struct Station\n200012: fn record()\nMore symbols were not shown.";
    assert_eq!(part.copy_text(), expected);
    assert_eq!(part.speak(), expected);
    assert_eq!(
        View {
            parts: vec![part],
            ..View::default()
        }
        .copy_text()
        .as_deref(),
        Some(expected)
    );
}

#[test]
fn plain_short_scalars_long_fields_and_json_result_keep_their_own_places() {
    let result = "{\"words\":[1,2]}";
    let long = "p".repeat(44);
    let at_limit = "s".repeat(42);
    let view = built(
        &tool(
            json!({"tool":"another","arguments":{"filter":at_limit,"brief":"first\nsecond","large":long,"nested":[1]},"content":result}),
        ),
        None,
        None,
    );
    assert!(
        matches!(&view.parts[0], Part::Facts(items) if items.len() == 1 && items[0].words() == format!("filter: {at_limit}"))
    );
    assert!(matches!(&view.parts[1], Part::Caption { label, .. } if label == "brief"));
    assert_eq!(outputs(&view), ["first\nsecond", &long, "[1]", result]);
    assert!(
        matches!(&view.parts[7], Part::Caption { label, facts, .. } if label == "OUTPUT" && facts == &["6 lines"])
    );
    assert!(matches!(
        &view.parts[8],
        Part::Output {
            format: Format::Json,
            ..
        }
    ));
    assert_eq!(view.parts[7].copy_text(), result);
    assert_eq!(
        laid_out(result).unwrap(),
        "{\n  \"words\": [\n    1,\n    2\n  ]\n}"
    );
}

fn record(fields: Value) -> Record {
    Record {
        record: Some(
            json!({"command":COMMAND, "description":"Print a greeting", "workdir":"/workspace/demo"}),
        ),
        completion: Some(fields),
    }
}

fn launch_record(completion: Option<Value>) -> Record {
    // The pinned display samples lack a background launch. Use the fields AFT
    // writes when the foreground call returns the task ID.
    Record {
        record: Some(json!({"phase":"background_started", "outcome":"success", "taskId":TASK})),
        completion,
    }
}

#[test]
fn command_finished_from_completion_and_from_task_trailer() {
    let held = record(json!({"exitCode":0, "outcome":"success", "durationMs":10}));
    let made = built(
        &tool(json!({"arguments":{"command":"fallback"}})),
        Some(&held),
        Some(&json!({"output":"hello"})),
    );
    let text = built(
        &tool(json!({"arguments":{"command":COMMAND}, "content":format!("hello\n[task {TASK}]")})),
        None,
        None,
    );
    for view in [made, text] {
        assert_eq!(ending(&view), ("Exit 0", Tone::Muted, false));
        assert_eq!(outputs(&view), [COMMAND, "hello"]);
        assert!(
            view.parts
                .iter()
                .any(|p| matches!(p, Part::Facts(facts) if facts[0].text == "/workspace/demo"))
        );
    }
}

#[test]
fn command_failed_from_completion_and_from_exit_before_task() {
    let held = record(json!({"exitCode":7, "status":"failed", "output":"could not print\n"}));
    let made = built(&tool(json!({})), Some(&held), None);
    let text = built(
        &tool(
            json!({"arguments":{"command":COMMAND},"content":format!("could not print\n\n[exit code: 7]\n[task {TASK}]")}),
        ),
        None,
        None,
    );
    for view in [made, text] {
        assert_eq!(ending(&view), ("Exit 7", Tone::Danger, false));
        assert_eq!(outputs(&view), [COMMAND, "could not print\n"]);
    }
}

#[test]
fn background_call_uses_completion_if_held_and_launch_text_if_that_is_all_it_has() {
    let held = launch_record(Some(json!({
        "phase":"background_finished", "outcome":"success", "endReason":"exited",
        "exitCode":0, "durationMs":1_080_000,
    })));
    let part = tool(json!({"arguments":{"command":COMMAND,"background":true},"content":LAUNCH}));
    let ended = built(&part, Some(&held), Some(&json!({"output":"hello"})));
    assert!(
        matches!(&ended.parts[3], Part::State { words, beside: Some(task), .. } if words == "Ran in the background and ended 18 minutes later." && task == TASK)
    );
    assert_eq!(outputs(&ended), [COMMAND, "hello"]);
    let launched = built(&part, None, None);
    assert!(
        matches!(&launched.parts[3], Part::State { words, beside: Some(task), .. } if words == "Running in the background." && task == TASK)
    );
    assert_eq!(outputs(&launched), [COMMAND]);
}

#[test]
fn a_foreground_command_moved_to_the_background_reads_as_running_there_not_failed() {
    let deadline = "AFT kills this task at 2026-12-07 16:10:00.000Z, when it has run 30 minutes (the `timeout` you passed); about 27 minutes remain.";
    let detached = format!(
        "Foreground bash is running in background as {TASK}. A completion reminder will be \
         delivered automatically; use bash_status({{ taskId: \"{TASK}\" }}) to inspect output \
         or bash_kill({{ taskId: \"{TASK}\" }}) to terminate.\n\
         Detached because a user message arrived.\n{deadline}"
    );
    let record = launch_record(None);
    for (record, status, is_error) in [
        (Some(&record), "failed", false),
        (Some(&record), "error", false),
        (None, "error", true),
    ] {
        let part = tool(json!({
            "arguments":{"command":COMMAND}, "content":detached, "status":status, "isError":is_error,
        }));
        let view = built(&part, record, None);
        assert!(
            view.parts.iter().any(|p| matches!(p, Part::State { kind: StateKind::Running, words, beside: Some(task) } if words == "Running in the background." && task == TASK)),
            "a detached command doesn't read as running in the background"
        );
        assert_eq!(ending(&view), ("Running", Tone::Muted, true));
        assert!(view.parts.iter().any(|p| matches!(p, Part::Hint { text, .. } if text == &format!("Detached because a user message arrived.\n{deadline}"))));
    }
}

#[test]
fn a_background_launch_uses_its_record_even_if_aft_rewords_the_result() {
    let part =
        tool(json!({"arguments":{"command":COMMAND}, "content":"Handed off.", "status":"failed"}));
    let view = built(&part, Some(&launch_record(None)), None);
    assert_eq!(ending(&view), ("Running", Tone::Muted, true));
    assert!(view.parts.iter().any(|p| matches!(p, Part::State { words, beside: Some(task), .. } if words == "Running in the background." && task == TASK)));
}

#[test]
fn background_completion_reports_failure_stop_and_timeout() {
    let part =
        tool(json!({"arguments":{"command":COMMAND}, "content":LAUNCH, "status":"completed"}));
    for (reason, exit, badge, state) in [
        (
            "exited",
            2,
            "Exit 2",
            "Ran in the background and failed 3 minutes later.",
        ),
        ("killed", 137, "Stopped", "Stopped."),
        ("timed_out", 124, "Timed out", "Timed out."),
    ] {
        let held = launch_record(Some(json!({
            "phase":"background_finished", "outcome":"error", "endReason":reason,
            "exitCode":exit, "durationMs":180_000,
        })));
        let view = built(&part, Some(&held), None);
        assert_eq!(ending(&view), (badge, Tone::Danger, false));
        assert!(view.parts.iter().any(|p| matches!(p, Part::State { kind: StateKind::Failed, words, beside: Some(task) } if words == state && task == TASK)));
    }
}

#[test]
fn background_launch_framing_uses_only_the_first_line() {
    for text in [
        format!("PTY task started: {TASK}. Use bash_write to send input."),
        format!(
            "Foreground bash didn't finish within 10 seconds and was promoted to background: {TASK}"
        ),
        format!(
            "The command is still running after 30 minutes, the wait limit (bash.worker_wait_max_ms), so it now runs in the background as {TASK}."
        ),
        format!(
            "Foreground bash is running in background as {TASK}.\nDetached because AFT is restarting; the command keeps running."
        ),
    ] {
        let part = tool(json!({"content":text, "status":"error"}));
        let view = built(&part, None, None);
        assert_eq!(ending(&view), ("Running", Tone::Muted, true), "{text}");
        let stdout = tool(json!({"content":format!("stdout:\n{text}"), "status":"error"}));
        assert_eq!(
            ending(&built(&stdout, None, None)),
            ("Failed", Tone::Danger, false)
        );
    }
}

#[test]
fn matching_live_shell_overrides_background_completion_and_keeps_launch_text() {
    let part = tool(json!({"arguments":{"command":COMMAND}, "content":LAUNCH}));
    let held = launch_record(Some(json!({
        "phase":"background_finished", "outcome":"error", "endReason":"exited", "exitCode":2,
    })));
    let mut row = recorded_row(|_| ());
    let live_view = |row: &CommandRow, held: &Record| {
        let text = "live output".into();
        let shell = LiveShell { row, text: &text };
        let Shown::Built { view } = choose(&Call {
            shell: Some(ShellRow::Held(shell)),
            ..call(&part, Some(held), None)
        }) else {
            panic!("a launch did not build a view");
        };
        view
    };
    assert_eq!(
        ending(&live_view(&row, &held)),
        ("Exit 2", Tone::Danger, false),
        "a different task must not override this one"
    );
    row.task_id = TASK.into();
    let running = live_view(&row, &held);
    assert_eq!(ending(&running), ("Running", Tone::Muted, true));
    assert_eq!(outputs(&running), [COMMAND, "live output"]);
    (row.running, row.ending) = (false, Some(Ending::Unknown));
    let ended = live_view(&row, &launch_record(None));
    assert_eq!(ending(&ended), ("Ended", Tone::Muted, false));
    assert!(ended.parts.iter().any(
        |p| matches!(p, Part::State { kind: StateKind::Info, words, .. } if words == "Ended.")
    ));
}

/// A command AFT's record calls killed reads as the person's stop when its
/// row says the person stopped it, and as the record says once AFT no
/// longer lists the row.
#[test]
fn a_killed_record_reads_stopped_by_you_from_the_row_and_stopped_without_it() {
    let part =
        tool(json!({"arguments":{"command":COMMAND}, "content":LAUNCH, "status":"completed"}));
    let completion = json!({
        "phase":"background_finished", "outcome":"error", "endReason":"killed", "exitCode":137,
    });
    assert!(row_tells_the_end(&completion));
    assert!(row_tells_the_end(&json!({"reason": "killed"})));
    assert!(!row_tells_the_end(
        &json!({"endReason": "exited", "exitCode": 2})
    ));
    let held = launch_record(Some(completion));
    let row = recorded_row(|row| {
        row["task_id"] = json!(TASK);
        row["state"] = json!("ended");
        row["exit"] = json!({"code": 137});
        row["end_reason"] = json!("killed");
        row["stopped_by"] = json!("person");
    });
    let text = Text::default();
    let shell = LiveShell {
        row: &row,
        text: &text,
    };
    let Shown::Built { view: followed } = choose(&Call {
        shell: Some(ShellRow::Held(shell)),
        ..call(&part, Some(&held), None)
    }) else {
        panic!("a launch did not build a view");
    };
    assert_eq!(ending(&followed), ("Stopped by you", Tone::Muted, false));
    assert!(followed.parts.iter().any(
        |p| matches!(p, Part::State { kind: StateKind::Info, words, .. } if words == "Stopped by you.")
    ));
    // The row is gone: the record says how it ended.
    let gone = built(&part, Some(&held), None);
    assert_eq!(ending(&gone), ("Stopped", Tone::Danger, false));
}

#[test]
fn running_command_from_record_and_from_launch_shows_no_output() {
    let held =
        record(json!({"status":"running","elapsedMs":240_000,"taskId":TASK,"background":true}));
    let made = built(
        &tool(json!({"arguments":{"command":COMMAND,"runon":"linux,8c"}})),
        Some(&held),
        Some(&json!({"output":"partial"})),
    );
    let text = built(
        &tool(
            json!({"arguments":{"command":COMMAND,"runon":"linux,8c"},"startedAtMs":60_000,"content":LAUNCH}),
        ),
        None,
        None,
    );
    for view in [made, text] {
        assert_eq!(ending(&view), ("4 m 00 s", Tone::Muted, true));
        assert_eq!(outputs(&view), [COMMAND]);
        assert!(view.parts.iter().any(|p| matches!(p, Part::State { words, .. } if words == "Running in the background on a build server.")));
    }
}

#[test]
fn refused_command_from_record_and_from_transport_text_starts_with_its_own_words() {
    let reason = "Command refused by the provider.";
    let held = record(json!({"status":"refused","reason":reason}));
    let made = built(&tool(json!({})), Some(&held), None);
    let framed = format!("{reason}\nmodule: aft\ncode: module_reloading\nnothing was sent");
    let text = built(
        &tool(json!({"arguments":{"command":COMMAND},"content":framed})),
        None,
        None,
    );
    for (view, message) in [(made, reason), (text, framed.as_str())] {
        assert_eq!(ending(&view), ("Refused", Tone::Danger, false));
        assert_eq!(outputs(&view), [COMMAND]);
        assert!(matches!(&view.parts[0], Part::State { words, .. } if words == message));
    }
}

#[test]
fn unrecognised_result_is_whole_byte_for_byte() {
    let text = "\n café\r\n[exit code: seven]\n[task bash-not-a-key]\n";
    let view = built(
        &tool(json!({"arguments":{"command":COMMAND}, "content":text})),
        None,
        None,
    );
    assert_eq!(
        outputs(&view),
        [COMMAND, text],
        "unrecognised result bytes were lost"
    );
}

#[test]
fn framing_like_lines_in_the_middle_stay_output() {
    let kept = format!("first\n[exit code: 7]\n[task {TASK}]\n{LAUNCH}\nlast");
    let text = format!("{kept}\n[task {TASK}]");
    let view = built(
        &tool(json!({"arguments":{"command":COMMAND}, "content":text})),
        None,
        None,
    );
    assert_eq!(
        outputs(&view),
        [COMMAND, &kept],
        "interior framing-like output was removed"
    );
    assert_eq!(ending(&view), ("Exit 0", Tone::Muted, false));
}

#[test]
fn fold_keeps_head_and_tail_and_counts_only_the_lines_between() {
    let text = (1..=194)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let pieces = Fold::OUTPUT.pieces(&text, false);
    assert!(
        matches!(pieces.as_slice(), [Piece::Text(_, first), Piece::Cut(170), Piece::Text(_, last)]
        if first.starts_with("line 1\n") && first.ends_with("\nline 17") && last.starts_with("line 188\n") && last.ends_with("\nline 194")),
        "fold did not keep the final seven lines and count the middle"
    );
    assert_eq!(
        Fold::OUTPUT.pieces(&text, true),
        [Piece::Text(0..text.len(), &text)]
    );
}

#[test]
fn reported_commands_draw_each_pinned_notice_and_call_out_a_cut_preview() {
    let cards: Value = serde_json::from_str(include_str!(
        "../tests/recordings/notices-of-finished-commands.json"
    ))
    .unwrap();
    let of = |record: &Value| {
        reported(Notice {
            sender: record["sender"].as_str().unwrap(),
            view: record["view"].as_str().unwrap(),
            data: &record["data"],
        })
        .unwrap()
    };
    for (id, label, tone) in [
        ("msg_2", "Exit 0", Tone::Muted),
        ("msg_3", "Exit 1", Tone::Danger),
        ("msg_4", "Stopped", Tone::Danger),
        ("msg_5", "Timed out", Tone::Danger),
        ("msg_6", "1 m 35 s", Tone::Muted),
        ("msg_7", "Exit 0", Tone::Muted),
    ] {
        let card = &cards["result"]["notices"][id];
        let view = of(card);
        assert_eq!(ending(&view), (label, tone, id == "msg_6"), "{id}");
        assert_eq!(
            outputs(&view),
            [
                card["data"]["command"].as_str().unwrap(),
                card["data"]["output_preview"].as_str().unwrap()
            ]
        );
        assert_eq!(
            view.parts.iter().any(
                |p| matches!(p, Part::Hint { text, .. } if text == "Only the end of the output was kept.")
            ),
            card["data"]["output_cut"].as_bool().unwrap()
        );
        if id == "msg_6" {
            assert!(view.parts.iter().any(|p| matches!(p, Part::State { words, .. } if words == "Watch matched: error: build failed")));
        }
    }
    let samples: Value = serde_json::from_str(include_str!(
        "../tests/recordings/notice-of-a-running-command.json"
    ))
    .unwrap();
    let card = &samples["result"]["calls"]["ck_one"][0]["noticeRecord"];
    let view = of(card);
    assert_eq!(ending(&view), ("20 m 00 s", Tone::Muted, true));
    assert_eq!(outputs(&view), [card["data"]["command"].as_str().unwrap()]);
}

#[test]
fn each_part_has_spoken_words_even_without_contents() {
    let parts = [
        Part::Caption {
            label: "".into(),
            facts: vec![],
            copies: None,
        },
        Part::Output {
            text: "".into(),
            fold: Fold::Whole,
            format: Format::Literal,
        },
        Part::Facts(vec![]),
        Part::State {
            kind: StateKind::Running,
            words: "".into(),
            beside: None,
        },
        Part::Hint {
            text: "".into(),
            style: HintStyle::Quiet,
        },
        Part::Lines {
            path: "".into(),
            first: 1,
            lines: vec![],
            some_of_file: false,
            more: None,
        },
        Part::Matches(vec![]),
        Part::SourceMatches(vec![]),
        Part::Table {
            rows: vec![],
            refusal: None,
        },
        Part::Changes(vec![]),
        Part::Picture(StoredFile {
            name: "".into(),
            detail: None,
            mime: None,
            sha256: None,
            width: None,
            height: None,
        }),
        Part::words(""),
        Part::Parties {
            from: Party {
                name: "".into(),
                agent: None,
            },
            to: vec![],
            note: None,
        },
        Part::Rows(vec![]),
    ];
    for part in parts {
        assert!(!part.speak().trim().is_empty(), "{part:?} is silent");
    }
}

#[test]
fn a_call_reads_at_most_eight_pictures() {
    let view = |count| View {
        head: None,
        action: None,
        parts: (0..count)
            .map(|index| {
                Part::Picture(StoredFile {
                    name: format!("picture-{index}.png"),
                    detail: Some("PNG".into()),
                    mime: None,
                    sha256: Some(format!("digest-{index}")),
                    width: Some(640),
                    height: Some(160),
                })
            })
            .collect(),
    };
    let budget = picture_budget(&view(10));
    assert_eq!(budget.drawn, (0..PICTURE_READ_LIMIT).collect::<Vec<_>>());
    assert_eq!(budget.not_shown, 2);
    assert_eq!(picture_budget(&view(8)).not_shown, 0);
}

#[test]
fn words_fold_above_800_characters_and_keep_the_whole_text() {
    assert!(matches!(
        Part::words("é".repeat(800)),
        Part::Words { fold: None, .. }
    ));
    let text = format!("{}the end", "é".repeat(1673));
    let words = Part::words(&text);
    assert!(
        matches!(&words, Part::Words { fold: Some(fold), .. } if fold.caption() == "1,680 characters")
    );
    assert_eq!(words.copy_text(), text);
    assert_eq!(words.speak(), text);
    assert!(matches!(
        Part::words("a".repeat(801)),
        Part::Words { fold: Some(_), .. }
    ));
}

#[test]
fn a_view_action_exists_only_for_a_supported_destination_with_an_id() {
    assert_eq!(
        Action::from_ref("Open the work", "work", "sample-item")
            .unwrap()
            .opens,
        Opens::Work("sample-item".into())
    );
    assert_eq!(
        Action::from_ref("Open the ask", "ask", "sample-ask")
            .unwrap()
            .opens,
        Opens::Ask("sample-ask".into())
    );
    assert_eq!(
        Action::from_ref("Open the link", "link", "https://example.test")
            .unwrap()
            .opens,
        Opens::Link("https://example.test".into())
    );
    for kind in ["room", "consult", "unknown"] {
        assert!(
            Action::from_ref("Open", kind, "sample").is_none(),
            "unsupported destination {kind} received an action"
        );
    }
    assert!(Action::from_ref("Open", "work", " ").is_none());
}

#[test]
fn a_table_speaks_the_refusal_before_the_rows_and_sources_keep_the_whole_excerpt() {
    let table = Part::Table {
        rows: vec![TableRow {
            name: "In".into(),
            text: "Sample app".into(),
            code: Some("test.sample".into()),
        }],
        refusal: Some(Refusal {
            title: "Refused".into(),
            detail: Some("The screen is locked.".into()),
        }),
    };
    assert_eq!(
        table.speak(),
        "Refused\nThe screen is locked.\nIn: Sample app · test.sample"
    );
    let sources = Part::SourceMatches(vec![SourceMatches {
        icon: Icon::Message,
        name: "Message".into(),
        agent: None,
        detail: Some("FINCH".into()),
        lines: vec![MatchText {
            text: "The first line.\nAnd the end of the whole excerpt.".into(),
            spans: vec![],
        }],
    }]);
    assert_eq!(
        sources.copy_text(),
        "Message · FINCH\nThe first line.\nAnd the end of the whole excerpt."
    );
}

/// A call left running overnight says the day it started, not a bare time
/// that reads as today's.
#[test]
fn a_call_running_since_another_day_names_that_day() {
    let utc = |d, h| {
        chrono::NaiveDate::from_ymd_opt(2026, 12, d)
            .unwrap()
            .and_hms_opt(h, 26, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis() as u64
    };
    let (now, zone) = (utc(4, 18), Zone::Utc);
    assert_eq!(
        running_since(Some(utc(4, 17)), now, zone),
        "Running since 17:26."
    );
    assert_eq!(
        running_since(Some(utc(3, 23)), now, zone),
        "Running since 3 Dec 23:26."
    );
    assert_eq!(running_since(None, now, zone), "Running.");
}

#[test]
fn source_runs_do_not_join_gaps_or_reordered_rows() {
    assert_eq!(source_runs([8, 9, 12, 13, 5, 5]), [0..2, 2..4, 4..5, 5..6]);
    assert!(source_runs([]).is_empty());
}
