//! Model Runner's recorded reply methods (`tests/data/broca-reply-method-v1/`,
//! copied byte for byte; runner contract 0.10.38 §9.28, where a runner
//! declaring `reply_method` records with each reply the method its plan named
//! for the person's answer). A chat starts under `say`; the owner switches to
//! `text` mid-run and then drops the method. Through Chat Views' real
//! handlers, each stored reply carries its own method and live words carry
//! the method of the step that wrote them. The replies are the sample set
//! `phone-reader-reply-method-broca-v1`.

use super::host_chat::store;
use super::say_samples::{chat_of, SESSION};
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-reply-method-broca-v1";

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-reply-method-v1")
}

fn sample(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_reply_method_recordings_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("ff198bb1"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The recorded heads decode and name the method in force: `say` while the
/// replacement waits, `text` once it applied, and none once it was dropped.
#[test]
fn the_recorded_heads_name_the_method_in_force() {
    use cortexkit_role_llm_runner::read::HeadMeta;
    let method = |file: &str| {
        let head: HeadMeta = serde_json::from_value(sample(file)).unwrap();
        head.last_run_reply_method.map(|method| {
            serde_json::to_value(method)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
    };
    assert_eq!(
        method("session.head.say.reply.json").as_deref(),
        Some("say")
    );
    assert_eq!(
        method("session.head.text.reply.json").as_deref(),
        Some("text")
    );
    assert_eq!(method("session.head.cleared.reply.json"), None);
}

/// Each assistant row's method, or `-`, by role.
fn methods(answer: &Value) -> Vec<String> {
    answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {}",
                row["role"].as_str().unwrap(),
                row["replyMethod"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn model_runner_reply_methods_read_and_stream_as_recorded() {
    let read = sample("session.read.opt-in.reply.json");
    let (app, route) = chat_of(read["messages"].as_array().unwrap().clone(), false);
    *route.describe.lock().unwrap() = Some(sample("role.describe.reply.json"));
    store(&route, &read);
    let mut served = Served::new(SET, app);

    // 01: the newest page asking for both turn facts. The run's three replies
    // carry `say`, `text` and none, and the person's and tool rows none.
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20,
            "acceptTurnEnds": true, "acceptTurnSaid": true}});
    let reply = served.read(1, &page).await;
    let answer = decoded(&reply)["result"].clone();
    let assistant: Vec<String> = methods(&answer)
        .into_iter()
        .filter(|row| row.starts_with("assistant"))
        .collect();
    assert_eq!(
        assistant,
        ["assistant say", "assistant text", "assistant -"],
        "{answer}"
    );
    assert!(
        methods(&answer)
            .iter()
            .filter(|row| !row.starts_with("assistant"))
            .all(|row| row.ends_with(" -")),
        "{answer}"
    );
    served.keep("01-newest-page", &page, reply);

    served.check();

    // Live: the run starts under `say`; the owner's plan switches it to `text`
    // between steps and then drops it, and each step's words carry the method
    // in force when they began.
    let frames =
        std::fs::read_to_string(data().join("session.subscribe.live.frames.jsonl")).unwrap();
    let frames: Vec<Value> = frames
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let mut methods: Vec<Value> = played(&mut Live::default(), &frames)
        .iter()
        .filter(|entry| entry["kind"] == "passage")
        .map(|entry| entry["content"]["step"]["replyMethod"].clone())
        .collect();
    methods.dedup();
    assert_eq!(methods, [json!("text"), Value::Null]);
}
