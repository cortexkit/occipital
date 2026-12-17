use cortexkit_role_llm_runner::plan_view::{PlanView, System, Tool};
use serde_json::json;

use super::*;

fn plan(tools: &[(&str, &str)]) -> PlanView {
    PlanView::new(
        7,
        System::new("Be brief."),
        tools
            .iter()
            .map(|(name, provider)| Tool::new(*name, "", json!({"type": "object"}), *provider))
            .collect(),
    )
}

/// Only prefrontal's `say`, under either of its names, makes it the chat's
/// message tool.
#[test]
fn only_prefrontal_s_say_counts() {
    for (tools, expected) in [
        (vec![("say", "prefrontal-core"), ("bash", "aft")], Some(SAY)),
        (vec![("say", "prefrontal")], Some(SAY)),
        (vec![("say", "aft")], None),
        (vec![("notify", "prefrontal-core")], None),
        (vec![], None),
    ] {
        assert_eq!(from_plan(&plan(&tools)).tool, expected, "{tools:?}");
    }
}

/// The plan's turn-end word comes with its answer, and a plan naming none
/// has none.
#[test]
fn the_plan_s_turn_end_word_is_kept_with_it() {
    let tools = [("say", "prefrontal")];
    assert_eq!(from_plan(&plan(&tools)).turn_end_word, None);
    let view = plan(&tools).with_turn_end_word("sent").unwrap();
    let facts = from_plan(&view);
    assert_eq!(facts.tool, Some(SAY));
    assert_eq!(facts.turn_end_word.as_deref(), Some("sent"));
}

/// Model Runner's recorded `session.plan_view` replies, copied byte for byte
/// from its serve loop (`broca-turn-end-word-v1`), read through the same
/// decode and facts as a page read. The word counts only once its plan is in
/// force: a refresh that carries it but hasn't applied yet names none.
#[test]
fn model_runner_s_recorded_plan_views_name_the_word_only_once_applied() {
    fn facts(reply: &str) -> PlanFacts {
        let reply: serde_json::Value = serde_json::from_str(reply).unwrap();
        let view: PlanView = serde_json::from_value(reply["result"].clone()).unwrap();
        from_plan(&view)
    }
    let before = include_str!(
        "../../../tests/data/broca-turn-end-word-v1/session.plan_view.before_word.json"
    );
    let pending = include_str!(
        "../../../tests/data/broca-turn-end-word-v1/session.plan_view.word_pending.json"
    );
    let applied = include_str!(
        "../../../tests/data/broca-turn-end-word-v1/session.plan_view.word_applied.json"
    );
    assert_eq!(facts(before).turn_end_word, None);
    assert_eq!(facts(pending).turn_end_word, None);
    assert_eq!(facts(applied).turn_end_word.as_deref(), Some("sent"));
}

/// Third-Party Harnesses' recorded `session.plan_view` bodies
/// (`thalamus-turn-end-word-v1`, copied byte for byte), one set per harness,
/// read through the same decode and facts as a page read. The word served is
/// always the plan in force's: none while the first word waits to apply, and
/// the old word while a change to another waits.
#[test]
fn third_party_harnesses_recorded_plan_views_name_the_word_in_force() {
    fn word(body: &str) -> Option<String> {
        let view: PlanView = serde_json::from_str(body).unwrap();
        from_plan(&view).turn_end_word.map(|word| word.to_string())
    }
    macro_rules! sample {
        ($file:literal) => {
            include_str!(concat!(
                "../../../tests/data/thalamus-turn-end-word-v1/",
                $file
            ))
        };
    }
    for (harness, pending, applied, change_pending) in [
        (
            "opencode2",
            sample!("plan-view-pending-opencode2.json"),
            sample!("plan-view-applied-opencode2.json"),
            sample!("plan-view-applied-word-pending-change-opencode2.json"),
        ),
        (
            "pi",
            sample!("plan-view-pending-pi.json"),
            sample!("plan-view-applied-pi.json"),
            sample!("plan-view-applied-word-pending-change-pi.json"),
        ),
        (
            "claude-code",
            sample!("plan-view-pending-claude-code.json"),
            sample!("plan-view-applied-claude-code.json"),
            sample!("plan-view-applied-word-pending-change-claude-code.json"),
        ),
    ] {
        assert_eq!(word(pending), None, "{harness}");
        assert_eq!(word(applied).as_deref(), Some("sent"), "{harness}");
        assert_eq!(word(change_pending).as_deref(), Some("sent"), "{harness}");
    }
}

/// Third-Party Harnesses' recorded `session.plan_view` bodies naming a
/// reply method (`thalamus-reply-method-v1`; runner contract 0.10.38 §9.28 adds
/// the plan's `reply_method`), applied, pending and from a runner that doesn't
/// declare `reply_method`, read
/// through the same decode and facts as a page read: the member decodes, and
/// the plan's message tool reads as before.
#[test]
fn third_party_harnesses_plan_views_with_a_reply_method_decode() {
    fn facts(file: &str) -> PlanFacts {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/thalamus-reply-method-v1")
            .join(file);
        let view: PlanView = serde_json::from_slice(&std::fs::read(path).unwrap())
            .unwrap_or_else(|error| panic!("{file}: {error}"));
        from_plan(&view)
    }
    for host in ["opencode2", "pi", "claude-code"] {
        for kind in ["applied", "pending", "applied-legacy"] {
            let file = format!("{host}-plan-view-{kind}.json");
            let _ = facts(&file);
        }
    }
}
