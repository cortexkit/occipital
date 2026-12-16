//! The sample set `phone-reader-turn-end-v1`: a chat whose agent talks
//! through prefrontal's `say`, and whose plan names `sent` as the word that
//! only ends a turn (runner contract §9.27), read by an app. Its README says
//! what each file shows.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-turn-end-v1";

fn entry(ordinal: u64, message: Value) -> Value {
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
        "message": message})
}

fn reply(ordinal: u64, content: Value) -> Value {
    entry(ordinal, json!({"role": "assistant", "content": content}))
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// The chat: a request answered through `say` and closed with the word, then
/// replies whose text holds the word among other words, or calls a tool after
/// it, which don't end a turn with it.
fn entries() -> Vec<Value> {
    let mut answered = reply(
        2,
        json!([{"type": "tool_call", "tool_call_id": "call_say", "tool_name": "say",
            "input": {"text": "The build passes now."}}]),
    );
    answered["tool_times"] = json!([{"tool_call_id": "call_say", "started_at": 2_000,
        "finished_at": 2_400, "call_key": "ck_say"}]);
    let mut goes_on = reply(
        7,
        json!([text("sent"), {"type": "tool_call", "tool_call_id": "call_read",
            "tool_name": "read", "input": {"path": "notes.md"}}]),
    );
    goes_on["tool_times"] = json!([{"tool_call_id": "call_read", "started_at": 7_000,
        "finished_at": 7_400, "call_key": "ck_read"}]);
    vec![
        entry(
            1,
            json!({"role": "user", "content": [text("Fix the build, please.")]}),
        ),
        answered,
        entry(
            3,
            json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": "call_say",
                "output": {"kind": "text", "text": "sent"}, "is_error": false}]}),
        ),
        reply(
            4,
            json!([{"type": "reasoning", "text": "Said it all."}, text(" sent\n")]),
        ),
        entry(
            5,
            json!({"role": "user", "content": [text("Did it reach the team?")]}),
        ),
        reply(6, json!([text("I sent it to the team.")])),
        goes_on,
        entry(
            8,
            json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": "call_read",
                "output": {"kind": "text", "text": "notes"}, "is_error": false}]}),
        ),
    ]
}

/// The plan in force: prefrontal's `say`, with `word` as its turn-end word
/// when it names one.
fn plan(word: Option<&str>) -> Value {
    let mut plan = json!({"generation": 4, "applied_at_ms": 1_794_400_000_000_u64,
        "system": {"text": "End a turn you said everything in with: sent"},
        "tools": [{"name": "say", "description": "Send the person a message.",
            "input_schema": {"type": "object", "properties": {"text": {"type": "string"}}},
            "provider": "prefrontal"}],
        "as_planned": true});
    if let Some(word) = word {
        plan["turn_end_word"] = json!(word);
    }
    plan
}

fn chat(word: Option<&str>) -> Arc<super::super::super::AppReader> {
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = entries();
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
    ]));
    *route.plan_view.lock().unwrap() = Some(Ok(plan(word)));
    Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route)),
        ),
    )))
}

/// The message ids and part indexes a page marks as only ending a turn.
fn marked(page: &Value) -> Vec<(String, usize)> {
    page["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| {
            let id = row["messageId"].as_str().unwrap().to_owned();
            row["parts"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .filter(|(_, part)| part["endsTurn"] == true)
                .map(move |(index, _)| (id.clone(), index))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[tokio::test]
async fn the_turn_end_samples_are_what_the_reader_serves() {
    let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}});

    let mut served = Served::new(SET, chat(Some("sent")));
    let page = served.read(1, &request).await;
    // Only the reply that is the word alone, after its reasoning, is marked.
    assert_eq!(marked(&decoded(&page)), [("m4".to_owned(), 1)]);
    served.keep("01-page-with-word", &request, page);

    // A plan that names no word marks nothing, the same reply included.
    let mut plain = Served::new(SET, chat(None));
    let page = plain.read(2, &request).await;
    assert!(marked(&decoded(&page)).is_empty());
    served.keep("02-page-without-word", &request, page);
    served.check();
}
