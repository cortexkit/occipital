//! The sample set `phone-reader-closing-word-v4`: a chat whose agent talks
//! through prefrontal's `say`, as each reply records (runner contract
//! §9.28), and whose plan names `sent` as the word that
//! only ends a turn (runner contract §9.27), read by an app. Chat Views leaves
//! each reply's closing line out (`occipital_app_reader::turn_end`), on pages
//! and live. Its README says what each file shows; `served_samples` says how
//! the set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::ordered_samples::fixed_ring;
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use subc_protocol::FrameType;

/// v1 to v3 are frozen. v1's replies recorded no method, and Chat Views then
/// drew a `say` call as a message by the plan in force; v2's ordered notices
/// and reads named no `mode`; v3's Simple pages name Simple rule 4.
const SET: &str = "phone-reader-closing-word-v4";

fn entry(ordinal: u64, message: Value) -> Value {
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1_000 * ordinal,
        "message": message})
}

/// A reply written under a plan whose method is `say`.
fn reply(ordinal: u64, content: Value) -> Value {
    let mut reply = entry(ordinal, json!({"role": "assistant", "content": content}));
    reply["reply_method"] = json!("say");
    reply
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn person(ordinal: u64, words: &str) -> Value {
    entry(ordinal, json!({"role": "user", "content": [text(words)]}))
}

fn call(ordinal: u64, before: Option<&str>, id: &str, tool: &str, input: Value) -> Value {
    let mut content = Vec::new();
    if let Some(before) = before {
        content.push(text(before));
    }
    content.push(
        json!({"type": "tool_call", "tool_call_id": id, "tool_name": tool,
        "input": input}),
    );
    let mut call = reply(ordinal, json!(content));
    call["tool_times"] = json!([{"tool_call_id": id, "started_at": 1_000 * ordinal,
        "finished_at": 1_000 * ordinal + 400, "call_key": format!("ck_{id}")}]);
    call
}

fn result(ordinal: u64, id: &str, output: &str) -> Value {
    entry(
        ordinal,
        json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": id,
            "output": {"kind": "text", "text": output}, "is_error": false}]}),
    )
}

/// The chat before the live run: a request answered through `say` and
/// closed with the word alone; a reply that has the word among other words;
/// one that calls a tool after the word; a `say` whose whole text is the
/// word; prose closed with a numbered word; and a reply that came back empty.
fn stored() -> Vec<Value> {
    vec![
        person(1, "Fix the build, please."),
        call(
            2,
            None,
            "call_say",
            "say",
            json!({"text": "The build passes now."}),
        ),
        result(3, "call_say", "sent"),
        reply(
            4,
            json!([{"type": "reasoning", "text": "Said it all."}, text(" Sent.\n")]),
        ),
        person(5, "Did it reach the team?"),
        reply(6, json!([text("I sent it to the team.")])),
        call(
            7,
            Some("sent"),
            "call_read",
            "read",
            json!({"path": "notes.md"}),
        ),
        result(8, "call_read", "notes"),
        call(9, None, "call_word", "say", json!({"text": "sent"})),
        result(10, "call_word", "sent"),
        reply(11, json!([text("The notes are read.\n\n§41§ sent")])),
        reply(12, json!([])),
    ]
}

/// What the live run below stores once it ends.
fn stored_by_the_run() -> Vec<Value> {
    vec![
        reply(
            13,
            json!([{"type": "reasoning", "text": "Checking the gate."},
                text("The gate is green.\nSent.")]),
        ),
        reply(14, json!([text("Sending the logs now.")])),
        call(
            15,
            Some("sent"),
            "call_logs",
            "read",
            json!({"path": "gate.log"}),
        ),
        result(16, "call_logs", "green"),
    ]
}

/// The plan in force: prefrontal's `say`, with `word` as its turn-end word
/// when it names one.
fn plan(word: Option<&str>) -> Value {
    let mut plan = json!({"generation": 4, "applied_at_ms": 1_794_400_000_000_u64,
        "system": {"text": "End a turn you said everything in with: sent"},
        "tools": [{"name": "say", "description": "Send the person a message.",
            "input_schema": {"type": "object", "properties": {"text": {"type": "string"}}},
            "provider": "prefrontal"}],
        "as_planned": true});
    if let Some(word) = word {
        plan["turn_end_word"] = json!(word);
    }
    plan
}

