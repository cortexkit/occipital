//! Third-Party Harnesses' recorded reply-method samples
//! (`thalamus-reply-method-v1`: runner contract 0.10.38 §9.28, where a runner
//! declaring `reply_method` records with each reply the method its plan
//! named for the person's answer), served by
//! Thalamus for OpenCode 2, Pi and Claude Code and copied byte for byte
//! except its two native exports, which hold the recording machine's
//! temporary folder and which Chat Views never reads. Each file goes through
//! Chat Views' real handlers: a reply's recorded method reaches its row, and
//! live words carry the method of the step that wrote them, seeded from the
//! head when a watch joins a run already going.

use super::ordered_samples::{host_chat, store};
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

const HOSTS: [&str; 3] = ["opencode2", "pi", "claude-code"];

fn sample(name: &str) -> Value {
    sample_in("thalamus-reply-method-v1", name)
}

fn sample_in(set: &str, name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set)
        .join(name);
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

/// The rows of `harness`'s newest page, served from the recorded
/// `role.describe` and `session.read` bodies, as the method each carries.
async fn row_methods(harness: &'static str, describe: &str, read: &str) -> Vec<(String, String)> {
    let (app, route) = host_chat(harness);
    *route.describe.lock().unwrap() = Some(sample(describe));
    store(&route, &sample(read));
    let page = app
        .read(
            crate::app_reader::TRANSCRIPT_PAGE,
            json!({"session": SESSION, "harness": harness, "limit": 50}),
        )
        .await
        .unwrap();
    page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["role"].as_str().unwrap().to_owned(),
                row["replyMethod"].as_str().unwrap_or("-").to_owned(),
            )
        })
        .collect()
}

/// Each stamped reply's method reaches its row, and nothing else carries
/// one: not the person's message, a steer, a tool row or an unstamped
/// reply. The recorded read without the opt-in, and the one a runner that
/// doesn't declare `reply_method` serves, give every row none.
#[tokio::test]
async fn each_recorded_reply_carries_its_own_method() {
    for host in HOSTS {
        let read = sample(&format!("{host}-read-opt-in.json"));
        let recorded: Vec<&str> = read["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["reply_method"].as_str())
            .collect();
        assert!(!recorded.is_empty(), "{host}");
        let rows = row_methods(
            host,
            &format!("{host}-role-describe.json"),
            &format!("{host}-read-opt-in.json"),
        )
        .await;
        let served: Vec<&str> = rows
            .iter()
            .filter(|(_, method)| method != "-")
            .map(|(role, method)| {
                assert_eq!(role, "assistant", "{host}: {rows:?}");
                method.as_str()
            })
            .collect();
        assert_eq!(served, recorded, "{host}: {rows:?}");
        for (describe, read) in [
            (
                format!("{host}-role-describe.json"),
                format!("{host}-read-plain.json"),
            ),
            (
                format!("{host}-role-describe-legacy.json"),
                format!("{host}-read-plain-legacy.json"),
            ),
        ] {
            let rows = row_methods(host, &describe, &read).await;
            assert!(
                rows.iter().all(|(_, method)| method == "-"),
                "{host} {read}: {rows:?}"
            );
        }
    }
}

/// Every notice the watch sent as request `corr` sends, until it has been
/// quiet for a second.
async fn notices(served: &mut Served, corr: u64) -> Vec<Value> {
    let mut bodies = Vec::new();
    while let Some((ty, body)) = served.next(corr, Duration::from_secs(1)).await {
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&body)
        );
        bodies.push(decoded(&body));
    }
    bodies
}

