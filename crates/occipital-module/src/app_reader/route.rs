use super::{admit, AppReader, RouteBinding, DISPLAY_WATCH};
use async_trait::async_trait;
use occipital_app_reader::{
    claim::NewestPageFit,
    display::{DisplayProjection, DisplayReadError, DisplayReadReply, DisplayReadRequest},
    display_watch::{self, DisplayWatchHost, DisplayWatchStopped},
    source::{ReadError, TranscriptSource},
    transcript_watch::{self, TranscriptWatchEnd, TranscriptWatchHost},
    watches::WatchSlot,
};
use serde_json::Value;
use std::sync::Arc;
use subc_client_rs::{HandlerOutcome, RequestCtx};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// One app request's way back to the app: which request it is, where a watch's
/// notices go, and when the app stops listening. The SDK's request context is
/// the production exchange; tests supply their own to see every frame a
/// request produces.
#[async_trait]
pub(crate) trait Exchange: Send + Sync {
    /// The route's channel and epoch, and the request's correlation id.
    fn key(&self) -> (u16, u32, u64);
    /// Send one watch notice. `Err` once the notice can no longer be sent.
    async fn emit(&self, body: Vec<u8>) -> Result<(), ()>;
    /// Cancelled when the app cancels the request or its route goes.
    fn cancellation(&self) -> CancellationToken;
}

/// A request the daemon delivered through the module SDK.
pub(crate) struct Sdk(pub RequestCtx);

#[async_trait]
impl Exchange for Sdk {
    fn key(&self) -> (u16, u32, u64) {
        let handle = self.0.route_handle();
        (handle.channel, handle.epoch, self.0.corr())
    }
    async fn emit(&self, body: Vec<u8>) -> Result<(), ()> {
        self.0.emit(body).await.map_err(|_| ())
    }
    fn cancellation(&self) -> CancellationToken {
        self.0.cancellation_token()
    }
}

/// A read, a send, a Stop or an upload, answered as one reply.
pub(super) async fn serve_read(
    app: Arc<AppReader>,
    caller: super::Caller,
    method: String,
    params: Value,
    correlation: String,
) -> HandlerOutcome {
    let session = params["session"].as_str().unwrap_or_default().to_string();
    let page_read = (method == super::TRANSCRIPT_PAGE).then(|| page_read(&params));
    super::observe::request(&method, &session, correlation, async {
        let work = async {
            // Boxed: the read dispatch's future is as large as its largest
            // operation's, and this one would otherwise carry it inline through
            // the request's observation and deadline wrappers.
            let read = async {
                if method == super::chat_list::READ {
                    return super::chat_list::read(&app, &params).await;
                }
                app.read_as(Some(&caller), &method, params).await
            };
            let result = super::observe::step("reader", Box::pin(read)).await;
            if let (Some(read), Ok(reply)) = (&page_read, &result) {
                super::observe::answer(page_answer(read, reply));
            }
            super::observe::synchronous("reply_encode", || match result {
                Ok(value) => result_outcome(value),
                Err(error) => {
                    super::observe::refused(error.code, &error.message);
                    error_outcome(&error)
                }
            })
        };
        match super::observe::deadline(&method, work).await {
            Ok(outcome) => outcome,
            Err(_) => {
                super::observe::outcome("deadline");
                error_outcome(
                    &ReadError::new(
                        "provider_unavailable",
                        "reader request exceeded its 45 second deadline; retry this read",
                    )
                    .with_detail(serde_json::json!({"retryable":true})),
                )
            }
        }
    })
    .await
}

/// Which read a page request asks for, for its log line: a claim on a held
/// copy, one message by position, a page around a message or after an ordinal,
/// a page further back, or the newest page; and `view=simple` for the Simple
/// view.
fn page_read(params: &Value) -> String {
    let present = |key: &str| params.get(key).is_some_and(|value| !value.is_null());
    let kind = if present("claim") {
        "claim"
    } else if present("messageOrdinal") {
        "exact"
    } else if present("aroundMessageId") || present("afterOrdinal") {
        "positioned"
    } else if present("beforeOrdinal") || present("beforeCursor") {
        "older"
    } else {
        "newest"
    };
    if params["view"] == "simple" {
        format!("read={kind} view=simple")
    } else {
        format!("read={kind}")
    }
}

