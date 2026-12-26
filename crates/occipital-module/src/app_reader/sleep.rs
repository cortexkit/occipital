//! Whether the person put a chat's agent to sleep. A sleeping agent gets nothing
//! until it wakes, so a message this module still keeps waits as well
//! (`send::resend`). Prefrontal keeps the Sleep and is asked for it.

use serde::Deserialize;
use serde_json::{json, Value};
use subc_client_rs::CallError;

use super::resolve::SessionRef;
use super::ReadError;

const SLEEP: &str = "agent.sleep";

/// Why a kept message waits, in the apps' list.
pub(super) const ASLEEP: &str = "agent_asleep";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Sleep {
    pub asleep: bool,
    /// Since when, where prefrontal says it.
    #[serde(default)]
    pub since_ms: Option<i64>,
}

pub(super) fn request(chat: &SessionRef, harness: &str) -> Value {
    json!({"method": SLEEP, "params": {"runner": chat.runner, "harness": harness,
        "session": chat.session}})
}

/// Prefrontal's answer, or `None` from an older one without this read. Any other
/// failure may pass, so this module asks again.
pub(super) fn of(answer: Result<Vec<u8>, CallError>) -> Result<Option<Sleep>, ReadError> {
    let unclear =
        |why: String| ReadError::new("provider_unavailable", format!("prefrontal {SLEEP}: {why}"));
    let bytes = match answer {
        Ok(bytes) => bytes,
        Err(CallError::Module(body)) if body.code == "unknown_method" => return Ok(None),
        Err(error) => return Err(unclear(error.to_string())),
    };
    let answer = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
    serde_json::from_value(answer["result"].clone())
        .map(Some)
        .map_err(|error| unclear(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefrontals_answers_are_read() {
        let answer = |value: Value| of(Ok(json!({"result": value}).to_string().into_bytes()));
        let asleep = answer(json!({"asleep": true, "since_ms": 7, "later": 1}));
        let expected = Sleep {
            asleep: true,
            since_ms: Some(7),
        };
        assert_eq!(asleep.unwrap(), Some(expected));
        let awake = answer(json!({"asleep": false})).unwrap().unwrap();
        assert!(!awake.asleep && awake.since_ms.is_none());
        assert!(answer(json!({})).is_err());
        let refused = |code: &str| {
            of(Err(CallError::Module(subc_protocol::ErrorBody::new(
                code, "no",
            ))))
        };
        assert_eq!(refused("unknown_method").unwrap(), None);
        assert!(refused("unavailable").is_err());
    }
}
