//! Work given to somebody else: a worker, a sidekick or a panel of models, and
//! the result a worker hands in.

use serde_json::Value;

use crate::{
    Call,
    held::{Held, fact, row, state, words},
    object::{Object, items},
    outcome::{Outcome, Tone},
    questions::question_call,
    view::{Action, CompletionMark, Icon, Part, Row, StateKind, View},
    words::{count, is_id, line_count, word},
    work_phase::Phase,
};

mod message;
mod submitted;
pub(crate) use submitted::view as submitted;

const WORK_FIELDS: &[(&str, &str)] = &[
    ("id", "Work item"),
    ("iq", "Demand"),
    ("eq", "People skills"),
    ("model", "Model"),
    ("root", "Repository"),
    ("base", "Starts from"),
    ("allow_paths", "Allowed paths"),
    ("score", "Score"),
    ("merged_ref", "Merged at"),
    ("merged_with_changes", "Changed while merging"),
    ("title", "Title"),
    ("description", "Description"),
    ("prompt", "Prompt"),
    ("notes", "Notes"),
];

pub(crate) fn work(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let action = held.word("action")?;
    let named = held.word("id");
    let work_id = held
        .row_id("workId", "wi_")
        .or(named.filter(|s| is_id(s, "wi_")));
    let reply = held.known_reply();
    let (title, success) = match action {
        "run" => return run(&held, work_id),
        "settle" => ("Settle delivered work", "Settled"),
        "reject" => ("Reject delivered work", "Rejected"),
        "discard" => ("Discard delivered work", "Discarded"),
        "show" => ("Read the work", ""),
        "list" => ("List delegated work", ""),
        "prompt" => ("Write to the worker", ""),
        "wait" => ("Wait for the work", ""),
        "cancel" => ("Cancel the work", ""),
        "pause" => ("Pause the work", ""),
        "resume" => ("Resume the work", ""),
        _ => return None,
    };
    if !matches!(action, "list" | "wait") {
        named?;
    }
    let prompt = if action == "prompt" {
        Some(held.word("prompt")?)
    } else {
        None
    };
    let notes = matches!(action, "settle" | "reject" | "discard")
        .then(|| held.word("notes"))
        .flatten();
    let shown = match (prompt, notes) {
        (Some(_), _) => &["action", "prompt"][..],
        (_, Some(_)) => &["action", "notes"][..],
        _ => &["action"][..],
    };
    let settlement = (action == "settle")
        .then(|| reply.and_then(|text| settlement(text, named?)))
        .flatten();
    let shown_work = (action == "show")
        .then(|| reply.and_then(|text| shown_work(text, named?)))
        .flatten();
    let transcript = (action == "show")
        .then(|| reply.and_then(message::parse))
        .flatten();
    let mut view = held.begin(
        Icon::Work,
        held.title(shown_work.map_or(title, |(title, _, _)| title)),
        None,
        settlement.map(|_| success.into()),
    );
    view.action = work_id.and_then(|item| Action::from_ref("Open the work", "work", item));
    if action == "list" && held.input.get("waiting").and_then(Value::as_bool) == Some(true) {
        view.parts
            .push(state(StateKind::Info, "Only work that waits for review"));
    }
    held.extra(&mut view.parts, shown, WORK_FIELDS);
    if let Some(text) = prompt {
        words(&mut view.parts, "Prompt", Vec::new(), text);
    }
    if let Some(text) = notes {
        words(&mut view.parts, "Notes", Vec::new(), text);
    }
    if let Some(transcript) = transcript {
        transcript.append(&mut view.parts, call);
    } else if let Some((_, status, rest)) = shown_work {
        view.parts.push(state(StateKind::Info, held.shared(status)));
        if !rest.is_empty() {
            words(&mut view.parts, "Answer", Vec::new(), held.shared(rest));
        }
    } else if let Some((integration, reported_notes)) = settlement {
        view.parts.push(state(
            StateKind::Accepted(CompletionMark::Package),
            held.shared(integration),
        ));
        if let Some(text) = reported_notes.filter(|text| Some(*text) != notes) {
            words(&mut view.parts, "Notes", Vec::new(), held.shared(text));
        }
    } else if let Some(rows) = (action == "list")
        .then(|| reply.and_then(|text| listed(&held, text)))
        .flatten()
    {
        view.parts.push(Part::Rows(rows));
    } else {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

fn run(held: &Held<'_>, work_id: Option<&str>) -> Option<View> {
    let brief = held.word("prompt")?;
    let launch = held.known_reply().and_then(launched);
    let mut view = held.begin(
        Icon::Work,
        held.title(launch.as_ref().map_or("Start delegated work", |l| l.title)),
        None,
        launch.as_ref().map(|_| "Started".into()),
    );
    view.action = work_id
        .or(launch.as_ref().map(|l| l.id))
        .and_then(|item| Action::from_ref("Open the work", "work", item));
    let mut facts = vec![fact(
        Some(Icon::Work),
        None,
        "A worker, in its own checkout",
    )];
    if let Some(demand) = held
        .input
        .get("iq")
        .and_then(Value::as_u64)
        .or_else(|| held.number("iq"))
    {
        facts.push(fact(Some(Icon::Timer), Some("Demand"), demand.to_string()));
    }
    if let Some(model) = held.record("model").or_else(|| held.word("model")) {
        facts.push(fact(None, Some("Model"), model));
    }
    if let Some(base) = held.word("base") {
        facts.push(fact(
            Some(Icon::Folder),
            None,
            format!("Starts from {base}"),
        ));
    }
    view.parts.push(Part::Facts(facts));
    if launch.is_some() {
        let (kind, label, words) = match held.record("state").map(Phase::of) {
            Some(Phase::Done | Phase::Delivered) => (
                StateKind::Ended(CompletionMark::Package),
                "Delivered",
                "The worker delivered its work.",
            ),
            Some(Phase::Failed) => (StateKind::Failed, "Failed", "The worker failed."),
            Some(Phase::Stopped) => (StateKind::Info, "Stopped", "The worker stopped."),
            _ => (StateKind::Running, "Started", "The worker started."),
        };
        if let Some(head) = &mut view.head {
            head.outcome = Some(Outcome {
                label: label.into(),
                tone: if kind == StateKind::Failed {
                    Tone::Danger
                } else {
                    Tone::Muted
                },
                running: kind == StateKind::Running,
            });
        }
        view.parts.push(state(kind, words));
    }
    held.extra(
        &mut view.parts,
        &["action", "prompt", "iq", "base", "model"],
        WORK_FIELDS,
    );
    words(&mut view.parts, "Brief", vec![line_count(brief)], brief);
    if launch.is_none() {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

struct Launch<'a> {
    id: &'a str,
    title: &'a str,
}

fn launched(text: &str) -> Option<Launch<'_>> {
    // A launch starts with "Created work <id>: <title>" and confirms the launch on its own line.
    let (first, rest) = text.split_once('\n')?;
    let (item, title) = first.strip_prefix("Created work ")?.split_once(": ")?;
    let mut lines = rest.lines();
    (is_id(item, "wi_")
        && !title.trim().is_empty()
        && lines.next()? == "Background task launched."
        && lines.filter(|line| !line.is_empty()).all(|line| {
            ["Agent: ", "Model: ", "Status: "]
                .iter()
                .any(|prefix| line.starts_with(prefix))
        }))
    .then_some(Launch { id: item, title })
}

fn shown_work<'a>(text: &'a str, named: &str) -> Option<(&'a str, &'a str, &'a str)> {
    // A work read starts with "<id> · <title> · open for <age>" before the report.
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (item, title_status) = first.split_once(" · ")?;
    let (title, status) = title_status.rsplit_once(" · ")?;
    if item != named
        || !is_id(item, "wi_")
        || title.is_empty()
        || status.strip_prefix("open for ")?.is_empty()
    {
        return None;
    }
    Some((title, status, rest))
}

fn settlement<'a>(text: &'a str, item: &str) -> Option<(&'a str, Option<&'a str>)> {
    // Settlement starts with acceptedRef, affectedItemIds, and integration, in that order.
    let (accepted, rest) = text.split_once('\n')?;
    let (affected, rest) = rest.split_once('\n')?;
    accepted
        .strip_prefix("acceptedRef: refs/alfonso/accepted/")
        .filter(|s| !s.is_empty())?;
    if affected.strip_prefix("affectedItemIds: ")? != item || !is_id(item, "wi_") {
        return None;
    }
    let (first, after) = rest.split_once('\n').unwrap_or((rest, ""));
    let line = first
        .strip_prefix("integration: ")
        .filter(|s| !s.is_empty())?;
    let notes = if after.is_empty() {
        None
    } else {
        Some(after.strip_prefix("notes: ")?)
    };
    Some((line, notes))
}

