//! Arrange calls for tool programs, reminders, public search and screen control.

use serde_json::Value;

use crate::{
    Call,
    fields::output,
    outcome::Tone,
    pictures::returned_picture,
    status::{
        Input, Status, as_written, caption, count, fact, label, number, row, shared, table, word,
    },
    view::{Fold, Format, HintStyle, Icon, Part, Refusal, Row, TableRow, View},
    words::{duration, line_count},
};

pub(crate) fn codemode(call: &Call<'_>) -> Option<View> {
    let input = Input::preview(call);
    let title = input
        .as_ref()
        .and_then(|input| input.word("description"))
        .unwrap_or(if input.as_ref().is_some_and(reads_on) {
            "Read more of a program\u{2019}s result"
        } else {
            "Run a program that calls tools"
        });
    let mut status = Status::of(call);
    let mut parts = Vec::new();
    if let Some(code) = input.as_ref().and_then(|input| input.get("code")?.as_str()) {
        output(
            &mut parts,
            "Program".into(),
            code.into(),
            Format::Source("program.js"),
            Fold::OUTPUT,
            vec![line_count(code)],
        );
    }
    if let Some(text) = status.text(call) {
        if let Some(run) = program_result(text) {
            status.outcome = Some(label("Completed", Tone::Muted, false));
            let mut facts = vec![
                fact(None, count(run.calls, "tool call", "tool calls")),
                fact(Some(Icon::Timer), duration(run.elapsed)),
            ];
            if run.waited != 0 {
                facts.push(fact(
                    Some(Icon::Timer),
                    format!("Waited on a person for {}", duration(run.waited)),
                ));
            }
            parts.push(Part::Facts(facts));
            output(
                &mut parts,
                "Returned".into(),
                shared(call, run.returned),
                Format::Literal,
                Fold::OUTPUT,
                vec![line_count(run.returned)],
            );
            if !run.rows.is_empty() {
                parts.push(caption("Tool calls", Vec::new(), None));
                parts.push(Part::Rows(run.rows));
            }
        } else if let Some((header, reason)) = text.split_once('\n')
            && program_header(header, "failed").is_some()
            && reason.starts_with("Error (")
        {
            status.fail(shared(call, text));
        } else {
            as_written(&mut parts, &status, call);
        }
    } else {
        as_written(&mut parts, &status, call);
    }
    Some(status.finish(Icon::Command, title, None, parts))
}

/// Whether the call ran no program and only read on in the result of one
/// that ran before, which it names.
fn reads_on(input: &Input<'_>) -> bool {
    input.get("code").is_none() && input.get("run_id").is_some()
}

struct ProgramResult<'a> {
    elapsed: u64,
    calls: u64,
    waited: u64,
    returned: &'a str,
    rows: Vec<Row>,
}

fn program_header(header: &str, phase: &str) -> Option<(u64, u64, u64)> {
    // The outer program can complete even if some of its tool calls failed.
    let mut fields = header.split(" · ");
    if fields.next()? != phase {
        return None;
    }
    let elapsed = number(fields.next()?.strip_suffix(" ms")?)?;
    let calls = number(fields.next()?.strip_suffix(" calls")?)?;
    let waited = number(
        fields
            .next()?
            .strip_prefix("person wait ")?
            .strip_suffix(" ms")?,
    )?;
    fields.next().is_none().then_some((elapsed, calls, waited))
}

fn program_result(text: &str) -> Option<ProgramResult<'_>> {
    let (header, body) = text.split_once("\n\nReturn value:\n")?;
    let (elapsed, calls, waited) = program_header(header, "completed")?;
    const HEADER: &str =
        "Tool | Outcome | Waited on person | Duration (ms)\n--- | --- | --- | ---\n";
    let (returned, rows) = body.rsplit_once(&format!("\n\n{HEADER}"))?;
    let mut entries = Vec::new();
    for line in rows.lines() {
        let mut columns = line.split(" | ");
        let tool = columns.next()?;
        if tool.is_empty() {
            return None;
        }
        let (tone, outcome) = match columns.next()? {
            "ok" => (Tone::Success, "Done"),
            "error" => (Tone::Danger, "Failed"),
            _ => return None,
        };
        let waited = match columns.next()? {
            "true" => true,
            "false" => false,
            _ => return None,
        };
        let elapsed = duration(number(columns.next()?)?);
        if columns.next().is_some() {
            return None;
        }
        entries.push(Row {
            label: tool.into(),
            agent: None,
            detail: Some(if waited {
                format!("{elapsed} · Waited on person").into()
            } else {
                elapsed.into()
            }),
            state: Some((tone, outcome.into())),
        });
    }
    if entries.len() as u64 != calls {
        return None;
    }
    Some(ProgramResult {
        elapsed,
        calls,
        waited,
        returned: returned.strip_prefix('\n').unwrap_or(returned),
        rows: entries,
    })
}

