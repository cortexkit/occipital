//! The sample set `phone-reader-ordered-v9`: the apps' ordered feed
//! (`acceptOrderedFrames`), as a display watch and page reads serve it. Its
//! README says what each file shows.
//!
//! Recorded cases come from Model Runner's `block_order` streams
//! (`tests/data/broca-block-order-v1.3/`, copied unchanged): an Anthropic, a
//! Gemini and two OpenAI Responses replies (one whose reasoning has a summary,
//! one without), an OpenAI Chat reply the runner leaves unordered, a reset
//! that withdraws a dropped call, and a watch attaching mid-step. More come
//! from Thalamus's real OpenCode 2, Pi and Claude Code replies
//! (`tests/data/thalamus-block-order-v1.4/`, copied unchanged), each served
//! as its own harness, live and then as the stored page: Pi streams under a
//! `live_id`, renamed to its stored `mid` by a `rekey` frame and named on
//! pages in `liveIDs`; a call with no streamed input; replies whose live
//! words were lost; replies stored without orders, whose stored parts didn't
//! match what was announced; and Claude Code's reply as it rewrites it after
//! its call returns, keeping its orders with a hole. A cursored read with
//! another ring's identity is answered `windowExpired`. Every ordered notice
//! and read names its live view's `mode`: a chat whose host can't order its
//! blocks (Antigravity) is served plain frames, and one whose runner starts
//! ordering after a restart is served from a new ring.
//! The frozen `phone-reader-ordered-v1` came from Model Runner's first
//! recording, whose Responses reasoning was announced as a block apps don't
//! draw, and its message state frames named no message; the frozen v2's
//! ordered notices and reads named no `ring`. The frozen v3 holds Thalamus's
//! first recordings, from before its runner stopped inventing orders for a
//! reply it couldn't match, and no Claude Code. The frozen v4 has no `say`
//! sent whole when its call starts, as a runner that streams no argument
//! pieces (OpenCode 2) sends it; the frozen v5 has that `say` without a call
//! key, and no baseline naming a `say` block's call key. The frozen v6 has
//! Thalamus's earlier recordings (v1.3); v7's (v1.4) come from its
//! released build and put a few independent events the other way round: a
//! Claude Code call starting and its reply being stored, and an OpenCode 2
//! tool reply being stored and the next reply starting. The frozen v7's
//! ordered notices and reads named no `mode`. The cases the apps
//! asked for that no recording holds yet (a `say` around a call, five blocks of
//! one step, a call announced before its tool, a replayed call, a gap) feed
//! contract-shaped events to the chat of `say_samples`, whose agent talks
//! through `say`. Every reply byte is what the module's handlers serve.
//! `served_samples` says how the set is checked and rewritten.

use super::claude_code_samples::fixed_clock;
use super::say_samples::{chat, OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-ordered-v9";
/// The `mid` Pi stored its recorded reply as, after streaming it under a
/// `live_id`.
const PI_STORED: &str = "0810dc5a";
/// What a served ring identity reads as in the set: each projection's is new,
/// so the bytes would otherwise change on every run.
const RING: &str = "@RING@";

/// `body` with its ring identity, at the top or in its `result`, as [`RING`].
pub(super) fn fixed_ring(body: Vec<u8>) -> Vec<u8> {
    let Ok(mut value) = serde_json::from_slice::<Value>(&body) else {
        return body;
    };
    let mut fixed = false;
    if let Some(ring) = value.get_mut("ring") {
        *ring = json!(RING);
        fixed = true;
    }
    if let Some(ring) = value
        .get_mut("result")
        .and_then(|result| result.get_mut("ring"))
    {
        *ring = json!(RING);
        fixed = true;
    }
    if fixed {
        serde_json::to_vec(&value).unwrap()
    } else {
        body
    }
}

/// One of Thalamus's recordings.
fn thalamus(host: &str) -> Value {
    serde_json::from_slice(
        &std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/data/thalamus-block-order-v1.4/{host}.json")),
        )
        .unwrap(),
    )
    .unwrap()
}

fn recording() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/broca-block-order-v1.3")
}