/// An app reading the chat, on a runner that announces the blocks of each
/// message and whose plan is `plan(word)`.
fn chat(word: Option<&str>) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = stored();
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
        "live_events",
        "read_display_facts",
        "block_order",
        "plans",
        "reply_method",
    ]));
    *route.plan_view.lock().unwrap() = Some(Ok(plan(word)));
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route.clone())),
        ),
    )));
    (app, route)
}

/// A page's rows as `id: [part texts]`, with `+` before a part whose closing
/// line was left out, `say:` before a message and `call:` before a call.
fn rows(page: &[u8]) -> Vec<String> {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let parts: Vec<String> = row["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| {
                    let mark = if part["closingRemoved"] == true {
                        "+"
                    } else {
                        ""
                    };
                    match part["type"].as_str().unwrap() {
                        "message" => format!("say:{}", part["text"].as_str().unwrap()),
                        "tool" => format!("call:{}", part["tool"].as_str().unwrap()),
                        kind => format!("{mark}{kind}:{}", part["text"].as_str().unwrap_or("")),
                    }
                })
                .collect();
            format!(
                "{}: {}",
                row["messageId"].as_str().unwrap(),
                parts.join(" | ")
            )
        })
        .collect()
}

fn display(event: Value) -> Value {
    json!({"kind": "display", "event": event})
}

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

fn delta(mid: &str, order: u32, text: &str) -> Value {
    display(json!({"type": "text_delta", "mid": mid, "order": order, "delta": text}))
}

fn block(mid: &str, order: u32, kind: &str) -> Value {
    display(json!({"type": "block_started", "mid": mid, "order": order, "kind": kind}))
}

/// Every notice watch `corr` sends until it has been quiet for a second.
async fn notices(served: &mut Served, corr: u64) -> Vec<Vec<u8>> {
    let mut bodies = Vec::new();
    while let Some((ty, body)) = served.next(corr, Duration::from_secs(1)).await {
        assert_eq!(
            ty,
            FrameType::StreamData,
            "{}",
            String::from_utf8_lossy(&body)
        );
        bodies.push(fixed_ring(fixed_clock(body)));
    }
    bodies
}

/// The reply words a feed's notices or reads carry, as `messageID order
/// words`, in arrival order, with the other frames by kind.
fn words(bodies: &[Vec<u8>]) -> Vec<String> {
    bodies
        .iter()
        .flat_map(|body| {
            let notice = decoded(body);
            let notice = notice.get("result").cloned().unwrap_or(notice);
            notice["frames"].as_array().cloned().unwrap_or_default()
        })
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            let order = frame
                .get("order")
                .map_or("-".to_owned(), |order| order.to_string());
            match frame["kind"].as_str().unwrap() {
                "display" => format!(
                    "{} {} {order} {:?}",
                    frame["partType"].as_str().unwrap(),
                    frame["messageID"].as_str().unwrap(),
                    frame["chunk"].as_str().unwrap()
                ),
                "block" => format!(
                    "block {} {order} {}",
                    frame["messageID"].as_str().unwrap(),
                    frame["blockKind"].as_str().unwrap()
                ),
                "tool" => format!("tool {order} {}", frame["phase"].as_str().unwrap()),
                other => other.to_owned(),
            }
        })
        .collect()
}

/// Keep `bodies` as `<case>-NN-watch-notice.json`, numbered from `from`.
fn keep_notices(served: &mut Served, case: &str, from: &mut usize, bodies: &[Vec<u8>]) {
    for body in bodies {
        served.keep_file(
            &format!("{case}-{:02}-watch-notice.json", *from),
            body.clone(),
        );
        *from += 1;
    }
}

