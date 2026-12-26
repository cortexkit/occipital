//! Calls on the conversation archive.

use serde_json::{Value, json};

use super::Stored;
use crate::*;

pub(crate) fn built(tool: &str, input: Value, output: Option<&str>, phase: &str) -> View {
    selected(tool, input, output, phase, false)
}

pub(crate) fn selected(
    tool: &str,
    input: Value,
    output: Option<&str>,
    phase: &str,
    cut: bool,
) -> View {
    chosen(json!({
        "type":"tool", "tool":tool, "input":input, "content":output,
        "startedAtMs":1_800_000, "finishedAtMs":(phase != "running").then_some(1_801_000),
        "status":phase, "inputTruncatedFields":if cut { vec!["/description"] } else { vec![] }
    }))
}

pub(crate) fn chosen(part: Value) -> View {
    let part = Stored::of(part);
    let shown = choose(&Call {
        now: 1_900_000,
        ..part.call()
    });
    let Shown::Built { view } = shown else {
        panic!("expected a built or plain view");
    };
    super::readable::check(&part, &view);
    view
}

pub(crate) fn includes(view: &View, words: &[&str]) {
    let copy = view.copy_text().expect("a view can be copied");
    for word in words {
        assert!(copy.contains(word), "copy omitted {word:?}: {copy}");
    }
}

pub(crate) fn literal_output(view: &View, output: &str) -> bool {
    view.parts
        .iter()
        .any(|part| matches!(part, Part::Output { text, .. } if text == output))
}

pub(crate) fn lifecycle(tool: &str, input: Value, asked: &str, table_error: bool) {
    let running = built(tool, input.clone(), None, "running");
    assert!(
        running
            .head
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap()
            .running,
        "{tool} lost its running state"
    );
    assert!(matches!(
        running.parts.last(),
        Some(Part::State {
            kind: StateKind::Running,
            ..
        })
    ));
    assert_request(&running, asked);
    let failed = built(
        tool,
        input.clone(),
        Some("The station is unavailable."),
        "error",
    );
    assert_eq!(
        failed.head.as_ref().unwrap().outcome.as_ref().unwrap().tone,
        Tone::Danger
    );
    if table_error {
        assert!(matches!(
            failed.parts.first(),
            Some(Part::Table {
                refusal: Some(_),
                ..
            })
        ));
    } else {
        assert!(matches!(
            failed.parts.first(),
            Some(Part::State {
                kind: StateKind::Failed,
                ..
            })
        ));
    }
    assert_request(&failed, asked);
    includes(&failed, &["The station is unavailable."]);
    let cut = selected(
        tool,
        input.clone(),
        Some("A station replied."),
        "completed",
        true,
    );
    if tool == "codemode" {
        assert!(cut.head.is_some(), "{tool} lost its program preview");
        assert_request(&cut, asked);
    } else {
        assert!(cut.head.is_none(), "{tool} read shortened input as whole");
    }
    let unrecognised = "A station replied in a new form.\n  Keep its spacing.";
    let unknown = built(tool, input, Some(unrecognised), "completed");
    assert!(
        literal_output(&unknown, unrecognised),
        "{tool} changed an unknown output"
    );
    assert_request(&unknown, asked);
    includes(&unknown, &[unrecognised]);
}

fn assert_request(view: &View, asked: &str) {
    if !view
        .head
        .as_ref()
        .is_some_and(|head| head.title == asked || head.beside.as_deref() == Some(asked))
    {
        includes(view, &[asked]);
    }
}

