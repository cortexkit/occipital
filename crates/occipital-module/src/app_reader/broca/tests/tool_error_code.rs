//! Failed tool results that carry the tool's own error code, as Model Runner
//! records and streams them (`tests/data/broca-tool-error-code-v1/`, copied
//! unchanged from its serving code): one with a code, one without, one whose
//! code was too long to keep, one with the longest code, a cut one, and a call
//! nobody knows the outcome of. The apps show the words, so the code changes
//! nothing for them.

use super::ordered_samples::store;
use super::reply_method_samples::attached;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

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

#[tokio::test(start_paused = true)]
async fn a_calls_end_arrives_live_with_its_error_code_beside_it() {
    let reply: Value = serde_json::from_str(&recorded("session.read.reply.json")).unwrap();
    let (app, route) = chat_of(Vec::new(), false);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "transcript_reads",
        "read_display_facts",
        "live_events",
    ]));
    let mut before = reply["result"].clone();
    before["messages"].as_array_mut().unwrap().truncate(2);
    store(&route, &before);
    *route.run_state.lock().unwrap() =
        json!({"run_id": before["messages"][1]["run"]["run_id"], "state": "active"});
    let mut served = Served::new("unused", app);
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": {"session": SESSION, "harness": "broca", "acceptToolFrames": true}});
    served.send(1, &watch).await;
    attached(&route, 1).await;
    // The recording holds only the calls' ends, so each is started here first.
    let ends = recorded("session.subscribe.tool_results.jsonl");
    let ends: Vec<Value> = ends
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let starts = ends.iter().map(|end| {
        let (call, seq) = (&end["event"], end["seq"].as_u64().unwrap());
        json!({"kind": "control", "seq": seq - ends.len() as u64,
            "event": {"type": "tool_started", "mid": call["mid"], "name": "work",
                "tool_call_id": call["tool_call_id"], "call_key": call["call_key"],
                "started_at": 1_000}})
    });
    for start in starts {
        route.emit(start).await;
    }
    while served.next(1, Duration::from_secs(1)).await.is_some() {}
    let mut ended = Vec::new();
    for end in &ends {
        route.emit(end.clone()).await;
        while let Some((ty, body)) = served.next(1, Duration::from_secs(1)).await {
            assert_eq!(ty, FrameType::StreamData);
            ended.push(decoded(&body).to_string());
        }
    }
    served.cancel(1);
    for call in CALLS {
        let told = ended.iter().filter(|frame| frame.contains(call)).count();
        assert_eq!(told, 1, "{call}: {ended:?}");
    }
}