/// A page reply as its log line names it: the claim's answer (`matched`,
/// `diverged`, `cursor_expired`, `outside_window`), `unchanged` for a read that
/// found the chat as the app holds it, or `page`; and how many messages it
/// carried. Counts only, never message text.
fn page_answer(read: &str, reply: &Value) -> String {
    let result = reply["claim"]
        .as_str()
        .unwrap_or(if reply["unchanged"] == true {
            "unchanged"
        } else {
            "page"
        });
    let rows = reply["newTurns"]
        .as_array()
        .or_else(|| reply["resync"]["messages"].as_array())
        .or_else(|| reply["messages"].as_array())
        .map_or(0, Vec::len);
    format!("{read} result={result} rows={rows}")
}

/// A successful reply: the value under `result`, as every app operation answers.
pub(super) fn result_outcome(value: Value) -> HandlerOutcome {
    match serde_json::to_vec(&serde_json::json!({ "result": value })) {
        Ok(body) => HandlerOutcome::Response(body),
        Err(error) => {
            super::observe::outcome("reply_encode_failed");
            HandlerOutcome::Error {
                code: "internal".into(),
                message: format!("cannot encode the reply: {error}"),
            }
        }
    }
}

pub(super) fn error_outcome(error: &ReadError) -> HandlerOutcome {
    detailed_error(error.code, &error.message, error.detail.clone())
}

fn detailed_error(code: &str, message: &str, detail: Option<Value>) -> HandlerOutcome {
    match detail {
        Some(detail) => HandlerOutcome::ErrorWithDetail {
            code: code.into(),
            message: message.into(),
            detail,
        },
        None => HandlerOutcome::Error {
            code: code.into(),
            message: message.into(),
        },
    }
}

struct Watch {
    display: Arc<super::display_hub::RunnerDisplay>,
    app: Arc<AppReader>,
    binding: Option<RouteBinding>,
    params: Value,
    exchange: Box<dyn Exchange>,
    ended: watch::Receiver<bool>,
    /// Set when the app cancels the watch or its route goes.
    cancelled: CancellationToken,
    source: Option<Arc<dyn TranscriptSource>>,
    quiet: watch::Sender<u64>,
    /// Notices this watch sent, and how many of them were a list-only change of
    /// the waiting messages, for the line logged when it ends.
    notices: std::sync::atomic::AtomicU32,
    queue_lists: std::sync::atomic::AtomicU32,
    /// For a display watch: the tool frames and message frames among them,
    /// running calls and live messages on a baseline counted too, so the end
    /// line shows whether a reader that asked for them got any.
    tool_frames: std::sync::atomic::AtomicU32,
    message_frames: std::sync::atomic::AtomicU32,
    /// And the reply words among them: text and reasoning batches.
    text_frames: std::sync::atomic::AtomicU32,
}

/// The frames a display watch notice carries, by kind.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Frames {
    pub tools: u32,
    pub messages: u32,
    /// Batches of reply words: text and reasoning, not a message's words.
    pub texts: u32,
    /// The bytes those batches hold.
    pub text_bytes: usize,
}

