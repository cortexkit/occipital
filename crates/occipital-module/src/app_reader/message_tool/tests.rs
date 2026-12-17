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