#[test]
fn search_groups_scored_hits_by_source_and_marks_utf8_words() {
    let view = built(
        "functions.ctx_search",
        json!({"query":"café station","limit":5}),
        Some(concat!(
            "Found 5 results for \"café station\":\n\n",
            "[1] [memory] score=0.8 id=31 category=PROJECT_RULES match=fts\nThe café station held its reading.\n\n",
            "[2] [message] score=0.4 compartment_id=77 range=15-20 match=semantic title=Weather report\nWeather report\n\n",
            "[3] [memory] score=0.3 id=32 category=CONSTRAINTS level=workspace match=fts\nThe western station lost power.\n\n",
            "[4] [git_commit] score=0.2 sha=6cdef12 5d ago match=semantic\nExport last observation.\n\n",
            "[5] [primer] score=0.1 id=22 support=3 match=semantic\nQ: What was measured? A: Rain.\n\n",
            "Memories: 7 additional matches suppressed because they are already visible."
        )),
        "completed",
    );
    let hits = view
        .parts
        .iter()
        .find_map(|p| match p {
            Part::SourceMatches(hits) => Some(hits),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        hits.iter().map(|hit| hit.name.as_str()).collect::<Vec<_>>(),
        [
            "Memory 31",
            "Memory 32",
            "Messages 15 to 20",
            "Commit 6cdef12",
            "Saved answer 22"
        ]
    );
    assert_eq!(
        hits[0].lines[0]
            .spans
            .iter()
            .map(|range| &hits[0].lines[0].text[range.clone()])
            .collect::<Vec<_>>(),
        ["café", "station"]
    );
    includes(
        &view,
        &[
            "café station",
            "The western station lost power.",
            "Weather report",
            "Export last observation.",
            "7 additional matches suppressed",
        ],
    );
}

#[test]
fn unknown_archive_search_output_stays_literal() {
    let result = "Found 2 results for \"station\":\n\n[1] [memory] score=0.8 id=31 category=PROJECT_RULES match=fts\nA reading arrived.";
    let view = built(
        "ctx_search",
        json!({"query":"station"}),
        Some(result),
        "completed",
    );
    assert!(
        literal_output(&view, result),
        "an incomplete list was read as a known search result"
    );
    assert!(
        !view
            .parts
            .iter()
            .any(|part| matches!(part, Part::SourceMatches(_)))
    );
}

#[test]
fn expand_uses_reported_count_not_number_of_printed_rows() {
    let body = format!(
        "[1201-1293] A: {}",
        "The north station waits for its next measurement. ".repeat(25)
    );
    let reply = format!("Messages 1201-1293 (93 messages, ~720 tokens):\n\n\n{body}");
    let view = built(
        "ctx_expand",
        json!({"start":1201,"end":1293}),
        Some(&reply),
        "completed",
    );
    assert!(
        matches!(view.parts.last(), Some(Part::Words { text, fold: Some(_) }) if text == &body)
    );
    includes(&view, &["93 messages", "about 720 tokens", &body]);
}

#[test]
fn verbose_expand_uses_range_and_unknown_single_expansions_keep_output() {
    let reply = "Messages 31-32 (verbose). Recover any one in full with ctx_expand(message=<ordinal>):\n\n[31] U (user)\n    • Is it raining?\n\n[32] A (assistant)\n    • Yes.";
    let view = built(
        "ctx_expand",
        json!({"start":31,"end":32,"verbose":true}),
        Some(reply),
        "completed",
    );
    assert!(matches!(view.parts.last(), Some(Part::Words { .. })));
    includes(&view, &["Messages 31 to 32", "Is it raining?", "Yes."]);
    for (input, heading) in [
        (json!({"message":31}), "message 31"),
        (json!({"tag":17}), "item 17"),
    ] {
        let view = built(
            "ctx_expand",
            input,
            Some("The archive returned an item."),
            "completed",
        );
        assert_eq!(view.head.as_ref().unwrap().beside.as_deref(), Some(heading));
        assert!(literal_output(&view, "The archive returned an item."));
    }
}

#[test]
fn memory_write_update_and_get_keep_their_text() {
    for (action, verb, outcome) in [
        ("write", "Saved", "Memory saved"),
        ("update", "Updated", "Memory updated"),
    ] {
        let view = built(
            "ctx_memory",
            json!({"action":action,"category":"PROJECT_RULES","ids":[31],"content":"Record the station clock first."}),
            Some(&format!("{verb} memory [ID: 31] in PROJECT_RULES.")),
            "completed",
        );
        assert_eq!(
            view.head.as_ref().unwrap().outcome.as_ref().unwrap().label,
            outcome
        );
        includes(
            &view,
            &[
                "Project rules",
                "Memory 31",
                "Record the station clock first.",
            ],
        );
    }
    let reply = "Found 1 active memory:\n\nID | CATEGORY | STATUS | VERIFY | UPDATED | CONTENT\n---+---+---+---+---+---\n31 | ARCHITECTURE | active | unverified | 2026-01-05 | Keep the first reading.";
    let view = built(
        "ctx_memory",
        json!({"action":"get","category":"PROJECT_RULES","content":"","ids":[31]}),
        Some(reply),
        "completed",
    );
    includes(&view, &["Project rules", "31", reply]);
    assert!(literal_output(&view, reply));
}

#[test]
fn note_write_update_and_dismiss_show_the_receipt() {
    const NOTE: &str = "Review both station exports.";
    for (action, body, receipt, outcome) in [
        (
            "write",
            NOTE,
            "Saved session note #17. 3 active, oldest 2w.",
            "Note saved",
        ),
        (
            "update",
            NOTE,
            "Updated note #17:\nContent: Review both station exports.",
            "Note updated",
        ),
        ("dismiss", "", "Note #17 dismissed.", "Note dismissed"),
    ] {
        let view = built(
            "ctx_note",
            json!({"action":action,"content":body,"note_ids":[17]}),
            Some(receipt),
            "completed",
        );
        assert_eq!(
            view.head.as_ref().unwrap().outcome.as_ref().unwrap().label,
            outcome
        );
        includes(&view, &["Note 17", body]);
    }
}

#[test]
fn reduce_does_not_count_requested_items_as_marked() {
    let view = built(
        "ctx_reduce",
        json!({"drop":"21-22,25"}),
        Some("2 tags stamped. 1 was a ctx_reduce call; it will be cleaned up automatically."),
        "completed",
    );
    assert_eq!(
        view.head.as_ref().unwrap().title,
        "Marked 2 items as no longer needed"
    );
    includes(
        &view,
        &[
            "21-22,25",
            "next sweep",
            "automatically",
            "Nothing is deleted",
        ],
    );
}

#[test]
fn archive_adapters_handle_running_failed_cut_and_unrecognised_calls() {
    for (tool, input, asked) in [
        ("ctx_search", json!({"query":"station"}), "station"),
        ("ctx_expand", json!({"start":31,"end":32}), "31 to 32"),
        (
            "ctx_memory",
            json!({"action":"write","content":"Station reading", "category":"PROJECT_RULES"}),
            "Station reading",
        ),
        (
            "ctx_note",
            json!({"action":"write","content":"Station reading"}),
            "Station reading",
        ),
        ("ctx_reduce", json!({"drop":"17-22"}), "17-22"),
    ] {
        lifecycle(tool, input, asked, false);
    }
}

#[test]
fn archive_shaped_input_does_not_register_another_modules_tool() {
    // A name no adapter claims: a real tool of another module would be
    // arranged by that module's adapter and prove nothing about this one.
    let view = built(
        "station_lookup",
        json!({"query":"station"}),
        Some("A reading arrived."),
        "completed",
    );
    assert!(
        view.head.is_none(),
        "another module's call was routed to an archive adapter"
    );
    includes(&view, &["query: station", "A reading arrived."]);
    let view = built("ctx_search", json!({"query":"station"}), None, "running");
    assert_eq!(view.head.unwrap().icon, Icon::Archive);
}