/// The frames in a display watch notice: an incremental one's `frames`, or a
/// baseline's running calls and live messages. A message frame is a
/// message's words (`partType: "message"`) or its freeze or withdrawal
/// (`kind: "message"`).
pub(super) fn frames_in(body: &[u8]) -> Frames {
    let Ok(notice) = serde_json::from_slice::<Value>(body) else {
        return Frames::default();
    };
    let count = |member: &str| {
        notice[member]
            .as_array()
            .map_or(0, |list| u32::try_from(list.len()).unwrap_or(u32::MAX))
    };
    let mut frames = Frames {
        tools: count("tools"),
        messages: count("messages"),
        ..Frames::default()
    };
    for sequenced in notice["frames"].as_array().into_iter().flatten() {
        let frame = &sequenced["frame"];
        if frame["kind"] == "tool" {
            frames.tools = frames.tools.saturating_add(1);
        } else if frame["kind"] == "message" || frame["partType"] == "message" {
            frames.messages = frames.messages.saturating_add(1);
        } else if frame["kind"] == "display" {
            frames.texts = frames.texts.saturating_add(1);
            frames.text_bytes = frames
                .text_bytes
                .saturating_add(frame["chunk"].as_str().map_or(0, str::len));
        }
    }
    frames
}

/// A watch refused before it opened, for a request the module can't read,
/// such as a member this build doesn't know. Its opening is never logged
/// otherwise, since the session is never resolved.
fn refused_opening(method: &str, params: &Value, caller: &str, code: &str, message: &str) {
    let session = params["session"].as_str().unwrap_or_default();
    tracing::warn!(method = %method, session = %session, caller = %caller, code = %code,
        message = %message, "app watch refused before it opened");
}

async fn signalled(mut receiver: watch::Receiver<bool>) {
    loop {
        if *receiver.borrow_and_update() {
            return;
        }
        if receiver.changed().await.is_err() {
            return;
        }
    }
}

async fn source_lost(receiver: Option<watch::Receiver<bool>>) {
    let Some(mut receiver) = receiver else {
        return std::future::pending().await;
    };
    loop {
        let live = *receiver.borrow_and_update();
        if !live || receiver.changed().await.is_err() {
            return;
        }
    }
}

impl Watch {
    /// A transcript watch notice with the session's queued and unsent sends on it, as
    /// every page reply carries them, its `liveIDs`, and for an app that asks
    /// its `turnEnds` and `turnSaid`. A notice they would push past the notice
    /// bound goes out without them; the next page read carries them.
    async fn with_queued(&self, body: Vec<u8>) -> Vec<u8> {
        let Some(session) = self.params["session"].as_str() else {
            return body;
        };
        let Ok(mut notice) = serde_json::from_slice::<Value>(&body) else {
            return body;
        };
        if !notice.is_object() {
            return body;
        }
        self.app.sends.attach_queued(&mut notice, session).await;
        self.app
            .attach_live_ids(&mut notice, self.source.as_deref(), session);
        // The claim this notice answers, which the watch moves on.
        let claim = notice["answers"].clone();
        if self.params[super::TURN_ENDS_OPT_IN] == true {
            super::attach_turn_ends(&mut notice, self.source.as_deref(), &claim);
        }
        if self.params[super::TURN_SAID_OPT_IN] == true {
            super::attach_turn_said(&mut notice, self.source.as_deref(), &claim);
        }
        match serde_json::to_vec(&notice) {
            Ok(enriched) if enriched.len() <= transcript_watch::NOTICE_BOUND => enriched,
            _ => body,
        }
    }

    async fn stop(&self) {
        tokio::select! {
            _ = signalled(self.ended.clone()) => {},
            _ = self.cancelled.cancelled() => {},
        }
    }

