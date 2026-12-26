//! Questions to the person, and replies to a note in a document.

use serde_json::Value;

use crate::{
    Call,
    held::{Held, fact, state, words},
    outcome::{Outcome, Tone},
    view::{Action, CompletionMark, Icon, Part, StateKind, View},
    words::{count, is_id, word},
};

const ASK_FIELDS: &[(&str, &str)] = &[
    ("id", "Ask"),
    ("title", "Title"),
    ("urgency", "Urgency"),
    ("default_decision", "On silence"),
    ("scope", "Scope"),
    ("reversibility", "Reversibility"),
    ("recommended", "Recommended"),
    ("limit", "Limit"),
    ("state", "State"),
];

pub(crate) fn ask(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let action = held.word("action")?;
    let title = match action {
        "create" => "Ask a question",
        "append" => "Add to an ask",
        "update" => "Update an ask",
        "dismiss" => "Dismiss an ask",
        "read" => "Read an ask",
        "list" => "List asks",
        _ => return None,
    };
    let id_given = held.word("id");
    if !matches!(action, "create" | "list") {
        id_given?;
    }
    if action == "append" {
        held.word("text")?;
    }
    let confirmation = held
        .known_reply()
        .and_then(|text| ask_confirmation(text, action, id_given));
    let ask_id = held
        .row_id("askId", "ask_")
        .or(id_given.filter(|s| is_id(s, "ask_")))
        .or(confirmation.map(|(id, _)| id));
    let question = held.word("question");
    let options = option_lines(held.input.get("options"))?;
    let form = ask_form(held.input.get("questions"))?;
    if (question.is_some() && form.is_some())
        || (action == "create" && question.is_none() && form.is_none())
    {
        return None;
    }
    let attachments = attachment_lines(held.input.get("attachments"))?;
    let mut view = held.begin(
        Icon::Message,
        held.word("title")
            .unwrap_or_else(|| held.title(question.unwrap_or(title))),
        None,
        confirmation.map(|(_, outcome)| outcome.into()),
    );
    view.action = ask_id.and_then(|id| Action::from_ref("Open the ask", "ask", id));
    if action == "create" {
        view.parts
            .push(Part::Facts(vec![fact(None, None, "To you")]));
    }
    if !held.failed()
        && !held.running()
        && let Some(status) = held.record("state")
    {
        let state_text = match status {
            "answered" => held
                .number("option")
                .and_then(|i| {
                    let i = usize::try_from(i).ok()?;
                    options.get(i).map(|option| format!("Answered: {option}"))
                })
                .or_else(|| {
                    held.number("answered")
                        .map(|n| format!("Answered {n} questions."))
                })
                .or_else(|| Some("Answered.".into())),
            "open" => Some("Waiting for an answer.".into()),
            "dismissed" => Some("Dismissed.".into()),
            _ => None,
        };
        if let Some(text) = state_text {
            let kind = match status {
                "answered" => StateKind::Accepted(CompletionMark::Check),
                "dismissed" => StateKind::Ended(CompletionMark::Check),
                _ => StateKind::Info,
            };
            view.parts.push(state(kind, text));
        }
    }
    let mut shown = vec!["action", "options", "questions", "attachments"];
    if question.is_some() {
        shown.push("question");
    }
    for key in ["text", "resolution", "context", "why_it_matters"] {
        if held.word(key).is_some() {
            shown.push(key);
        }
    }
    held.extra(&mut view.parts, &shown, ASK_FIELDS);
    if let Some(text) = question {
        let mut text = text.to_owned();
        if !options.is_empty() {
            text.push_str("\n\n");
            text.push_str(&numbered(&options));
        }
        words(&mut view.parts, "Question", Vec::new(), text);
    } else if !options.is_empty() {
        words(&mut view.parts, "Options", Vec::new(), numbered(&options));
    }
    if let Some(form) = form {
        for question in form {
            words(&mut view.parts, "Question", Vec::new(), question);
        }
    }
    for (key, label) in [
        ("text", "Clarification"),
        ("resolution", "Resolution"),
        ("context", "Context"),
        ("why_it_matters", "Why it matters"),
    ] {
        if let Some(text) = held.word(key) {
            words(&mut view.parts, label, Vec::new(), text);
        }
    }
    if let Some(attachments) = attachments {
        words(
            &mut view.parts,
            "Attached",
            vec![count(attachments.len() as u64, "file", "files")],
            attachments.join("\n\n"),
        );
    }
    if confirmation.is_some() {
        if let Some(text) = held.known_reply() {
            if action == "read" {
                if let Some((_, question)) = text.split_once("\nQuestion: ") {
                    words(
                        &mut view.parts,
                        "Question",
                        Vec::new(),
                        held.shared(question),
                    );
                }
            } else if let Some((_, rest)) = text.split_once('\n')
                && !rest.trim().is_empty()
            {
                // The first line tells the Fonso how to go on, and the head
                // already says what became of the ask.
                words(&mut view.parts, "Answer", Vec::new(), held.shared(rest));
            }
        }
    } else {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

fn option_lines(value: Option<&Value>) -> Option<Vec<String>> {
    let Some(value) = value else {
        return Some(Vec::new());
    };
    value
        .as_array()?
        .iter()
        .map(|option| Some(word(option)?.to_owned()))
        .collect()
}

fn numbered(lines: &[String]) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}. {line}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

fn ask_form(value: Option<&Value>) -> Option<Option<Vec<String>>> {
    let Some(value) = value else {
        return Some(None);
    };
    let items = value.as_array()?;
    if items.is_empty() {
        return None;
    }
    items
        .iter()
        .map(|question| {
            let fields = question.as_object()?;
            let title = word(fields.get("title")?)?;
            let mut text = title.to_owned();
            if let Some(subtitle) = fields.get("subtitle").and_then(word) {
                text.push_str(&format!("\n\n{subtitle}"));
            }
            if let Some(options) = fields.get("options") {
                let options = options
                    .as_array()?
                    .iter()
                    .map(|option| {
                        let option = option.as_object()?;
                        let label = word(option.get("label")?)?;
                        let mut line = label.to_owned();
                        if let Some(detail) = option.get("detail").and_then(word) {
                            line.push_str(&format!(" — {detail}"));
                        }
                        if let Some(option_id) = option.get("id").and_then(word)
                            && fields.get("recommended").and_then(word) == Some(option_id)
                        {
                            line.push_str(" (recommended)");
                        }
                        Some(line)
                    })
                    .collect::<Option<Vec<_>>>()?;
                text.push_str(&format!("\n\n{}", numbered(&options)));
            }
            Some(text)
        })
        .collect::<Option<Vec<_>>>()
        .map(Some)
}

fn attachment_lines(value: Option<&Value>) -> Option<Option<Vec<String>>> {
    let Some(value) = value else {
        return Some(None);
    };
    let attachments = value
        .as_array()?
        .iter()
        .map(|file| {
            let path = word(file.get("path")?)?;
            Some(
                file.get("title")
                    .and_then(word)
                    .map_or_else(|| path.into(), |title| format!("{path}: {title}")),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    Some((!attachments.is_empty()).then_some(attachments))
}

fn ask_confirmation<'a>(
    text: &'a str,
    action: &str,
    named: Option<&str>,
) -> Option<(&'a str, &'static str)> {
    let first = text.lines().next()?;
    let (ask_id, rest) = first.split_once(" · ")?;
    if !is_id(ask_id, "ask_") || named.is_some_and(|name| name != ask_id) {
        return None;
    }
    // The first line begins with the ask id and a verb-specific receipt or state.
    let label = match action {
        // Each says how the Fonso goes on: it waits, it goes on at once, or
        // it goes on when nobody answers in time.
        "create"
            if [
                "this one blocks; do NOT act on this thread until they answer. ",
                "parked as an FYI: ",
                "parked for the user; ",
            ]
            .iter()
            .any(|start| rest.starts_with(start)) =>
        {
            "Filed"
        }
        "append" if rest.starts_with("clarification appended (") => "Added",
        "update" if rest.starts_with("updated in place (revision ") => "Updated",
        "dismiss" if rest == "dismissed · no longer waiting on the user." => "Dismissed",
        "read" if rest == "open" && text.split_once('\n')?.1.starts_with("Question: ") => "Open",
        _ => return None,
    };
    Some((ask_id, label))
}

pub(crate) fn review(call: &Call<'_>) -> Option<View> {
    question_call(
        call,
        Icon::File,
        "Review a note",
        "Reply to the note",
        &["reply", "text", "body"],
        "Receipt",
        None,
    )
}

/// A question put in the call's own words, and the answer as it came.
pub(crate) fn question_call(
    call: &Call<'_>,
    icon: Icon,
    fallback: &str,
    label: &str,
    fields: &[&str],
    response_label: &str,
    pending_message: Option<&str>,
) -> Option<View> {
    let held = Held::new(call)?;
    let written = fields.iter().find_map(|&key| Some((key, held.word(key)?)));
    let mut view = held.begin(
        icon,
        held.title(written.map_or(fallback, |(_, text)| text)),
        None,
        None,
    );
    let shown = written.iter().map(|(key, _)| *key).collect::<Vec<_>>();
    held.extra(
        &mut view.parts,
        &shown,
        &[
            ("id", "Reference"),
            ("path", "Document"),
            ("evidence", "Evidence"),
            ("status", "State"),
        ],
    );
    if let Some((_, text)) = written {
        words(&mut view.parts, label, Vec::new(), text);
    }
    if let Some(message) = pending_message.filter(|message| held.known_reply() == Some(*message)) {
        if let Some(head) = &mut view.head {
            head.outcome = Some(Outcome {
                label: "Gathering evidence".into(),
                tone: Tone::Muted,
                running: true,
            });
        }
        view.parts.push(state(StateKind::Running, message));
    } else {
        held.unparsed_as(&mut view.parts, response_label);
    }
    Some(view)
}
