//! The board where a Fonso keeps its work.

use serde_json::{Map, Value};

use crate::{
    Call,
    fields::{field, fields, table},
    held::{Held, caption, row, state, words},
    outcome::Tone,
    view::{Icon, Part, Refusal, Row, StateKind, TableRow, View},
    words::{count, is_id, word},
};

pub(crate) fn board(call: &Call<'_>) -> Option<View> {
    let held = Held::new(call)?;
    match held.word("verb")? {
        "show" => Some(show(&held)),
        "update" => update(&held),
        _ => None,
    }
}

fn show(held: &Held<'_>) -> View {
    let reply = held.known_reply();
    let lane = reply.and_then(|text| lane_rows(held, text));
    let digest = reply.and_then(|text| digest_rows(held, text));
    let fallback = held
        .word("lane")
        .map_or_else(|| "The board".into(), |s| format!("Show {s}"));
    let mut view = held.begin(
        Icon::Rows,
        lane.as_ref()
            .map_or_else(|| held.title(&fallback), |(name, _, _)| name),
        None,
        lane.as_ref()
            .map(|(_, _, rows)| count(rows.len() as u64, "item", "items")),
    );
    if let Some((_, status, rows)) = lane {
        if !status.is_empty() {
            view.parts.push(state(StateKind::Info, held.shared(status)));
        }
        if !rows.is_empty() {
            view.parts.push(caption("Items", Vec::new(), None));
            view.parts.push(Part::Rows(rows));
        }
    } else if let Some(rows) = digest {
        view.parts.push(caption("Lanes", Vec::new(), None));
        view.parts.push(Part::Rows(rows));
    } else {
        if let Some(selector) = held.word("lane").filter(|selector| !is_id(selector, "ln_")) {
            view.table(vec![field("Lane", selector)]);
        }
        held.unparsed(&mut view.parts);
    }
    view
}