fn listed(held: &Held<'_>, text: &str) -> Option<Vec<Row>> {
    // A list of work ready for settlement has one "settle <id> (<task>) · …" per line.
    let mut rows = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if lines.peek().is_none()
            && line.strip_suffix(" shown.") == Some(rows.len().to_string().as_str())
        {
            break;
        }
        let (refs, detail) = line.strip_prefix("settle ")?.split_once(" · age ")?;
        let (item, execution) = refs.strip_suffix(')')?.split_once(" (")?;
        if !is_id(item, "wi_") || !is_id(execution, "bg_") || detail.is_empty() {
            return None;
        }
        rows.push(row(
            held.shared(refs),
            Some(format!("age {detail}").into()),
            Some((Tone::Muted, "Ready to settle".into())),
        ));
    }
    (!rows.is_empty()).then_some(rows)
}

pub(crate) fn sidekick(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let tasks = held
        .input
        .text("tasks")
        .and_then(items)?
        .into_iter()
        .map(task_text)
        .collect::<Option<Vec<_>>>()?;
    if tasks.is_empty() {
        return None;
    }
    let known = held.known_reply();
    let pending = known.is_some_and(pending_sidekick);
    let answered = known.filter(|text| {
        text.lines()
            .next()
            .is_some_and(|s| matches!(s, "## 1. explore" | "## 1. map" | "## 1. review"))
    });
    let mut view = held.begin(
        Icon::Work,
        held.title("Ask a sidekick"),
        None,
        if answered.is_some() {
            Some("Answered".into())
        } else {
            pending.then(|| "Started".into())
        },
    );
    view.parts.push(Part::Facts(vec![
        fact(Some(Icon::Work), None, "A sidekick, which only reads"),
        fact(None, None, count(tasks.len() as u64, "task", "tasks")),
    ]));
    if pending {
        if let Some(outcome) = view.head.as_mut().and_then(|head| head.outcome.as_mut()) {
            outcome.running = true;
        }
        view.parts.push(state(
            StateKind::Running,
            "Waiting for the sidekick’s answer.",
        ));
    } else if answered.is_some() {
        view.parts.push(state(
            StateKind::Accepted(CompletionMark::Check),
            "The sidekick answered.",
        ));
    }
    held.extra(
        &mut view.parts,
        &["tasks", "title", "description"],
        &[("background", "In the background")],
    );
    let asked = tasks
        .iter()
        .enumerate()
        .map(|(i, task)| format!("{}. {task}", i + 1))
        .collect::<Vec<_>>()
        .join("\n\n");
    words(&mut view.parts, "Asked", Vec::new(), asked);
    if let Some(text) = answered {
        words(&mut view.parts, "Answer", Vec::new(), held.shared(text));
    } else {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

fn task_text(task: &str) -> Option<String> {
    let fields = Object::read(task)?;
    let mut tasks = ["explore", "map", "review"]
        .into_iter()
        .filter(|key| fields.contains_key(key));
    let key = tasks.next()?;
    let prompt = word(fields.get(key)?)?;
    if tasks.next().is_some() {
        return None;
    }
    let label = match key {
        "explore" => "Explore",
        "map" => "Map",
        _ => "Review",
    };
    let mut text = format!("{label}: {prompt}");
    for row in crate::fields::fields(
        fields.iter(),
        &[("root", "Repository"), ("files", "Files")],
        &[],
    ) {
        text.push_str(&format!("\n\n   {}: {}", row.name, row.text));
    }
    Some(text)
}

fn pending_sidekick(text: &str) -> bool {
    let Some((request, rest)) = text
        .strip_prefix("Sidekick is still working on this as ")
        .and_then(|text| text.split_once(". Its answer arrives by itself as a notice naming "))
    else {
        return false;
    };
    is_id(request, "sk_")
        && rest
            == format!(
                "{request}; to wait for it now, call work(action=\"wait\", id=\"{request}\")."
            )
}

pub(crate) fn athena(call: &Call<'_>) -> Option<View> {
    question_call(
        call,
        Icon::Work,
        "Ask a panel of models",
        "Asked",
        &["question", "prompt"],
        "Answer",
        Some("The panel is gathering evidence."),
    )
}

pub(crate) fn athena_view(call: &Call<'_>) -> Option<View> {
    question_call(
        call,
        Icon::Work,
        "Read a panel’s answer",
        "Asked",
        &["question", "prompt"],
        "Answer",
        None,
    )
}
