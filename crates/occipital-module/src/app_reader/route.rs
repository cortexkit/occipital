use super::AppReader;
use async_trait::async_trait;
use occipital_app_reader::source::ReadError;
use serde_json::Value;
use std::sync::Arc;
use subc_client_rs::{HandlerOutcome, RequestCtx};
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
            super::observe::synchronous("reply_encode", || match result {
                Ok(value) => result_outcome(value),
                Err(error) => {
                    super::observe::refused(error.code, &error.message);
                    if method == super::chat_list::READ {
                        chat_error(&error)
                    } else {
                        error_outcome(&error)
                    }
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

pub(super) fn chat_error(error: &ReadError) -> HandlerOutcome {
    detailed_error(
        error.code,
        &error.message,
        crate::causes::chat_detail(error),
    )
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