pub(crate) fn flow(call: &Call<'_>) -> Option<View> {
    let input = Input::read(call)?;
    let action = input.word("action")?;
    let mut status = Status::of(call);
    let mut parts = Vec::new();
    let mut rows = Vec::new();
    let mut beside = None;
    let mut title = input
        .word("title")
        .unwrap_or("Manage a reminder or automation");
    if (action, input.word("template")) == ("instantiate", Some("remind-at")) {
        title = input.word("title").unwrap_or("Set a reminder");
        let params = input.get("params").and_then(Value::as_object);
        let at = params.and_then(|p| read_time(p.get("at")?.as_str()?));
        let note = params.and_then(|p| word(p.get("note")?));
        // Some hosts record this tool's parameter error as ordinary text.
        if let Some(text) = status.text(call)
            && note.is_none()
            && text
                .starts_with("param_missing: required parameter `note` is missing for remind-at.")
        {
            status.fail(shared(call, text));
        }
        let receipt = status.text(call).and_then(reminder_receipt);
        if let (Some(at), Some(note)) = (at, note) {
            if let Some((id, ref expires)) = receipt {
                title = input.word("title").unwrap_or("Set a reminder");
                rows.push(TableRow {
                    name: "Did".into(),
                    text: "Started a reminder".into(),
                    code: Some(id.into()),
                });
                status.outcome = Some(label("Started", Tone::Muted, false));
                rows.push(row("Fires", &at));
                rows.push(row("Will say", note));
                rows.push(row("Ends by itself", expires));
                parts.push(Part::Hint {
                    text: "When it runs, the automation wakes the Fonso with the note.".into(),
                    style: HintStyle::Info,
                });
            } else {
                rows.push(row("Fires", &at));
                rows.push(row("Will say", note));
            }
            beside = Some(at);
            if receipt.is_none()
                && let Some(window) = input.word("expires_in").and_then(expiry_words)
            {
                rows.push(row("Ends after", window));
            }
        } else {
            rows.push(row("Action", "Set a reminder"));
        }
        if receipt.is_none() || beside.is_none() {
            as_written(&mut parts, &status, call);
        }
    } else {
        if action == "list" {
            rows.push(row("Action", "List reminders and automations"));
        }
        as_written(&mut parts, &status, call);
    }
    parts.splice(..0, table(rows, None));
    Some(status.finish(Icon::Timer, title, beside, parts))
}

fn expiry_words(window: &str) -> Option<String> {
    let units = match window.as_bytes().last()? {
        b's' => ("second", "seconds"),
        b'm' => ("minute", "minutes"),
        b'h' => ("hour", "hours"),
        b'd' => ("day", "days"),
        _ => return None,
    };
    Some(count(
        number(window.get(..window.len() - 1)?)?,
        units.0,
        units.1,
    ))
}

fn read_time(time: &str) -> Option<String> {
    let time = chrono::DateTime::parse_from_rfc3339(time).ok()?.to_utc();
    let format = if time.timestamp_subsec_nanos() != 0 {
        "%e %B %Y, %H:%M:%S%.f UTC"
    } else {
        "%e %B %Y, %H:%M:%S UTC"
    };
    Some(time.format(format).to_string().trim_start().into())
}

fn reminder_receipt(text: &str) -> Option<(&str, String)> {
    // The created instance names its template, version and actual expiry.
    let (id, rest) = text
        .strip_prefix("Instance ")?
        .split_once(" created from remind-at v")?;
    let (version, expires) = rest.strip_suffix('.')?.split_once("; expires ")?;
    number(version)?;
    let suffix = id.strip_prefix("remind-at_")?;
    if suffix.len() != 16 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((id, read_time(expires)?))
}

pub(crate) fn web_search(call: &Call<'_>) -> Option<View> {
    public_search(call, false)
}

pub(crate) fn code_search(call: &Call<'_>) -> Option<View> {
    public_search(call, true)
}

