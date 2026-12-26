//! Arrange calls that read or change the conversation archive.

use std::ops::Range;

use crate::{
    Call, Text,
    outcome::Tone,
    status::{
        Input, Status, as_written, caption, count, fact, label, literal, number, row, shared, table,
    },
    view::{HintStyle, Icon, MatchText, Part, SourceMatches, View},
};

pub(crate) fn search(call: &Call<'_>) -> Option<View> {
    let input = Input::read(call)?;
    let query = input.word("query")?;
    let scope = match input.get("sources") {
        None => "Memories, messages, commits and notes".into(),
        Some(value) => {
            let names = value
                .as_array()?
                .iter()
                .map(|value| {
                    Some(match value.as_str()? {
                        "memory" => "Memories",
                        "message" => "Messages",
                        "git_commit" => "Commits",
                        "note" => "Notes",
                        "primer" => "Saved answers",
                        _ => return None,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            if names.is_empty() {
                "Memories, messages, commits and notes".into()
            } else {
                names.join(", ")
            }
        }
    };
    let mut status = Status::of(call);
    let mut parts = vec![
        caption("Searched for", vec![], Some(query.into())),
        Part::Facts(vec![fact(None, query), fact(Some(Icon::Archive), scope)]),
    ];
    input.facts(&mut parts, &[("from", "From"), ("to", "Through")]);
    if let Some((total, hits, footer)) = status
        .text(call)
        .and_then(|text| search_hits(call, text, query))
    {
        let results = count(total, "result", "results");
        status.outcome = Some(label(&results, Tone::Muted, false));
        parts.push(caption("Found", vec![results], None));
        if !hits.is_empty() {
            parts.push(Part::SourceMatches(hits));
        }
        if let Some(footer) = footer {
            literal(&mut parts, "Search notes", shared(call, footer));
        }
    } else {
        as_written(&mut parts, &status, call);
    }
    Some(status.finish(Icon::Archive, query, Some("the archive".into()), parts))
}

fn search_hits<'a>(
    call: &Call<'_>,
    text: &'a str,
    query: &str,
) -> Option<(u64, Vec<SourceMatches>, Option<&'a str>)> {
    // The first line names the query and the number of following ranked blocks.
    let (header, body) = text.trim_end_matches('\n').split_once("\n\n")?;
    let (total, named) = header
        .strip_prefix("Found ")?
        .split_once(" results for \"")?;
    let total = number(total)?;
    if named.strip_suffix("\":")? != query {
        return None;
    }
    let (blocks, footer) = body
        .split_once("\n\nMemories: ")
        .map_or((body, None), |(blocks, _)| {
            (blocks, body.get(blocks.len() + 2..))
        });
    if footer.is_some_and(|footer| !footer.contains(" additional matches suppressed ")) {
        return None;
    }
    let mut hits = Vec::new();
    for (i, block) in blocks.split("\n\n").filter(|s| !s.is_empty()).enumerate() {
        let (metadata, excerpt) = block.split_once('\n')?;
        let (rank, metadata) = metadata.strip_prefix('[')?.split_once("] [")?;
        let (source, metadata) = metadata.split_once("] score=")?;
        let (score, fields) = metadata.split_once(' ')?;
        if number(rank)? != i as u64 + 1
            || !score.parse::<f64>().ok()?.is_finite()
            || excerpt.trim().is_empty()
        {
            return None;
        }
        let get = |key: &str| {
            fields
                .split_whitespace()
                .find_map(|field| field.strip_prefix(key))
        };
        let (icon, name, detail) = match source {
            "memory" => (
                Icon::Archive,
                format!("Memory {}", number(get("id=")?)?),
                Some(category(get("category=")?).into()),
            ),
            "message" => {
                let range = get("range=")?;
                let (from, to) = range.split_once('-')?;
                (
                    Icon::Message,
                    format!("Messages {} to {}", number(from)?, number(to)?),
                    fields
                        .split_once(" title=")
                        .map(|(_, title)| title.to_owned())
                        .filter(|title| title != excerpt),
                )
            }
            "git_commit" => {
                let sha = fields.strip_prefix("sha=")?.split_whitespace().next()?;
                if sha.is_empty() || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let (_, rest) = fields.split_once(' ')?;
                (
                    Icon::Change,
                    format!("Commit {sha}"),
                    rest.split_once(" match=").map(|(age, _)| age.to_owned()),
                )
            }
            "note" => (Icon::File, format!("Note {}", number(get("id=")?)?), None),
            "primer" => (
                Icon::File,
                format!("Saved answer {}", number(get("id=")?)?),
                None,
            ),
            _ => return None,
        };
        let spans = matches(excerpt, query);
        hits.push((
            source,
            SourceMatches {
                icon,
                name,
                agent: None,
                detail,
                lines: vec![MatchText {
                    text: shared(call, excerpt),
                    spans,
                }],
            },
        ));
    }
    if hits.len() as u64 != total {
        return None;
    }
    // Keep the first-seen order of sources and the reported rank within each.
    let mut sources = Vec::new();
    for (source, _) in &hits {
        if !sources.contains(source) {
            sources.push(*source);
        }
    }
    hits.sort_by_key(|(source, _)| sources.iter().position(|s| s == source));
    Some((
        total,
        hits.into_iter().map(|(_, hit)| hit).collect(),
        footer,
    ))
}

fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    // The tool reports how it matched, but not which words it matched. Mark
    // literal whole words only; a semantic match need not repeat the query.
    let words = query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|s| s.chars().count() >= 4)
        .collect::<Vec<_>>();
    let mut at = 0;
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter_map(|word| {
            let start = at;
            at += word.len()
                + text
                    .get(at + word.len()..)?
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
            words
                .iter()
                .any(|key| word.eq_ignore_ascii_case(key))
                .then_some(start..start + word.len())
        })
        .collect()
}

pub(crate) fn expand(call: &Call<'_>) -> Option<View> {
    let input = Input::read(call)?;
    let (asked, icon) = match (
        input.get("start"),
        input.get("end"),
        input.get("message"),
        input.get("tag"),
    ) {
        (Some(start), Some(end), None, None) if start.as_u64()? <= end.as_u64()? => (
            format!("Messages {} to {}", start.as_u64()?, end.as_u64()?),
            Icon::Message,
        ),
        (None, None, Some(message), None) => {
            (format!("Message {}", message.as_u64()?), Icon::Message)
        }
        (None, None, None, Some(tag)) => (
            format!("Item {}", tag.as_u64().or_else(|| number(tag.as_str()?))?),
            Icon::Archive,
        ),
        _ => return None,
    };
    let mut status = Status::of(call);
    let mut parts = vec![Part::Facts(vec![fact(Some(icon), &asked)])];
    if let Some((messages, tokens, body)) = status
        .text(call)
        .and_then(|text| expand_range(&input, text))
    {
        let mut facts = Vec::new();
        if let Some(messages) = messages {
            let messages = count(messages, "message", "messages");
            status.outcome = Some(label(&messages, Tone::Muted, false));
            facts.push(messages);
        } else {
            facts.push(asked.clone());
        }
        if let Some(tokens) = tokens {
            facts.push(format!("about {tokens} tokens"));
        }
        let body = shared(call, body);
        parts.push(caption("What it got back", facts, Some(body.clone())));
        parts.push(Part::words(body));
    } else {
        as_written(&mut parts, &status, call);
    }
    Some(status.finish(
        Icon::Archive,
        "Opened earlier history",
        Some(asked.to_lowercase()),
        parts,
    ))
}

fn expand_range<'a>(
    input: &Input<'_>,
    text: &'a str,
) -> Option<(Option<u64>, Option<u64>, &'a str)> {
    let (header, body) = text.split_once("\n\n")?;
    let range = format!(
        "Messages {}-{}",
        input.get("start")?.as_u64()?,
        input.get("end")?.as_u64()?
    );
    let tail = header.strip_prefix(&range)?;
    let body = body.trim_start_matches('\n');
    // A compact range can combine consecutive ordinals into one printed row.
    // Only its declared count says how many messages that row represents.
    let (messages, tokens) =
        if tail == " (verbose). Recover any one in full with ctx_expand(message=<ordinal>):" {
            (None, None)
        } else {
            let (messages, tokens) = tail
                .strip_prefix(" (")?
                .strip_suffix(" tokens):")?
                .split_once(" messages, ~")?;
            (Some(number(messages)?), Some(number(tokens)?))
        };
    (!body.is_empty()).then_some((messages, tokens, body))
}

