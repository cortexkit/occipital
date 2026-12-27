//! A runner that says how each reply ends (`turn_end_stamp`, runner contract
//! §9.32): its plan is never read for a page, and each stored reply goes by the
//! word of the plan it was written under.

use super::*;

const GROUPS: [&str; 10] = [
    "run_status",
    "attachments",
    "transcript_reads",
    "plans",
    "plan_view",
    "turn_end_word",
    "reply_method",
    "turn_end_stamp",
    "live_events",
    "read_display_facts",
];

#[tokio::test]
async fn plain_answer_only_after_success_without_a_message_or_question() {
    for (state, earlier, expected) in [
        ("completed", "read", true),
        ("completed", "ask", false),
        ("completed", "say", false),
        ("cancelled", "read", false),
        ("error", "read", false),
        ("interrupted", "read", false),
        ("active", "read", false),
    ] {
        let route = FakeRoute::new();
        *route.describe.guard() = Some(describe_with(&GROUPS));
        *route.run_state.guard() = json!({"run_id":"old","state":state});
        let mut start = reply(1, "A note.", Some(json!("sent")));
        start["message"]["content"].as_array_mut().unwrap().push(json!({"type":"tool_call","tool_call_id":"a","tool_name":earlier,"input":{"text":"Already sent.","action":"create"}}));
        let mut end = reply(2, "The answer.\nsent", Some(json!("sent")));
        for (row, last) in [(&mut start, false), (&mut end, true)] {
            row["run"] = json!({"run_id":"old","episode":"old","final":last && state!="active"});
            row["reply_method"] = json!("say");
        }
        *route.entries.guard() = vec![start, end];
        for saved in [false, true] {
            if saved {
                *route.run_state.guard() = json!({"run_id":"other","state":"completed"});
                route
                    .prior_runs
                    .guard()
                    .insert("old".into(), json!({"state":state}));
            }
            let source = BrocaSource::new(resolved(), route.clone());
            for _ in 0..2 {
                let page = source.after(1, 1).await.unwrap().page;
                let row = page.rows.iter().find(|r| r.mid == "m2").unwrap();
                assert_eq!(row.display["parts"][0]["text"], "The answer.");
                let entries =
                    occipital_app_reader::chat_list::stored::entries(row, &Default::default());
                assert_eq!(entries.len(), 1);
                let entry = &entries[0];
                assert_eq!(entry.simple, expected, "{state} {earlier} {saved}");
                assert_eq!(entry.content.get("final") == Some(&json!(true)), expected);
                assert_eq!(entry.text(), Some("The answer."));
            }
            assert_eq!(
                route
                    .calls
                    .guard()
                    .iter()
                    .filter(|c| c["method"] == "run.status")
                    .count(),
                usize::from(saved && state != "active" && earlier == "read")
            );
        }
    }
}

fn reply(ordinal: u64, text: &str, word: Option<Value>) -> Value {
    let mut reply = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
        "written_at": 1_000 * ordinal,
        "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}});
    if let Some(word) = word {
        reply["turn_end_word"] = word;
    }
    reply
}

#[tokio::test]
async fn each_reply_ends_with_the_word_of_its_own_plan() {
    // Whether the agent has `say` now, and what the reply whose word nobody
    // knows shows then.
    for (plan, tool, unknown) in [
        (
            json!({"reply_method": "say", "turn_end_word": "sent"}),
            Some("say"),
            "",
        ),
        (
            json!({"reply_method": "text", "turn_end_word": null}),
            None,
            "sent",
        ),
        (Value::Null, None, "sent"),
    ] {
        let route = FakeRoute::new();
        *route.describe.guard() = Some(describe_with(&GROUPS));
        *route.run_state.guard() = json!({"run_id": "r1", "state": "completed"});
        *route.entries.guard() = vec![
            reply(1, "All done.\n\nsent", Some(json!("sent"))),
            reply(2, "sent", Some(Value::Null)),
            reply(3, "sent", None),
        ];
        if !plan.is_null() {
            let mut extra = route.head_extra.guard();
            extra.insert("plan_reply".into(), plan.clone());
        }
        let source = BrocaSource::new(resolved(), route.clone());
        let page = source.after(0, 10).await.unwrap().page;
        let texts = page.rows.iter().map(|row| {
            let part = &row.display["parts"][0];
            part["text"].as_str().unwrap_or_default().to_owned()
        });
        let texts: Vec<String> = texts.collect();
        assert_eq!(texts, ["All done.", "sent", unknown], "{plan}");
        assert_eq!(source.message_tool().await, tool, "{plan}");
        let calls = route.calls.guard();
        let asked = calls
            .iter()
            .any(|call| call["method"] == "session.plan_view");
        assert!(!asked, "{plan}");
    }
}
