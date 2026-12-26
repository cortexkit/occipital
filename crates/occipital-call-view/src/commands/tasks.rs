use super::{Fields, display_folder, task_id};
use crate::{
    Call, Text,
    fields::{field, output},
    outcome::{Outcome, Tone},
    request::{Request, fact, hint, title_outcome},
    view::{CompletionMark, Fold, Format, Icon, Part, StateKind, View},
    words::{capitalized, duration, limit, line_count, number, word},
};

const TASK_FIELDS: &[(&str, &str)] = &[
    ("taskId", "Task"),
    ("timeoutMs", "Wait limit (ms)"),
    ("pattern", "Wait for"),
    ("outputMode", "Output"),
    ("outputOffset", "Start output at byte"),
    ("stderrOffset", "Start error output at byte"),
    ("once", "Once"),
];

fn held<'a>(call: &Call<'a>) -> Fields<'a, 3> {
    Fields([call.completion, call.detail, call.record])
}

pub(crate) fn status(call: &Call<'_>) -> Option<View> {
    task_view(call, false)
}
pub(crate) fn watch(call: &Call<'_>) -> Option<View> {
    task_view(call, true)
}

fn task_view(call: &Call<'_>, watching: bool) -> Option<View> {
    let req = Request::of(call)?;
    let id = req.word("taskId").filter(|id| task_id(id))?;
    let stored = held(call);
    let command = stored.word("command");
    let ask = if watching {
        "Wait for a background command"
    } else {
        "Check a background command"
    };
    let mut view = req.view(
        Icon::Command,
        stored.word("description").unwrap_or(ask),
        (!watching).then(|| "status".into()),
    );
    if let Some(command) = command {
        output(
            &mut view.parts,
            "COMMAND".into(),
            command.into(),
            Format::Literal,
            Fold::Whole,
            Vec::new(),
        );
    }
    let seen = req.answer().and_then(|text| {
        if watching {
            watch_answer(text, id)
        } else {
            status_answer(text, id)
        }
    });
    let mut facts = Vec::new();
    facts.extend(
        stored
            .word("workdir")
            .map(|dir| fact(Some(Icon::Folder), None, display_folder(dir))),
    );
    facts.extend(
        req.word("pattern")
            .map(|p| fact(None, None, format!("Waiting for {p}"))),
    );
    facts.extend(req.uint("timeoutMs").map(|ms| {
        fact(
            Some(Icon::Timer),
            None,
            format!("For at most {}", limit(ms)),
        )
    }));
    facts.extend(
        seen.as_ref()
            .and_then(|answer| answer.elapsed)
            .map(|elapsed| fact(Some(Icon::Timer), Some("Command ran for"), elapsed)),
    );
    if !facts.is_empty() {
        view.parts.push(Part::Facts(facts));
    }
    let mut skip = vec![];
    if seen.is_some() {
        skip.push("taskId");
    }
    if req.word("pattern").is_some() {
        skip.push("pattern");
    }
    if req.uint("timeoutMs").is_some() {
        skip.push("timeoutMs");
    }
    req.extra(&mut view, TASK_FIELDS, &skip);
    let Some(seen) = seen else {
        req.written(&mut view);
        return Some(view);
    };
    let tone = if seen.exit.is_some_and(|exit| exit != 0) {
        Tone::Danger
    } else {
        Tone::Muted
    };
    let label = seen.exit.map_or_else(
        || {
            if watching {
                "Still running".into()
            } else {
                "Running".into()
            }
        },
        |exit| format!("Exit {exit}"),
    );
    if let Some(head) = &mut view.head {
        head.outcome = Some(Outcome {
            label: label.into(),
            tone,
            running: seen.exit.is_none(),
        });
        if let Some(wait_ms) = seen.wait_ms {
            head.beside = Some(format!("waited {}", duration(wait_ms)));
        }
    }
    // A returned wait is complete even when the command it watched is not.
    let kind = match (watching, seen.exit) {
        (true, _) | (false, Some(0)) => StateKind::Ended(CompletionMark::Check),
        (false, Some(_)) => StateKind::Failed,
        (false, None) => StateKind::Running,
    };
    view.parts
        .push(Part::state(kind, seen.state, Some(id.into())));
    let printed = seen.printed.map(|text| req.shared(text));
    if let Some(text) = printed.or_else(|| stored.text("output").map(Text::from)) {
        let label = if seen.exit.is_some() {
            "OUTPUT, WHEN IT ENDED"
        } else {
            "OUTPUT SO FAR"
        };
        let lines = vec![line_count(&text)];
        output(
            &mut view.parts,
            label.into(),
            text,
            Format::Literal,
            Fold::OUTPUT,
            lines,
        );
        if stored.boolean("outputCut") == Some(true) {
            view.parts
                .push(hint("Only the end of the output was kept."));
        }
    }
    Some(view)
}

