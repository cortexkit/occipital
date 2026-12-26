//! A runner that says how each reply ends (`turn_end_stamp`, runner contract
//! §9.32): its plan is never read for a page, and each stored reply goes by the
//! word of the plan it was written under.

use super::*;

const GROUPS: [&str; 9] = [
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
