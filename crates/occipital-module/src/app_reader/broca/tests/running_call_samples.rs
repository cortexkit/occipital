//! The sample set `phone-reader-running-call-v1`: a Model Runner agent's
//! `bash` call while it runs and after it ends, as an app's display watch and
//! page reads see it. Its README says what each file shows.
//!
//! Model Runner recorded the turn through its real serve loop
//! (`tests/data/broca-running-pinned-call-v1/`, copied unchanged), with a
//! stand-in shell provider that holds the call. The runner stores the step
//! when the model finishes it, before its call runs. So a page read during
//! the call holds the step with the call and no result, and the call's
//! running frame carries its tool version (`schemaPin`) and `input`, from
//! which an app can draw the call's page before its result is stored.
//! `served_samples` says how the set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-running-call-v1";
const STEP: &str = "g36f138e5b9afc1e4.8";
const CALL: &str = "example-tests";

pub(super) fn recording() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-running-pinned-call-v1")
}

/// A recorded reply's `result`.
fn reply(name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(recording().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

/// Serve the runner's state at one recorded moment: its stored messages and
/// its head as `session.read` and `session.head` answered then.
pub(super) fn at_moment(route: &FakeRoute, moment: &str) {
    let read = reply(&format!("session.read.{moment}.reply.json"));
    let head = reply(&format!("session.head.{moment}.reply.json"));
    *route.entries.lock().unwrap() = read["messages"].as_array().unwrap().clone();
    route
        .history
        .store(read["history_version"].as_u64().unwrap(), Ordering::Relaxed);
    *route.incarnation.lock().unwrap() = read["incarnation"].as_str().unwrap().to_owned();
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
}

/// Every notice the watch sends until it has been quiet for a second.
async fn notices(served: &mut Served) -> Vec<Vec<u8>> {
    let mut bodies = Vec::new();
    while let Some((ty, body)) = served.next(1, Duration::from_secs(1)).await {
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

/// The tool part for the call on a served page.
fn call_part(page: &[u8]) -> Value {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().unwrap().clone())
        .find(|part| part["type"] == "tool" && part["callId"] == CALL)
        .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(page)))
}

#[tokio::test(start_paused = true)]
async fn the_running_call_samples_are_what_the_reader_serves() {
    let sums = std::fs::read(recording().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("0f9cea91f82f27cf"));
    let frames =
        std::fs::read_to_string(recording().join("session.subscribe.frames.jsonl")).unwrap();
    let frames: Vec<Value> = frames
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let running_at = frames
        .iter()
        .position(|frame| frame["event"]["type"] == "tool_started")
        .unwrap();

    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "live_events",
        "read_display_facts",
        "rich_ui_stamp",
        "call_identity",
    ]));
    // Before the turn: the person's message and the turn's instructions.
    at_moment(&route, "running");
    route.entries.lock().unwrap().truncate(2);
    *route.run_state.lock().unwrap() = Value::Null;
    route.head_extra.lock().unwrap().clear();
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route.clone())),
        ),
    )));
    let mut served = Served::new(SET, app);
    let session = json!({"session": SESSION, "harness": "broca"});
    let with = |extra: Value| {
        let mut params = session.clone();
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        params
    };
    let watch = json!({"method": super::super::super::DISPLAY_WATCH,
        "params": with(json!({"acceptToolFrames": true}))});
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": with(json!({"limit": 20}))});
    let baseline_read = json!({"method": super::super::super::DISPLAY_READ,
        "params": with(json!({"acceptToolFrames": true}))});

    let mut watched: Vec<Value> = Vec::new();
    let mut next = 2;
    let mut keep_notices = |served: &mut Served, bodies: Vec<Vec<u8>>, next: &mut usize| {
        for body in bodies {
            watched.push(decoded(&body));
            served.keep_file(&format!("{:02}-watch-notice.json", *next), body);
            *next += 1;
        }
    };

    // 01: the watch opens before the turn.
    served.keep_file(
        "01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(1, &watch).await;
    let opened = notices(&mut served).await;
    keep_notices(&mut served, opened, &mut next);
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }

    // The turn up to the call's start: the step's words, its stored copy, and
    // the call starting.
    for frame in &frames[..=running_at] {
        route.emit(frame.clone()).await;
    }
    let started = notices(&mut served).await;
    keep_notices(&mut served, started, &mut next);

    // While the provider holds the call: a page and a baseline read.
    at_moment(&route, "running");
    let running_page = served.read(2, &page).await;
    let stored_running = call_part(&running_page);
    served.keep(
        &format!("{next:02}-page-step-stored-call-running"),
        &page,
        running_page,
    );
    next += 1;
    let baseline = fixed_clock(served.read(3, &baseline_read).await);
    let tools = decoded(&baseline)["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(tools.len(), 1, "{}", String::from_utf8_lossy(&baseline));
    served.keep(
        &format!("{next:02}-session.display_read-baseline-call-running"),
        &baseline_read,
        baseline,
    );
    next += 1;

    // The call ends, then the final step and the run's end.
    for frame in &frames[running_at + 1..] {
        route.emit(frame.clone()).await;
    }
    let ended = notices(&mut served).await;
    keep_notices(&mut served, ended, &mut next);
    at_moment(&route, "completed");
    let completed_page = served.read(4, &page).await;
    let stored_answered = call_part(&completed_page);
    served.keep(
        &format!("{next:02}-page-call-answered-run-ended"),
        &page,
        completed_page,
    );

    // The running frame names the call as its stored row does, with the tool
    // version and the whole input, so an app can draw the call's page from it.
    let calls: Vec<Value> = watched
        .iter()
        .filter_map(|notice| notice["frames"].as_array())
        .flatten()
        .map(|sequenced| sequenced["frame"].clone())
        .filter(|frame| frame["kind"] == "tool" && frame["callId"] == CALL)
        .collect();
    let running = calls
        .iter()
        .find(|frame| frame["phase"] == "running")
        .unwrap();
    let answered = calls
        .iter()
        .find(|frame| frame["phase"] == "answered")
        .unwrap();
    assert_eq!(running["messageID"], STEP);
    assert_eq!(running["schemaPin"], stored_running["schemaPin"]);
    assert_eq!(running["callKey"], stored_running["callKey"]);
    assert_eq!(
        running["input"],
        json!({"command": "cargo test -p example", "description": "Run the example tests"})
    );
    assert_eq!(running["inputTruncatedFields"], json!([]));
    assert_eq!(tools[0]["callId"], CALL);
    assert_eq!(tools[0]["schemaPin"], running["schemaPin"]);
    // The page read during the call holds the stored call with no result yet;
    // the one after it holds the answer the end frame reported.
    assert!(stored_running["finishedAtMs"].is_null(), "{stored_running}");
    assert!(
        stored_answered["finishedAtMs"].is_u64(),
        "{stored_answered}"
    );
    assert_eq!(stored_answered["outputBytes"], answered["outputBytes"]);
    served.check();
}