#[tokio::test(start_paused = true)]
async fn the_closing_word_samples_are_what_the_reader_serves() {
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}});
    let simple = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20, "view": "simple"}});

    // 01: the page, with the plan naming `sent`. Each closing line is left
    // out: `m4`'s whole text, and `m11`'s last line, from the part and the
    // row's text. Everything else stays, and the empty reply `m12` has no
    // parts, where `m4` has an empty one.
    let (without, _) = chat(None);
    let (app, route) = chat(Some("sent"));
    let mut served = Served::new(SET, app.clone());
    let with_word = served.read(1, &page).await;
    assert_eq!(
        rows(&with_word),
        [
            "m1: text:Fix the build, please.",
            "m2: say:The build passes now.",
            "m3: ",
            "m4: reasoning:Said it all. | +text:",
            "m5: text:Did it reach the team?",
            "m6: text:I sent it to the team.",
            "m7: text:sent | call:read",
            "m8: ",
            "m9: say:sent",
            "m10: ",
            "m11: +text:The notes are read.",
            "m12: ",
        ],
        "{}",
        String::from_utf8_lossy(&with_word)
    );
    let texts: Vec<Value> = decoded(&with_word)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| ["m4", "m11"].contains(&row["messageId"].as_str().unwrap()))
        .map(|row| row["text"].clone())
        .collect();
    assert_eq!(texts, [json!(""), json!("The notes are read.")]);
    served.keep("01-page-with-word", &page, with_word);

    // 02: the Simple view, which draws none of those replies.
    let simple_page = served.read(2, &simple).await;
    assert!(
        rows(&simple_page).iter().all(|row| !row.contains("+text")),
        "{}",
        String::from_utf8_lossy(&simple_page)
    );
    served.keep("02-simple-page-with-word", &simple, simple_page);

    // 03: a plan naming no word leaves every reply whole.
    served.serve_with(without);
    let plain = served.read(3, &page).await;
    let plain_rows = rows(&plain);
    assert!(plain_rows.contains(&"m4: reasoning:Said it all. | text: Sent.\n".to_owned()));
    assert!(
        plain_rows.iter().all(|row| !row.contains("+text")),
        "{plain_rows:?}"
    );
    served.keep("03-page-without-word", &page, plain);

    // 04 to 07: a plain display watch and an ordered one, open on the chat
    // with the word while a run streams. The ordered one is served on a
    // connection of its own, so each watch's notices are read apart.
    served.serve_with(app.clone());
    let mut ordered = Served::new(SET, app);
    let watch = |ordered: bool| {
        let mut params = json!({"session": SESSION, "harness": "broca",
            "acceptToolFrames": true, "acceptMessageFrames": true});
        if ordered {
            params["acceptOrderedFrames"] = json!(true);
        }
        json!({"method": super::super::super::DISPLAY_WATCH, "params": params})
    };
    let read = |ordered: bool| {
        let mut request = watch(ordered);
        request["method"] = json!(super::super::super::DISPLAY_READ);
        request
    };
    served.keep_file(
        "04-plain-01-session.display_watch.request.json",
        watch(false).to_string().into_bytes(),
    );
    served.keep_file(
        "05-ordered-01-session.display_watch.request.json",
        watch(true).to_string().into_bytes(),
    );
    served.send(4, &watch(false)).await;
    ordered.send(5, &watch(true)).await;
    let (mut plain_from, mut ordered_from) = (2, 2);
    let mut plain_notices = notices(&mut served, 4).await;
    let mut ordered_notices = notices(&mut ordered, 5).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) >= 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(route.attaches.load(Ordering::Relaxed) >= 1);

    // `m13` thinks, then writes prose and starts its closing line.
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "run_started", "run_id": "r1"})),
        block("m13", 0, "reasoning"),
        display(json!({"type": "reasoning_delta", "mid": "m13", "order": 0,
            "delta": "Checking the gate."})),
        block("m13", 1, "text"),
        delta("m13", 1, "The gate is green.\n"),
        delta("m13", 1, "Se"),
    ] {
        route.emit(event).await;
    }
    let plain_now = notices(&mut served, 4).await;
    let ordered_now = notices(&mut ordered, 5).await;
    plain_notices.extend(plain_now);
    ordered_notices.extend(ordered_now);

    // 06, 07: a read without a cursor now: the baseline has the prose, and
    // not the line it holds back.
    let baseline = served.read(6, &read(false)).await;
    assert_eq!(
        decoded(&baseline)["result"]["frame"]["chunk"],
        "The gate is green.\n",
        "{}",
        String::from_utf8_lossy(&baseline)
    );
    served.keep(
        "06-plain-baseline-holding",
        &read(false),
        fixed_clock(baseline),
    );
    let baseline = fixed_ring(served.read(7, &read(true)).await);
    let blocks = &decoded(&baseline)["result"]["blocks"];
    assert_eq!(blocks[1]["text"], "The gate is green.\n", "{blocks}");
    served.keep(
        "07-ordered-baseline-holding",
        &read(true),
        fixed_clock(baseline),
    );

    // The line becomes `Sent.` and the message is stored: it never shows.
    // `m14` starts a line with `Se` that becomes ordinary words, and `m15`
    // writes the word and then calls a tool, which shows it after all.
    for event in [
        delta("m13", 1, "nt."),
        control(json!({"type": "message_finished", "mid": "m13"})),
        block("m14", 0, "text"),
        delta("m14", 0, "Se"),
    ] {
        route.emit(event).await;
    }
    let plain_now = notices(&mut served, 4).await;
    let ordered_now = notices(&mut ordered, 5).await;
    plain_notices.extend(plain_now);
    ordered_notices.extend(ordered_now);
    for event in [
        delta("m14", 0, "nding the logs now."),
        control(json!({"type": "message_finished", "mid": "m14"})),
        block("m15", 0, "text"),
        delta("m15", 0, "sent"),
    ] {
        route.emit(event).await;
    }
    let plain_now = notices(&mut served, 4).await;
    let ordered_now = notices(&mut ordered, 5).await;
    plain_notices.extend(plain_now);
    ordered_notices.extend(ordered_now);
    for event in [
        display(json!({"type": "block_started", "mid": "m15", "order": 1,
            "kind": "tool_call", "tool_call_id": "call_logs", "name": "read"})),
        control(json!({"type": "tool_started", "mid": "m15", "order": 1,
            "tool_call_id": "call_logs", "name": "read", "started_at": 15_000,
            "call_key": "ck_call_logs"})),
        control(
            json!({"type": "tool_finished", "mid": "m15", "tool_call_id": "call_logs",
            "outcome": "ok", "output_bytes": 5, "finished_at": 15_400}),
        ),
        control(json!({"type": "message_finished", "mid": "m15"})),
    ] {
        route.emit(event).await;
    }
    let mut stored = stored();
    stored.extend(stored_by_the_run());
    *route.entries.lock().unwrap() = stored;
    route.history.fetch_add(1, Ordering::Relaxed);
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "completed"});
    route
        .emit(control(json!({"type": "run_finished", "run_id": "r1"})))
        .await;
    let plain_now = notices(&mut served, 4).await;
    let ordered_now = notices(&mut ordered, 5).await;
    plain_notices.extend(plain_now);
    ordered_notices.extend(ordered_now);
    served.cancel(4);
    ordered.cancel(5);

    let plain_words: Vec<String> = words(&plain_notices)
        .into_iter()
        .filter(|line| !line.starts_with("reasoning"))
        .collect();
    assert_eq!(
        plain_words,
        [
            "text m13 - \"The gate is green.\\n\"",
            "display_end",
            "text m14 - \"Sending the logs now.\"",
            "display_end",
            "text m15 - \"sent\"",
            "tool - running",
            "tool - answered",
            "display_end",
            "display_end",
        ],
        "{plain_words:?}"
    );
    let ordered_words: Vec<String> = words(&ordered_notices)
        .into_iter()
        .filter(|line| line.starts_with("text") || line.starts_with("block"))
        .collect();
    assert_eq!(
        ordered_words,
        [
            "block m13 0 reasoning",
            "block m13 1 text",
            "text m13 1 \"The gate is green.\\n\"",
            "block m14 0 text",
            "text m14 0 \"Sending the logs now.\"",
            "block m15 0 text",
            "text m15 0 \"sent\"",
            "block m15 1 tool",
        ],
        "{ordered_words:?}"
    );
    keep_notices(&mut served, "04-plain", &mut plain_from, &plain_notices);
    keep_notices(
        &mut served,
        "05-ordered",
        &mut ordered_from,
        &ordered_notices,
    );

    // 08: the page once the run is stored hands over: `m13` without its
    // closing line, `m14` whole, and `m15`'s word before its call.
    let handed_over = served.read(8, &page).await;
    let handed_rows = rows(&handed_over);
    assert_eq!(
        handed_rows[12..15],
        [
            "m13: reasoning:Checking the gate. | +text:The gate is green.",
            "m14: text:Sending the logs now.",
            "m15: text:sent | call:read",
        ],
        "{handed_rows:?}"
    );
    served.keep("08-page-after-the-run", &page, handed_over);
    served.check();
}
