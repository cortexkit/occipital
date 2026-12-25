//! Failed tool results that carry the tool's own error code, as Model Runner
//! records and streams them (`tests/data/broca-tool-error-code-v1/`, copied
//! unchanged from its serving code): one with a code, one without, one whose
//! code was too long to keep, one with the longest code, a cut one, and a call
//! nobody knows the outcome of. The apps show the words, so the code changes
//! nothing for them.

use super::host_chat::store;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const CALLS: [&str; 6] = ["c-coded", "c-plain", "c-longc", "c-max", "c-cut", "c-unkn"];

fn recorded(name: &str) -> String {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-tool-error-code-v1");
    std::fs::read_to_string(data.join(name)).unwrap()
}

#[tokio::test]
async fn a_failed_call_reads_the_same_with_and_without_its_error_code() {
    let reply: Value = serde_json::from_str(&recorded("session.read.reply.json")).unwrap();
    let (app, route) = chat_of(Vec::new(), false);
    store(&route, &reply["result"]);
    let mut served = Served::new("unused", app);
    let exact = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "messageOrdinal": 2}});
    let page = decoded(&served.read(1, &exact).await);
    let calls: Vec<&Value> = page["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().unwrap())
        .collect();
    let named: Vec<&str> = calls
        .iter()
        .map(|call| call["callId"].as_str().unwrap())
        .collect();
    assert_eq!(named, CALLS, "{page}");
    for call in &calls {
        assert_eq!(call["isError"], true, "{call}");
        assert!(!call.to_string().contains("remote_script_failure_zz"));
    }
    for same in 1..4 {
        assert_eq!(calls[0]["content"], calls[same]["content"]);
    }
}

#[test]
fn a_calls_end_arrives_live_with_its_error_code_beside_it() {
    // The recording holds only the calls' ends, so each is started here first.
    let ends = recorded("session.subscribe.tool_results.jsonl");
    let ends: Vec<Value> = ends
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let starts = ends.iter().enumerate().flat_map(|(order, end)| {
        let mut call = end["event"].clone();
        call["name"] = json!("work");
        let mut announced = call.clone();
        announced["type"] = json!("block_started");
        announced["kind"] = json!("tool_call");
        announced["order"] = json!(order);
        call["type"] = json!("tool_started");
        call["order"] = json!(order);
        [
            json!({"kind": "display", "event": announced}),
            json!({"kind": "control", "event": call}),
        ]
    });
    let frames: Vec<Value> = starts.chain(ends.iter().cloned()).collect();
    stays_open("the calls", &frames);
    let shown = drawn(&played(&mut Live::default(), &frames));
    let states: Vec<&str> = shown
        .iter()
        .map(|line| line.rsplit(' ').next().unwrap())
        .collect();
    assert_eq!(
        states,
        [
            "failed",
            "failed",
            "failed",
            "failed",
            "failed",
            "unanswered"
        ],
        "{shown:?}"
    );
}
