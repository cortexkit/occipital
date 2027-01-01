use super::super::{chat_list_samples::steady, phone_app::App};
use super::{set_head, DETAILS};
use crate::app_reader::chat_list;
use occipital_app_reader::chat_list::live::{Live, Next};
use serde_json::{json, Value};

fn samples() -> Value {
    serde_json::from_str(cortexkit_role_llm_runner::vectors::file("mid-run-model.json").unwrap())
        .unwrap()
}

#[test]
fn model_change_events_refresh_the_head() {
    let mut live = Live::default();
    let samples = samples();
    let events = samples["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    for event in events {
        assert_eq!(
            live.take(&json!({"kind":"control","event":event}), 2),
            Next::Head
        );
    }
}

#[tokio::test(start_paused = true)]
async fn model_change_matches_in_details_and_chat() {
    let set = "chat-list-model-change-v2";
    let mut kept = App::new(set);
    let samples = samples();
    for case in ["waiting", "failed", "none", "effort", "malformed"] {
        let mut app = App::new(set);
        let here = app.places.here.clone();
        *here.route.run_state.lock().unwrap() = json!({"run_id":"run-31","state":"active"});
        let mut head = samples["head"]
            .get(case)
            .unwrap_or(&samples["head"]["waiting"])
            .clone();
        if case == "effort" {
            head["model"]["variant"] = json!("high");
            head["model_change"]["running"] =
                json!({"provider":"sample","model":"green","variant":"low"});
            head["model_change"]["from"] = json!("next_run");
        } else if case == "malformed" {
            head["model_change"]["from"] = json!("unknown");
        }
        for key in ["model", "model_change"] {
            if let Some(value) = head.get(key) {
                set_head(&here.route, key, value.clone());
            }
        }
        let (_, reply) = app.ask(app.request(DETAILS, json!({}))).await;
        let (_, list) = app.ask(app.request(chat_list::READ, json!({}))).await;
        let mut shown = steady(list["result"].clone());
        // Date the read after the failed switch in mid-run-model.json.
        shown["atMs"] = json!(1_798_420_001_000_u64);
        let chat = &shown["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == "chat")
            .unwrap()["content"];
        for facts in [&reply["result"], chat] {
            assert_eq!(facts["model"], head["model"], "{case}: {facts}");
            if matches!(case, "none" | "malformed") {
                assert!(facts.get("modelChange").is_none());
                continue;
            }
            let change = &facts["modelChange"];
            let raw = &head["model_change"];
            assert_eq!(change["from"], raw["from"], "{case}: {facts}");
            assert_eq!(change["sinceMs"], raw["since_ms"]);
            let mut running = raw["running"].clone();
            if let Some(tier) = running.as_object_mut().unwrap().remove("service_tier") {
                running["serviceTier"] = tier;
            }
            assert_eq!(change["running"], running);
            if case == "failed" {
                assert_eq!(
                    change["failed"],
                    json!({"atMs":raw["failed"]["at_ms"],"causes":raw["failed"]["causes"]})
                );
            } else {
                assert!(change.get("failed").is_none());
            }
        }
        if case != "malformed" {
            kept.served.keep_file(
                &format!("{case}.json"),
                serde_json::to_vec_pretty(&shown).unwrap(),
            );
        }
    }
    kept.served.check();
}
