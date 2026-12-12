//! Model Runner's persistent reasoning runs (runner contract 0.10.23),
//! recorded through its real producer and copied unchanged into
//! `tests/data/broca-persistent-reasoning-v1.2/`. On an API key, a run whose
//! reasoning deadline passed ends `error` with `reasoning_deadline`, keeping
//! its partial reply, and its timing items are stored as provider items. On a
//! ChatGPT sign-in, the runner's own `clock.curr_time` and `clock.sleep` calls
//! are ordinary transcript calls, though the agent's tool list doesn't name them,
//! run in the order the model asked for them; the recording also holds that
//! run caught while `clock.sleep` runs (`chatgpt_sleeping`).
//!
//! [`the_persistent_reasoning_samples_are_what_the_reader_serves`] records what
//! the apps receive for both runs as the sample set [`SET`].

use super::claude_code_samples::fixed_clock;
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-persistent-reasoning-v1";

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-persistent-reasoning-v1.2")
}

fn result(name: &str) -> Value {
    let body: Value = serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

fn frames(name: &str) -> Vec<Value> {
    std::fs::read_to_string(data().join(name))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn the_persistent_reasoning_recording_keeps_its_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("bb7cf37b"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The app rows for a run's stored messages, as a page shows them (`full`
/// false) and as an exact read does: every message reads, no part is
/// unreadable, and no part carries the provider's own items as text.
fn rows(run: &str, full: bool) -> Vec<Value> {
    let read = result(&format!("{run}.session_read.json"));
    let source = BrocaSource::new(resolved(), FakeRoute::new());
    let rows = source
        .rows(read["messages"].as_array().unwrap(), full, &[])
        .unwrap();
    let rows: Vec<Value> = rows
        .iter()
        .map(|row| serde_json::to_value(&row.display).unwrap())
        .collect();
    for row in &rows {
        assert_ne!(row["type"], "unreadable", "{run}: {row}");
        assert!(!row.to_string().contains("provider_format"), "{run}: {row}");
        for part in row["parts"].as_array().into_iter().flatten() {
            assert_ne!(part["type"], "unreadable", "{run}: {row}");
        }
    }
    rows
}

/// The tools the reply rows call, in order. A tool row's own result part
/// names no tool.
fn tool_names(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .filter(|row| row["role"] == "assistant")
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .map(|part| part["tool"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn persistent_runs_read_with_their_calls_and_no_unreadable_part() {
    // The timing items (provider items) are stored but not drawn, so the call
    // after them keeps its stored position, and the partial reply reads.
    for full in [false, true] {
        let api = rows("api_deadline", full);
        assert_eq!(tool_names(&api), ["work"]);
        assert_eq!(api[1]["parts"].as_array().unwrap().len(), 1, "{}", api[1]);
        assert_eq!(api[1]["parts"][0]["partIndex"], 3, "{}", api[1]);
        assert_eq!(api.last().unwrap()["text"], "Partial findings so far");
        let chatgpt = rows("chatgpt", full);
        assert_eq!(tool_names(&chatgpt), ["clock.curr_time", "clock.sleep"]);
    }
}

/// The deadline reaches the apps as a provider code the contract names, like
/// any other run error.
#[tokio::test]
async fn a_reasoning_deadline_ends_the_run_with_its_code() {
    for run in ["api_deadline", "chatgpt"] {
        let head = result(&format!("{run}.session_head.json"));
        head_meta(&head).unwrap_or_else(|error| panic!("{run}: {error:?}"));
        let status = result(&format!("{run}.run_status.json"));
        serde_json::from_value::<cortexkit_role_llm_runner::run::RunStatus>(status.clone())
            .unwrap_or_else(|error| panic!("{run}: {error}"));
        let ended = result(&format!("{run}.run_result.json"));
        serde_json::from_value::<cortexkit_role_llm_runner::run::RunResult>(ended)
            .unwrap_or_else(|error| panic!("{run}: {error}"));
        let route = FakeRoute::new();
        *route.run_state.lock().unwrap() = head["last_run_state"].clone();
        *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
        let app = super::session_facts::read_only(&route);
        let last = super::session_facts::details(&app).await["lastRun"].clone();
        if run == "api_deadline" {
            assert_eq!(
                (&last["state"], &last["error"]["providerCode"]),
                (&json!("error"), &json!("reasoning_deadline")),
                "{last}"
            );
        } else {
            assert_eq!(last["state"], "completed", "{last}");
            assert!(last.get("error").is_none(), "{last}");
        }
    }
}

/// A run sleeping on `clock.sleep` is running its tools, with no pause and no
/// wait of its own.
#[tokio::test]
async fn a_sleeping_run_reads_as_running() {
    let status = result("chatgpt_sleeping.run_status.json");
    serde_json::from_value::<cortexkit_role_llm_runner::run::RunStatus>(status.clone()).unwrap();
    assert_eq!(status["step"]["phase"], "running_tools");
    let head = result("chatgpt_sleeping.session_head.json");
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    let app = super::session_facts::read_only(&route);
    let last = super::session_facts::details(&app).await["lastRun"].clone();
    assert_eq!(last["state"], "active", "{last}");
    assert!(
        last.get("awaits").is_none() && last.get("error").is_none(),
        "{last}"
    );
}

/// No live frame of either run ends the session's live feed, so a watch stays
/// open through the whole run.
#[test]
fn the_live_frames_keep_the_feed() {
    for file in [
        "api_deadline.subscribe.jsonl",
        "chatgpt.subscribe.jsonl",
        "chatgpt_sleeping.subscribe_baseline.jsonl",
    ] {
        let source = BrocaSource::new(resolved(), FakeRoute::new());
        for (index, frame) in frames(file).into_iter().enumerate() {
            assert!(source.observe(frame), "{file}:{index} ended the feed");
        }
    }
}

/// Every notice the watch sends until it has been quiet for a second.
async fn notices(served: &mut Served, corr: u64) -> Vec<Vec<u8>> {
    let mut bodies = Vec::new();
    while let Some((ty, body)) = served.next(corr, Duration::from_secs(1)).await {
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&body)
        );
        bodies.push(fixed_clock(body));
    }
    bodies
}

/// The runner's state at `moment`, as `session.read` and `session.head`
/// answered then.
fn at_moment(route: &FakeRoute, moment: &str) {
    let read = result(&format!("{moment}.session_read.json"));
    let head = result(&format!("{moment}.session_head.json"));
    *route.entries.lock().unwrap() = read["messages"].as_array().unwrap().clone();
    route
        .history
        .store(read["history_version"].as_u64().unwrap(), Ordering::Relaxed);
    *route.incarnation.lock().unwrap() = read["incarnation"].as_str().unwrap().to_owned();
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
}

/// The tools whose calls `notices` start running, in the order they first
/// start. A display reset re-sends each call still running after its gap, so
/// a call is counted once, by its id.
fn live_tools(notices: &[Vec<u8>]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    notices
        .iter()
        .flat_map(|body| {
            let notice = decoded(body);
            let notice = notice.get("result").cloned().unwrap_or(notice);
            match (notice.get("frames"), notice.get("frame")) {
                (Some(frames), _) => frames.as_array().cloned().unwrap_or_default(),
                (None, Some(frame)) => vec![frame.clone()],
                _ => Vec::new(),
            }
        })
        .map(|frame| frame.get("frame").cloned().unwrap_or(frame))
        .filter(|frame| frame["kind"] == "tool" && frame["phase"] == "running")
        .filter(|frame| seen.insert(frame["callId"].to_string()))
        .map(|frame| frame["tool"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The tools a served page's reply rows call, in stored order.
fn page_tools(page: &[u8]) -> Vec<String> {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "assistant")
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .map(|part| part["tool"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The sample set the apps pin for persistent reasoning: for each run, a
/// display watch open while the run streams, then the chat's page and details
/// once it ended; and for the ChatGPT run caught mid-sleep, a watch that
/// attaches then, and the page and details at that moment. Its README says
/// what each file shows.
#[tokio::test(start_paused = true)]
async fn the_persistent_reasoning_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    // Each case: its name, the frames a watch gets, and the moment whose page
    // and details follow. A watch on a finished run opens on an empty chat and
    // sees the whole run; one on the sleeping run attaches with the chat as it
    // stood then and gets the runner's baseline.
    for (run, frames_file, moment) in [
        (
            "api_deadline",
            "api_deadline.subscribe.jsonl",
            "api_deadline",
        ),
        ("chatgpt", "chatgpt.subscribe.jsonl", "chatgpt"),
        (
            "chatgpt_sleeping",
            "chatgpt_sleeping.subscribe_baseline.jsonl",
            "chatgpt_sleeping",
        ),
    ] {
        let route = FakeRoute::new();
        *route.describe.lock().unwrap() = Some(describe_with(&[
            "live_events",
            "read_display_facts",
            "rich_ui_stamp",
            "call_identity",
        ]));
        if run == "chatgpt_sleeping" {
            at_moment(&route, moment);
        } else {
            route.entries.lock().unwrap().clear();
            *route.run_state.lock().unwrap() = Value::Null;
        }
        let app = Arc::new(super::super::super::AppReader::new(Arc::new(
            BrocaSources::new(
                Arc::new(Resolver::new(Arc::new(OneChat))),
                Arc::new(OneRoute(route.clone())),
            ),
        )));
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        let session = json!({"session": SESSION, "harness": "broca"});
        let mut watch_params = session.clone();
        watch_params["acceptToolFrames"] = json!(true);
        watch_params["acceptMessageFrames"] = json!(true);
        let watch = json!({"method": super::super::super::DISPLAY_WATCH, "params": watch_params});
        served.keep_file(
            &format!("{run}-01-session.display_watch.request.json"),
            watch.to_string().into_bytes(),
        );
        corr += 1;
        let watching = corr;
        served.send(watching, &watch).await;
        let mut kept = notices(served, watching).await;
        for _ in 0..1000 {
            if route.attaches.load(Ordering::Relaxed) == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
        for frame in frames(frames_file) {
            route.emit(frame).await;
        }
        kept.extend(notices(served, watching).await);
        let started = live_tools(&kept);
        for (index, body) in kept.into_iter().enumerate() {
            served.keep_file(&format!("{run}-{:02}-watch-notice.json", index + 2), body);
        }
        served.cancel(watching);

        at_moment(&route, moment);
        let mut page_params = session.clone();
        page_params["limit"] = json!(20);
        let page = json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": page_params});
        corr += 1;
        let reply = served.read(corr, &page).await;
        let text = String::from_utf8_lossy(&reply);
        assert!(
            !text.contains("unreadable") && !text.contains("provider_format"),
            "{text}"
        );
        // Live calls start in the order the page stores them.
        let stored = page_tools(&reply);
        assert_eq!(started, stored, "{run}");
        if run == "chatgpt" {
            assert_eq!(stored, ["clock.curr_time", "clock.sleep"]);
        }
        served.keep(&format!("{run}-page"), &page, reply);
        let details = json!({"method": super::super::super::DETAILS, "params": session});
        corr += 1;
        let reply = served.read(corr, &details).await;
        let last = decoded(&reply)["result"]["lastRun"].clone();
        match run {
            "api_deadline" => assert_eq!(
                last["error"]["providerCode"], "reasoning_deadline",
                "{last}"
            ),
            "chatgpt_sleeping" => assert_eq!(last["state"], "active", "{last}"),
            _ => assert_eq!(last["state"], "completed", "{last}"),
        }
        served.keep(&format!("{run}-details"), &details, reply);
    }
    served.unwrap().check();
}