fn public_search(call: &Call<'_>, code: bool) -> Option<View> {
    let input = Input::read(call)?;
    let query = input.word("query")?;
    let scope = if code {
        "public repositories"
    } else {
        "the web"
    };
    let mut facts = vec![
        fact(None, query),
        fact(
            Some(Icon::Search),
            if code {
                "Public GitHub repositories"
            } else {
                "The public web"
            },
        ),
    ];
    if code {
        if let Some(repo) = input.word("repo") {
            facts.push(fact(Some(Icon::Folder), repo));
        }
        if let Some(languages) = input.get("language").and_then(Value::as_array)
            && let Some(names) = languages.iter().map(word).collect::<Option<Vec<_>>>()
            && !names.is_empty()
        {
            facts.push(fact(Some(Icon::File), names.join(", ")));
        }
    } else if let Some(period) = input.word("recency").and_then(|period| {
        Some(match period {
            "day" => "Past day",
            "week" => "Past week",
            "month" => "Past month",
            "year" => "Past year",
            _ => return None,
        })
    }) {
        facts.push(fact(Some(Icon::Timer), period));
    }
    let status = Status::of(call);
    let mut parts = vec![
        caption("Searched for", vec![], Some(query.into())),
        Part::Facts(facts),
    ];
    // A list of result fields does not define how the transcript prints them.
    as_written(&mut parts, &status, call);
    Some(status.finish(Icon::Search, query, Some(scope.into()), parts))
}

/// A declined request has no action to report as “Did”. Its provider gives
/// one sentence instead. A held request's completion supersedes its record.
pub(crate) fn declined_control(name: &str, call: &Call<'_>) -> bool {
    matches!(name, "browser_use" | "computer_use")
        && call.completion.or(call.record).is_some_and(|result| {
            result.get("outcome").and_then(Value::as_str) == Some("error")
                && result.get("reason").and_then(Value::as_str) == Some("consent_declined")
        })
}

pub(crate) fn browser(call: &Call<'_>) -> Option<View> {
    control(call, true)
}

pub(crate) fn computer(call: &Call<'_>) -> Option<View> {
    control(call, false)
}

fn control(call: &Call<'_>, browser: bool) -> Option<View> {
    let input = Input::read(call)?;
    let default_place = if browser { "Browser" } else { "Computer" };
    // A saved browser call can name a path without naming an action.
    let (did, default_title): (&str, String) = match input.word("action") {
        Some("snapshot") if browser => ("Read what is on the page", "Read the page".into()),
        Some("screenshot") => ("Take a picture of the screen", "Take a screenshot".into()),
        Some("click") => ("Press a button", "Press a button".into()),
        Some("type") => ("Enter text", "Enter text".into()),
        Some("read_screen") if !browser => ("Read the screen", "Read the screen".into()),
        Some(_) => ("", format!("Use the {}", default_place.to_lowercase())),
        None if browser && input.word("path").is_some() => ("Read a file", "Read a file".into()),
        None => return None,
    };
    let title = input
        .word("description")
        .or_else(|| input.word("title"))
        .unwrap_or(&default_title);
    let place = input
        .word("app")
        .or_else(|| input.word("url"))
        .unwrap_or(default_place);
    let mut status = Status::of(call);
    let refusal = status.first.take().map(|part| Refusal {
        title: match part {
            Part::State { words, .. } => words,
            part => part.copy_text().into(),
        },
        detail: None,
    });
    let mut rows = vec![row("Did", did), row("In", place)];
    if let Some(scope) = input.word("scope") {
        rows.push(row("Kept to", scope));
    }
    if let Some(phase) = &status.outcome
        && !phase.running
    {
        let elapsed = call
            .finished_at_ms
            .zip(call.started_at_ms)
            .and_then(|(end, start)| end.checked_sub(start))
            .map(duration);
        rows.push(row(
            "Ended",
            elapsed.map_or_else(
                || phase.label.to_string(),
                |elapsed| format!("{}, after {elapsed}", phase.label),
            ),
        ));
    }
    let succeeded = refusal.is_none();
    let mut parts: Vec<_> = table(rows, refusal).into_iter().collect();
    if succeeded {
        as_written(&mut parts, &status, call);
    }
    parts.extend(
        call.media
            .iter()
            .filter_map(returned_picture)
            .map(Part::Picture),
    );
    Some(status.finish(Icon::Control, title, Some(place.into()), parts))
}
