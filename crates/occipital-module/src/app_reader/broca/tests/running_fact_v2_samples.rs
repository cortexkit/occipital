//! The sample set `phone-reader-running-v4`: the session's `running` fact
//! with two calls running at once, one of which has a key but no pin, and in
//! the Simple view. Its README says what each file shows.
//!
//! It replays Model Runner's recorded `bash` turn
//! (`tests/data/broca-running-pinned-call-v1/`), as `phone-reader-running-v1`
//! does, with a second call started and finished while the `bash` call runs:
//! a `read` whose start names a call key and no schema pin, as a runner that
//! pins no tools sends it. Those two frames are made up for the set and
//! numbered into the recording's order; every other frame is the recording's.

use super::claude_code_samples::fixed_clock;
use super::running_call_samples::{at_moment, recording};
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

/// v2 and v3 are frozen: their Simple pages name Simple rules 3 and 4.
const SET: &str = "phone-reader-running-v4";

/// Every notice sent to the watch with request id `corr` until it has been
/// quiet for a second.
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

/// The last of `bodies` that carries the session facts, the newest state the
/// watch announced.
fn newest(bodies: &[Vec<u8>]) -> Vec<u8> {
    bodies.last().cloned().expect("a notice")
}

/// The recording's frames with the second call's start right after the
/// `bash` call's start, and its end right after that: each made from the
/// recording's own `tool_started`, numbered into the frames' order.
fn frames() -> (Vec<Value>, usize) {
    let recorded: Vec<Value> =
        std::fs::read_to_string(recording().join("session.subscribe.frames.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
    let at = recorded
        .iter()
        .position(|frame| frame["event"]["type"] == "tool_started")
        .unwrap();
    let started = &recorded[at];
    let key = started["event"]["call_key"].as_str().unwrap();
    let read_key = format!("{}:15", key.rsplit_once(':').unwrap().0);
    let mut read_started = started.clone();
    read_started["cursor"]["sub_index"] = json!(1);
    read_started["event"] = json!({"type": "tool_started", "mid": started["event"]["mid"],
        "tool_call_id": "example-read", "name": "read",
        "arguments": "{\"path\":\"src/lib.rs\"}",
        "started_at": started["event"]["started_at"].as_u64().unwrap() + 3,
        "call_key": read_key});
    let mut read_finished = started.clone();
    read_finished["cursor"]["sub_index"] = json!(2);
    read_finished["event"] = json!({"type": "tool_finished", "mid": started["event"]["mid"],
        "tool_call_id": "example-read", "outcome": "ok", "output_bytes": 12,
        "finished_at": started["event"]["started_at"].as_u64().unwrap() + 5,
        "call_key": read_key});
    let mut frames: Vec<Value> = recorded[..=at].to_vec();
    frames.push(read_started);
    frames.push(read_finished);
    frames.extend(recorded[at + 1..].iter().cloned());
    for (index, frame) in frames.iter_mut().enumerate() {
        frame["seq"] = json!(index + 1);
    }
    (frames, at)
}

/// The request params for the recorded chat with `extra` added.
fn with(extra: Value) -> Value {
    let mut params = json!({"session": SESSION, "harness": "broca"});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    params
}

/// The recorded chat before its turn, served to an app that has the chat's
/// live view open, where Chat Views learns a call runs.
async fn chat() -> (Arc<FakeRoute>, Served) {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "live_events",
        "read_display_facts",
        "rich_ui_stamp",
        "call_identity",
    ]));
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
    let display = json!({"method": super::super::super::DISPLAY_READ,
        "params": with(json!({"acceptToolFrames": true}))});
    served.read(1, &display).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    (route, served)
}

/// An app that doesn't read the running call (no `acceptRunning`) expects
/// only claim verdicts on a watch of an empty page. While the turn's run
/// starts and its calls run, the page stays empty, so that watch sends
/// nothing; the run's end adds the turn's answer to the Simple view, which is
/// a claim verdict, never an `unchanged` answer.
#[tokio::test(start_paused = true)]
async fn a_watch_without_the_opt_in_is_sent_no_unchanged_answers() {
    let (frames, bash_at) = frames();
    let (route, mut served) = chat().await;
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": with(json!({"limit": 20, "view": "simple"}))});
    let held = decoded(&served.read(2, &page).await)["result"].clone();
    assert_eq!(held["messages"], json!([]), "{held}");
    let watch = json!({"method": super::super::super::TRANSCRIPT_WATCH,
        "params": with(json!({"limit": 20, "view": "simple",
            "claim": {"heldVersion": held["version"]}}))});
    served.send(3, &watch).await;
    let mut heard = notices(&mut served, 3).await;
    at_moment(&route, "running");
    for frame in &frames[..=bash_at + 2] {
        route.emit(frame.clone()).await;
        heard.extend(notices(&mut served, 3).await);
    }
    at_moment(&route, "completed");
    for frame in &frames[bash_at + 3..] {
        route.emit(frame.clone()).await;
    }
    let running: Vec<String> = heard
        .iter()
        .map(|body| String::from_utf8_lossy(body).into_owned())
        .collect();
    assert!(running.is_empty(), "{running:?}");
    let ended = notices(&mut served, 3).await;
    assert!(!ended.is_empty());
    for notice in &ended {
        assert!(decoded(notice).get("unchanged").is_none(), "{notice:?}");
    }
    served.cancel(3);
}