pub(crate) fn memory(call: &Call<'_>) -> Option<View> {
    let input = Input::read(call)?;
    let action = input.word("action")?;
    let (title, past, prefix) = match action {
        "write" => (
            "Save a memory",
            "Saved a memory",
            Some("Saved memory [ID: "),
        ),
        "update" => (
            "Update a memory",
            "Updated a memory",
            Some("Updated memory [ID: "),
        ),
        "get" => ("Read memories", "Read memories", None),
        "merge" => ("Merge memories", "Merge memories", None),
        "retire" => ("Retire a memory", "Retire a memory", None),
        _ => return None,
    };
    let category_name = input.word("category");
    let text = input.word("content");
    let mut status = Status::of(call);
    if status.success()
        && matches!(action, "write" | "update")
        && (text.is_none() || category_name.is_none())
    {
        return None;
    }
    let saved = status.text(call).and_then(|result| {
        let (id, stored) = result
            .strip_prefix(prefix?)?
            .strip_suffix('.')?
            .split_once("] in ")?;
        let id = number(id)?;
        (Some(stored) == category_name).then_some(id)
    });
    let mut facts = Vec::new();
    if let Some(category_name) = category_name {
        facts.push(fact(Some(Icon::Folder), category(category_name)));
    }
    if let Some(id) = saved {
        facts.push(fact(Some(Icon::Archive), format!("Memory {id}")));
    }
    let mut parts = Vec::new();
    if !facts.is_empty() {
        parts.push(Part::Facts(facts));
    }
    input.facts(&mut parts, &[("ids", "Memories")]);
    if let Some(text) = text {
        let text = Text::from(text);
        parts.push(caption("The memory", vec![], Some(text.clone())));
        parts.push(Part::words(text));
    }
    if saved.is_some() {
        status.outcome = Some(label(
            if action == "write" {
                "Memory saved"
            } else {
                "Memory updated"
            },
            Tone::Muted,
            false,
        ));
    } else {
        as_written(&mut parts, &status, call);
    }
    Some(status.finish(
        Icon::Archive,
        if saved.is_some() { past } else { title },
        None,
        parts,
    ))
}

