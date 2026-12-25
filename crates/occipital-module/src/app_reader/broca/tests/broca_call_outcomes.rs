//! Model Runner's recorded `call_outcomes` (`tests/data/broca-call-outcomes-v1.1/`,
//! copied byte for byte; runner contract 0.10.52 §4.7.2): a call carries its
//! end, outcome and output size as soon as it ends, while slower calls of its
//! step still run and no result is stored. Through Chat Views' real handlers,
//! a watched chat and a page opened between two ends both show the ended call
//! as ended, and the results stored later change no call that ended before.

use super::ordered_samples::store;
use super::reply_method_samples::attached;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

fn data(case: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-call-outcomes-v1.1")
        .join(case)
}

fn reply(case: &str, name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(data(case).join(name)).unwrap()).unwrap();
    body["result"].clone()
}

#[test]
fn the_call_outcome_recordings_keep_their_checksums() {
    for (case, sums_of) in [
        (
            "finished",
            "0550656d895837bd98818d05d7f5ab1b85b66f9678c74dc78783fc794f3e501b",
        ),
        (
            "stopped",
            "d405d229ce4048bee9736fdc50e51463799528712b5af66853732149750d711d",
        ),
    ] {
        let sums = std::fs::read(data(case).join("SHA256SUMS")).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&sums)), sums_of, "{case}");
        for line in String::from_utf8(sums).unwrap().lines() {
            let (expected, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(data(case).join(name)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        }
    }
}

/// Serve the chat as Model Runner recorded it at `moment`.
fn at(route: &FakeRoute, case: &str, moment: &str) {
    store(
        route,
        &reply(case, &format!("session.read.{moment}.reply.json")),
    );
    let head = reply(case, &format!("session.head.{moment}.reply.json"));
    route
        .updated_at
        .store(head["updated_at"].as_u64().unwrap(), Ordering::Relaxed);
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
}

/// The step's parts, from the rows of a page or a watch's notice.
fn step(body: &[u8]) -> Option<Vec<Value>> {
    let body = decoded(body);
    let result = body.get("result").cloned().unwrap_or(body);
    result["messages"]
        .as_array()
        .or_else(|| result["newTurns"].as_array())
        .or_else(|| result["resync"]["messages"].as_array())?
        .iter()
        .find(|row| row["role"] == "assistant" && row["parts"][1]["tool"] == "bash")
        .map(|row| row["parts"].as_array().unwrap().clone())
}

/// What a card says of each call, as `tool finished outcome`.
fn calls(parts: &[Value]) -> Vec<String> {
    parts
        .iter()
        .filter(|part| part["type"] == "tool")
        .map(|part| {
            let ended = if part["finishedAtMs"].is_u64() {
                assert!(part["outputBytes"].is_u64(), "{part}");
                "ended"
            } else {
                assert!(part.get("outputBytes").is_none(), "{part}");
                "running"
            };
            let outcome = match (&part["unanswered"], &part["isError"]) {
                (Value::String(why), _) => why.clone(),
                (_, Value::Bool(true)) => "failed".into(),
                _ => "-".into(),
            };
            format!("{} {ended} {outcome}", part["tool"].as_str().unwrap())
        })
        .collect()
}

/// Follow the recorded turn `case` in a watched chat, moving the store to each
/// moment just before the event that ends it, and read the page anew at each.
/// Answers the step's calls at each moment, from the page.
async fn follow(case: &str, moments: &[(&str, &str)]) -> Vec<Vec<String>> {
    let (app, route) = chat_of(Vec::new(), false);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "transcript_reads",
        "read_display_facts",
        "live_events",
        "call_outcomes",
    ]));
    at(&route, case, moments[0].1);
    let mut served = Served::new("unused", app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20, "acceptHeldCopy": true}});
    let first = served.read(1, &page).await;
    let mut seen = vec![calls(&step(&first).unwrap())];
    let mut held = step(&first).unwrap();
    let opened = decoded(&first)["result"].clone();
    let rows = opened["messages"].as_array().unwrap();
    let mut watch = page.clone();
    watch["method"] = json!(super::super::super::TRANSCRIPT_WATCH);
    watch["params"]["claim"] = json!({"heldVersion": opened["version"],
        "heldFloorMessageId": rows[0]["messageId"],
        "sinceMessageId": rows.last().unwrap()["messageId"], "heldCopy": opened["heldCopy"]});
    served.send(2, &watch).await;
    attached(&route, 1).await;
    let quiet = occipital_app_reader::transcript_watch::TRANSCRIPT_SWEEP + Duration::from_secs(1);
    let _ = served.drain(quiet).await;

    let mut rest = moments[1..].iter().peekable();
    let frames =
        std::fs::read_to_string(data(case).join("session.subscribe.frames.jsonl")).unwrap();
    for line in frames.lines() {
        let frame: Value = serde_json::from_str(line).unwrap();
        let event = &frame["event"];
        let name = format!(
            "{} {}",
            event["type"].as_str().unwrap_or_default(),
            event["tool_call_id"].as_str().unwrap_or_default()
        );
        let reached = rest.next_if(|(ends, _)| name.trim() == *ends);
        if let Some((_, moment)) = reached {
            at(&route, case, moment);
        }
        route.emit(frame).await;
        let Some((_, moment)) = reached else { continue };
        // The open watch and a page read anew show the same calls.
        let mut told = None;
        for (_, ty, body) in served.drain(quiet).await {
            assert_eq!(ty, FrameType::StreamData);
            told = step(&body).or(told);
        }
        let now = step(&served.read(3, &page).await).unwrap();
        if now != held {
            assert_eq!(told.as_ref(), Some(&now), "{case} {moment}");
        }
        // A call that ended already is unchanged, by its place too, and every
        // other keeps its identity.
        for (before, after) in held.iter().zip(&now) {
            if before["finishedAtMs"].is_u64() {
                assert_eq!(before, after, "{case} {moment}");
            }
            for fact in ["callId", "callKey", "startedAtMs"] {
                assert_eq!(before.get(fact), after.get(fact), "{case} {moment} {fact}");
            }
        }
        assert_eq!(held.len(), now.len(), "{case} {moment}");
        seen.push(calls(&now));
        held = now;
    }
    assert!(rest.next().is_none(), "{case}: a moment never came");

    // A runner that restarted reads the same.
    at(&route, case, "after_restart");
    assert_eq!(step(&served.read(4, &page).await).unwrap(), held);
    served.cancel(2);
    seen
}

#[tokio::test(start_paused = true)]
async fn a_call_that_ended_reads_as_ended_while_others_run() {
    let seen = follow(
        "finished",
        &[
            ("", "1-all-running"),
            ("tool_finished example-read", "2-read-finished"),
            ("tool_finished example-say", "3-say-failed"),
            ("tool_finished example-tests", "4-bash-finished"),
            ("run_finished", "5-turn-ended"),
        ],
    )
    .await;
    assert_eq!(
        seen,
        [
            ["bash running -", "read running -", "say running -"],
            ["bash running -", "read ended -", "say running -"],
            ["bash running -", "read ended -", "say ended failed"],
            ["bash ended -", "read ended -", "say ended failed"],
            ["bash ended -", "read ended -", "say ended failed"],
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn stopping_a_turn_ends_only_the_calls_still_running() {
    let seen = follow(
        "stopped",
        &[("", "1-read-finished"), ("run_finished", "2-turn-stopped")],
    )
    .await;
    assert_eq!(
        seen,
        [
            ["bash running -", "read ended -", "say running -"],
            [
                "bash ended cancelled",
                "read ended -",
                "say ended cancelled"
            ],
        ]
    );
}