#[tokio::test(start_paused = true)]
async fn the_running_fact_v2_samples_are_what_the_reader_serves() {
    let (frames, bash_at) = frames();
    let (route, mut served) = chat().await;

    // 01: the Simple view's newest page before the turn holds no rows: it
    // shows neither of the turn's first two rows.
    let simple_page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": with(json!({"limit": 20, "view": "simple", "acceptRunning": true}))});
    let before = served.read(2, &simple_page).await;
    let held = decoded(&before)["result"].clone();
    assert!(held.get("running").is_none());
    assert_eq!(held["messages"], json!([]), "{held}");
    served.keep(
        "01-simple-page-before-the-turn",
        &simple_page,
        before.clone(),
    );

    // The app watches the empty Simple page: a claim of its version alone.
    let watch = json!({"method": super::super::super::TRANSCRIPT_WATCH,
        "params": with(json!({"limit": 20, "view": "simple", "acceptRunning": true,
            "claim": {"heldVersion": held["version"]}}))});
    served.send(3, &watch).await;
    assert!(
        notices(&mut served, 3).await.is_empty(),
        "an unchanged empty page says nothing"
    );

    // 02: the `bash` call runs. The Simple page is still empty, so the watch's
    // notice is its `unchanged` answer, sent because `running` changed.
    at_moment(&route, "running");
    for frame in &frames[..=bash_at] {
        route.emit(frame.clone()).await;
    }
    let bash = newest(&notices(&mut served, 3).await);
    assert_eq!(decoded(&bash)["unchanged"], true);
    let bash_running = decoded(&bash)["running"].clone();
    assert_eq!(bash_running["tool"], "bash", "{bash_running}");
    assert!(bash_running["pin"].is_string(), "{bash_running}");
    served.keep("02-simple-watch-bash-running", &watch, bash);

    // 03: a `read` starts while `bash` runs. The newest running call is the
    // `read`, which has a key and no pin, so `pin` is absent.
    route.emit(frames[bash_at + 1].clone()).await;
    let read = newest(&notices(&mut served, 3).await);
    let read_running = decoded(&read)["running"].clone();
    assert_eq!(read_running["tool"], "read", "{read_running}");
    assert!(read_running["callKey"].is_string(), "{read_running}");
    assert!(read_running.get("pin").is_none(), "{read_running}");
    assert_ne!(read_running["callKey"], bash_running["callKey"]);
    served.keep("03-simple-watch-newer-call-without-pin", &watch, read);

    // 04: the Simple page while both run carries the newest.
    let page = fixed_clock(served.read(4, &simple_page).await);
    assert_eq!(decoded(&page)["result"]["running"], read_running);
    served.keep("04-simple-page-two-running", &simple_page, page);

    // 05: a newest full page read naming the activity token it was just
    // given is answered `unchanged`, with `running`.
    let full_page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": with(json!({"limit": 20, "acceptRunning": true}))});
    let token = decoded(&served.read(5, &full_page).await)["result"]["activityToken"].clone();
    assert!(token.is_string(), "{token}");
    let mut again = full_page.clone();
    again["params"]["activityToken"] = token;
    let unchanged = fixed_clock(served.read(6, &again).await);
    assert_eq!(decoded(&unchanged)["result"]["unchanged"], true);
    assert_eq!(decoded(&unchanged)["result"]["running"], read_running);
    served.keep("05-page-unchanged-token-running", &again, unchanged);

    // 06: the `read` ends: the `bash` call, still running, is named again.
    route.emit(frames[bash_at + 2].clone()).await;
    let back = newest(&notices(&mut served, 3).await);
    assert_eq!(decoded(&back)["running"], bash_running);
    served.keep("06-simple-watch-older-call-again", &watch, back);

    // 07: the `bash` call ends and the run finishes: the notice carries no
    // `running`.
    at_moment(&route, "completed");
    for frame in &frames[bash_at + 3..] {
        route.emit(frame.clone()).await;
    }
    let ended = newest(&notices(&mut served, 3).await);
    assert!(
        decoded(&ended).get("running").is_none(),
        "{}",
        String::from_utf8_lossy(&ended)
    );
    served.keep("07-simple-watch-run-ended", &watch, ended);
    served.cancel(3);
    served.check();
}