fn category(name: &str) -> &str {
    match name {
        "PROJECT_RULES" => "Project rules",
        "ARCHITECTURE" => "Architecture",
        "CONSTRAINTS" => "Constraints",
        _ => name,
    }
}

pub(crate) fn note(call: &Call<'_>) -> Option<View> {
    let input = Input::read(call)?;
    let action = input.word("action")?;
    let (title, done) = match action {
        "write" => ("Save a note", "Saved a note"),
        "update" => ("Update a note", "Updated a note"),
        "get" | "read" | "list" => ("Read notes", "Read notes"),
        "dismiss" => ("Dismiss a note", "Dismissed a note"),
        _ => return None,
    };
    let text = input.word("content");
    let mut status = Status::of(call);
    if status.success() && matches!(action, "write" | "update") && text.is_none() {
        return None;
    }
    let receipt = status
        .text(call)
        .and_then(|result| note_receipt(action, result, text));
    let mut parts = Vec::new();
    input.facts(&mut parts, &[("note_ids", "Notes")]);
    if let Some((id, summary)) = receipt {
        parts.push(Part::Facts(vec![fact(
            Some(Icon::Archive),
            format!("Note {id}"),
        )]));
        if let Some(summary) = summary {
            parts.push(Part::Facts(vec![fact(None, summary)]));
        }
        status.outcome = Some(label(
            match action {
                "write" => "Note saved",
                "update" => "Note updated",
                _ => "Note dismissed",
            },
            Tone::Muted,
            false,
        ));
    } else {
        as_written(&mut parts, &status, call);
    }
    if let Some(text) = text {
        let text = Text::from(text);
        parts.push(caption("The note", vec![], Some(text.clone())));
        parts.push(Part::words(text));
    }
    Some(status.finish(
        Icon::Archive,
        if receipt.is_some() { done } else { title },
        None,
        parts,
    ))
}

fn note_receipt<'a>(
    action: &str,
    result: &'a str,
    input: Option<&str>,
) -> Option<(u64, Option<&'a str>)> {
    match action {
        "write" => {
            let (id, summary) = result
                .strip_prefix("Saved session note #")?
                .split_once(". ")?;
            let (active, age) = summary.strip_suffix('.')?.split_once(" active, oldest ")?;
            number(active)?;
            if age.is_empty() || age.contains('\n') {
                return None;
            }
            Some((number(id)?, Some(summary)))
        }
        "update" => {
            let (id, body) = result
                .strip_prefix("Updated note #")?
                .split_once(":\nContent: ")?;
            (Some(body) == input).then_some((number(id)?, None))
        }
        "dismiss" => Some((
            number(result.strip_prefix("Note #")?.strip_suffix(" dismissed.")?)?,
            None,
        )),
        _ => None,
    }
}

pub(crate) fn reduce(call: &Call<'_>) -> Option<View> {
    let input = Input::read(call)?;
    let drop = input.word("drop")?;
    let mut status = Status::of(call);
    let mut rows = vec![row("Items", drop)];
    let known = status.text(call).and_then(stamped);
    let mut title = "Mark items as no longer needed".into();
    if let Some((n, rest)) = known {
        title = format!("Marked {} as no longer needed", count(n, "item", "items"));
        status.outcome = Some(label(format!("{n} marked"), Tone::Muted, false));
        rows.insert(0, row("Did", &title));
        rows.push(row("Then", "They leave the context at the next sweep"));
        if let Some(rest) = rest {
            rows.push(row("Skipped", rest));
        }
    }
    let mut parts: Vec<_> = table(rows, None).into_iter().collect();
    if known.is_some() {
        parts.push(Part::Hint {
            text: "Nothing is deleted: a marked item can be read back from the archive.".into(),
            style: HintStyle::Info,
        });
    } else {
        as_written(&mut parts, &status, call);
    }
    Some(status.finish(Icon::Archive, title, None, parts))
}

fn stamped(text: &str) -> Option<(u64, Option<&str>)> {
    let (total, rest) = text.split_once(" stamped.")?;
    let (n, unit) = total.split_once(' ')?;
    let n = number(n)?;
    if unit != if n == 1 { "tag" } else { "tags" } {
        return None;
    }
    if rest.is_empty() {
        return Some((n, None));
    }
    let rest = rest.strip_prefix(' ')?;
    let (skipped, _) = rest.split_once(" was a ctx_reduce call;")?;
    number(skipped)?;
    if rest.contains('\n') {
        return None;
    }
    Some((n, Some(rest)))
}
