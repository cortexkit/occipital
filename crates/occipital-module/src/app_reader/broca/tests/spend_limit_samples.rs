//! A run paused at a spend limit (runner contract 0.10.22), as Model Runner
//! recorded its head, copied unchanged with its README into
//! `tests/data/broca-spend-limit-writer-v1/`: paused with the person's
//! approval card open, the same pause with no card, and the run after it
//! resumed and finished, whose head no longer names the limit.
//!
//! Each head goes through the module's handlers. The limit reaches the apps as
//! `lastRun.spendLimit` beside `state: "paused"` and `reason: "spend_limit"`,
//! so an app can say which limit paused the run and when it resets. Each
//! `lastRun` is a file of [`SET`].

use super::*;
use std::path::{Path, PathBuf};

const SET: &str = "phone-reader-spend-limit-v1";

/// `value` as file `name` of [`SET`]: written there when
/// `OCCIPITAL_WRITE_SAMPLES` names a folder, else compared with the published
/// file.
fn sample(name: &str, value: &Value) {
    if let Some(folder) = std::env::var_os("OCCIPITAL_WRITE_SAMPLES") {
        let folder = PathBuf::from(folder).join(SET);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        return;
    }
    let published = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors")
        .join(SET)
        .join(name);
    let published: Value = serde_json::from_slice(&std::fs::read(published).unwrap()).unwrap();
    assert_eq!(value, &published, "{name}");
}

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-spend-limit-writer-v1")
}

fn head(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap()
}

/// The app's `lastRun` for a head whose last run and spend limit are `head`'s.
async fn last_run(head: &Value) -> Value {
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    if let Some(limit) = head.get("last_run_spend_limit") {
        route
            .head_extra
            .lock()
            .unwrap()
            .insert("last_run_spend_limit".into(), limit.clone());
    }
    let app = super::session_facts::read_only(&route);
    super::session_facts::details(&app).await["lastRun"].clone()
}

#[tokio::test]
async fn recorded_reservation_preserves_the_pause_and_total() {
    let input: Value = serde_json::from_str(include_str!(
        "../../../../tests/data/broca-held-amount-v1/reserved.head.json"
    ))
    .unwrap();
    assert!(super::super::head_meta(&input)
        .unwrap()
        .last_run_spend_limit
        .is_some());
    let run = last_run(&input).await;
    assert_eq!(run["state"], "paused");
    let limit = &run["spendLimit"];
    assert_eq!(limit["spentNanos"], 3_160_344_000_u64);
    assert_eq!(limit["heldNanos"], 2_993_944_000_u64);
}