struct TaskAnswer<'a> {
    state: String,
    printed: Option<&'a str>,
    wait_ms: Option<u64>,
    exit: Option<i64>,
    elapsed: Option<&'a str>,
}

fn task_line<'a>(line: &'a str, id: &str) -> Option<&'a str> {
    let (task, status) = line.strip_prefix("Task ")?.split_once(": ")?;
    (task == id).then_some(status)
}

fn status_answer<'a>(text: &'a str, id: &str) -> Option<TaskAnswer<'a>> {
    let (line, note) = text.trim_end_matches('\n').split_once('\n')?;
    if note != "A completion reminder will be delivered automatically; don't poll." {
        return None;
    }
    let status = task_line(line, id)?;
    let (job, detail) = status
        .strip_prefix("running · remote job ")?
        .split_once(" · ")?;
    if !job.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        || !job.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
        || detail.is_empty()
    {
        return None;
    }
    Some(TaskAnswer {
        state: format!("Running · remote job {job} · {detail}"),
        printed: None,
        wait_ms: None,
        exit: None,
        elapsed: None,
    })
}

fn watch_answer<'a>(text: &'a str, id: &str) -> Option<TaskAnswer<'a>> {
    let (line, rest) = text.split_once('\n')?;
    let status = task_line(line, id)?;
    let (waited, tail) = rest.split_once('\n').unwrap_or((rest, ""));
    let (ms, rest) = waited.strip_prefix("Waited ")?.split_once("ms (limit ")?;
    let (limit, reason) = rest.split_once("ms); ")?;
    let wait_ms = Some(number(ms)?);
    number(limit)?;
    // A wait can end before the task does. Its timeout is not the command's.
    let (state, printed, exit, elapsed) = if status == "running"
        && reason
            == "timeout reached without match. The command is still running; this is not a failure. Watch again, do other work, or end your turn: the completion reminder wakes you."
    {
        // Below that sentence stands only when the shell would end the command.
        (
            "The wait ended first. The command goes on.",
            None,
            None,
            None,
        )
    } else {
        let (exit, elapsed) = status.strip_prefix("completed (exit ")?.split_once(") ")?;
        let exit: i64 = exit.parse().ok()?;
        if reason != format!("task exited (completed, exit {exit}).") {
            return None;
        }
        number(elapsed.strip_suffix('s')?)?;
        (
            "The command ended while the Fonso waited.",
            (!tail.is_empty()).then_some(tail),
            Some(exit),
            Some(elapsed),
        )
    };
    Some(TaskAnswer {
        state: state.into(),
        printed,
        wait_ms,
        exit,
        elapsed,
    })
}

pub(crate) fn kill(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let id = req.word("taskId").filter(|id| task_id(id))?;
    let stored = held(call);
    let command = stored.word("command");
    let stopped = req
        .answer()
        .and_then(|text| task_line(text.trim_end_matches('\n'), id))
        == Some("killed");
    let title = if stopped {
        "Stopped a background command"
    } else {
        "Stop a background command"
    };
    let mut view = req.view(Icon::Command, title, command.map(str::to_owned));
    if stopped {
        title_outcome(&mut view, "Stopped", false);
        let mut rows = vec![field("Task", id)];
        rows.extend(
            stored
                .uint("runDurationMs")
                .map(|ms| field("Had run", duration(ms))),
        );
        rows.push(field("Ended", "Killed"));
        rows.extend(req.table(TASK_FIELDS, &["taskId"]));
        view.table(rows);
    } else {
        req.extra(&mut view, TASK_FIELDS, &[]);
        req.written(&mut view);
    }
    Some(view)
}

pub(crate) fn write_input(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    req.word("taskId").filter(|id| task_id(id))?;
    let input = req.input.get("input")?;
    let input = if let Some(text) = input.as_str() {
        text.to_owned()
    } else {
        input
            .as_array()?
            .iter()
            .map(|item| {
                if let Some(text) = item.as_str() {
                    Some(text.to_owned())
                } else {
                    item.get("key").and_then(word).map(press_key)
                }
            })
            .collect::<Option<Vec<_>>>()?
            .join(" · ")
    };
    let mut view = req.view(Icon::Command, "Write to a running program", None);
    let mut rows = req.table(TASK_FIELDS, &[]);
    rows.push(field("Input", input));
    view.table(rows);
    req.written(&mut view);
    Some(view)
}

fn press_key(key: &str) -> String {
    if let Some(letter) = key.strip_prefix("ctrl-") {
        return format!("Press Ctrl+{}", letter.to_uppercase());
    }
    format!("Press {}", capitalized(key))
}
