//! Thalamus hosting Google's Antigravity agent (`antigravity`), recorded on
//! Linux with agent 1.5.29 against a loopback stand-in for Google's service:
//! its `role.describe`, `session.head`, `session.read` and `session.history`
//! after one turn, copied unchanged with their checksums into
//! `tests/data/thalamus-antigravity-chat-v1/`.
//!
//! Antigravity stores one Gemini step per message: the person's prompt, each
//! model step, and each tool step answering a model step's calls. The runner
//! contract's `gemini-steps` projection turns a step into a display row, its
//! role taken from the step's `kind`. Chat Views reads such a chat as it
//! reads the other Thalamus hosts, through that projection, so it reaches the
//! apps in the same row shape.

use super::ordered_samples::{host_chat, plain_chat, store};
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-antigravity-chat-v1")
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_antigravity_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("8d38a125e4e98a76"));
    let sums = String::from_utf8(sums).unwrap();
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The recorded turn reaches the apps as four rows, in the row shape of every
/// other harness: the person's message, the model's words with its tool call
/// (the call's result joined to it), the tool step, which holds nothing of its
/// own to draw, and the final reply. The page and the chat's details are the
/// sample set `phone-reader-antigravity-v1`; its README says what each file
/// shows.
#[tokio::test]
async fn an_antigravity_chat_reads_as_rows() {
    let (app, route) = host_chat("antigravity");
    *route.describe.lock().unwrap() = Some(recorded("role-describe.json"));
    store(&route, &recorded("session-read.json"));
    // The head as the runner served it after the turn.
    let head = recorded("session-head.json");
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    let mut served = Served::new("phone-reader-antigravity-v1", app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let reply = served.read(1, &page).await;
    let result = decoded(&reply)["result"].clone();
    let rows = result["messages"].as_array().unwrap();
    let roles: Vec<&str> = rows
        .iter()
        .map(|row| row["role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        ["user", "assistant", "tool", "assistant"],
        "{result}"
    );
    assert_eq!(
        rows[0]["text"],
        "ANTIGRAVITY_READER_SAMPLE: Please echo the sample text."
    );
    let call = &rows[1]["parts"][1];
    assert_eq!(call["type"], "tool", "{call}");
    assert_eq!(call["tool"], "mcp_thalamus_echo");
    assert_eq!(call["callId"], "f4a61f17-5197-4a71-9cae-962d18a2c9e8");
    // The result's 14 bytes, "ECHO_RECOVERED", joined to the call.
    assert_eq!(call["outputBytes"], 14);
    assert_eq!(rows[2]["parts"], json!([]));
    assert_eq!(rows[3]["text"], "The echo is complete.");
    assert!(!reply.windows(10).any(|w| w == b"unreadable"), "{result}");
    served.keep("01-page", &page, reply);

    let details = json!({"method": super::super::super::DETAILS,
        "params": {"session": SESSION, "harness": "antigravity"}});
    let reply = served.read(2, &details).await;
    let facts = decoded(&reply)["result"].clone();
    assert_eq!(
        facts["model"]["model"], "antigravity-gemini-4-neon",
        "{facts}"
    );
    assert_eq!(facts["lastRun"]["state"], "completed", "{facts}");
    served.keep("02-details", &details, reply);
    served.check();
}

/// `thalamus-antigravity-chat-v2`: the same kind of turn, from a real agent
/// 1.5.29 chat, after Thalamus began serving display facts on this route
/// (`read_display_facts`, `history_display`). Each row now carries when it
/// was created and finished, and the call its time. The page and details are
/// the sample set `phone-reader-antigravity-v2`.
fn recorded_v2(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-chat-v2")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_antigravity_v2_samples_keep_their_checksums() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-antigravity-chat-v2");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("814d65522f3d2d54"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

#[tokio::test]
async fn an_antigravity_chat_with_display_facts_reads_as_rows() {
    let (app, route) = host_chat("antigravity");
    let describe = recorded_v2("role-describe.json");
    let checked = check_describe(&describe).unwrap();
    assert!(checked.declares("read_display_facts") && checked.declares("history_display"));
    *route.describe.lock().unwrap() = Some(describe);
    store(&route, &recorded_v2("session-read.json"));
    let head = recorded_v2("session-head.json");
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    let mut served = Served::new("phone-reader-antigravity-v2", app);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let reply = served.read(1, &page).await;
    let result = decoded(&reply)["result"].clone();
    println!(
        "ANTIGRAVITY-V2 {}",
        serde_json::to_string_pretty(&result).unwrap()
    );
    let rows = result["messages"].as_array().unwrap();
    let roles: Vec<&str> = rows
        .iter()
        .map(|row| row["role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        ["user", "assistant", "tool", "assistant"],
        "{result}"
    );
    for reply in [&rows[1], &rows[3]] {
        assert!(reply["completedAtMs"].is_u64(), "{reply}");
        assert_ne!(reply["completion"], "unknown", "{reply}");
    }
    assert!(!reply.windows(10).any(|w| w == b"unreadable"), "{result}");
    served.keep("01-page", &page, reply);
    let details = json!({"method": super::super::super::DETAILS,
        "params": {"session": SESSION, "harness": "antigravity"}});
    let reply = served.read(2, &details).await;
    let facts = decoded(&reply)["result"].clone();
    assert_eq!(
        facts["model"]["model"], "antigravity-gemini-4-neon",
        "{facts}"
    );
    served.keep("02-details", &details, reply);
    served.check();
}

/// A file of a Thalamus recording of an Antigravity chat after the route
/// declared `call_identity` (copied unchanged), with one call answered and one
/// failed. Its `tool_times` and live tool frames name each call's `call_key`,
/// `schema_pin` and times: `thalamus-antigravity-call-identity-v1`, and
/// `thalamus-antigravity-tool-name-v1`, where each plan call's `tool_times`
/// item also names the tool as live frames do (`name`, llm-runner 0.10.45
/// §4.2) while the stored step keeps its MCP name (`mcp_thalamus_echo`).
fn recorded_in(folder: &str, name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(folder)
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

const IDENTITY: &str = "thalamus-antigravity-call-identity-v1";
const TOOL_NAME: &str = "thalamus-antigravity-tool-name-v1";

pub(super) fn keeps_checksums(folder: &str, digest: &str, files: usize) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(folder);
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with(digest));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, files);
}

#[test]
fn the_antigravity_call_identity_samples_keep_their_checksums() {
    keeps_checksums(IDENTITY, "0ff1aab2ee0e7cfd", 5);
}

#[test]
fn the_antigravity_tool_name_samples_keep_their_checksums() {
    keeps_checksums(TOOL_NAME, "1921ee8a2d5be097", 5);
}

/// Serve `folder`'s chat, live and stored, as the sample set `set`: each
/// Antigravity call reaches the apps as other hosts' calls do. On a page it
/// carries its `callKey` and its start and finish times, the answered call as
/// succeeded and the failed one as failed. On a live watch each call's frames
/// carry its `callKey` and times, and the failed call ends answered with
/// `isError`. Returns the page's tool parts.
async fn identity_case(folder: &str, set: &'static str) -> Vec<Value> {
    let describe = recorded_in(folder, "role-describe.json");
    let checked = check_describe(&describe).unwrap();
    assert!(checked.declares("call_identity"));
    let read = recorded_in(folder, "session-read.json");
    let read = read.get("result").cloned().unwrap_or(read);
    let times: Vec<Value> = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["tool_times"].as_array())
        .flatten()
        .cloned()
        .collect();
    assert_eq!(times.len(), 2);

    let (app, route) = plain_chat("antigravity");
    *route.describe.lock().unwrap() = Some(describe);
    let mut served = Served::new(set, app.clone());

    // The live watch, while the two calls run.
    let frames: Vec<Value> =
        serde_json::from_value(recorded_in(folder, "live-tool-frames.json")).unwrap();
    let watched = super::ordered_samples::watch_case_on(
        &mut served,
        &route,
        "antigravity",
        "live",
        1,
        &frames,
    )
    .await;
    let tool: Vec<Value> = watched
        .iter()
        .flat_map(|body| {
            decoded(body)["frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|sequenced| sequenced["frame"].clone())
        .filter(|frame| frame["kind"] == "tool")
        .collect();
    let seen: Vec<(&str, &str, bool)> = tool
        .iter()
        .map(|frame| {
            (
                frame["callKey"].as_str().unwrap_or_default(),
                frame["phase"].as_str().unwrap_or_default(),
                frame["isError"] == true,
            )
        })
        .collect();
    let (answered, failed) = (
        times[0]["call_key"].as_str().unwrap(),
        times[1]["call_key"].as_str().unwrap(),
    );
    assert_eq!(
        seen,
        [
            (answered, "running", false),
            (answered, "answered", false),
            (failed, "running", false),
            (failed, "answered", true),
        ],
        "{tool:?}"
    );
    for (frame, time) in tool.iter().skip(1).step_by(2).zip(&times) {
        assert_eq!(frame["startedAtMs"], time["started_at"], "{frame}");
        assert_eq!(frame["finishedAtMs"], time["finished_at"], "{frame}");
    }

    // The stored chat: each call with its key and times.
    store(&route, &read);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let reply = served.read(10, &page).await;
    let result = decoded(&reply)["result"].clone();
    assert!(!reply.windows(10).any(|w| w == b"unreadable"), "{result}");
    let calls: Vec<Value> = result["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .collect();
    assert_eq!(calls.len(), 2, "{result}");
    for (call, time) in calls.iter().zip(&times) {
        assert_eq!(call["callKey"], time["call_key"], "{call}");
        assert_eq!(call["schemaPin"], time["schema_pin"], "{call}");
        assert_eq!(call["startedAtMs"], time["started_at"], "{call}");
        assert_eq!(call["finishedAtMs"], time["finished_at"], "{call}");
    }
    assert_ne!(calls[0]["isError"], true, "{}", calls[0]);
    assert_eq!(calls[1]["isError"], true, "{}", calls[1]);
    served.keep("page", &page, reply);
    served.check();
    calls
}

/// `phone-reader-antigravity-v3`: before Thalamus named plan calls in
/// `tool_times`, the page named each by the stored step's MCP name.
#[tokio::test(start_paused = true)]
async fn antigravity_calls_carry_their_key_and_times() {
    let calls = identity_case(IDENTITY, "phone-reader-antigravity-v3").await;
    for call in &calls {
        assert_eq!(call["tool"], "mcp_thalamus_echo", "{call}");
    }
}

/// `phone-reader-antigravity-v4`: with each plan call's `tool_times` item
/// naming it `echo`, the page names it as its live frames do, while the
/// stored step keeps `mcp_thalamus_echo`.
#[tokio::test(start_paused = true)]
async fn antigravity_plan_calls_carry_their_plan_name() {
    let read = recorded_in(TOOL_NAME, "session-read.json");
    assert!(serde_json::to_string(&read)
        .unwrap()
        .contains("mcp_thalamus_echo"));
    let calls = identity_case(TOOL_NAME, "phone-reader-antigravity-v4").await;
    for call in &calls {
        assert_eq!(call["tool"], "echo", "{call}");
    }
}

/// A message the person sends from the app while an Antigravity call runs, and
/// a reminder Magic Context sends right after it, both joining the run once
/// the call ends (`thalamus-antigravity-steer-v1.1`, agent 1.6.1, copied
/// unchanged).
const STEER: &str = "thalamus-antigravity-steer-v1.1";

#[test]
fn the_antigravity_steer_samples_keep_their_checksums() {
    keeps_checksums(STEER, "2d83b82503ef96f1", 23);
}

/// The sample set `phone-reader-antigravity-v5`: one run live, then stored,
/// with the person's message as their own row in its middle, carrying the
/// `clientMessageId` the app gave it, and the reminder as Magic Context's
/// notice. Only the last reply ends the run. Its README says what each file
/// shows.
#[tokio::test(start_paused = true)]
async fn a_message_sent_while_an_antigravity_call_runs_stands_in_its_run() {
    let answer = |name: &str| -> Value {
        let body = recorded_in(STEER, name);
        body.get("result").cloned().unwrap_or(body)
    };
    let describe = answer("role-describe.reply.json");
    assert!(check_describe(&describe).unwrap().declares("steer"));
    let (app, route) = plain_chat("antigravity");
    *route.describe.lock().unwrap() = Some(describe);
    let mut served = Served::new("phone-reader-antigravity-v5", app);

    let events: Vec<Value> =
        serde_json::from_value(answer("session-subscribe.reply.json")).unwrap();
    let watched = super::ordered_samples::watch_case_on(
        &mut served,
        &route,
        "antigravity",
        "live",
        1,
        &events,
    )
    .await;
    let frames: Vec<Value> = watched
        .iter()
        .flat_map(|body| {
            decoded(body)["frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|sequenced| sequenced["frame"].clone())
        .collect();
    let seen: Vec<String> = frames
        .iter()
        .map(|frame| {
            let of = |name: &str| frame[name].as_str().unwrap_or("-").to_owned();
            match frame["kind"].as_str().unwrap() {
                "display" => format!("{} {}", of("messageID"), of("chunk")),
                "tool" => format!("{} {} {}", of("messageID"), of("tool"), of("phase")),
                kind => kind.to_owned(),
            }
        })
        .collect();
    assert_eq!(
        seen,
        [
            "step-1 I will echo the sample text.",
            "step-1 echo running",
            "step-1 echo answered",
            "step-5 Stand-in final response.",
            "display_end",
        ],
        "{frames:?}"
    );

    store(&route, &answer("session-read.reply.json"));
    let head = answer("session-head.reply.json");
    *route.run_state.lock().unwrap() = head["last_run_state"].clone();
    *route.head_extra.lock().unwrap() = head.as_object().unwrap().clone();
    for (corr, name, view) in [(2, "page", None), (3, "page-simple", Some("simple"))] {
        let mut request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
            "params": {"session": SESSION, "harness": "antigravity", "limit": 20,
                "acceptTurnEnds": true, "acceptTurnSaid": true}});
        if let Some(view) = view {
            request["params"]["view"] = json!(view);
        }
        let reply = served.read(corr, &request).await;
        let result = decoded(&reply)["result"].clone();
        let rows = result["messages"].as_array().unwrap();
        let message = rows
            .iter()
            .find(|row| row["messageId"] == "step-3")
            .unwrap_or_else(|| panic!("{name}: {result}"));
        assert_eq!(message["role"], "user", "{message}");
        assert_eq!(message["text"], "Please also count the words.");
        assert_eq!(message["clientMessageId"], "app-message-1", "{message}");
        assert!(message.get("sentBy").is_none(), "{message}");
        assert_eq!(result["turnEnds"], json!(["step-5"]), "{name}: {result}");
        if view.is_none() {
            let ids: Vec<&Value> = rows.iter().map(|row| &row["messageId"]).collect();
            assert_eq!(
                ids,
                ["step-0", "step-1", "step-2", "step-3", "step-4", "step-5"]
            );
            assert_eq!(
                rows[4]["notice"],
                json!({"sender": "magic-context", "deliveredAs": "steer"}),
                "{}",
                rows[4]
            );
        }
        served.keep(name, &request, reply);
    }
    served.check();
}

/// Two turns followed from before the first prompt, then the chat read
/// (`thalamus-antigravity-parity-a-v1.1`, agent 1.6.1, copied unchanged).
const TWO_TURNS: &str = "thalamus-antigravity-parity-a-v1.1";

#[test]
fn the_antigravity_two_turn_samples_keep_their_checksums() {
    keeps_checksums(TWO_TURNS, "4171a79024d3ef2f", 7);
}

/// Every word of both turns reaches a watch, under the message that stores it,
/// and none of the second turn arrives before the first has ended. A reply
/// after a call starts live with two line breaks that its stored text lacks.
#[tokio::test(start_paused = true)]
async fn a_watch_gets_every_word_of_two_antigravity_turns() {
    let events: Vec<Value> = serde_json::from_value(recorded_in(
        TWO_TURNS,
        "session-subscribe-two-turns.reply.json",
    ))
    .unwrap();
    let (app, route) = plain_chat("antigravity");
    // Never checked against files: the tagged sets already show these shapes.
    let mut served = Served::new("two-antigravity-turns", app);
    let watched = super::ordered_samples::watch_case_on(
        &mut served,
        &route,
        "antigravity",
        "live",
        1,
        &events,
    )
    .await;
    let mut words: Vec<(String, String)> = Vec::new();
    let mut order: Vec<String> = Vec::new();
    for body in &watched {
        let notice = decoded(body);
        for sequenced in notice["frames"].as_array().into_iter().flatten() {
            let frame = &sequenced["frame"];
            let of = |name: &str| frame[name].as_str().unwrap_or("-").to_owned();
            match frame["kind"].as_str().unwrap() {
                "display" => {
                    let message = of("messageID");
                    match words.last_mut() {
                        Some((last, text)) if *last == message => text.push_str(&of("chunk")),
                        _ => {
                            order.push(message.clone());
                            words.push((message, of("chunk")));
                        }
                    }
                }
                "tool" => order.push(format!("{} {}", of("messageID"), of("phase"))),
                // Each step's words end with one, and so does the turn.
                "display_end" => {}
                kind => panic!("{kind}: {frame}"),
            }
        }
    }
    assert_eq!(
        order,
        [
            "step-1",
            "step-1 running",
            "step-3",
            "step-1 answered",
            "step-5",
            "step-5 running",
            "step-5 answered",
            "step-7",
        ]
    );

    let mut read = recorded_in(TWO_TURNS, "session-read-compact.reply.json");
    if let Some(result) = read.get("result") {
        read = result.clone();
    }
    store(&route, &read);
    let page = served
        .read(
            2,
            &json!({"method": super::super::super::TRANSCRIPT_PAGE,
                "params": {"session": SESSION, "harness": "antigravity", "limit": 20}}),
        )
        .await;
    let page = decoded(&page);
    let rows = page["result"]["messages"].as_array().unwrap();
    for (message, text) in &words {
        let stored = rows
            .iter()
            .find(|row| row["messageId"] == message.as_str())
            .unwrap_or_else(|| panic!("{message}: {page}"));
        assert_eq!(stored["text"], text.trim_start_matches('\n'), "{message}");
    }
}

/// Two turns whose second one begins with the model's thinking
/// (`thalamus-antigravity-thinking-v1`, agent 1.6.1, copied unchanged).
const THINKING: &str = "thalamus-antigravity-thinking-v1";

#[test]
fn the_antigravity_thinking_samples_keep_their_checksums() {
    keeps_checksums(THINKING, "0c92ad70affa4ee6", 9);
}

/// The thinking a watch gets as it is written is what stands before the
/// reply's words once it is stored, which Antigravity keeps beside the message.
#[tokio::test(start_paused = true)]
async fn an_antigravity_reply_shows_its_thinking_live_and_stored() {
    let recorded = |name: &str| recorded_in(THINKING, name);
    let events: Vec<Value> =
        serde_json::from_value(recorded("session-subscribe-two-turns.reply.json")).unwrap();
    let (app, route) = plain_chat("antigravity");
    // Never checked against files: the tagged sets already show these shapes.
    let mut served = Served::new("antigravity-thinking", app);
    let watched = super::ordered_samples::watch_case_on(
        &mut served,
        &route,
        "antigravity",
        "live",
        1,
        &events,
    )
    .await;
    let mut live: std::collections::BTreeMap<(String, String), String> = Default::default();
    for body in &watched {
        for sequenced in decoded(body)["frames"].as_array().into_iter().flatten() {
            let frame = &sequenced["frame"];
            if frame["kind"] == "display" {
                let of = |name: &str| frame[name].as_str().unwrap_or("-").to_owned();
                let words = live.entry((of("messageID"), of("partType"))).or_default();
                words.push_str(&of("chunk"));
            }
        }
    }
    let read = recorded("session-read-facts.reply.json");
    store(&route, read.get("result").unwrap_or(&read));
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "antigravity", "limit": 20}});
    let page = decoded(&served.read(2, &page).await);
    let mut thought = 0;
    for row in page["result"]["messages"].as_array().unwrap() {
        let parts = row["parts"].as_array().unwrap();
        for (at, part) in parts.iter().enumerate() {
            if part["type"] != "reasoning" {
                continue;
            }
            thought += 1;
            assert_eq!(at, 0, "{row}");
            let message = row["messageId"].as_str().unwrap().to_owned();
            let live = &live[&(message, "reasoning".to_owned())];
            assert_eq!(part["text"], live.as_str(), "{row}");
        }
    }
    assert_eq!(thought, 1, "{page}");
}
