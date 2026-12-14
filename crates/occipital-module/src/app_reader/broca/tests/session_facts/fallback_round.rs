//! The fallback round in force on a chat (runner contract 0.10.29,
//! `session.head` `fallback`): while another model answers in place of the
//! plan's, the session facts carry the round as `fallback` beside `model`, on
//! the chat's details, its newest page and a transcript watch's notices, so
//! both apps show their "answering on a fallback model" indicator. The heads
//! are the contract's own (`tests/data/llm-runner-head-fallback/`, copied
//! unchanged from its `head-fallback.json`), and the sample set's idle round
//! is the one Model Runner recorded (`tests/data/broca-head-fallback-v1/`).
//! The sample set the apps pin is `phone-reader-fallback-round-v1`; its README
//! says what each file shows.

use super::*;
use std::time::Duration;

/// The contract file's digest, so a changed copy can't pass unnoticed.
const HEAD_FALLBACK_SHA256: &str =
    "c06d330869a3a4072d7600c732c4b377419102c1dfb4924e847eafcd1a4d9fd8";

fn contract() -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/llm-runner-head-fallback/head-fallback.json");
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        HEAD_FALLBACK_SHA256
    );
    serde_json::from_slice(&bytes).unwrap()
}

/// The contract's head answers, by name: an idle round with its deadline, and
/// one that ends on a probe.
fn round(case: usize) -> Value {
    contract()["answers"][case]["answer"]["fallback"].clone()
}

/// The `fallback` the apps should read for the contract's `round`, written out
/// from the contract's field list rather than with the reader's code.
fn expected(round: &Value) -> Value {
    let mut expected = json!({
        "requested": round["requested"],
        "answered": round["answered"],
        "sinceMs": round["since_ms"],
        "until": round["until"],
    });
    for (wire, app) in [
        ("until_ms", "untilMs"),
        ("category", "category"),
        ("remaining_replies", "remainingReplies"),
    ] {
        if !round[wire].is_null() {
            expected[app] = round[wire].clone();
        }
    }
    expected
}

/// Both of the contract's rounds reach the apps on details and on the newest
/// page, beside the model, and a head with none carries no `fallback`.
#[tokio::test]
async fn a_fallback_round_reaches_the_apps_beside_the_model() {
    let route = sample_route();
    set_head(&route, "model", model());
    let app = read_only(&route);
    let reply = details(&app).await;
    assert!(reply.get("fallback").is_none(), "{reply}");
    for case in 0..2 {
        set_head(&route, "fallback", round(case));
        let expected = expected(&round(case));
        let reply = details(&app).await;
        assert_eq!(reply["fallback"], expected, "{reply}");
        assert_eq!(reply["model"], model(), "{reply}");
        let newest = page(&app, params()).await;
        assert_eq!(newest["fallback"], expected, "{newest}");
    }
}

/// A member a later contract adds to `fallback` doesn't stop the head from
/// reading, and doesn't reach the apps: they get the members this build knows.
#[tokio::test]
async fn a_round_with_a_member_this_build_does_not_know_still_reads() {
    let route = sample_route();
    let mut later = round(0);
    later["by"] = json!("provider");
    set_head(&route, "fallback", later);
    let reply = details(&read_only(&route)).await;
    assert_eq!(reply["fallback"], expected(&round(0)), "{reply}");
}

/// Every round the contract refuses (an idle round without its deadline, a
/// deadline on another end, an empty or malformed member, the same model
/// twice) costs only the indicator: the chat still reads, with no `fallback`.
#[tokio::test]
async fn a_round_the_contract_refuses_is_left_out_and_the_chat_still_reads() {
    let refusals = contract()["refusals"].as_array().unwrap().clone();
    assert_eq!(refusals.len(), 10);
    for case in refusals {
        let route = sample_route();
        set_head(&route, "model", model());
        set_head(&route, "fallback", case["fallback"].clone());
        let reply = details(&read_only(&route)).await;
        assert!(reply.get("fallback").is_none(), "{}: {reply}", case["name"]);
        assert_eq!(reply["model"], model(), "{}", case["name"]);
        let newest = page(&read_only(&route), params()).await;
        assert!(newest["messages"].is_array(), "{}: {newest}", case["name"]);
    }
}

/// The head's `model` for a round: the plan's model, which the round names as
/// `requested`, in the head's `{provider, model}` shape.
fn plan_model(round: &Value) -> Value {
    let (provider, model) = round["requested"]
        .as_str()
        .unwrap()
        .split_once('/')
        .unwrap();
    json!({"provider": provider, "model": model})
}

#[tokio::test]
async fn the_fallback_round_samples_are_what_the_handlers_answer() {
    let route = sample_route();
    let recorded = super::super::head_fallback_samples::recorded_idle_round();
    set_head(&route, "model", plan_model(&recorded));
    set_head(&route, "sender", grant());
    *route.incarnation.lock().unwrap() = "6a6ce2eb-b065-4df0-806e-44bcf531e128".into();
    let app = sending(&route);
    let mut served =
        super::super::served_samples::Served::new("phone-reader-fallback-round-v2", app.clone());
    let details_request = json!({"method": DETAILS,
        "params": {"session": "alfonso:s1", "harness": "broca"}});
    let page_request = json!({"method": TRANSCRIPT_PAGE, "params": params()});
    let decoded = |reply: &[u8]| super::super::served_samples::decoded(reply)["result"].clone();

    let reply = served.read(1, &details_request).await;
    assert!(decoded(&reply).get("fallback").is_none());
    served.keep("01-details-no-round", &details_request, reply);

    // While a round is in force, the head's `model` is still the plan's: the
    // model the round names as `requested`.
    let rounds = [("idle", recorded.clone(), 2_u64), ("probe", round(1), 5)];
    for (name, round, corr) in rounds {
        set_head(&route, "model", plan_model(&round));
        set_head(&route, "fallback", round.clone());
        let expected = expected(&round);
        let reply = served.read(corr, &details_request).await;
        assert_eq!(decoded(&reply)["fallback"], expected, "{name}");
        served.keep(
            &format!("{corr:02}-details-{name}-round"),
            &details_request,
            reply,
        );
        let reply = served.read(corr + 1, &page_request).await;
        assert_eq!(decoded(&reply)["fallback"], expected, "{name}");
        served.keep(
            &format!("{:02}-newest-page-{name}-round", corr + 1),
            &page_request,
            reply,
        );
        // A watch's first notice for a claim on the newest page carries the
        // session facts, the round with them, at its top level.
        let newest = page(&app, params()).await;
        let watch = json!({"method": crate::app_reader::TRANSCRIPT_WATCH,
            "params": claim(&newest, "m20", "m21")});
        served.send(corr + 2, &watch).await;
        let (_, notice) = served.next(corr + 2, Duration::from_secs(5)).await.unwrap();
        let body = super::super::served_samples::decoded(&notice);
        let body = body.get("result").unwrap_or(&body);
        assert_eq!(body["fallback"], expected, "{name}: {body}");
        served.keep(
            &format!("{:02}-watch-{name}-round", corr + 2),
            &watch,
            notice,
        );
        served.cancel(corr + 2);
    }

    // Once the round has ended, the head names none, and neither do details.
    set_head(&route, "model", plan_model(&recorded));
    clear_head(&route, "fallback");
    let reply = served.read(8, &details_request).await;
    assert!(decoded(&reply).get("fallback").is_none());
    served.keep("08-details-round-ended", &details_request, reply);
    served.check();
}