fn recorded(name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(recording().join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

fn stream(name: &str) -> Vec<Value> {
    std::fs::read_to_string(recording().join(name))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn the_block_order_recording_keeps_its_checksums() {
    let sums = std::fs::read(recording().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("912d0ea3"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(recording().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Every recorded frame decodes and keeps the feed, opted in or not.
#[test]
fn every_recorded_frame_keeps_the_feed() {
    for line in std::fs::read_to_string(recording().join("SHA256SUMS"))
        .unwrap()
        .lines()
    {
        let (_, name) = line.split_once("  ").unwrap();
        if !name.ends_with(".jsonl") {
            continue;
        }
        let source = BrocaSource::new(resolved(), FakeRoute::new());
        for (index, frame) in stream(name).into_iter().enumerate() {
            assert!(source.observe(frame), "{name}:{index} ended the feed");
        }
    }
}

/// Model Runner's display history now shows a Responses reasoning summary as a
/// `reasoning` part. Occipital reads display history only for the person's
/// rows (their `clientMessageId`), so every family's page still decodes and
/// its replies are left to `session.read`.
#[test]
fn every_display_history_page_decodes() {
    for family in [
        "anthropic",
        "gemini",
        "openai_chat",
        "openai_responses",
        "openai_responses_no_summary",
    ] {
        let page: DisplayPage =
            serde_json::from_value(recorded(&format!("{family}.session_history.display.json")))
                .unwrap_or_else(|error| panic!("{family}: {error}"));
        assert!(
            page.messages
                .iter()
                .any(|entry| entry.row.role == "assistant"),
            "{family}"
        );
    }
}

/// A page names the `live_id` of each row the chat showed live under one, from
/// Pi's recorded reply (`tests/data/thalamus-block-order-v1.4/`), whichever
/// feed the app reads: on the ordered one a row can reach the app before its
/// `rekey` frame, and on the others nothing else names it. A page without such
/// a row carries no list.
#[tokio::test]
async fn a_page_names_each_stored_live_id() {
    let (app, route) = recorded_chat();
    // The stored reply, as Model Runner's recording holds it, under the `mid`
    // Pi stored it as.
    let mut stored = recorded("anthropic.session_read.display_facts.json")["messages"]
        .as_array()
        .unwrap()
        .clone();
    stored[0]["mid"] = json!(PI_STORED);
    *route.entries.lock().unwrap() = stored.clone();
    let pi = thalamus("pi");
    let runner = app.resolver.display_runner(SESSION, None).await.unwrap();
    let display = app.display.runner(&runner);
    let mut live_id = None;
    for frame in pi["live"].as_array().unwrap() {
        if let Some(id) = frame["event"]["live_id"].as_str() {
            live_id.get_or_insert_with(|| id.to_owned());
        }
        if let Some(input) = occipital_app_reader::display_events::map(frame) {
            display.ingest(SESSION, input);
        }
    }
    let page = |ordered: bool| {
        let mut params = json!({"session": SESSION, "harness": "broca", "limit": 20});
        if ordered {
            params["acceptOrderedFrames"] = json!(true);
        }
        params
    };
    let ordered = app
        .read(super::super::super::TRANSCRIPT_PAGE, page(true))
        .await
        .unwrap();
    let named = json!([{"liveID": live_id.unwrap(), "messageID": PI_STORED}]);
    assert_eq!(ordered["liveIDs"], named, "{ordered}");
    let plain = app
        .read(super::super::super::TRANSCRIPT_PAGE, page(false))
        .await
        .unwrap();
    assert_eq!(plain["liveIDs"], named, "without the opt-in: {plain}");
    stored[0]["mid"] = json!("another");
    *route.entries.lock().unwrap() = stored;
    route.history.fetch_add(1, Ordering::Relaxed);
    let other = app
        .read(super::super::super::TRANSCRIPT_PAGE, page(true))
        .await
        .unwrap();
    assert!(other.get("liveIDs").is_none(), "{other}");
}

fn display(event: Value) -> Value {
    json!({"kind": "display", "event": event})
}

fn control(event: Value) -> Value {
    json!({"kind": "control", "event": event})
}

/// Every notice the watch opened under request id `corr` sends until it has
/// been quiet for a second.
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

/// What the ordered feed showed, one line per frame, in arrival order.
fn feed(bodies: &[Vec<u8>]) -> Vec<String> {
    bodies
        .iter()
        .flat_map(|body| {
            let notice = decoded(body);
            let notice = notice.get("result").cloned().unwrap_or(notice);
            match (notice.get("frames"), notice.get("frame")) {
                (Some(frames), _) => frames.as_array().cloned().unwrap_or_default(),
                (None, Some(frame)) => vec![json!({"frame": frame})],
                _ => Vec::new(),
            }
        })
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            let order = frame
                .get("order")
                .map_or("-".to_owned(), |order| order.to_string());
            match frame["kind"].as_str().unwrap_or_default() {
                "block" => format!("block {order} {}", frame["blockKind"].as_str().unwrap()),
                "display" => format!(
                    "{} {order} {}",
                    frame["partType"].as_str().unwrap(),
                    frame["chunk"].as_str().unwrap()
                ),
                "tool" => format!(
                    "tool {order} {} {}",
                    frame["callId"].as_str().unwrap(),
                    frame["phase"].as_str().unwrap()
                ),
                "message" => format!(
                    "state {order} {}",
                    if frame["withdrawn"] == true {
                        "withdrawn"
                    } else {
                        "frozen"
                    }
                ),
                other => other.to_owned(),
            }
        })
        .collect()
}

/// The ordered watch request every case opens, on a chat of `harness`.
fn ordered_watch(harness: &str) -> Value {
    json!({"method": super::super::super::DISPLAY_WATCH, "params": {"session": SESSION,
        "harness": harness, "acceptToolFrames": true, "acceptMessageFrames": true,
        "acceptOrderedFrames": true}})
}

/// Entorhinal's record of the one chat, which Thalamus hosts as `harness`.
pub(super) struct HostChat(pub(super) &'static str);

#[async_trait]
impl Entorhinal for HostChat {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        assert_eq!(params["session"], SESSION, "{method}");
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":THALAMUS_RUNNER_MODULE_ID, "session":SESSION, "harness":self.0,
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

/// A Model Runner chat on a runner declaring `block_order`. Each case serves
/// the recorded run's stored messages once the run ended.
fn recorded_chat() -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    chat_of(Arc::new(OneChat))
}

/// A chat Thalamus hosts as `harness`, on a runner declaring `block_order`.
pub(super) fn host_chat(
    harness: &'static str,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    chat_of(Arc::new(HostChat(harness)))
}

fn chat_of(
    entorhinal: Arc<dyn Entorhinal>,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(ordered_describe());
    route.entries.lock().unwrap().clear();
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(entorhinal)),
            Arc::new(OneRoute(route.clone())),
        ),
    )));
    (app, route)
}

/// Serve `read`, a recorded `session.read` answer, as the chat's history.
pub(super) fn store(route: &FakeRoute, read: &Value) {
    *route.entries.lock().unwrap() = read["messages"].as_array().unwrap().clone();
    route
        .history
        .store(read["history_version"].as_u64().unwrap(), Ordering::Relaxed);
    *route.incarnation.lock().unwrap() = read["incarnation"].as_str().unwrap().to_owned();
}

/// The ordered page read of a chat of `harness`.
pub(super) fn ordered_page(harness: &str) -> Value {
    json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": harness, "limit": 20,
            "acceptOrderedFrames": true}})
}

/// Each reply row of a served page, as the order of each of its parts.
pub(super) fn reply_orders(page: &[u8]) -> Vec<Vec<Option<u64>>> {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "assistant")
        .map(|row| {
            row["parts"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|part| part.get("order").and_then(Value::as_u64))
                .collect()
        })
        .collect()
}

