//! Model Runner's stored steer on a real head
//! (`tests/data/broca-steer-stored-v1.2/`, copied unchanged): Agent
//! Coordination owns the head and starts a turn whose tool call is held; Chat
//! Views, a sender the plan names, steers a message with `client_message_id`
//! `client-steer-1` into that turn, which answers it, and queues one with
//! `client-queue-1`, which starts its own turn. The runner keeps each id on its
//! stored user row, in the read's display facts and in display history. Chat
//! Views serves the newest page, full and Simple, through its real handlers;
//! the replies are the sample set `phone-reader-steer-stored-v1`.

use super::ordered_samples::store;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-steer-stored-v1";

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-steer-stored-v1.2")
}

fn recorded(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_steer_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("28673e5b4be9abb6"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 13);
}

/// The person's own rows on a served page (user rows no module sent), as
/// `(ordinal, clientMessageId, text)`.
fn people(reply: &[u8]) -> Vec<(u64, Value, Value)> {
    decoded(reply)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "user" && row.get("sentBy").is_none())
        .map(|row| {
            (
                row["ordinal"].as_u64().unwrap(),
                row["clientMessageId"].clone(),
                row["text"].clone(),
            )
        })
        .collect()
}

/// The steered message and the queued one each reach the apps as the
/// person's row carrying its `clientMessageId`, at its stored ordinal, on the
/// full page and on the Simple one. The turn's first message, which Agent
/// Coordination sent, is a module's message, not the person's.
#[tokio::test]
async fn a_stored_steer_carries_its_client_message_id() {
    let read = recorded("04.session.read.reply.json");
    let (app, route) = chat_of(read["messages"].as_array().unwrap().clone(), false);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
        "history_display",
    ]));
    store(&route, &read);
    route
        .history_replies
        .lock()
        .unwrap()
        .insert(1, Ok(recorded("05.session.history.display.reply.json")));
    let mut served = Served::new(SET, app);
    let opt_ins = |view: Option<&str>| {
        let mut params = json!({"session": SESSION, "harness": "broca", "limit": 20,
            "acceptTurnEnds": true, "acceptTurnSaid": true});
        if let Some(view) = view {
            params["view"] = json!(view);
        }
        json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": params})
    };
    for (at, label, view) in [(1, "page", None), (2, "page-simple", Some("simple"))] {
        let request = opt_ins(view);
        let reply = served.read(at, &request).await;
        let people = people(&reply);
        assert_eq!(
            people
                .iter()
                .map(|(ordinal, id, _)| (*ordinal, id.clone()))
                .collect::<Vec<_>>(),
            [(5, json!("client-steer-1")), (7, json!("client-queue-1"))],
            "{label}: {people:?}"
        );
        served.keep(&format!("{at:02}-{label}"), &request, reply);
    }
    served.check();
}
