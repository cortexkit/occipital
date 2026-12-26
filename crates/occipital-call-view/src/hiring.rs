//! A Fonso proposed to the person, or proposed for retirement.

use serde_json::Value;

use crate::{
    Call,
    fields::field,
    held::{Held, words},
    view::{Icon, TableRow, View},
    words::word,
};

pub(crate) fn hire(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    let action = held.word("action")?;
    let title = match action {
        "propose" => format!("Propose to hire {}", held.word("name")?),
        "retire" => format!(
            "Propose to retire {}",
            held.party(held.word("agent_id")?).name
        ),
        "list" => "The Fonsos it proposed or leads".into(),
        _ => return None,
    };
    let mut view = held.begin(Icon::Work, held.title(&title), None, None);
    let mut rows: Vec<TableRow> = held
        .word("tag")
        .map(|tag| field("Tag", tag))
        .into_iter()
        .collect();
    let persona = held.input.get("persona");
    let composed = persona.and_then(|persona| persona.get("compose"));
    rows.extend(
        persona
            .and_then(|persona| {
                word(persona)
                    .or_else(|| word(persona.get("package")?))
                    .or_else(|| word(composed?.get("title")?))
            })
            .map(|persona| field("Persona", persona)),
    );
    rows.extend(held.input.get("model").and_then(model));
    rows.extend(
        held.word("harness")
            .map(|name| field("Harness", harness(name))),
    );
    rows.extend(
        held.word("start_folder")
            .map(|folder| field("Folder", folder)),
    );
    view.table(rows);
    for (key, label) in [("purpose", "What it is for"), ("reason", "Why")] {
        if let Some(text) = held.word(key) {
            words(&mut view.parts, label, Vec::new(), text);
        }
    }
    // A persona written for this hire is new to the person who decides.
    if let Some(prompt) = composed.and_then(|composed| word(composed.get("prompt")?)) {
        words(&mut view.parts, "The new persona", Vec::new(), prompt);
    }
    held.unparsed(&mut view.parts);
    Some(view)
}

/// The name that people know a harness by.
fn harness(name: &str) -> &str {
    match name {
        "broca" => "Model Runner",
        "opencode" => "OpenCode",
        "opencode2" => "OpenCode 2",
        "pi" => "Pi",
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        _ => name,
    }
}

fn model(model: &Value) -> Option<TableRow> {
    let part = |key| model.get(key).and_then(word);
    let mut name = format!("{}/{}", part("provider")?, part("model")?);
    if let Some(variant) = part("variant") {
        name = format!("{name}:{variant}");
    }
    Some(field("Model", name))
}
