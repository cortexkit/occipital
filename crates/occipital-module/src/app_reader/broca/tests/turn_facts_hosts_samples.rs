//! The sample set `phone-reader-turn-facts-hosts-v1`: what each host's real
//! recording gives an app that asks for `turnEnds` and `turnSaid`, beside the
//! same page without the opt-ins. Third-Party Harnesses' reads
//! (`thalamus-reply-method-v1`: OpenCode 2, Pi and Claude Code) attribute every
//! message to a run and record each reply's method. Model Runner's
//! (`broca-run-references-v1.1`, copied byte for byte) attribute runs and
//! record no method, since Model Runner doesn't declare `reply_method` yet.

use super::ordered_samples::{host_chat, store};
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-turn-facts-hosts-v1";

fn sample(set: &str, name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set)
        .join(name);
    let body: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_run_reference_samples_keep_their_checksums() {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-run-references-v1.1");
    let sums = std::fs::read(data.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("f026140f"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The newest page of `harness`'s chat, with both opt-ins and without, kept
/// as `at` and `at + 1`. Returns the answer with the opt-ins.
async fn pages(served: &mut Served, harness: &str, at: u64) -> Value {
    let both = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": harness, "limit": 20,
            "acceptTurnEnds": true, "acceptTurnSaid": true}});
    let reply = served.read(at, &both).await;
    let answer = decoded(&reply)["result"].clone();
    served.keep(&format!("{at:02}-{harness}-both"), &both, reply);
    let plain = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": harness, "limit": 20}});
    let reply = served.read(at + 1, &plain).await;
    let without = decoded(&reply)["result"].clone();
    assert!(without.get("turnEnds").is_none() && without.get("turnSaid").is_none());
    served.keep(&format!("{:02}-{harness}-without", at + 1), &plain, reply);
    answer
}

