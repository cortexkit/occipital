//! Tool display data (`tool-display/v1`): what tool providers write for their
//! calls after answering them, kept for the apps' rows and pages.
//!
//! Providers write records, details and completions here; the app reader
//! serves them beside transcript pages, joined to calls only through views the
//! writer itself serves for the call's pin.

pub mod app;
pub mod call_pins;
pub mod daemon;
pub mod model_names;
pub mod pull;
pub mod store;
pub mod views;

use std::sync::Arc;

use cortexkit_role_tool_display::{check_writer, DisplayWrite, InvalidParams, WriteReply};
use serde::de::DeserializeOwned;
use serde_json::Value;
use subc_client_rs::HandlerOutcome;
use subc_protocol::{ErrorBody, Principal};

use store::DisplayStore;

/// The display store, once HELLO_ACK has named the module's data folder.
#[derive(Clone)]
pub enum State {
    Open(Arc<DisplayStore>),
    /// The file couldn't be opened. Display data is never needed to serve a
    /// chat, so the module goes on without it and refuses writes.
    Failed(String),
}

/// Serve one `display.write` named request. `writer` is the route's attested
/// opener, `None` before the daemon stamped one; `arguments` are the request's.
/// The store write runs off the async workers, since a detail can be 3 MiB.
/// A newly stored write asks `views` for its writer's view of the pin, so the
/// view is usually kept before any app reads the call, and is announced to
/// `hints`, so a records watch on the call's session tells its app.
pub async fn write(
    state: Option<&State>,
    views: Option<&views::Fetcher>,
    hints: Option<&tokio::sync::broadcast::Sender<app::Hint>>,
    writer: Option<Principal>,
    arguments: &Value,
) -> HandlerOutcome {
    match store_write(state, views, hints, writer, arguments).await {
        Ok(reply) => match serde_json::to_vec(&reply) {
            Ok(bytes) => HandlerOutcome::Response(bytes),
            Err(error) => refused(ErrorBody::new("internal", error.to_string())),
        },
        Err(refusal) => refused(refusal),
    }
}

/// Store one write's `arguments` (`display.write`'s params) as `writer`'s,
/// whichever way they arrived: pushed by `display.write`, or read back from the
/// writer with `display.read` after its bus event ([`pull`]).
pub(crate) async fn store_write(
    state: Option<&State>,
    views: Option<&views::Fetcher>,
    hints: Option<&tokio::sync::broadcast::Sender<app::Hint>>,
    writer: Option<Principal>,
    arguments: &Value,
) -> Result<WriteReply, ErrorBody> {
    let store = match state {
        // Before HELLO_ACK: the contract's retryable refusal for a server that
        // isn't ready, which a provider may also skip.
        None => return Err(cortexkit_role_tool_display::not_ready()),
        Some(State::Failed(reason)) => {
            return Err(ErrorBody::new(
                "provider_unavailable",
                format!("display store unavailable: {reason}"),
            ))
        }
        Some(State::Open(store)) => store.clone(),
    };
    let writer = writer.unwrap_or(Principal::Unverified);
    check_writer(&writer)?;
    let write = params(arguments)?;
    let pin = write.schema_pin.clone();
    let call_key = write.call_key.clone();
    // A `say` message record draws through no provider's view.
    let wants_view = write.kind != cortexkit_role_tool_display::DisplayKind::Message;
    let runner = match &write.runner {
        Principal::Reserved { module_id } => Some(module_id.clone()),
        _ => None,
    };
    let module = match &writer {
        Principal::Reserved { module_id } => module_id.clone(),
        _ => String::new(),
    };
    // Live output is announced with its `seq`, so a watch can name the
    // newest body without anyone reading it.
    let live_seq = (write.kind == cortexkit_role_tool_display::DisplayKind::Live)
        .then(|| cortexkit_role_tool_display::schema::validate_live(&write.body).ok())
        .flatten();
    let stored =
        tokio::task::spawn_blocking(move || store.write(&writer, &write, store::now_ms())).await;
    if let Ok(Ok(WriteReply::Stored)) = &stored {
        if let Some(views) = views.filter(|_| wants_view) {
            views.want(&module, &pin);
        }
        if let (Some(hints), Some(runner)) = (hints, runner) {
            // No watch open is no one to tell, not a failure.
            let _ = hints.send(match live_seq {
                Some(seq) => app::Hint::Live {
                    runner,
                    call_key,
                    seq,
                },
                None => app::Hint::Write { runner, call_key },
            });
        }
    }
    match stored {
        Ok(result) => result,
        Err(error) => Err(ErrorBody::new("internal", error.to_string())),
    }
}

