//! The result a worker hands in when its work is done.

use serde_json::Value;

use crate::{
    Call,
    choose::plain_fields,
    fields::{field, output, table_value, table_with_labels},
    object::{Object, items},
    outcome::{Outcome, Tone},
    paths::split,
    view::{Fact, Fold, Format, Head, Icon, Part, Row, View},
    words::word,
    work_phase::{Phase, state_words},
};

pub(crate) fn view(call: &Call<'_>) -> Option<View> {
    if call.input.shortened {
        return None;
    }
    let mut input = Object::read(call.input.as_deref()?)?;
    let outcome = input.remove("status").as_ref().and_then(status);
    let mut facts = Vec::new();
    if let Some(confidence) = input.remove("confidence").filter(Value::is_number) {
        facts.push(Fact {
            icon: None,
            label: None,
            text: format!("Confidence {confidence}"),
            copies: None,
        });
    }
    facts.push(commit(input.remove("commit_sha").as_ref()));
    let mut parts = vec![Part::Facts(facts)];

    let notes = section(&mut input, "notes", |item| Some(Part::words(word(item)?)));
    if !notes.is_empty() {
        let unit = if notes.len() == 1 { "note" } else { "notes" };
        parts.push(Part::Caption {
            label: "Notes".into(),
            facts: vec![format!("{} {unit}", notes.len())],
            copies: None,
        });
        parts.extend(notes);
    }
    let paths = section(&mut input, "changed_files", |item| Some(file(word(item)?)));
    if !paths.is_empty() {
        append(&mut parts, "Changed files", vec![Part::Rows(paths)]);
    }
    let least = section(&mut input, "least_confident", least_confident);
    append(&mut parts, "Least confident", least);
    let mutations = input.text("mutation_evidence").and_then(items);
    input.remove("mutation_evidence");
    let mutations = mutations
        .into_iter()
        .flatten()
        .filter_map(mutation)
        .collect();
    append(&mut parts, "Mutation evidence", mutations);
    let verified = section(&mut input, "verified", |item| {
        Some(Part::words(word(item)?))
    });
    append(&mut parts, "Verified", verified);

    plain_fields(
        &mut parts,
        input.into_members().filter(|(_, value, _)| present(value)),
    );
    if let Some(text) = call.output.text.as_ref().filter(|s| !s.trim().is_empty()) {
        output(
            &mut parts,
            "Output".into(),
            text.clone(),
            Format::Literal,
            Fold::OUTPUT,
            Vec::new(),
        );
    }
    Some(View {
        head: Some(Head {
            icon: Icon::Work,
            title: "Submitted the result".into(),
            beside: None,
            outcome,
        }),
        action: None,
        parts,
    })
}

fn status(value: &Value) -> Option<Outcome> {
    let state = word(value)?;
    let (label, tone) = match Phase::of(state) {
        Phase::Done | Phase::Stopped => (state_words(state), Tone::Muted),
        Phase::Failed => (state_words(state), Tone::Danger),
        _ if state == "blocked" => ("Blocked".into(), Tone::Warning),
        _ => (state.into(), Tone::Muted),
    };
    Some(Outcome {
        label: label.into(),
        tone,
        running: false,
    })
}

fn commit(value: Option<&Value>) -> Fact {
    let commit = value.and_then(word);
    Fact {
        icon: None,
        label: commit.map(|_| "Commit".into()),
        text: commit.map_or_else(|| "No commit".into(), |sha| sha.chars().take(8).collect()),
        copies: commit.map(str::to_owned),
    }
}

fn present(value: &Value) -> bool {
    match value {
        Value::Array(values) => !values.is_empty(),
        Value::String(_) => word(value).is_some(),
        _ => true,
    }
}

fn section<T>(input: &mut Object<'_>, key: &str, item: impl FnMut(&Value) -> Option<T>) -> Vec<T> {
    match input.remove(key) {
        Some(Value::Array(items)) => items.iter().filter_map(item).collect(),
        _ => Vec::new(),
    }
}

fn append(parts: &mut Vec<Part>, label: &str, body: Vec<Part>) {
    if !body.is_empty() {
        parts.push(Part::Caption {
            label: label.into(),
            facts: Vec::new(),
            copies: None,
        });
        parts.extend(body);
    }
}

fn file(path: &str) -> Row {
    let (folder, name) = split(path);
    Row {
        label: name.into(),
        agent: None,
        detail: folder.map(Into::into),
        state: None,
    }
}

fn least_confident(item: &Value) -> Option<Part> {
    if let Some(text) = word(item) {
        return Some(Part::words(text));
    }
    let fields = item.as_object()?;
    let place = ["path", "hunk_or_symbol"]
        .into_iter()
        .filter_map(|key| word(fields.get(key)?))
        .collect::<Vec<_>>()
        .join(" · ");
    let text = [
        (!place.is_empty()).then_some(place.as_str()),
        fields.get("why").and_then(word),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n\n");
    (!text.is_empty()).then(|| Part::words(text))
}

fn mutation(item: &str) -> Option<Part> {
    if let Ok(value) = serde_json::from_str::<Value>(item)
        && let Some(text) = word(&value)
    {
        return Some(Part::words(text));
    }
    let rows = Object::read(item)?
        .into_members()
        .filter(|(_, value, _)| present(value))
        .map(|(key, value, text)| field(&key, table_value(&value).unwrap_or_else(|| text.into())))
        .collect();
    table_with_labels(rows, None, |_| true)
}
