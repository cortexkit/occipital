//! The sample set `phone-reader-running-v1`: the session's `running` fact,
//! the newest tool call still running, for an app that asks with
//! `acceptRunning`. Its README says what each file shows.
//!
//! It replays Model Runner's recorded `bash` turn
//! (`tests/data/broca-running-pinned-call-v1/`), whose call is held by a
//! stand-in shell provider, as `phone-reader-running-call-v1` does. Chat
//! Views knows a call runs only from the chat's live view, so the fact is
//! there only while an app watches the chat.

use super::claude_code_samples::fixed_clock;
use super::running_call_samples::{at_moment, recording};
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

const SET: &str = "phone-reader-running-v1";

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

#[tokio::test(start_paused = true)]
async fn the_running_fact_samples_are_what_the_reader_serves() {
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
    let with = |extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        params
    };
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": with(json!({"limit": 20, "acceptRunning": true}))});
    let details = json!({"method": super::super::super::DETAILS,
        "params": with(json!({"acceptRunning": true}))});

    // The app watches the chat's live view, which is where Chat Views learns
    // that a call runs.
    let display = json!({"method": super::super::super::DISPLAY_READ,
        "params": with(json!({"acceptToolFrames": true}))});
    served.read(1, &display).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }

    // 01: before the turn, no call runs.
    let before = served.read(2, &page).await;
    assert!(decoded(&before)["result"].get("running").is_none());
    served.keep("01-page-before-the-turn", &page, before.clone());

    // The app watches the transcript from the page it holds.
    let held = decoded(&before)["result"].clone();
    let messages = held["messages"].as_array().unwrap();
    let watch = json!({"method": super::super::super::TRANSCRIPT_WATCH,
        "params": with(json!({"limit": 20, "acceptRunning": true, "claim": {
            "heldVersion": held["version"],
            "heldFloorMessageId": messages.first().unwrap()["messageId"],
            "sinceMessageId": messages.last().unwrap()["messageId"]}}))});
    served.send(3, &watch).await;
    let _opened = notices(&mut served, 3).await;

    // 02: the step is stored and its call goes to its tool. A notice carries
    // the call as `running`.
    at_moment(&route, "running");
    for frame in &frames[..=running_at] {
        route.emit(frame.clone()).await;
    }
    let started = notices(&mut served, 3).await;
    let with_call = started
        .into_iter()
        .rfind(|body| decoded(body)["running"].is_object())
        .expect("a notice names the running call");
    let running = decoded(&with_call)["running"].clone();
    assert_eq!(running["tool"], "bash", "{running}");
    assert!(running["callKey"].is_string(), "{running}");
    assert!(
        running["pin"]
            .as_str()
            .is_some_and(|pin| pin.starts_with("tp")),
        "{running}"
    );
    assert!(running["startedAtMs"].is_u64(), "{running}");
    served.keep("02-watch-call-started", &watch, with_call);

    // 03 to 05: while the call runs, a page and the details carry it; a page
    // without the opt-in doesn't.
    let running_page = fixed_clock(served.read(4, &page).await);
    assert_eq!(decoded(&running_page)["result"]["running"], running);
    served.keep("03-page-call-running", &page, running_page);
    let mut plain = page.clone();
    plain["params"]
        .as_object_mut()
        .unwrap()
        .remove("acceptRunning");
    let plain_page = fixed_clock(served.read(5, &plain).await);
    assert!(decoded(&plain_page)["result"].get("running").is_none());
    served.keep("04-page-without-opt-in", &plain, plain_page);
    let running_details = fixed_clock(served.read(6, &details).await);
    assert_eq!(decoded(&running_details)["result"]["running"], running);
    served.keep("05-details-call-running", &details, running_details);

    // 06 and 07: the call ends and the run finishes. The watch's notice no
    // longer carries `running`, and neither do the details.
    at_moment(&route, "completed");
    for frame in &frames[running_at + 1..] {
        route.emit(frame.clone()).await;
    }
    let ended = notices(&mut served, 3).await;
    let last = ended.last().cloned().expect("a notice after the run ends");
    assert!(
        decoded(&last).get("running").is_none(),
        "{}",
        String::from_utf8_lossy(&last)
    );
    served.keep("06-watch-run-ended", &watch, last);
    let ended_details = fixed_clock(served.read(7, &details).await);
    assert!(decoded(&ended_details)["result"].get("running").is_none());
    served.keep("07-details-run-ended", &details, ended_details);
    served.cancel(3);
    served.check();
}