/// Decode the write's params one member at a time, so a refusal names the
/// first member that is missing or malformed, as `invalid_params` requires.
/// Unknown members are ignored.
fn params(arguments: &Value) -> Result<DisplayWrite, ErrorBody> {
    fn member<T: DeserializeOwned>(arguments: &Value, field: &str) -> Result<T, ErrorBody> {
        arguments
            .get(field)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .ok_or_else(|| InvalidParams::new(field).refusal())
    }
    Ok(DisplayWrite::new(
        member(arguments, "runner")?,
        member::<String>(arguments, "call_key")?,
        member(arguments, "kind")?,
        member::<String>(arguments, "schema_pin")?,
        member(arguments, "body")?,
    ))
}

/// Log a `display.write` this module refused, at most once a minute for each
/// writer, kind and code. The refusal goes back to the writer as an error,
/// and a writer that doesn't log it would leave its records missing without a
/// trace anywhere. The line names the writer (the route's opener as the
/// daemon stamped it), the write's kind, the code and the call key, an id;
/// never the body or the refusal's message.
pub(crate) fn write_refused(
    writer: Option<&Principal>,
    arguments: &Value,
    outcome: &HandlerOutcome,
) {
    type Seen = std::collections::HashMap<String, std::time::Instant>;
    static LAST: std::sync::OnceLock<std::sync::Mutex<Seen>> = std::sync::OnceLock::new();
    let code = match outcome {
        HandlerOutcome::Error { code, .. } | HandlerOutcome::ErrorWithDetail { code, .. } => code,
        _ => return,
    };
    let writer = match writer {
        Some(Principal::Reserved { module_id }) => format!("reserved:{module_id}"),
        Some(Principal::Direct) => "direct".to_owned(),
        Some(Principal::Unverified) | None => "unverified".to_owned(),
    };
    let kind = arguments
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let call_key = arguments
        .get("call_key")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let key = format!("{writer}|{kind}|{code}");
    let minute = std::time::Duration::from_secs(60);
    let now = std::time::Instant::now();
    let mut last = LAST
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if last
        .get(&key)
        .is_some_and(|at| now.duration_since(*at) < minute)
    {
        return;
    }
    // Writers seen over a minute ago may log again anyway. A burst of more
    // distinct writers than the map holds logs each one without recording it,
    // so the writers already recorded keep their throttle.
    last.retain(|_, at| now.duration_since(*at) < minute);
    if last.len() < 256 {
        last.insert(key, now);
    }
    tracing::warn!(
        writer = writer.as_str(),
        kind,
        code = code.as_str(),
        call_key,
        "display write refused"
    );
}