/// Open a display watch on `harness`'s chat after `head` (members the
/// recorded head adds to the route's own), feed it `frames`, and return the
/// live words it sent, each with its method.
async fn live_words(harness: &'static str, head: &Value, frames: &[Value]) -> Vec<String> {
    let (app, route) = host_chat(harness);
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    for member in ["last_run_reply_method", "last_run_rich_ui"] {
        if let Some(value) = head.get(member) {
            route
                .head_extra
                .lock()
                .unwrap()
                .insert(member.into(), value.clone());
        }
    }
    let mut served = Served::new("thalamus-reply-method-v1", app);
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": {"session": SESSION, "harness": harness, "acceptToolFrames": true,
            "acceptMessageFrames": true}});
    served.send(1, &watch).await;
    let mut heard = notices(&mut served, 1).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) >= 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    for frame in frames {
        if frame["event"]["type"] == "run_started" {
            *route.run_state.lock().unwrap() =
                json!({"run_id": frame["event"]["run_id"], "state": "active"});
        }
        route.emit(frame.clone()).await;
        heard.extend(notices(&mut served, 1).await);
    }
    served.cancel(1);
    heard
        .iter()
        .flat_map(|notice| notice["frames"].as_array().cloned().unwrap_or_default())
        .filter(|sequenced| sequenced["frame"]["kind"] == "display")
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            format!(
                "{} {}",
                frame["chunk"].as_str().unwrap(),
                frame["replyMethod"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

fn frames(value: &Value) -> Vec<Value> {
    value.as_array().unwrap().clone()
}

/// A run's words carry its plan's method; a plan applied between two steps
/// changes it for the next step's words, and a clear (`null`) makes it
/// unknown.
#[tokio::test(start_paused = true)]
async fn live_words_carry_the_method_of_their_step() {
    let words = live_words(
        "opencode2",
        &json!({"last_run_state": null}),
        &frames(&sample("opencode2-mid-run-live-apply.json")),
    )
    .await;
    assert_eq!(words, ["next words text"]);
    let words = live_words(
        "claude-code",
        &json!({"last_run_state": null}),
        &frames(&sample("claude-code-mid-run-live.json")),
    )
    .await;
    assert_eq!(
        words,
        ["Under the replacement method. say", "Method now unknown. -"]
    );
}

/// A watch that joins a run already going hears no change from before its
/// cursor, so it takes the method from the head: `text` after an apply that
/// landed before the next step's words, `say` after Claude Code's apply, and
/// none after a clear. Words a reset replays are stamped as of the attach;
/// their stored row keeps its own method.
#[tokio::test(start_paused = true)]
async fn a_watch_joining_mid_run_takes_the_method_from_the_head() {
    for (harness, file, expected) in [
        (
            "opencode2",
            "opencode2-attach-in-gap.json",
            vec!["next words text"],
        ),
        (
            "claude-code",
            "claude-code-mid-run-attach-1.json",
            vec!["Under the replacement method. say"],
        ),
        (
            "claude-code",
            "claude-code-mid-run-attach-2.json",
            vec!["Under the replacement method. -", "Method now unknown. -"],
        ),
    ] {
        let recorded = sample(file);
        let words = live_words(harness, &recorded["head"], &frames(&recorded["frames"])).await;
        assert_eq!(words, expected, "{file}");
    }
    // `thalamus-reply-method-v1.1` re-records Claude Code's attaches with the
    // earlier reply stored as a real intake stores it, so the second attach
    // replays no earlier words: the new step's words carry none.
    for (file, expected) in [
        (
            "claude-code-mid-run-attach-1.json",
            "Under the replacement method. say",
        ),
        ("claude-code-mid-run-attach-2.json", "Method now unknown. -"),
    ] {
        let recorded = sample_in("thalamus-reply-method-v1.1", file);
        let words = live_words(
            "claude-code",
            &recorded["head"],
            &frames(&recorded["frames"]),
        )
        .await;
        assert_eq!(words, [expected], "v1.1 {file}");
    }
    let live = live_words(
        "claude-code",
        &json!({"last_run_state": null}),
        &frames(&sample_in(
            "thalamus-reply-method-v1.1",
            "claude-code-mid-run-live.json",
        )),
    )
    .await;
    assert_eq!(
        live,
        ["Under the replacement method. say", "Method now unknown. -"]
    );
}

/// The recorded heads decode, and name the method in force at their cursor:
/// after an apply before the next step's words, and none after a restart
/// at a clear.
#[test]
fn the_recorded_heads_name_the_method_at_their_cursor() {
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
        method("opencode2-head-gap-after-apply.json").as_deref(),
        Some("text")
    );
    assert_eq!(method("opencode2-head-gap-after-restart-clear.json"), None);
    for host in HOSTS {
        assert_eq!(
            method(&format!("{host}-head.json")).as_deref(),
            Some("text"),
            "{host}"
        );
        assert_eq!(method(&format!("{host}-head-legacy.json")), None, "{host}");
    }
}

/// Third-Party Harnesses' stored server-fallback replies
/// (`thalamus-server-marker-display-v1`, copied byte for byte), on OpenCode 2
/// and Pi, as the sample set `phone-reader-server-fallback-v1` serves them:
/// the two host parts that record the fallback are left out of the row, the
/// model's own thinking and words stay, and the row names both models as
/// `modelFallback`, with no `by` or `cause`, since the runner recorded
/// neither.
#[tokio::test]
async fn a_stored_server_fallback_reads_as_a_fallback_note() {
    let mut served: Option<Served> = None;
    for (at, (harness, read)) in [
        ("opencode2", "opencode-v2-read.json"),
        ("pi", "pi-read.json"),
    ]
    .into_iter()
    .enumerate()
    {
        let entry = sample_in("thalamus-server-marker-display-v1", read);
        let (app, route) = host_chat(harness);
        *route.describe.lock().unwrap() =
            Some(describe_with(&["transcript_reads", "read_display_facts"]));
        *route.entries.lock().unwrap() = vec![entry.clone()];
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new("phone-reader-server-fallback-v1", app)),
        };
        let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
            "params": {"session": SESSION, "harness": harness, "limit": 10}});
        let reply = served.read(at as u64 + 1, &request).await;
        let page = decoded(&reply)["result"].clone();
        served.keep(&format!("{:02}-{harness}-page", at + 1), &request, reply);
        let row = page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["role"] == "assistant")
            .unwrap_or_else(|| panic!("{harness}: {page}"))
            .clone();
        let parts: Vec<(&str, &str)> = row["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| {
                (
                    part["type"].as_str().unwrap(),
                    part["text"].as_str().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(
            parts,
            [
                ("reasoning", "Ordinary thinking."),
                ("text", "Synthetic reply.")
            ],
            "{harness}: {row}"
        );
        assert_eq!(
            row["modelFallback"],
            json!({"requested": entry["model_fallback"]["requested"],
                "answered": entry["model_fallback"]["answered"]}),
            "{harness}: {row}"
        );
    }
    if let Some(served) = served {
        served.check();
    }
}