#[test]
fn the_spend_limit_recording_keeps_its_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("6ba7ebde"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[tokio::test]
async fn a_run_paused_at_a_spend_limit_names_the_limit_to_the_apps() {
    for (name, file, card) in [
        (
            "with-card.head.json",
            "01-last-run-paused-card-open.json",
            Some("example-card"),
        ),
        ("refused.head.json", "02-last-run-paused-no-card.json", None),
    ] {
        let recorded = head(name);
        // The whole recorded head decodes as the module reads every head.
        let meta = super::super::head_meta(&recorded).unwrap();
        assert!(meta.last_run_spend_limit.is_some(), "{name}");
        let last_run = last_run(&recorded).await;
        assert_eq!(last_run["state"], "paused", "{name}");
        assert_eq!(last_run["reason"], "spend_limit", "{name}");
        let limit = &last_run["spendLimit"];
        let recorded_limit = &recorded["last_run_spend_limit"]["limit"];
        assert_eq!(limit["scope"], "project");
        assert_eq!(limit["id"], "example-project");
        assert_eq!(limit["period"], "day");
        assert_eq!(limit["limitNanos"], recorded_limit["limit_nanos"]);
        assert_eq!(limit["spentNanos"], recorded_limit["spent_nanos"]);
        assert_eq!(limit["resetsAtMs"], recorded_limit["resets_at_ms"]);
        assert_eq!(limit["cardId"].as_str(), card, "{name}");
        sample(file, &json!({"lastRun": last_run}));
    }
    // Once the run resumes and ends, its head names no limit.
    let recorded = head("resumed.head.json");
    assert!(super::super::head_meta(&recorded).is_ok());
    let last_run = last_run(&recorded).await;
    assert_eq!(last_run["state"], "completed");
    assert!(last_run.get("spendLimit").is_none(), "{last_run}");
    sample(
        "03-last-run-resumed-and-finished.json",
        &json!({"lastRun": last_run}),
    );
}

#[tokio::test]
async fn money_set_aside_is_part_of_the_total_not_an_extra_charge() {
    for held in [None, Some(0), Some(2_990_000_000_u64)] {
        let mut recorded = head("refused.head.json");
        let limit = &mut recorded["last_run_spend_limit"]["limit"];
        limit["spent_nanos"] = json!(3_160_000_000_u64);
        limit["later_member"] = json!(1);
        if let Some(amount) = held {
            limit["held_nanos"] = json!(amount);
        }
        let run = last_run(&recorded).await;
        let shown = &run["spendLimit"];
        assert_eq!(shown["spentNanos"], 3_160_000_000_u64);
        assert_eq!(shown.get("heldNanos"), held.map(Value::from).as_ref());
    }
}

/// Why the limit refused reaches the apps as the Spending Tracker wrote it, also
/// a reason that this build doesn't know.
#[tokio::test]
async fn a_spend_limit_says_why_it_refused() {
    for reason in ["totals_unsynced", "a_later_reason"] {
        let mut recorded = head("refused.head.json");
        recorded["last_run_spend_limit"]["limit"]["reason"] = json!(reason);
        let last_run = last_run(&recorded).await;
        assert_eq!(last_run["spendLimit"]["reason"], reason, "{last_run}");
    }
    let last_run = last_run(&head("refused.head.json")).await;
    assert!(last_run["spendLimit"].get("reason").is_none(), "{last_run}");
}

/// A spend limit naming a scope or period the apps aren't told of, as a later
/// budget contract may add, costs only itself: the head still reads, and the
/// pause shows without its limit.
#[tokio::test]
async fn a_spend_limit_this_build_cant_read_leaves_a_plain_pause() {
    for (member, later) in [("scope", "workspace"), ("period", "week")] {
        let mut recorded = head("with-card.head.json");
        recorded["last_run_spend_limit"]["limit"][member] = json!(later);
        let meta = super::super::head_meta(&recorded).unwrap();
        assert!(meta.last_run_spend_limit.is_none(), "{member}");
        assert_eq!(
            meta.last_run_state.unwrap().reason.as_deref(),
            Some("spend_limit")
        );
        let route = FakeRoute::new();
        *route.run_state.lock().unwrap() = recorded["last_run_state"].clone();
        route.head_extra.lock().unwrap().insert(
            "last_run_spend_limit".into(),
            recorded["last_run_spend_limit"].clone(),
        );
        let app = super::session_facts::read_only(&route);
        let details = super::session_facts::details(&app).await;
        assert_eq!(details["lastRun"]["reason"], "spend_limit");
        assert!(details["lastRun"].get("spendLimit").is_none(), "{details}");
    }
}

/// Thalamus's paused head (`tests/data/thalamus-spend-pause-readers-v1/`,
/// copied unchanged; Thalamus checked it against its card's own build): an
/// overall monthly limit, which covers no one agent or project, so it has no
/// `id`.
#[tokio::test]
async fn thalamus_names_an_overall_spend_limit_to_the_apps() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-spend-pause-readers-v1");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("337c1cb2"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let recorded: Value =
        serde_json::from_slice(&std::fs::read(root.join("session-head.json")).unwrap()).unwrap();
    assert!(super::super::head_meta(&recorded).is_ok());
    assert_eq!(
        last_run(&recorded).await,
        json!({"awaits": {"party": "runner", "reason": "spend_limit", "sinceMs": 1_000_000},
            "reason": "spend_limit", "runId": "run_000000000000000000000001",
            "spendLimit": {"cardId": "card-a", "limitNanos": 80_000, "period": "month",
                "resetsAtMs": 2_000_000, "scope": "overall", "spentNanos": 80_000},
            "state": "paused"})
    );
}