pub(crate) fn refused(error: ErrorBody) -> HandlerOutcome {
    match error.detail {
        Some(detail) => HandlerOutcome::ErrorWithDetail {
            code: error.code,
            message: error.message,
            detail,
        },
        None => HandlerOutcome::Error {
            code: error.code,
            message: error.message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reserved(module: &str) -> Principal {
        Principal::Reserved {
            module_id: module.into(),
        }
    }

    /// `runner` is subc-protocol's `Principal` in its own serde form, written
    /// out here as literal bytes so a writer that hand-builds another spelling
    /// is caught: it is refused, naming the member.
    #[test]
    fn the_runner_is_decoded_as_subc_protocol_writes_a_principal() {
        let write = |runner: serde_json::Value| {
            params(&json!({
                "runner": runner,
                "call_key": "call-1",
                "kind": "record",
                "schema_pin": "tp1:bash:0123:1",
                "body": {"durationMs": 5, "outcome": "success"},
            }))
        };
        let decoded = write(json!({"kind": "reserved", "module_id": "broca"})).unwrap();
        assert_eq!(decoded.runner, reserved("broca"));
        let refused = write(json!({"reserved": {"module_id": "broca"}})).unwrap_err();
        assert_eq!(refused.code, "invalid_params");
        assert_eq!(refused.detail, Some(json!({"field": "runner"})));
    }

    /// Only a newly stored write asks for its writer's view of the pin and is
    /// announced to records watches: a repeat already was, and a refused write
    /// stored nothing.
    #[tokio::test]
    async fn a_newly_stored_write_asks_for_its_writer_s_view() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-display-wants");
        let descriptor = crate::store::tests::descriptor(&dir);
        let state = State::Open(Arc::new(
            store::DisplayStore::open(&descriptor, dir.path()).unwrap(),
        ));
        let (queue, mut wanted) = tokio::sync::mpsc::channel(8);
        let fetcher = views::Fetcher::from_queue(queue);
        let arguments = json!({
            "runner": serde_json::to_value(reserved("broca")).unwrap(),
            "call_key": "call-1",
            "kind": "record",
            "schema_pin": "tp1:bash:0123:1",
            "body": {"durationMs": 5, "outcome": "success"},
        });
        let (hints, mut announced) = tokio::sync::broadcast::channel(8);
        for writer in [reserved("aft"), reserved("aft"), Principal::Direct] {
            write(
                Some(&state),
                Some(&fetcher),
                Some(&hints),
                Some(writer),
                &arguments,
            )
            .await;
        }
        assert_eq!(
            wanted.try_recv().unwrap(),
            views::Want::Writer("aft".to_owned(), "tp1:bash:0123:1".to_owned())
        );
        assert!(wanted.try_recv().is_err());
        assert_eq!(
            announced.try_recv().unwrap(),
            app::Hint::Write {
                runner: "broca".into(),
                call_key: "call-1".into()
            }
        );
        assert!(announced.try_recv().is_err());
    }

    /// Joining a notice record asks the fetcher about its view whether or not
    /// one is kept, so a kept view is fetched again when due, as `display.views`
    /// asks for a pin, and records join against the writer's current schema.
    #[test]
    fn joining_a_notice_record_asks_about_its_view_when_kept() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-display-notice-wants");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(store::DisplayStore::open(&descriptor, dir.path()).unwrap());
        let key = "nv1:colliculus:hand_off:1";
        let kept = store::ViewState::View {
            manifest: b"{}".to_vec(),
            input_schema: b"{}".to_vec(),
        };
        store.keep_view("colliculus", key, &kept, "1.0", 1).unwrap();
        let (queue, mut wanted) = tokio::sync::mpsc::channel(8);
        let (hints, _) = tokio::sync::broadcast::channel(8);
        let display = app::ToolDisplay::new(store, Some(views::Fetcher::from_queue(queue)), hints);
        for writer in ["colliculus", "aft"] {
            display.serves_notice_view(writer, key);
            assert_eq!(
                wanted.try_recv().unwrap(),
                views::Want::Writer(writer.to_owned(), key.to_owned())
            );
        }
        assert!(wanted.try_recv().is_err());
    }

    /// Asking an app for views asks the fetcher about each writer with a kept
    /// answer for the pin, so one due again is fetched, including a writer
    /// whose catalog didn't hold the pin, since its view may carry the tool.
    #[tokio::test]
    async fn reading_views_asks_about_each_kept_answer() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-display-view-wants");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(store::DisplayStore::open(&descriptor, dir.path()).unwrap());
        let pin = "tp1:bash:0123:1";
        for (writer, state) in [
            ("aft", store::ViewState::Unknown),
            ("core", store::ViewState::NotInCatalog),
        ] {
            store.keep_view(writer, pin, &state, "1.0", 1).unwrap();
        }
        let (queue, mut wanted) = tokio::sync::mpsc::channel(8);
        let (hints, _) = tokio::sync::broadcast::channel(8);
        let display = Arc::new(app::ToolDisplay::new(
            store,
            Some(views::Fetcher::from_queue(queue)),
            hints,
        ));
        display.views(&json!({"pins": [pin]})).await.unwrap();
        for writer in ["aft", "core"] {
            assert_eq!(
                wanted.try_recv().unwrap(),
                views::Want::Writer(writer.to_owned(), pin.to_owned())
            );
        }
        assert!(wanted.try_recv().is_err());
    }
}