/// Open the ordered watch `corr` on `app`'s Model Runner chat, wait for its
/// live feed, feed it `frames`, and keep every notice as
/// `<case>-NN-watch-notice.json`.
async fn watch_case(
    served: &mut Served,
    route: &FakeRoute,
    case: &str,
    corr: u64,
    frames: &[Value],
) -> Vec<Vec<u8>> {
    watch_case_on(served, route, "broca", case, corr, frames).await
}

/// [`watch_case`] on a chat of `harness`.
pub(super) async fn watch_case_on(
    served: &mut Served,
    route: &FakeRoute,
    harness: &str,
    case: &str,
    corr: u64,
    frames: &[Value],
) -> Vec<Vec<u8>> {
    let watch = ordered_watch(harness);
    served.keep_file(
        &format!("{case}-01-session.display_watch.request.json"),
        watch.to_string().into_bytes(),
    );
    served.send(corr, &watch).await;
    let mut kept = notices(served, corr).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) >= 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    for frame in frames {
        route.emit(frame.clone()).await;
    }
    kept.extend(notices(served, corr).await);
    for (index, body) in kept.iter().enumerate() {
        served.keep_file(
            &format!("{case}-{:02}-watch-notice.json", index + 2),
            body.clone(),
        );
    }
    served.cancel(corr);
    kept
}