    async fn emit_body(&self, body: Vec<u8>) -> Result<(), ()> {
        if body.len() > transcript_watch::NOTICE_BOUND {
            return Err(());
        }
        let sent = tokio::select! {
            biased;
            _ = self.stop() => Err(()),
            result = self.exchange.emit(body) => result,
        };
        if sent.is_ok() {
            self.notices
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        sent
    }
}

/// Waits for ever. A watch's helper calls this once its watch can't take more
/// (the reply path failed, or the source of its notices closed): the watch's
/// own end stops it.
async fn idle() -> std::convert::Infallible {
    std::future::pending().await
}

/// Put each late send outcome for `session` on its transcript watch, as its own
/// notice beside the claim replies: a worker steer that expired before a run took
/// it is the app's only word that the message was never delivered. Never returns;
/// the watch's own end stops it.
async fn forward_late(
    host: &Watch,
    mut outcomes: tokio::sync::broadcast::Receiver<super::send::LateOutcome>,
    mut queue: Option<tokio::sync::broadcast::Receiver<String>>,
    session: &str,
) -> std::convert::Infallible {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let changed = async {
            match queue.as_mut() {
                Some(queue) => queue.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            outcome = outcomes.recv() => match outcome {
                Ok(outcome) if outcome.session == session => {
                    // A JSON value's text is its compact serialization.
                    let body = outcome.notice.to_string().into_bytes();
                    if host.emit_body(body).await.is_err() {
                        match idle().await {}
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => match idle().await {},
            },
            // A watch that opted in (`acceptQueuedSends`) is told when only the list
            // changed: a send queued or settled while nothing stored changed. A missed
            // change (`Lagged`) sends the current list too.
            change = changed => match change {
                Ok(changed) if changed != session => {}
                Ok(_) | Err(RecvError::Lagged(_)) => {
                    let list = host.app.sends.queued(session).await;
                    let mut notice = serde_json::json!({});
                    super::send_queue::attach(&mut notice, list);
                    // An emptied list is said as an empty one, so the phone clears it.
                    if let Some(notice) = notice.as_object_mut() {
                        notice
                            .entry("queuedSends")
                            .or_insert(serde_json::json!([]));
                    }
                    let body = notice.to_string().into_bytes();
                    if host.emit_body(body).await.is_err() {
                        match idle().await {}
                    }
                    host.queue_lists
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                Err(RecvError::Closed) => queue = None,
            },
        }
    }
}

/// How long a records watch gathers hints before it sends them, so a burst of
/// writes, such as a record and its detail, is one notice.
const GATHER: std::time::Duration = std::time::Duration::from_millis(250);

/// `session.tool_records_watch {session, harness?}`: tell the app which of its
/// session's calls got new display data, as `{callKeys}`, and which pins got a
/// newer template, as `{pins}`, so it reads those again. Notices carry no data.
/// The first notice, `{callKeys: []}`, says the watch is listening, so a
/// records read after it misses nothing. A watch that falls behind ends, and
/// the app reads everything again when it reopens.
///
/// An app that asks with `acceptLive: true` is also told when a running
/// call's live output grows, as one `{callKey, liveSeq}` notice per call,
/// naming the newest body's `seq`; it reads the body with
/// `session.tool_detail`. Other apps are never told, since they don't read
/// live output.
pub(super) async fn serve_records_watch(
    app: Arc<AppReader>,
    params: Value,
    exchange: Box<dyn Exchange>,
    slot: WatchSlot,
) -> HandlerOutcome {
    use crate::display::app::Hint;
    use std::collections::{BTreeMap, BTreeSet};
    use tokio::sync::broadcast::error::RecvError;

    let cancelled = exchange.cancellation();
    let ended = slot.ended();
    let accept_live = params.get("acceptLive").and_then(Value::as_bool) == Some(true);
    let work = async {
        let tool = app.tool_display()?.clone();
        let reference = app.session_reference(&params).await?;
        let mut hints = tool.hints().subscribe();
        let emit = |notice: Value| {
            let body = notice.to_string().into_bytes();
            exchange.emit(body)
        };
        if emit(serde_json::json!({"callKeys": []})).await.is_err() {
            return Ok(());
        }
        loop {
            let mut call_keys = BTreeSet::new();
            let mut pins = BTreeSet::new();
            let mut live: BTreeMap<String, u64> = BTreeMap::new();
            let mut gathering: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;
            loop {
                let next = match gathering.as_mut() {
                    None => hints.recv().await,
                    Some(deadline) => tokio::select! {
                        _ = deadline => break,
                        next = hints.recv() => next,
                    },
                };
                match next {
                    // Filed under the runner that minted the call's key, which
                    // for a call moved here isn't this session's runner.
                    Ok(Hint::Write { runner, call_key }) => {
                        if tool
                            .is_session_call(&runner, &reference.session, &call_key)
                            .await
                        {
                            call_keys.insert(call_key);
                        }
                    }
                    Ok(Hint::Pin(pin)) => {
                        pins.insert(pin);
                    }
                    Ok(Hint::Live {
                        runner,
                        call_key,
                        seq,
                    }) => {
                        if accept_live
                            && tool
                                .is_session_call(&runner, &reference.session, &call_key)
                                .await
                        {
                            let newest = live.entry(call_key).or_insert(seq);
                            *newest = (*newest).max(seq);
                        }
                    }
                    // Behind or closing: end, and the reopened watch starts over.
                    Err(RecvError::Lagged(_) | RecvError::Closed) => return Ok(()),
                }
                if gathering.is_none()
                    && !(call_keys.is_empty() && pins.is_empty() && live.is_empty())
                {
                    gathering = Some(Box::pin(tokio::time::sleep(GATHER)));
                }
            }
            if !call_keys.is_empty()
                && emit(serde_json::json!({ "callKeys": call_keys }))
                    .await
                    .is_err()
            {
                return Ok(());
            }
            if !pins.is_empty() && emit(serde_json::json!({ "pins": pins })).await.is_err() {
                return Ok(());
            }
            for (call_key, seq) in live {
                let notice = serde_json::json!({ "callKey": call_key, "liveSeq": seq });
                if emit(notice).await.is_err() {
                    return Ok(());
                }
            }
        }
    };
    let result: Result<(), ReadError> = tokio::select! {
        biased;
        _ = signalled(ended) => Ok(()),
        _ = cancelled.cancelled() => Ok(()),
        result = work => result,
    };
    drop(slot);
    match result {
        Ok(()) => HandlerOutcome::Streamed,
        Err(error) => error_outcome(&error),
    }
}

/// `session.notices_watch {session, harness?}`: tell the app which of its
/// session's calls a notice rode, as `{callKeys}`, so it reads their notices
/// again. Notices carry no data. The first notice, `{callKeys: []}`, says the
/// watch is listening, so a notices read after it misses nothing.
///
/// The watch holds the session's runner subscription, as the transcript and
/// display watches do, since a riding notice arrives on it
/// (`notice_delivered`). When that subscription is lost, or the watch falls
/// behind, it ends, and the app reads again when it reopens.
pub(super) async fn serve_notices_watch(
    app: Arc<AppReader>,
    params: Value,
    exchange: Box<dyn Exchange>,
    slot: WatchSlot,
) -> HandlerOutcome {
    use std::collections::BTreeSet;
    use tokio::sync::broadcast::error::RecvError;

    let cancelled = exchange.cancellation();
    let ended = slot.ended();
    let work = async {
        let notices = app.notices()?.clone();
        let reference = app.session_reference(&params).await?;
        let harness = occipital_app_reader::page::optional_transcript_harness(&params)
            .map_err(|error| ReadError::new(error.code, error.message))?;
        let mut arrivals = notices.arrivals();
        let followed = app
            .resolver
            .watch(&reference.session, harness, app.display.clone())
            .await?;
        let _lease = followed.lease;
        let emit = |notice: Value| {
            let body = notice.to_string().into_bytes();
            exchange.emit(body)
        };
        if emit(serde_json::json!({"callKeys": []})).await.is_err() {
            return Ok(());
        }
        let hinting = async {
            loop {
                let mut call_keys = BTreeSet::new();
                let mut gathering: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;
                loop {
                    let next = match gathering.as_mut() {
                        None => arrivals.recv().await,
                        Some(deadline) => tokio::select! {
                            _ = deadline => break,
                            next = arrivals.recv() => next,
                        },
                    };
                    match next {
                        // Filed under the runner that minted the call's key, which
                        // for a call moved here isn't this session's runner.
                        Ok(arrived) => {
                            if arrived.session == reference.session {
                                call_keys.insert(arrived.call_key);
                            }
                        }
                        // Behind or closing: end, and the reopened watch starts over.
                        Err(RecvError::Lagged(_) | RecvError::Closed) => return Ok(()),
                    }
                    if gathering.is_none() && !call_keys.is_empty() {
                        gathering = Some(Box::pin(tokio::time::sleep(GATHER)));
                    }
                }
                if emit(serde_json::json!({ "callKeys": call_keys }))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
        };
        tokio::select! {
            biased;
            _ = source_lost(followed.live) => Ok(()),
            result = hinting => result,
        }
    };
    let result: Result<(), ReadError> = tokio::select! {
        biased;
        _ = signalled(ended) => Ok(()),
        _ = cancelled.cancelled() => Ok(()),
        result = work => result,
    };
    drop(slot);
    match result {
        Ok(()) => HandlerOutcome::Streamed,
        Err(error) => error_outcome(&error),
    }
}

/// A stop interrupts source reads and stalled writes, not just the loop's idle wait.
pub(super) async fn serve(
    app: Arc<AppReader>,
    binding: Option<RouteBinding>,
    method: String,
    params: Value,
    exchange: Box<dyn Exchange>,
    correlation: String,
    slot: WatchSlot,
) -> HandlerOutcome {
    let cancelled = exchange.cancellation();
    let mut host = Watch {
        display: app.display.runner("broca"),
        app,
        binding,
        params,
        exchange,
        ended: slot.ended(),
        cancelled: cancelled.clone(),
        source: None,
        quiet: watch::channel(0).0,
        notices: std::sync::atomic::AtomicU32::new(0),
        queue_lists: std::sync::atomic::AtomicU32::new(0),
        tool_frames: std::sync::atomic::AtomicU32::new(0),
        message_frames: std::sync::atomic::AtomicU32::new(0),
        text_frames: std::sync::atomic::AtomicU32::new(0),
    };
    let ended = slot.ended();
    let started = std::time::Instant::now();
    let logged_correlation = correlation.clone();
    // Set once the session resolved and the watch started, so only a watch that
    // ran logs its end; a refused opening is logged by its request line.
    let opened = std::sync::atomic::AtomicBool::new(false);
    // Subscribed before the watch starts, so an outcome settled while the session
    // is still being resolved is not missed.
    let late = host.app.sends.late_outcomes();
    // Only a watch that opted in gets a notice for a list change alone: a phone build
    // that predates it ends a watch on a notice kind it doesn't know.
    let queue_changes = (host.params["acceptQueuedSends"] == Value::Bool(true))
        .then(|| host.app.sends.queue_changes());
    let work = async {
        let selection = if method == DISPLAY_WATCH {
            let unreadable = |code: &str, message: String| {
                refused_opening(
                    &method,
                    &host.params,
                    &super::watch_caller(host.binding.as_ref()),
                    code,
                    &message,
                );
                (code.to_owned(), message, None)
            };
            let request = DisplayReadRequest::parse(&host.params)
                .map_err(|e| unreadable(e.code, e.message))?;
            let harness = occipital_app_reader::page::optional_transcript_harness(&host.params)
                .map_err(|e| unreadable(e.code, e.message))?;
            Some((request.session.to_owned(), harness.map(str::to_string)))
        } else {
            occipital_app_reader::page::PageRequest::parse(&host.params)
                .ok()
                .map(|request| (request.session_id, request.requested_harness))
        };
        let watched = selection.as_ref().map(|(session, _)| session.clone());
        let source_watch = if let Some((session, harness)) = selection {
            // A watch is logged once, for its opening: the session's resolution, which
            // either starts the watch or ends it at once with the refusal.
            let resolver = host.app.resolver.clone();
            let display = host.app.display.clone();
            super::observe::request(&method, &session, correlation, async {
                let opened = resolver.watch(&session, harness.as_deref(), display).await;
                if let Err(error) = &opened {
                    super::observe::refused(error.code, &error.message);
                }
                opened
            })
            .await
            .map_err(|e| (e.code.to_owned(), e.message, e.detail))?
        } else {
            super::SourceWatch::default()
        };
        if let Some(display) = source_watch.display {
            host.display = display;
        }
        host.source = source_watch.source;
        let _lease = source_watch.lease;
        opened.store(true, std::sync::atomic::Ordering::Relaxed);
        let running = async {
            if method == DISPLAY_WATCH {
                return display_watch::run(&host, host.params.clone())
                    .await
                    .map_err(|e| (e.code.to_owned(), e.message, None));
            }
            match transcript_watch::run(&host, &host.params).await {
                TranscriptWatchEnd::Streamed => Ok(()),
                TranscriptWatchEnd::Error { code, message } => Err((code, message, None)),
                TranscriptWatchEnd::Refused(e) => Err((e.code.to_owned(), e.message, e.detail)),
            }
        };
        let forwarding = async {
            match (method == DISPLAY_WATCH, watched) {
                (false, Some(session)) => forward_late(&host, late, queue_changes, &session).await,
                _ => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            _ = source_lost(source_watch.live) => Ok(()),
            result = running => result,
            never = forwarding => match never {},
        }
    };
    // Keep independent receivers: `work` may be borrowing the host mutably during resolution.
    let (end, result) = tokio::select! {
        biased;
        _ = signalled(ended) => ("route_ended", Ok(())),
        _ = cancelled.cancelled() => ("cancelled", Ok(())),
        result = work => (if result.is_ok() { "stream_ended" } else { "refused" }, result),
    };
    drop(slot);
    // One line per watch that ran: when the app's view of a chat opened (its
    // duration back from now), how it ended, and how many notices reached it,
    // so a missed update can be told apart from one never sent. It also names
    // what the app opted in to (frames, and `heldCopy`, the id naming which
    // copy of the chat this app holds, with whether its claim named one) and
    // which view it read, since a client that never asks for one
    // looks the same as one whose request was dropped.
    if opened.load(std::sync::atomic::Ordering::Relaxed) {
        let session = host.params["session"].as_str().unwrap_or_default();
        let asked = |member: &str| host.params[member] == Value::Bool(true);
        let load = |counter: &std::sync::atomic::AtomicU32| {
            counter.load(std::sync::atomic::Ordering::Relaxed)
        };
        let caller = super::watch_caller(host.binding.as_ref());
        tracing::info!(method = %method, session = %session, correlation = %logged_correlation,
            caller = %caller,
            duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            notices = load(&host.notices),
            queue_lists = load(&host.queue_lists),
            accept_tool_frames = asked("acceptToolFrames"),
            accept_message_frames = asked("acceptMessageFrames"),
            accept_ordered_frames = asked("acceptOrderedFrames"),
            accept_held_copy = asked("acceptHeldCopy"),
            held_copy_claim = host.params["claim"]["heldCopy"].is_string(),
            view = host.params["view"].as_str().unwrap_or("full"),
            tool_frames = load(&host.tool_frames),
            message_frames = load(&host.message_frames),
            text_frames = load(&host.text_frames),
            end, "app watch ended");
    }
    match result {
        Ok(()) => HandlerOutcome::Streamed,
        Err((code, message, detail)) => detailed_error(&code, &message, detail),
    }
}

#[async_trait]
impl TranscriptWatchHost for Watch {
    type Refusal = ReadError;

    async fn read(&self, params: Value) -> Result<Value, ReadError> {
        self.app
            .reader
            .read_for_watch(self.source.as_deref(), params)
            .await
    }

    fn trimmed_newest(
        &self,
        session: &str,
        version: &str,
        newest: &Value,
        fits: &mut (dyn FnMut(&Value) -> bool + Send),
    ) -> Option<(NewestPageFit, Option<String>)> {
        self.app
            .reader
            .trimmed_newest(session, version, newest, fits)
    }

    fn subscribe_changes(&self, _: &str) -> watch::Receiver<u64> {
        self.source
            .as_ref()
            .map_or_else(|| self.quiet.subscribe(), |source| source.changes())
    }

    fn readmit(&self) -> Result<Value, ReadError> {
        admit(self.binding.as_ref(), super::TRANSCRIPT_PAGE)?;
        Ok(self.params.clone())
    }

    async fn emit(&self, body: Vec<u8>) -> Result<(), ()> {
        let body = self.with_queued(body).await;
        self.emit_body(body).await
    }
    async fn stopped(&self) {
        self.stop().await;
    }
    fn is_stopped(&self) -> bool {
        *self.ended.borrow() || self.cancelled.is_cancelled()
    }
}

#[async_trait]
impl DisplayWatchHost for Watch {
    async fn read(&self, params: Value) -> Result<DisplayReadReply, DisplayReadError> {
        let request = DisplayReadRequest::parse(&params)?;
        Ok(request.read(self.display.projection(request.session).as_deref()))
    }
    fn projection(&self, session: &str) -> Option<Arc<DisplayProjection>> {
        self.display.projection(session)
    }
    fn projection_changes(&self, session: &str) -> watch::Receiver<u64> {
        self.display.changes(session)
    }
    fn readmit(&self) -> Result<(), DisplayReadError> {
        admit(self.binding.as_ref(), super::DISPLAY_READ)
            .map(|_| ())
            .map_err(|e| DisplayReadError {
                code: e.code,
                message: e.message,
            })
    }
    async fn emit(&self, body: Vec<u8>) -> Result<(), DisplayWatchStopped> {
        let frames = frames_in(&body);
        let bytes = body.len();
        self.emit_body(body)
            .await
            .map_err(|_| DisplayWatchStopped)?;
        // Off unless asked for (`CK_LOG=…,live=debug`): when each notice
        // went out and what it held, to tell a runner that sends words in
        // one piece from a watch that sends them late.
        tracing::debug!(target: "live", session = %self.params["session"].as_str().unwrap_or_default(),
            tools = frames.tools, messages = frames.messages, texts = frames.texts,
            text_bytes = frames.text_bytes, bytes, "display watch notice sent");
        self.tool_frames
            .fetch_add(frames.tools, std::sync::atomic::Ordering::Relaxed);
        self.message_frames
            .fetch_add(frames.messages, std::sync::atomic::Ordering::Relaxed);
        self.text_frames
            .fetch_add(frames.texts, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    async fn stopped(&self) {
        self.stop().await;
    }
}

#[cfg(test)]
mod page_log_tests {
    use super::{page_answer, page_read};
    use serde_json::json;

    /// Each kind of page read, and each kind of answer, as the log line names
    /// it: the claim's verdict with the rows it sent back.
    #[test]
    fn a_page_read_s_log_names_the_read_its_answer_and_rows() {
        let claim =
            json!({"session":"s", "claim":{"sinceMessageId":"m1", "heldVersion":"history:1"}});
        let cases = [
            (
                json!({"session":"s"}),
                json!({"messages":[{}, {}]}),
                "read=newest result=page rows=2",
            ),
            (
                json!({"session":"s", "activityToken":"t"}),
                json!({"unchanged":true}),
                "read=newest result=unchanged rows=0",
            ),
            (
                json!({"session":"s", "beforeOrdinal":40, "view":"simple"}),
                json!({"messages":[{}]}),
                "read=older view=simple result=page rows=1",
            ),
            (
                json!({"session":"s", "messageOrdinal":7}),
                json!({"messages":[{}]}),
                "read=exact result=page rows=1",
            ),
            (
                json!({"session":"s", "aroundMessageId":"m3"}),
                json!({"messages":[]}),
                "read=positioned result=page rows=0",
            ),
            (
                claim.clone(),
                json!({"claim":"matched", "newTurns":[{}, {}, {}]}),
                "read=claim result=matched rows=3",
            ),
            (
                claim,
                json!({"claim":"diverged", "resync":{"messages":[{}]}}),
                "read=claim result=diverged rows=1",
            ),
        ];
        for (params, reply, line) in cases {
            assert_eq!(page_answer(&page_read(&params), &reply), line, "{params}");
        }
    }
}
