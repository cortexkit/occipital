//! Which of each host's replies speak to the person, from its real recordings.
//! Third-Party Harnesses' reads (`thalamus-reply-method-v1`: OpenCode 2, Pi and
//! Claude Code) attribute every message to a run and record each reply's
//! method. Model Runner's (`broca-run-references-v1.1`, copied byte for byte)
//! attribute runs and record no method. Where the agent has `say`, the last reply
//! of a turn without a `say` message speaks to the person there.

use super::host_chat::{host_chat, store};
use super::say_samples::{chat_of, SESSION};
use super::*;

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

/// The passages of `harness`'s chat, each as its message and whether it speaks
/// to the person.
async fn passages(app: &Arc<AppReader>, harness: &str) -> Vec<(String, bool)> {
    let ask = json!({"session": SESSION, "harness": harness});
    let answer = super::super::super::chat_list::read(app, &ask).await;
    let answer = json!(answer.unwrap());
    let entries = answer["entries"].as_array().unwrap().iter();
    let mut entries: Vec<&Value> = entries.filter(|e| e["kind"] == "passage").collect();
    entries.sort_by_key(|entry| entry["place"].as_str().unwrap().to_owned());
    let of = |entry: &&Value| {
        let message = entry["message"].as_str().unwrap().to_owned();
        (message, entry["content"]["final"] == true)
    };
    entries.iter().map(of).collect()
}

/// A reply written to the person speaks to them; one written beside `say` does
/// not; and one without a method does when it ends a turn without a `say`.
#[tokio::test]
async fn each_host_says_which_replies_speak_to_the_person() {
    for harness in ["opencode2", "pi", "claude-code"] {
        let (app, route) = host_chat(harness);
        let sample = |name: &str| {
            sample(
                "thalamus-reply-method-v1",
                &format!("{harness}-{name}.json"),
            )
        };
        *route.describe.lock().unwrap() = Some(sample("role-describe"));
        store(&route, &sample("read-opt-in"));
        let passages = passages(&app, harness).await;
        let of = |message: &str| {
            let mut of = passages.iter().filter(|(name, _)| name == message);
            of.next().map(|(_, speaks)| *speaks)
        };
        assert_eq!(of("reader-say"), Some(false), "{harness}: {passages:?}");
        assert_eq!(of("reader-text"), Some(true), "{harness}: {passages:?}");
        assert_eq!(of("reader-old"), Some(true), "{harness}: {passages:?}");
    }

    // A tool call and two steps in one run. While the run's end isn't stored,
    // nothing says that its last reply is the one.
    let recorded = sample(
        "broca-run-references-v1.1",
        "head-tool.session.read.reply.json",
    );
    let ended = recorded["messages"].as_array().unwrap().clone();
    let mut open = ended.clone();
    open[3]["run"]["final"] = json!(false);
    for (messages, speaks) in [(open, false), (ended, true)] {
        let (app, route) = chat_of(messages.clone(), true);
        store(&route, &recorded);
        *route.entries.lock().unwrap() = messages;
        let passages = passages(&app, "broca").await;
        let last = ("gb0c60414f970e222.18".to_owned(), speaks);
        assert_eq!(passages.last(), Some(&last), "{passages:?}");
    }
}