/// The tools a served page's reply rows call, with each part's order.
fn page_orders(page: &[u8]) -> Vec<(String, Option<u64>)> {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "assistant")
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .map(|part| {
            (
                part["type"].as_str().unwrap_or_default().to_owned(),
                part.get("order").and_then(Value::as_u64),
            )
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_ordered_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    let mut next = || {
        corr += 10;
        corr
    };
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}});

    // Recorded: each family's reply, then the page once stored.
    for (case, family, ordered) in [
        ("anthropic", "anthropic", true),
        ("gemini", "gemini", true),
        ("openai-responses", "openai_responses", true),
        (
            "openai-responses-no-summary",
            "openai_responses_no_summary",
            true,
        ),
        ("openai-chat-unordered", "openai_chat", false),
    ] {
        let (app, route) = recorded_chat();
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        let frames = stream(&format!("{family}.subscribe.block_order.jsonl"));
        let watched = watch_case(served, &route, case, next(), &frames).await;
        let shown = feed(&watched);
        store(
            &route,
            &recorded(&format!("{family}.session_read.display_facts.json")),
        );
        let reply = served.read(next(), &page).await;
        let stored = page_orders(&reply);
        served.keep(&format!("{case}-page"), &page, reply);
        if ordered {
            // The reply's blocks are announced before its call runs, and each
            // stored part sits at an order announced live: the live view and
            // the stored row place the same blocks.
            let announced: Vec<u64> = shown
                .iter()
                .take_while(|line| !line.starts_with("tool"))
                .filter_map(|line| line.strip_prefix("block "))
                .filter_map(|line| line.split(' ').next()?.parse().ok())
                .collect();
            assert!(!announced.is_empty(), "{case}: {shown:?}");
            for (_, order) in &stored {
                let order = order.unwrap_or_else(|| panic!("{case}: {stored:?}"));
                assert!(announced.contains(&order), "{case}: {shown:?} {stored:?}");
            }
        } else {
            // The wait rule: nothing of the unordered reply streams; only the
            // call of its stored message is shown.
            assert!(
                shown
                    .iter()
                    .all(|line| line.starts_with("tool") || line.starts_with("display_")),
                "{case}: {shown:?}"
            );
            assert!(
                stored.iter().all(|(_, order)| order.is_none()),
                "{case}: {stored:?}"
            );
        }
    }
    let mut recorder = served.unwrap();
    let served = &mut recorder;

    // Recorded: a reset withdraws a call dropped before storage, and the
    // reply is announced again from 0.
    let (app, route) = recorded_chat();
    served.serve_with(app);
    let reset = watch_case(
        served,
        &route,
        "reset",
        next(),
        &stream("reset.subscribe.block_order.jsonl"),
    )
    .await;
    let shown = feed(&reset);
    let gap = shown
        .iter()
        .rposition(|line| line == "display_gap")
        .unwrap();
    assert_eq!(
        shown[gap + 1..],
        ["block 0 text", "text 0 final answer", "display_end"]
    );

    // Recorded: a watch attaching mid-step gets the runner's snapshot; a read
    // with no cursor then places every live block.
    let (app, route) = recorded_chat();
    served.serve_with(app);
    watch_case(
        served,
        &route,
        "attach",
        next(),
        &stream("attach.subscribe.snapshot.jsonl"),
    )
    .await;
    let baseline_read = json!({"method": super::super::super::DISPLAY_READ, "params": {
        "session": SESSION, "harness": "broca", "acceptToolFrames": true,
        "acceptMessageFrames": true, "acceptOrderedFrames": true}});
    let baseline = fixed_ring(fixed_clock(served.read(next(), &baseline_read).await));
    let blocks: Vec<(u64, String)> = decoded(&baseline)["result"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| {
            (
                block["order"].as_u64().unwrap(),
                block["blockKind"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        blocks,
        [
            (0, "reasoning".into()),
            (1, "other".into()),
            (2, "text".into()),
            (3, "tool".into())
        ]
    );
    served.keep("attach-baseline", &baseline_read, baseline);

    // Recorded on OpenCode 2, Pi and Claude Code, each chat served as its own
    // harness: the live reply, then the page once stored. OpenCode 2's call
    // has no streamed input; Pi's reply is renamed by `rekey`, and its page
    // names the `live_id` it streamed under; `-gap` replies lost their live
    // words; `-unrepairable` replies didn't match what was announced, so the
    // runner stored them without orders and the session's next reply as
    // usual.
    let mut pi_app = None;
    for (host, harness) in [
        ("opencode2", "opencode2"),
        ("opencode2-gap", "opencode2"),
        ("opencode2-unrepairable", "opencode2"),
        ("pi", "pi"),
        ("pi-gap", "pi"),
        ("pi-unrepairable", "pi"),
        ("claude-code", "claude-code"),
        ("claude-code-gap", "claude-code"),
        ("claude-code-unrepairable", "claude-code"),
    ] {
        let (app, route) = host_chat(harness);
        served.serve_with(app.clone());
        let recording = thalamus(host);
        let shown = feed(
            &watch_case_on(
                served,
                &route,
                harness,
                host,
                next(),
                recording["live"].as_array().unwrap(),
            )
            .await,
        );
        let renamed = harness == "pi" && !host.ends_with("-gap");
        assert_eq!(
            shown.iter().any(|line| line == "rekey"),
            renamed,
            "{host}: {shown:?}"
        );
        if host.ends_with("-gap") {
            assert_eq!(
                shown.first().map(String::as_str),
                Some("display_gap"),
                "{host}"
            );
        }
        store(&route, &recording["read"]);
        let page = ordered_page(harness);
        let reply = served.read(next(), &page).await;
        let orders = reply_orders(&reply);
        assert!(!orders.is_empty(), "{host}");
        if host.ends_with("-gap") {
            assert!(
                orders.iter().flatten().all(Option::is_none),
                "{host}: {orders:?}"
            );
        } else if host.ends_with("-unrepairable") {
            assert!(orders[0].iter().all(Option::is_none), "{host}: {orders:?}");
            assert!(orders[1].iter().all(Option::is_some), "{host}: {orders:?}");
        } else {
            assert!(
                orders.iter().flatten().all(Option::is_some),
                "{host}: {orders:?}"
            );
        }
        let live_ids = decoded(&reply)["result"]["liveIDs"].clone();
        assert_eq!(live_ids.is_array(), renamed, "{host}: {live_ids}");
        if host == "pi" {
            assert_eq!(live_ids[0]["messageID"], PI_STORED, "{live_ids}");
            pi_app = Some(app);
        }
        served.keep(&format!("{host}-page"), &page, reply);
    }

    // Recorded on Claude Code: after its call returns, it rewrites the stored
    // reply under the same `mid` without the empty text block at order 0.
    // The rewritten reply keeps orders 1 and 2, so the blocks an app placed
    // don't move.
    let (app, route) = host_chat("claude-code");
    served.serve_with(app);
    store(&route, &thalamus("claude-code-after-rewrite")["read"]);
    let page = ordered_page("claude-code");
    let reply = served.read(next(), &page).await;
    assert_eq!(
        reply_orders(&reply)[0],
        [Some(1), Some(2)],
        "{}",
        String::from_utf8_lossy(&reply)
    );
    served.keep("claude-code-after-rewrite-page", &page, reply);

    // A cursored read names its ring: one from another ring, such as one
    // from before a restart, is answered `windowExpired`, so the app reads a
    // baseline again; one from this ring reads on.
    let app: Arc<super::super::super::AppReader> = pi_app.unwrap();
    served.serve_with(app.clone());
    let runner = app
        .resolver
        .display_runner(SESSION, Some("pi"))
        .await
        .unwrap();
    let ring = app
        .display
        .runner(&runner)
        .projection(SESSION)
        .unwrap()
        .ring()
        .to_owned();
    for (case, since_ring) in [
        ("cursor-this-ring", ring.as_str()),
        ("cursor-other-ring", "another"),
    ] {
        let mut cursored = json!({"method": super::super::super::DISPLAY_READ, "params": {
            "session": SESSION, "harness": "pi", "acceptToolFrames": true,
            "acceptMessageFrames": true, "acceptOrderedFrames": true, "sinceSeq": 1,
            "sinceRing": since_ring}});
        let reply = fixed_ring(fixed_clock(served.read(next(), &cursored).await));
        let result = decoded(&reply)["result"].clone();
        assert_eq!(
            result["windowExpired"].is_object(),
            case == "cursor-other-ring",
            "{result}"
        );
        assert_eq!(result["ring"], RING, "{result}");
        if since_ring == ring {
            cursored["params"]["sinceRing"] = json!(RING);
        }
        served.keep(case, &cursored, reply);
    }

    // Contract-shaped: the chat's agent talks through `say`.
    let say_chunk = |order: u32, call: &str, first: bool, delta: &str| {
        let mut event = json!({"type": "tool_input_delta", "tool_call_id": call,
            "delta": delta, "mid": "m8", "order": order, "part": order.to_string()});
        if first {
            event["tool_name"] = json!("say");
        }
        display(event)
    };
    let block = |order: u32, kind: &str| {
        display(json!({"type": "block_started", "mid": "m8", "order": order, "kind": kind}))
    };
    let call_block = |order: u32, call: &str, name: Option<&str>| {
        let mut event = json!({"type": "block_started", "mid": "m8", "order": order,
            "kind": "tool_call", "tool_call_id": call});
        if let Some(name) = name {
            event["name"] = json!(name);
        }
        display(event)
    };
    let started = |call: &str, tool: &str, order: u32| {
        control(
            json!({"type": "tool_started", "mid": "m8", "tool_call_id": call,
            "name": tool, "arguments": "{}", "started_at": 1_794_400_001_000_u64,
            "order": order}),
        )
    };
    let finished = |call: &str, outcome: &str| {
        control(
            json!({"type": "tool_finished", "mid": "m8", "tool_call_id": call,
            "outcome": outcome, "output_bytes": 4, "finished_at": 1_794_400_002_000_u64}),
        )
    };
    let text = |order: u32, kind: &str, words: &str| {
        display(
            json!({"type": kind, "mid": "m8", "delta": words, "order": order,
            "part": order.to_string()}),
        )
    };
    let run_started = control(json!({"type": "run_started", "run_id": "r1"}));
    let stored = control(json!({"type": "message_finished", "mid": "m8"}));
    let cases: Vec<(&str, Vec<Value>, Vec<&str>)> = vec![
        (
            "say-before-streaming-call",
            vec![
                run_started.clone(),
                call_block(0, "s1", Some("say")),
                say_chunk(0, "s1", true, r#"{"text":"On it"#),
                call_block(1, "c1", Some("bash")),
                say_chunk(0, "s1", false, r#"."}"#),
                stored.clone(),
                started("c1", "bash", 1),
            ],
            vec![
                "block 0 message",
                "message 0 On it",
                "block 1 tool",
                "message 0 .",
                "tool 1 c1 running",
            ],
        ),
        (
            "call-before-one-chunk-say",
            vec![
                run_started.clone(),
                call_block(0, "p1", Some("peer_send")),
                call_block(1, "s1", Some("say")),
                say_chunk(1, "s1", true, r#"{"text":"Sent."}"#),
                stored.clone(),
                started("p1", "peer_send", 0),
                finished("p1", "ok"),
            ],
            vec![
                "block 0 tool",
                "block 1 message",
                "message 1 Sent.",
                "tool 0 p1 running",
                "tool 0 p1 answered",
            ],
        ),
        (
            "five-blocks",
            vec![
                run_started.clone(),
                block(0, "text"),
                text(0, "text_delta", "Before"),
                call_block(1, "c1", Some("read")),
                call_block(2, "c2", Some("bash")),
                block(3, "reasoning"),
                text(3, "reasoning_delta", "Thinking"),
                block(4, "text"),
                text(4, "text_delta", "After"),
            ],
            vec![
                "block 0 text",
                "text 0 Before",
                "block 1 tool",
                "block 2 tool",
                "block 3 reasoning",
                "reasoning 3 Thinking",
                "block 4 text",
                "text 4 After",
            ],
        ),
        (
            "say-announced-as-call",
            vec![
                run_started.clone(),
                call_block(0, "s1", None),
                say_chunk(0, "s1", true, r#"{"text":"Hi"#),
                finished("s1", "error"),
            ],
            vec![
                "block 0 tool",
                "block 0 message",
                "message 0 Hi",
                "state 0 withdrawn",
            ],
        ),
        (
            "replayed-call-before-its-block",
            vec![
                run_started.clone(),
                started("c1", "bash", 0),
                call_block(0, "c1", Some("bash")),
            ],
            vec!["block 0 tool", "tool 0 c1 running"],
        ),
        (
            "gap",
            vec![
                run_started.clone(),
                block(0, "text"),
                text(0, "text_delta", "Before"),
                block(1, "reasoning"),
                display(json!({"type": "display_gap"})),
                text(0, "text_delta", " lost"),
                block(2, "text"),
            ],
            vec![
                "block 0 text",
                "text 0 Before",
                "block 1 reasoning",
                "display_gap",
            ],
        ),
    ];
    for (case, frames, expected) in cases {
        let (app, route) = ordered_say_chat();
        served.serve_with(app);
        let watched = watch_case(served, &route, case, next(), &frames).await;
        let shown: Vec<String> = feed(&watched)
            .into_iter()
            .filter(|line| line != "display_gap" || case == "gap")
            .collect();
        let tail = &shown[shown.len().saturating_sub(expected.len())..];
        assert_eq!(tail, expected.as_slice(), "{case}: {shown:?}");
    }
    // Contract-shaped: a runner that streams no argument pieces (OpenCode 2)
    // sends a `say` call's whole arguments when the call goes to its tool,
    // with its call key. Its text fills the `say` block then, while the
    // step's next call runs, and a baseline read then carries the block's
    // text and call key.
    let (app, route) = ordered_say_chat();
    served.serve_with(app);
    let mut say_whole = started("s1", "say", 0);
    say_whole["event"]["arguments"] = json!(r#"{"text":"Starting now.","level":"chat"}"#);
    say_whole["event"]["call_key"] = json!("thalamus-harness:m8/s1");
    let watched = watch_case(
        served,
        &route,
        "say-sent-whole",
        next(),
        &[
            run_started.clone(),
            call_block(0, "s1", Some("say")),
            call_block(1, "c1", Some("bash")),
            say_whole,
            finished("s1", "ok"),
            started("c1", "bash", 1),
        ],
    )
    .await;
    let shown = feed(&watched);
    assert_eq!(
        shown[shown.len() - 4..],
        [
            "block 0 message",
            "block 1 tool",
            "message 0 Starting now.",
            "tool 1 c1 running",
        ],
        "{shown:?}"
    );
    let baseline = fixed_ring(fixed_clock(served.read(next(), &baseline_read).await));
    let blocks = decoded(&baseline)["result"]["blocks"].clone();
    assert_eq!(blocks[0]["text"], "Starting now.", "{blocks}");
    assert_eq!(blocks[0]["callKey"], "thalamus-harness:m8/s1", "{blocks}");
    served.keep("say-sent-whole-baseline", &baseline_read, baseline);
    // Contract-shaped: a frame too large for one notice. The watch sends a
    // numbered `windowExpired` in its place and reads on after it; a watch
    // opened while that text is still live finds its baseline too large too,
    // so it gets the same notice and reads on.
    let (app, route) = ordered_say_chat();
    served.serve_with(app);
    let huge = "x".repeat(200 * 1024);
    let watch = ordered_watch("broca");
    let first = next();
    served.keep_file(
        "oversize-01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(first, &watch).await;
    let mut kept = notices(served, first).await;
    for _ in 0..1000 {
        if route.attaches.load(Ordering::Relaxed) >= 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    for frame in [
        run_started.clone(),
        block(0, "text"),
        text(0, "text_delta", &huge),
        block(1, "text"),
        text(1, "text_delta", "After"),
    ] {
        route.emit(frame).await;
    }
    kept.extend(notices(served, first).await);
    let shown = feed(&kept);
    assert!(
        shown.iter().all(|line| !line.contains(&huge)),
        "a frame too large went out"
    );
    let expired: Vec<Value> = kept
        .iter()
        .map(|body| decoded(body))
        .filter(|notice| notice["windowExpired"].is_object())
        .collect();
    assert_eq!(expired.len(), 1, "{shown:?}");
    assert_eq!(
        shown[shown.len() - 2..],
        ["block 1 text", "text 1 After"],
        "{shown:?}"
    );
    for (index, body) in kept.iter().enumerate() {
        served.keep_file(
            &format!("oversize-{:02}-watch-notice.json", index + 2),
            body.clone(),
        );
    }
    let second = next();
    served.keep_file(
        "oversize-baseline-01-session.display_watch.request.json",
        watch.to_string().into_bytes(),
    );
    served.send(second, &watch).await;
    let opened = notices(served, second).await;
    let first_notice = decoded(&opened[0]);
    assert!(first_notice["windowExpired"].is_object(), "{first_notice}");
    for (index, body) in opened.iter().enumerate() {
        served.keep_file(
            &format!("oversize-baseline-{:02}-watch-notice.json", index + 2),
            body.clone(),
        );
    }
    served.cancel(second);
    served.cancel(first);

    // Contract-shaped: a chat whose host can't order its blocks (Antigravity),
    // so its runner doesn't declare `block_order` for its harness. Its live
    // view is plain: the ordered watch's notices say `mode: "plain"` and
    // carry the frames a reader of tool and message frames gets, so the
    // reply's words stream rather than waiting for its stored row.
    let (app, route) = plain_chat("antigravity");
    served.serve_with(app.clone());
    let plain = [
        control(json!({"type": "run_started", "run_id": "r1"})),
        display(json!({"type": "reasoning_delta", "mid": "m1", "delta": "Checking it."})),
        display(json!({"type": "text_delta", "mid": "m1", "delta": "Listing the folder."})),
        control(
            json!({"type": "tool_started", "mid": "m1", "tool_call_id": "c1",
            "name": "list_dir", "arguments": "{}", "started_at": 1_794_400_001_000_u64}),
        ),
        control(
            json!({"type": "tool_finished", "mid": "m1", "tool_call_id": "c1",
            "outcome": "ok", "output_bytes": 4, "finished_at": 1_794_400_002_000_u64}),
        ),
    ];
    let watched = watch_case_on(served, &route, "antigravity", "plain", next(), &plain).await;
    for body in &watched {
        assert_eq!(
            decoded(body)["mode"],
            "plain",
            "{}",
            String::from_utf8_lossy(body)
        );
    }
    let shown = feed(&watched);
    assert!(
        shown.contains(&"text - Listing the folder.".to_owned())
            && shown.contains(&"tool - c1 answered".to_owned())
            && !shown.iter().any(|line| line.starts_with("block ")),
        "{shown:?}"
    );

    // The runner restarts declaring ordering for the harness: the live view
    // is made again, ordered, on a new ring. A watch opened then starts from
    // an ordered baseline, and a cursor from the plain ring is answered
    // `windowExpired`, so the app reads a baseline again.
    let runner = app
        .resolver
        .display_runner(SESSION, Some("antigravity"))
        .await
        .unwrap();
    let plain_ring = app
        .display
        .runner(&runner)
        .projection(SESSION)
        .unwrap()
        .ring()
        .to_owned();
    route.senders.lock().unwrap().clear();
    for _ in 0..1000 {
        if app.display.runner(&runner).projection(SESSION).is_none() {
            break;
        }
        tokio::task::yield_now().await;
    }
    *route.describe.lock().unwrap() = Some(ordered_describe());
    let reopened = watch_case_on(served, &route, "antigravity", "mode-change", next(), &[]).await;
    let baseline = decoded(&reopened[0]);
    assert_eq!(baseline["mode"], "ordered", "{baseline}");
    let ordered_ring = app
        .display
        .runner(&runner)
        .projection(SESSION)
        .unwrap()
        .ring()
        .to_owned();
    assert_ne!(ordered_ring, plain_ring);
    let mut stale = json!({"method": super::super::super::DISPLAY_READ, "params": {
        "session": SESSION, "harness": "antigravity", "acceptToolFrames": true,
        "acceptMessageFrames": true, "acceptOrderedFrames": true, "sinceSeq": 1,
        "sinceRing": plain_ring}});
    let reply = fixed_ring(fixed_clock(served.read(next(), &stale).await));
    let result = decoded(&reply)["result"].clone();
    assert!(result["windowExpired"].is_object(), "{result}");
    assert_eq!(result["mode"], "ordered", "{result}");
    stale["params"]["sinceRing"] = json!(PLAIN_RING);
    served.keep("mode-change-cursor-plain-ring", &stale, reply);

    // Contract-shaped: a gap on a plain ring, on a chat whose agent talks
    // through `say` and whose runner doesn't order its blocks. The gap drops
    // the reply words shown so far, freezes the message being written (its
    // prefix stays and won't grow) and sends the running call again; the
    // words after it stream as a fresh reply.
    let (app, route) = plain_say_chat();
    served.serve_with(app);
    let plain_text =
        |words: &str| display(json!({"type": "text_delta", "mid": "m8", "delta": words}));
    let watched = watch_case_on(
        served,
        &route,
        "broca",
        "plain-gap",
        next(),
        &[
            run_started.clone(),
            plain_text("Checking the log."),
            control(
                json!({"type": "tool_started", "mid": "m8", "tool_call_id": "c1",
                "name": "bash", "arguments": "{}", "started_at": 1_794_400_001_000_u64}),
            ),
            display(
                json!({"type": "tool_input_delta", "mid": "m8", "tool_call_id": "s1",
                "tool_name": "say", "delta": r#"{"text":"Found the"#}),
            ),
            display(json!({"type": "display_gap"})),
            plain_text("Then the fix."),
        ],
    )
    .await;
    for body in &watched {
        assert_eq!(
            decoded(body)["mode"],
            "plain",
            "{}",
            String::from_utf8_lossy(body)
        );
    }
    let shown = feed(&watched);
    let at = |line: &str| shown.iter().position(|shown| shown == line);
    // The opening baseline's frame is a gap too; the runner's is the last.
    let gap = shown
        .iter()
        .rposition(|line| line == "display_gap")
        .unwrap_or_else(|| panic!("{shown:?}"));
    assert!(
        at("message - Found the").is_some_and(|said| said < gap)
            && at("state - frozen").is_some_and(|frozen| frozen > gap)
            && shown[gap..].contains(&"tool - c1 running".to_owned())
            && at("text - Then the fix.").is_some_and(|after| after > gap)
            && !shown.iter().any(|line| line.starts_with("block ")),
        "{shown:?}"
    );
    // A baseline read after the gap: the frozen message with its text so far
    // in `messages`, the running call in `tools`, and no `blocks`.
    let baseline = fixed_ring(fixed_clock(served.read(next(), &baseline_read).await));
    let result = decoded(&baseline)["result"].clone();
    assert_eq!(result["mode"], "plain", "{result}");
    assert_eq!(result["messages"][0]["text"], "Found the", "{result}");
    assert_eq!(result["messages"][0]["frozen"], true, "{result}");
    assert_eq!(result["tools"][0]["callId"], "c1", "{result}");
    assert!(result.get("blocks").is_none(), "{result}");
    served.keep("plain-gap-baseline", &baseline_read, baseline);

    // Contract-shaped: a frame too large for one notice on a plain ring. As on
    // the ordered ring, the watch sends a numbered `windowExpired` in its
    // place and reads on (here to a call starting), sending nothing else for
    // it. A plain ring batches a reply's words into one frame, so words that
    // follow the large ones in the same batch are lost with them.
    let (app, route) = plain_say_chat();
    served.serve_with(app);
    let watched = watch_case_on(
        served,
        &route,
        "broca",
        "plain-oversize",
        next(),
        &[
            run_started.clone(),
            plain_text(&huge),
            control(
                json!({"type": "tool_started", "mid": "m8", "tool_call_id": "c2",
                "name": "bash", "arguments": "{}", "started_at": 1_794_400_001_000_u64}),
            ),
        ],
    )
    .await;
    let shown = feed(&watched);
    assert!(
        shown.iter().all(|line| !line.contains(&huge)),
        "a frame too large went out"
    );
    let expired = watched
        .iter()
        .map(|body| decoded(body))
        .filter(|notice| notice["windowExpired"].is_object() && notice["mode"] == "plain")
        .count();
    assert_eq!(expired, 1, "{shown:?}");
    assert_eq!(
        shown.last().map(String::as_str),
        Some("tool - c2 running"),
        "{shown:?}"
    );
    // Only the opening baseline's frame is a gap.
    assert_eq!(
        shown.iter().filter(|line| *line == "display_gap").count(),
        1,
        "{shown:?}"
    );

    // Recorded: a real Antigravity turn (`thalamus-antigravity-plain-feed-v1.1`),
    // whose runner's describe doesn't declare `block_order`. Its words and its
    // call stream on a plain ring, named by the `mid` and `call_key` its stored
    // steps get.
    let (app, route) = plain_chat("antigravity");
    *route.describe.lock().unwrap() =
        Some(antigravity("antigravity-role-describe.reply.json")["result"].clone());
    served.serve_with(app);
    let frames: Vec<Value> =
        serde_json::from_value(antigravity("plain-subscribe.reply.json")).unwrap();
    let watched = watch_case_on(
        served,
        &route,
        "antigravity",
        "antigravity",
        next(),
        &frames,
    )
    .await;
    let mut live = Vec::new();
    for body in &watched {
        let notice = decoded(body);
        assert_eq!(notice["mode"], "plain", "{notice}");
        assert!(!notice.to_string().contains("\"order\""), "{notice}");
        live.extend(notice["frames"].as_array().cloned().unwrap_or_default());
    }
    let stored = antigravity("session-history-display.reply.json");
    let stored = stored["result"]["messages"].as_array().unwrap();
    let call = &stored[1]["row"]["parts"][1];
    let tool: Vec<&Value> = live
        .iter()
        .map(|sequenced| &sequenced["frame"])
        .filter(|frame| frame["kind"] == "tool")
        .collect();
    assert_eq!(
        tool.iter()
            .map(|frame| frame["phase"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["running", "answered"],
        "{live:?}"
    );
    for frame in &tool {
        assert_eq!(frame["messageID"], stored[1]["mid"], "{frame}");
        assert_eq!(frame["callId"], call["tool_call_id"], "{frame}");
        assert_eq!(frame["callKey"], call["call_key"], "{frame}");
        assert_eq!(frame["tool"], "echo", "{frame}");
    }
    let words = |mid: &Value| -> String {
        live.iter()
            .map(|sequenced| &sequenced["frame"])
            .filter(|frame| frame["kind"] == "display" && &frame["messageID"] == mid)
            .map(|frame| frame["chunk"].as_str().unwrap())
            .collect()
    };
    for step in [&stored[1], &stored[3]] {
        assert_eq!(
            words(&step["mid"]).trim(),
            step["row"]["text"].as_str().unwrap(),
            "{live:?}"
        );
    }
    recorder.check();
}

/// A file of Third-Party Harnesses' real Antigravity plain-feed recording
/// (`tests/data/thalamus-antigravity-plain-feed-v1.1/`, copied unchanged).
fn antigravity(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-plain-feed-v1.1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_antigravity_plain_feed_recording_keeps_its_checksums() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/thalamus-antigravity-plain-feed-v1.1");
    let sums = std::fs::read(root.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("781c62619f173e63"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest, "{name}");
    }
}

/// [`ordered_say_chat`]'s chat on a runner that doesn't order its blocks for
/// it, as Third-Party Harnesses doesn't Antigravity's: its live view is plain.
fn plain_say_chat() -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let (app, route) = chat(true);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
        "live_events",
        "read_display_facts",
    ]));
    (app, route)
}

/// [`chat`]'s chat, whose agent talks through `say`, on a runner that orders
/// its blocks, as every runner these cases stand in for does.
fn ordered_say_chat() -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let (app, route) = chat(true);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plan_view",
        "live_events",
        "read_display_facts",
        "block_order",
    ]));
    (app, route)
}

/// What the plain ring's identity reads as in a kept request: a projection's
/// ring is new on every run.
const PLAIN_RING: &str = "@PLAIN_RING@";

/// A `role.describe` answer declaring `block_order`, as [`chat_of`]'s.
fn ordered_describe() -> Value {
    describe_with(&[
        "live_events",
        "read_display_facts",
        "block_order",
        "live_ids",
    ])
}

/// A chat Thalamus hosts as `harness`, on a runner that doesn't order that
/// harness's blocks, as it doesn't Antigravity's.
pub(super) fn plain_chat(
    harness: &'static str,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let (app, route) = host_chat(harness);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "live_events",
        "read_display_facts",
        "live_ids",
    ]));
    (app, route)
}

/// Model Runner's OpenAI Chat replies stored in the order they streamed
/// (`tests/data/broca-chat-arrival-order-v1.1/`, copied unchanged): text and
/// reasoning stored whole in the order they started, calls at the tail, and a
/// call that streams first reset once for each block that starts after it,
/// and a final answer whose text starts before its reasoning.
fn arrival(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-chat-arrival-order-v1.1")
        .join(name)
}

#[test]
fn the_chat_arrival_recording_keeps_its_checksums() {
    let sums = std::fs::read(arrival("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("38452937f89b755d"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(arrival(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest, "{name}");
    }
}

/// `phone-reader-chat-arrival-v2`: each recorded Chat reply on the ordered
/// feed, then its stored row on an ordered page and on a plain one. The
/// frozen v1's ordered notices named no `mode`. A stored
/// part sits at the order its block was last announced at, so the stored row
/// replaces the live blocks in place, text before reasoning when the text
/// started first.
#[tokio::test(start_paused = true)]
async fn the_chat_arrival_samples_are_what_the_reader_serves() {
    chat_arrival_samples("phone-reader-chat-arrival-v2", json!({})).await;
}

/// `phone-reader-chat-arrival-v3`: v2's chats, with both pages asking for the
/// turn facts the apps fold a chat with (`acceptTurnEnds`, `acceptTurnSaid`).
/// The recorded replies name no reply method, so each turn's `turnSaid`
/// entry is what decides whether its plain text is the answer.
#[tokio::test(start_paused = true)]
async fn the_chat_arrival_samples_with_turn_facts_are_what_the_reader_serves() {
    chat_arrival_samples(
        "phone-reader-chat-arrival-v3",
        json!({"acceptTurnEnds": true, "acceptTurnSaid": true}),
    )
    .await;
}

/// Record the arrival chats as the sample set `set`, each page request with
/// `extra`'s members added.
async fn chat_arrival_samples(set: &'static str, extra: Value) {
    let with = |mut request: Value| {
        for (name, value) in extra.as_object().unwrap() {
            request["params"][name] = value.clone();
        }
        request
    };
    let mut served: Option<Served> = None;
    let mut corr = 0;
    let mut next = || {
        corr += 10;
        corr
    };
    let plain = with(json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": "broca", "limit": 20}}));
    let ordered_request = with(ordered_page("broca"));
    for (case, expected) in [
        ("text-first", vec!["text", "reasoning", "tool"]),
        ("reasoning-first", vec!["reasoning", "text", "tool"]),
        ("call-only", vec!["tool"]),
        ("call-before-text", vec!["text", "tool"]),
        ("final-text-first", vec!["text", "reasoning"]),
    ] {
        let (app, route) = recorded_chat();
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(set, app)),
        };
        let frames: Vec<Value> =
            std::fs::read_to_string(arrival(&format!("{case}.subscribe.jsonl")))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        let watched = watch_case(served, &route, case, next(), &frames).await;
        let shown = feed(&watched);
        let read: Value = serde_json::from_slice(
            &std::fs::read(arrival(&format!("{case}.session-read.json"))).unwrap(),
        )
        .unwrap();
        store(&route, &read["result"]);
        let ordered = served.read(next(), &ordered_request).await;
        let stored = page_orders(&ordered);
        served.keep(&format!("{case}-page-ordered"), &ordered_request, ordered);
        let reply = served.read(next(), &plain).await;
        served.keep(&format!("{case}-page"), &plain, reply);
        // The first step's stored row: its parts in the stored order, each at
        // the order its block was last announced at.
        let first: Vec<&str> = stored
            .iter()
            .take(expected.len())
            .map(|(kind, _)| kind.as_str())
            .collect();
        assert_eq!(first, expected, "{case}: {stored:?}");
        if case == "call-before-text" {
            // The call streamed first, then the text started: one reset,
            // after which the text is announced at 0 and the call at 1.
            let gaps = shown.iter().filter(|line| *line == "display_gap").count();
            assert_eq!(gaps, 2, "the attach reset and one more: {shown:?}");
            assert_eq!(shown[1], "block 0 tool", "{shown:?}");
        }
        // A reset reaches the feed as a gap; the blocks announced after the
        // last one are the ones the stored row replaces.
        let last_reset = shown
            .iter()
            .rposition(|line| line == "display_gap")
            .map_or(0, |at| at + 1);
        let announced: Vec<String> = shown[last_reset..]
            .iter()
            .filter(|line| line.starts_with("block "))
            .cloned()
            .collect();
        for (index, (kind, order)) in stored.iter().take(expected.len()).enumerate() {
            assert_eq!(*order, Some(index as u64), "{case}: {stored:?}");
            let block = if kind == "tool" {
                "tool"
            } else {
                kind.as_str()
            };
            assert!(
                announced.contains(&format!("block {index} {block}")),
                "{case}: {shown:?}"
            );
        }
    }
    served.unwrap().check();
}
