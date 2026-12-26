//! One message read whole: `session.transcript_page {session, harness?,
//! messageOrdinal}`, for a page that shows a call with everything it was given
//! and answered. The chat list ([`crate::chat_list`]) serves the rest of a
//! chat, with long parts shortened.

use serde_json::{json, Value};

use crate::source::{accepts, Anchor, Head, ReadError, TranscriptSource};

/// Leave space for framing below the transport's four MiB ceiling.
pub const MAX_REPLY_BODY_BYTES: usize = 4_194_304 - 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRequest {
    pub session: String,
    pub harness: Option<String>,
    pub ordinal: u64,
}

impl MessageRequest {
    pub fn parse(params: &Value) -> Result<Self, ReadError> {
        let harness = optional_transcript_harness(params)?.map(str::to_owned);
        let ordinal = params["messageOrdinal"]
            .as_u64()
            .filter(|ordinal| *ordinal < i64::MAX as u64)
            .ok_or_else(|| invalid("messageOrdinal must be a message's number"))?;
        Ok(Self {
            session: required_session(params, "session.transcript_page")?,
            harness,
            ordinal,
        })
    }
}

/// The message with everything it holds (`fullContent: true`). While it can't
/// be read whole, such as before each of its calls has answered, it comes
/// shortened, with `fullContentUnavailable` saying why.
pub async fn read(
    source: &dyn TranscriptSource,
    request: &MessageRequest,
) -> Result<Value, ReadError> {
    assert_transcript_harness(request.harness.as_deref(), source.harness())?;
    let head = source.head().await?;
    let ordinal = request.ordinal;
    let mut reply = match source.exact(&Anchor::Ordinal(ordinal)).await {
        Ok(Some(row)) if row.ordinal == Some(ordinal) => {
            json!({"messages": [row.value()?], "fullContent": true})
        }
        Err(error) if error.code != "full_content_unavailable" => return Err(error),
        unavailable => {
            let reason = match unavailable {
                Err(error) => error.message,
                _ => format!("source no longer contains message [{ordinal}]"),
            };
            let shortened = source.after(ordinal.saturating_sub(1), 1).await?.page.rows;
            let rows = shortened
                .into_iter()
                .filter(|row| row.ordinal == Some(ordinal))
                .map(|row| row.value())
                .collect::<Result<Vec<_>, _>>()?;
            json!({"messages": rows, "fullContentUnavailable": reason})
        }
    };
    let after = source.head().await?;
    if (after.history_version, &after.incarnation) != (head.history_version, &head.incarnation) {
        // The message may be of the history after the change, and the reply would
        // name the one before.
        return Err(ReadError::new(
            "observation_unstable",
            "the history changed during the read",
        ));
    }
    describe(&mut reply, &after);
    if let Some((activity, at)) = source.activity() {
        reply["activity"] = json!(activity);
        reply["activityAtMs"] = json!(at);
    }
    check_reply_size(serde_json::to_vec(&reply).map_or(usize::MAX, |body| body.len()))?;
    Ok(reply)
}

fn describe(reply: &mut Value, head: &Head) {
    // The apps take this reply for a page, which says how far back it goes.
    reply["reachedStart"] = json!(true);
    if let Some(version) = head.history_version {
        reply["historyVersion"] = json!(version);
    }
    accepts(reply, head);
}

fn invalid(message: impl Into<String>) -> ReadError {
    ReadError::new("invalid_request", message)
}

pub fn required_session(params: &Value, method: &str) -> Result<String, ReadError> {
    params["session"]
        .as_str()
        .filter(|session| !session.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| invalid(format!("{method} requires a non-empty string 'session'")))
}

pub fn optional_transcript_harness(params: &Value) -> Result<Option<&str>, ReadError> {
    match params.get("harness") {
        None => Ok(None),
        Some(Value::String(harness))
            if matches!(
                harness.as_str(),
                "opencode2" | "claude-code" | "broca" | "pi" | "antigravity"
            ) =>
        {
            Ok(Some(harness))
        }
        Some(Value::String(harness)) => Err(invalid(format!(
            "transcript harness '{harness}' is not served here; the served harnesses are 'opencode2', 'claude-code', 'broca', 'pi' and 'antigravity'"
        ))),
        Some(_) => Err(invalid("transcript harness must be a string when present")),
    }
}

pub fn assert_transcript_harness(
    requested_harness: Option<&str>,
    actual_harness: &str,
) -> Result<(), ReadError> {
    match requested_harness {
        Some(requested) if requested != actual_harness => Err(invalid(format!(
            "transcript harness mismatch: you said {requested}, the session is {actual_harness}"
        ))),
        _ => Ok(()),
    }
}

/// Check the serialized reply body, not a row count or an estimate of its JSON size.
fn check_reply_size(bytes: usize) -> Result<(), ReadError> {
    if bytes > MAX_REPLY_BODY_BYTES {
        return Err(ReadError::new(
            "reply_too_large",
            format!("the message is {bytes} bytes, above the 4 MiB transport limit"),
        ));
    }
    Ok(())
}