/// The rows' ids, each with its method or `-`.
fn rows(answer: &Value) -> Vec<String> {
    answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {} {}",
                row["messageId"].as_str().unwrap(),
                row["role"].as_str().unwrap(),
                row["replyMethod"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

#[tokio::test]
async fn each_host_says_which_rows_end_their_turns() {
    let (app, _) = chat_of(Vec::new(), false);
    let mut served = Served::new(SET, app);
    let mut at = 1;
    for harness in ["opencode2", "pi", "claude-code"] {
        let (app, route) = host_chat(harness);
        *route.describe.lock().unwrap() = Some(sample(
            "thalamus-reply-method-v1",
            &format!("{harness}-role-describe.json"),
        ));
        store(
            &route,
            &sample(
                "thalamus-reply-method-v1",
                &format!("{harness}-read-opt-in.json"),
            ),
        );
        served.serve_with(app);
        let answer = pages(&mut served, harness, at).await;
        // The recording marks its runs' last messages on the tool row and on
        // the reply that records no method; only that reply's turn is one
        // whose method is unknown, and it sent no `say` message.
        assert_eq!(
            answer["turnEnds"],
            json!(["reader-tool", "reader-old"]),
            "{harness}: {:?}",
            rows(&answer)
        );
        assert_eq!(
            answer["turnSaid"],
            json!({"reader-old": false}),
            "{harness}"
        );
        assert!(
            rows(&answer).contains(&"reader-say assistant say".to_owned())
                && rows(&answer).contains(&"reader-text assistant text".to_owned()),
            "{harness}: {:?}",
            rows(&answer)
        );
        at += 2;
    }
    let recorded = sample(
        "broca-run-references-v1.1",
        "head-tool.session.read.reply.json",
    );
    let (app, route) = chat_of(recorded["messages"].as_array().unwrap().clone(), false);
    store(&route, &recorded);
    served.serve_with(app);
    let answer = pages(&mut served, "broca", at).await;
    // A tool call and two steps in one run: its last reply ends it, records
    // no method, and its turn sent no `say` message.
    let last = "gb0c60414f970e222.18";
    assert_eq!(answer["turnEnds"], json!([last]), "{:?}", rows(&answer));
    assert_eq!(answer["turnSaid"], json!({ last: false }));
    assert!(rows(&answer).iter().all(|row| row.ends_with(" -")));
    claims(&mut served, &recorded, at + 2).await;
    served.check();
}

/// A claim on Model Runner's chat that asks for both opt-ins, kept from
/// `at`. 09 and 10: the app holds the run's first three messages, then the
/// run's last reply is stored, and the claim that follows sends it among its
/// `newTurns`, naming it in both lists. 11 and 12: the app holds all four, but the
/// run's end wasn't stored yet, so no list names the last reply; once it is,
/// a `matched` claim with no new rows names that held row.
async fn claims(served: &mut Served, recorded: &Value, at: u64) {
    let messages = recorded["messages"].as_array().unwrap().clone();
    let last = "gb0c60414f970e222.18";
    let first = "gb0c60414f970e222.5";
    let page = |extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca", "limit": 20,
            "acceptTurnEnds": true, "acceptTurnSaid": true});
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": params})
    };
    let claim = |version: &Value, since: &str| {
        json!({"claim": {"heldVersion": version, "sinceMessageId": since,
            "heldFloorMessageId": first}})
    };

    // 09 and 10: the last reply arrives after the page the app holds.
    let (app, route) = chat_of(messages.clone(), false);
    store(&route, recorded);
    route.entries.lock().unwrap().truncate(3);
    served.serve_with(app);
    let newest = page(json!({}));
    let reply = served.read(at, &newest).await;
    let held = decoded(&reply)["result"].clone();
    assert_eq!(held["messages"].as_array().unwrap().len(), 3, "{held}");
    assert!(held.get("turnSaid").is_none(), "{held}");
    served.keep(&format!("{at:02}-broca-before-the-end"), &newest, reply);
    route.entries.lock().unwrap().push(messages[3].clone());
    let since = held["messages"][2]["messageId"]
        .as_str()
        .unwrap()
        .to_owned();
    let request = page(claim(&held["version"], &since));
    let reply = served.read(at + 1, &request).await;
    let answer = decoded(&reply)["result"].clone();
    assert_eq!(answer["claim"], "matched", "{answer}");
    let new_turns = json!({"messages": answer["newTurns"]});
    assert_eq!(
        rows(&new_turns),
        [format!("{last} assistant -")],
        "{answer}"
    );
    assert_eq!(answer["turnEnds"], json!([last]), "{answer}");
    assert_eq!(answer["turnSaid"], json!({ last: false }), "{answer}");
    served.keep(
        &format!("{:02}-broca-claim-new-end", at + 1),
        &request,
        reply,
    );

    // 11 and 12: the last reply is held before its run's end is stored.
    let mut open = messages.clone();
    open[3]["run"]["final"] = json!(false);
    let (app, route) = chat_of(open.clone(), false);
    store(&route, recorded);
    *route.entries.lock().unwrap() = open;
    served.serve_with(app);
    let reply = served.read(at + 2, &newest).await;
    let held = decoded(&reply)["result"].clone();
    assert_eq!(held["messages"].as_array().unwrap().len(), 4, "{held}");
    assert!(held.get("turnSaid").is_none(), "{held}");
    assert!(
        held["turnEnds"].as_array().is_none_or(Vec::is_empty),
        "{held}"
    );
    served.keep(
        &format!("{:02}-broca-end-not-stored", at + 2),
        &newest,
        reply,
    );
    route.entries.lock().unwrap()[3] = messages[3].clone();
    let request = page(claim(&held["version"], last));
    let reply = served.read(at + 3, &request).await;
    let answer = decoded(&reply)["result"].clone();
    assert_eq!(answer["claim"], "matched", "{answer}");
    assert!(
        answer["newTurns"].as_array().is_none_or(Vec::is_empty),
        "{answer}"
    );
    assert_eq!(answer["turnEnds"], json!([last]), "{answer}");
    assert_eq!(answer["turnSaid"], json!({ last: false }), "{answer}");
    served.keep(
        &format!("{:02}-broca-claim-end-stored", at + 3),
        &request,
        reply,
    );
}