/// The person answered a spending card with "Don't allow": the turn ended, and its head says which limit asked, that it was a
/// no, and whether anything had run. The app gets all three. A limit that can't
/// be read costs only itself.
#[tokio::test]
async fn a_turn_that_ended_with_a_no_says_so() {
    let file = cortexkit_role_llm_runner::vectors::file("head-last-run-error.json").unwrap();
    let recorded: Value = serde_json::from_str(file).unwrap();
    for (case, name) in [
        ("a person's no before anything ran", "declined-first"),
        ("a person's no in the middle of a turn", "declined-later"),
    ] {
        let answers = recorded["answers"].as_array().unwrap();
        let named = answers.iter().find(|answer| answer["name"] == case);
        let mut head = named.unwrap()["answer"].clone();
        let last_run = ended_run(&head).await;
        let error = &last_run["error"];
        assert_eq!(error["providerCode"], "spend_limit_reached");
        assert_eq!(error["detail"]["limit"]["reason"], "declined");
        assert_eq!(error["detail"]["limit"]["limitNanos"], 200_000_000);
        let nothing_ran = (name == "declined-first").then_some(json!(true));
        assert_eq!(error.get("nothingRan"), nothing_ran.as_ref(), "{case}");
        super::chat_list_samples::keep_in("chat-list-declined-v1", name, &last_run);

        head["last_run_error"]["spend_limit"]["limit"]["limit_nanos"] = json!("a lot");
        let error = ended_run(&head).await["error"].clone();
        assert_eq!(error["providerCode"], "spend_limit_reached", "{case}");
        assert_eq!(error.get("detail"), None, "{case}");
        assert_eq!(error.get("nothingRan"), nothing_ran.as_ref(), "{case}");
    }
}

/// Model Runner's own answers for a message that ended because of its cost, and
/// for one that a hook refused (`tests/data/broca-declined-v1/`, with its
/// README). Only the limit's reason tells a person's no from a full limit.
#[tokio::test]
async fn model_runner_says_whether_the_person_said_no() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-declined-v1");
    let sums = std::fs::read_to_string(folder.join("SHA256SUMS")).unwrap();
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(folder.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let read = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(folder.join(name)).unwrap()).unwrap()
    };
    for (case, reason, nothing_ran) in [
        ("declined-before-the-first-request", Some("declined"), true),
        ("declined-after-a-step", Some("declined"), false),
        ("declined-after-a-full-account", Some("declined"), false),
        (
            "ended-at-the-limit-before-the-first-request",
            Some("limit_reached"),
            true,
        ),
        (
            "ended-at-the-limit-after-a-step",
            Some("limit_reached"),
            false,
        ),
        ("refused-by-a-hook", None, true),
    ] {
        let mut read_as = Vec::new();
        for form in ["open", "reopened"] {
            let name = format!("{case}.{form}.head.json");
            if !folder.join(&name).exists() {
                continue;
            }
            let run = ended_run(&read(&name)).await;
            let error = &run["error"];
            let code = match reason {
                Some(_) => "spend_limit_reached",
                None => "pre_user_unavailable",
            };
            assert_eq!(error["providerCode"], code, "{name}");
            let limit = error.get("detail").map(|detail| &detail["limit"]);
            assert_eq!(
                limit.and_then(|limit| limit["reason"].as_str()),
                reason,
                "{name}"
            );
            let says = nothing_ran.then_some(json!(true));
            assert_eq!(error.get("nothingRan"), says.as_ref(), "{name}");
            read_as.push(run);
        }
        assert!(!read_as.is_empty(), "{case}");
        assert!(read_as.windows(2).all(|pair| pair[0] == pair[1]), "{case}");
    }
}

/// The app's `lastRun` for a head whose last run ended in an error.
async fn ended_run(head: &Value) -> Value {
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    route
        .head_extra
        .lock()
        .unwrap()
        .insert("last_run_error".into(), head["last_run_error"].clone());
    let app = super::session_facts::read_only(&route);
    super::session_facts::details(&app).await["lastRun"].clone()
}
