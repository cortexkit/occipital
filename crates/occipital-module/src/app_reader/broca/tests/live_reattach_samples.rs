//! The sample set `phone-reader-live-reattach-v1`: a runner ending a chat's
//! live subscription mid-turn while an app watches, as Third-Party Harnesses
//! does when a Claude Code host rewrites its newest message ("subscription
//! source changed; reattach"). Chat Views subscribes again in place, so the
//! app's display watch stays open: it gets a gap, the message still being
//! written is withdrawn, and the message already answered stays in the
//! baseline until its stored message shows it. Its README says what each file
//! shows; `served_samples` says how the set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{chat, CATALOG, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

/// A chunk of `call`'s arguments in message `mid`; `tool` names it on the
/// chunk that begins them.
fn chunk(mid: &str, call: &str, tool: Option<&str>, text: &str) -> Value {
    let mut event = json!({"type": "tool_input_delta", "tool_call_id": call, "delta": text,
        "mid": mid, "part": "0"});
    if let Some(tool) = tool {
        event["tool_name"] = json!(tool);
    }
    json!({"kind": "display", "event": event})
}

/// The runner ends the subscription it serves now, asking for another.
async fn end_for_reattach(route: &FakeRoute) {
    let sender = route.senders.lock().unwrap().last().unwrap().clone();
    sender
        .send(Err(ReadError::new(
            REATTACH,
            "thalamus-harness subscription ended: subscription source changed; reattach",
        )))
        .await
        .unwrap();
}

async fn attaches(route: &FakeRoute, count: usize) {
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) == count {
            return;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(route.attaches.load(Ordering::Relaxed), count);
}

/// Every notice the watch sends until it has been quiet for a second; each
/// must be a notice, never the watch's end.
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

/// The frames of these notices, each as `kind call text`.
fn frames(bodies: &[Vec<u8>]) -> Vec<String> {
    bodies
        .iter()
        .filter_map(|body| decoded(body)["frames"].as_array().cloned())
        .flatten()
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            match frame["kind"].as_str().unwrap() {
                "display" => format!(
                    "text {} {}",
                    frame["callId"].as_str().unwrap_or("-"),
                    frame["chunk"].as_str().unwrap()
                ),
                "message" if frame["withdrawn"] == true => {
                    format!("withdrawn {}", frame["callId"].as_str().unwrap())
                }
                "message" => format!("message {}", frame["callId"].as_str().unwrap()),
                kind => kind.to_owned(),
            }
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_live_reattach_samples_are_what_the_reader_serves() {
    let (app, route) = chat(true);
    let mut served = Served::new("phone-reader-live-reattach-v1", app);
    let session = json!({"session": SESSION, "harness": "broca"});
    let mut params = session.clone();
    params["acceptToolFrames"] = json!(true);
    params["acceptMessageFrames"] = json!(true);
    let watch = json!({"method": super::super::super::DISPLAY_WATCH, "params": params});
    let baseline_read = json!({"method": super::super::super::DISPLAY_READ, "params": params});
    let mut next = 2;
    let keep = |served: &mut Served, bodies: &[Vec<u8>], next: &mut usize| {
        for body in bodies {
            served.keep_file(&format!("{:02}-watch-notice.json", *next), body.clone());
            *next += 1;
        }
    };

    // 01, 02: the watch opens on the idle chat.
    served.keep_file(
        "01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(1, &watch).await;
    let opened = notices(&mut served).await;
    assert_eq!(opened.len(), 1, "the first notice");
    keep(&mut served, &opened, &mut next);
    attaches(&route, 1).await;

    // A run writes one message whole and its call is answered, then begins a
    // second.
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    route
        .emit(control(json!({"type": "run_started", "run_id": "r1",
            "rich_ui": {"dialect": "1.0", "catalog_digest": CATALOG}})))
        .await;
    route
        .emit(chunk(
            "m8",
            "call_sent",
            Some("say"),
            r#"{"text":"Tests passed.","level":"chat"}"#,
        ))
        .await;
    route
        .emit(control(
            json!({"type": "tool_started", "mid": "m8", "tool_call_id": "call_sent",
            "name": "say", "arguments": r#"{"text":"Tests passed.","level":"chat"}"#,
            "started_at": 1_794_400_001_000_u64, "call_key": "broca:call_sent"}),
        ))
        .await;
    route
        .emit(control(
            json!({"type": "tool_finished", "mid": "m8", "tool_call_id": "call_sent",
            "outcome": "ok", "output_bytes": 4, "finished_at": 1_794_400_001_200_u64}),
        ))
        .await;
    route
        .emit(chunk("m8", "call_open", Some("say"), r#"{"text":"Now the"#))
        .await;
    let written = notices(&mut served).await;
    assert_eq!(
        frames(&written),
        ["text call_sent Tests passed.", "text call_open Now the"],
        "{written:?}"
    );
    keep(&mut served, &written, &mut next);

    // The runner ends the subscription mid-turn, asking for another. Chat
    // Views subscribes again in place: the watch stays open and takes a gap,
    // and the message still being written is withdrawn.
    end_for_reattach(&route).await;
    attaches(&route, 2).await;
    let reattached = notices(&mut served).await;
    assert_eq!(
        frames(&reattached),
        ["display_gap", "withdrawn call_open"],
        "{reattached:?}"
    );
    keep(&mut served, &reattached, &mut next);

    // A baseline still carries the answered message, until its stored
    // message shows it.
    let baseline = served.read(2, &baseline_read).await;
    assert_eq!(
        decoded(&baseline)["result"]["messages"],
        json!([{"messageID": "m8", "partKey": "0", "callId": "call_sent",
            "callKey": "broca:call_sent", "text": "Tests passed.",
            "richUi": {"dialect": "1.0", "catalogDigest": CATALOG}}]),
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep(
        &format!("{next:02}-session.display_read-baseline"),
        &baseline_read,
        fixed_clock(baseline),
    );
    next += 1;

    // The new subscription's events reach the same watch.
    route
        .emit(chunk(
            "m9",
            "call_after",
            Some("say"),
            r#"{"text":"Done.","level":"chat"}"#,
        ))
        .await;
    let after = notices(&mut served).await;
    assert_eq!(frames(&after), ["text call_after Done."], "{after:?}");
    keep(&mut served, &after, &mut next);
    served.check();
}

/// A runner that keeps ending the subscription is subscribed again at most
/// three times a minute; then the watch ends, as it did before reattaching.
#[tokio::test(start_paused = true)]
async fn a_feed_the_runner_keeps_ending_stops_being_reopened() {
    let (app, route) = chat(true);
    let mut served = Served::new("unused", app);
    let mut params = json!({"session": SESSION, "harness": "broca"});
    params["acceptToolFrames"] = json!(true);
    params["acceptMessageFrames"] = json!(true);
    served
        .send(
            1,
            &json!({"method": super::super::super::DISPLAY_WATCH, "params": params}),
        )
        .await;
    let _ = served.next(1, Duration::from_secs(1)).await.unwrap();
    attaches(&route, 1).await;
    for reopened in 2..=4 {
        end_for_reattach(&route).await;
        attaches(&route, reopened).await;
    }
    end_for_reattach(&route).await;
    let ended = loop {
        let (ty, _) = served.next(1, Duration::from_secs(5)).await.unwrap();
        if ty != FrameType::StreamData {
            break ty;
        }
    };
    assert_eq!(ended, FrameType::StreamEnd);
    assert_eq!(route.attaches.load(Ordering::Relaxed), 4);
}