fn lane_rows<'a>(held: &Held<'_>, text: &'a str) -> Option<(&'a str, &'a str, Vec<Row>)> {
    // A lane read starts with "[<title>] (<lane id>) …" followed by indented item rows.
    let (header, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (name, info) = header.strip_prefix('[')?.split_once("] (")?;
    let (lane, status) = info.split_once(')')?;
    if name.is_empty() || !is_id(lane, "ln_") {
        return None;
    }
    let rows = rest
        .lines()
        .map(|line| {
            let (mark, item) = line.strip_prefix("  ")?.split_once(' ')?;
            let state = match mark {
                "✓" => (Tone::Success, "Done"),
                "⏸" => (Tone::Danger, "Blocked"),
                "▶" => (Tone::Muted, "Active"),
                _ => return None,
            };
            let item = item.rsplit_once(" [").map_or(item, |(text, suffix)| {
                if suffix
                    .strip_suffix(']')
                    .is_some_and(|item| is_id(item, "it_"))
                {
                    text
                } else {
                    item
                }
            });
            let (item, detail) = item
                .split_once(" — ")
                .map_or((item, None), |(item, detail)| {
                    (item, Some(held.shared(detail)))
                });
            (!item.is_empty())
                .then(|| row(held.shared(item), detail, Some((state.0, state.1.into()))))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((name, status.trim(), rows))
}

fn digest_rows(held: &Held<'_>, text: &str) -> Option<Vec<Row>> {
    // The digest begins with status, then includes ask lines and lines keyed by lane id.
    let (status, rest) = text.split_once('\n')?;
    let status = status.strip_prefix("status: ")?;
    let mut rows = vec![row("Status", Some(held.shared(status)), None)];
    for line in rest.lines() {
        if let Some(ask) = line.strip_prefix("asks: ") {
            rows.push(row("Ask", Some(held.shared(ask)), None));
        } else {
            let (lane, detail) = line.split_once(' ')?;
            if !is_id(lane, "ln_") || detail.is_empty() {
                return None;
            }
            rows.push(row(held.shared(detail), None, None));
        }
    }
    Some(rows)
}

fn update(held: &Held<'_>) -> Option<View> {
    let ops = held.input.get("ops")?.as_array()?;
    if ops.is_empty() {
        return None;
    }
    let mut changes = ops.iter().map(change).collect::<Option<Vec<_>>>()?;
    let applied = held.known_reply().and_then(|text| applied_item(text, ops));
    let all_applied = !held.failed()
        && !held.running()
        && held.number("opsApplied") == Some(ops.len() as u64)
        && held.number("opsRefused") == Some(0);
    let refused = held
        .failed()
        .then(|| held.reply().and_then(|text| refused_ops(text, ops.len())))
        .flatten();
    let mut view = held.begin(
        Icon::Rows,
        held.title("Update the board"),
        Some(count(ops.len() as u64, "change", "changes")),
        (all_applied || applied.is_some()).then(|| format!("{} applied", ops.len())),
    );
    if all_applied || applied.is_some() {
        for first in changes.iter_mut().filter_map(|rows| rows.first_mut()) {
            first.code = Some("Applied".into());
        }
    }
    if let Some(reasons) = refused {
        for (rows, reason) in changes.iter_mut().zip(reasons) {
            if let Some(first) = rows.first_mut() {
                first.code = Some("Refused".into());
            }
            rows.push(field("Reason", reason));
        }
        if let Some(first) = view.parts.first_mut()
            && let Part::State { words, .. } = first
        {
            let title = words.share(words.lines().next()?);
            *first = table(
                Vec::new(),
                Some(Refusal {
                    title,
                    detail: None,
                }),
            )?;
        }
    }
    for rows in changes {
        view.table(rows);
    }
    if let Some(text) = applied {
        words(&mut view.parts, "Answer", Vec::new(), held.shared(text));
    } else {
        held.unparsed(&mut view.parts);
    }
    Some(view)
}

fn members(object: &Map<String, Value>) -> impl Iterator<Item = (&str, &Value)> {
    object.iter().map(|(name, value)| (name.as_str(), value))
}

fn change(value: &Value) -> Option<Vec<TableRow>> {
    let op = value.as_object()?;
    let text = |name| op.get(name).and_then(word);
    let rows = match text("op")? {
        "item" => item_rows("Item", text("item")?, op),
        "add_item" => {
            let item = op.get("item")?.as_object()?;
            item_rows("New item", item.get("text").and_then(word)?, item)
        }
        "lane" => {
            let lane = op.get("lane")?.as_object()?;
            let name = lane.get("title").or_else(|| lane.get("id"))?;
            let mut rows = vec![field("Lane", word(name)?)];
            rows.extend(fields(members(lane), &[("status", "Status")], &[]));
            if let Some(items) = lane.get("items").and_then(Value::as_array) {
                rows.push(field("Items", items.len().to_string()));
            }
            rows
        }
        "status" => vec![field("Status", text("status")?)],
        "post" => vec![field(
            "Status",
            word(op.get("props")?.as_object()?.get("text")?)?,
        )],
        "retire_lane" => vec![field("Retired lane", text("title").or_else(|| text("id"))?)],
        "retire" => vec![field("Retired", text("blockId")?)],
        "decline" => {
            let mut rows = vec![field("Declined", text("ref")?)];
            rows.extend(text("reason").map(|reason| field("Reason", reason)));
            rows
        }
        _ => return None,
    };
    Some(rows)
}

fn item_rows(label: &str, name: &str, item: &Map<String, Value>) -> Vec<TableRow> {
    let mut rows = vec![field(label, name)];
    let state = match item.get("state").and_then(word) {
        Some("done") => Some("Done"),
        Some("blocked") => Some("Blocked"),
        Some("active") => Some("Active"),
        Some("pending") => Some("Pending"),
        _ => None,
    };
    rows.extend(state.map(|state| field("State", state)));
    rows.extend(fields(members(item), &[("follow_up", "Follow-up")], &[]));
    rows
}

fn applied_item<'a>(text: &'a str, ops: &[Value]) -> Option<&'a str> {
    // The sampled single-item success names the item, lane and new state on its first line.
    let [op] = ops else {
        return None;
    };
    if op.get("op")?.as_str()? != "item" {
        return None;
    }
    let first = text.lines().next()?;
    let (item, rest) = first.strip_prefix("ok: item ")?.split_once(" in lane ")?;
    let (lane, status) = rest.split_once(" set to ")?;
    let selector = word(op.get("item")?)?;
    (is_id(item, "it_")
        && (item == selector || item.strip_prefix("it_")?.starts_with(selector))
        && is_id(lane, "ln_")
        && lane == word(op.get("lane")?)?
        && status == word(op.get("state")?)?)
    .then_some(text)
}

fn refused_ops(text: &str, count: usize) -> Option<Vec<&str>> {
    // A full refusal starts "Error: no ops applied"; each following line names its input index.
    let (header, rest) = text.split_once('\n')?;
    if header != "Error: no ops applied" {
        return None;
    }
    let mut reasons = vec![None; count];
    for line in rest.lines() {
        let (index, reason) = line.strip_prefix("op ")?.split_once(" refused: ")?;
        let slot = reasons.get_mut(index.parse::<usize>().ok()?)?;
        if slot.is_some() || reason.is_empty() {
            return None;
        }
        *slot = Some(reason);
    }
    reasons.into_iter().collect()
}
