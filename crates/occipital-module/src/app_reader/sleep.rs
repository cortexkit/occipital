//! Whether the person put a chat's agent to sleep. A sleeping agent gets nothing
//! until it wakes, so a message this module still keeps waits as well
//! (`send::resend`). Prefrontal keeps the Sleep and is asked for it. It is also told
//! when the person writes to a chat, which ends a Sleep that began before.

use serde::Deserialize;
use serde_json::{json, Value};
use subc_client_rs::CallError;

use super::resolve::SessionRef;
use super::ReadError;

const SLEEP: &str = "agent.sleep";
const PERSON_WROTE: &str = "agent.person_wrote";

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

pub(super) fn wrote_request(chat: &SessionRef, harness: &str, written_at: i64) -> Value {
    json!({"method": PERSON_WROTE, "params": {"runner": chat.runner, "harness": harness,
        "session": chat.session, "written_at_ms": written_at}})
}

/// Whether prefrontal heard that the person wrote. An older one without this call
/// never will, and the app wakes the agent itself then.
pub(super) fn was_told(answer: Result<Vec<u8>, CallError>) -> Result<(), ReadError> {
    match answer {
        Ok(_) => Ok(()),
        Err(CallError::Module(body)) if body.code == "unknown_method" => Ok(()),
        Err(error) => Err(ReadError::new(
            "provider_unavailable",
            format!("prefrontal {PERSON_WROTE}: {error}"),
        )),
    }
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

    /// Prefrontal's own recordings, in `tests/data/prefrontal-agent-sleep-v1`.
    #[test]
    fn prefrontals_recordings_are_asked_for_and_read() {
        let recorded = |name: &str| -> Value {
            let folder = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/prefrontal-agent-sleep-v1"
            );
            let file = std::fs::read(format!("{folder}/{name}.json")).unwrap();
            serde_json::from_slice(&file).unwrap()
        };
        for (name, since) in [
            ("asleep", Some(1_798_000_000_000)),
            ("awake", None),
            ("without-a-fonso", None),
        ] {
            let told = recorded(name);
            let of_chat = |member: &str| told["request"]["params"][member].as_str().unwrap();
            let chat = SessionRef {
                runner: of_chat("runner").into(),
                session: of_chat("session").into(),
            };
            assert_eq!(
                request(&chat, of_chat("harness")),
                told["request"],
                "{name}"
            );
            let sleep = of(Ok(told["reply"].to_string().into_bytes()))
                .unwrap()
                .unwrap();
            assert_eq!(
                (sleep.asleep, sleep.since_ms),
                (since.is_some(), since),
                "{name}"
            );
        }
        let refused = recorded("wrong-request")["reply"]["error"].clone();
        let refused = subc_protocol::ErrorBody::new(refused["code"].as_str().unwrap(), "no");
        assert!(of(Err(CallError::Module(refused))).is_err());
    }

    #[test]
    fn a_failed_call_is_repeated_and_an_older_prefrontal_is_not_asked_again() {
        let refused = |code: &str| {
            was_told(Err(CallError::Module(subc_protocol::ErrorBody::new(
                code, "no",
            ))))
        };
        assert!(was_told(Ok(Vec::new())).is_ok());
        assert!(refused("unknown_method").is_ok());
        assert!(refused("unavailable").is_err());
    }
}
