//! The chats an agent had before the one it has now. When an agent changes its
//! harness, its history goes on in a new session on another runner, so what
//! this module keeps under the old session's name, such as the messages that
//! were never delivered, has to follow. Prefrontal keeps each such switch.

use serde::Deserialize;
use serde_json::{json, Value};
use subc_client_rs::CallError;

use super::ReadError;

/// Prefrontal's read of an agent's committed harness switches, newest last.
const CHAT_SWITCHES: &str = "agent.chat_switches";

/// A chat as its runner names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Place {
    pub harness: String,
    pub session: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Switch {
    pub from: Place,
    pub to: Place,
}

pub(super) fn request(agent: &str) -> Value {
    json!({"method": CHAT_SWITCHES, "params": {"agent_id": agent}})
}

/// The switches in prefrontal's answer. An older prefrontal without this read
/// counts as knowing none. Any other failure may pass, so this module asks
/// again.
pub(super) fn of(answer: Result<Vec<u8>, CallError>) -> Result<Vec<Switch>, ReadError> {
    let unclear = |why: String| {
        ReadError::new(
            "provider_unavailable",
            format!("prefrontal {CHAT_SWITCHES}: {why}"),
        )
    };
    let bytes = match answer {
        Ok(bytes) => bytes,
        Err(CallError::Module(body)) if body.code == "unknown_method" => return Ok(Vec::new()),
        Err(error) => return Err(unclear(error.to_string())),
    };
    let answer = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
    serde_json::from_value(answer["result"]["switches"].clone())
        .map_err(|error| unclear(error.to_string()))
}

/// The chats whose history went on in `now`, through any number of switches,
/// newest first.
pub(super) fn places_before(switches: &[Switch], now: &Place) -> Vec<Place> {
    let mut chats = vec![now];
    for switch in switches.iter().rev() {
        if chats.contains(&&switch.to) && !chats.contains(&&switch.from) {
            chats.push(&switch.from);
        }
    }
    chats.into_iter().skip(1).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn before(switches: &[Switch], now: &Place) -> Vec<String> {
        let earlier = places_before(switches, now).into_iter();
        earlier.map(|chat| chat.session).collect()
    }

    fn place(harness: &str, session: &str) -> Place {
        Place {
            harness: harness.into(),
            session: session.into(),
        }
    }

    #[test]
    fn a_chats_earlier_ones_are_found_through_every_switch() {
        let (a, b, c) = (
            place("opencode2", "a"),
            place("pi", "b"),
            place("broca", "c"),
        );
        let other = (place("pi", "x"), place("broca", "y"));
        let switch = |from: &Place, to: &Place| Switch {
            from: from.clone(),
            to: to.clone(),
        };
        let there = [switch(&a, &b), switch(&other.0, &other.1), switch(&b, &c)];
        assert_eq!(before(&there, &c), ["b", "a"]);
        assert_eq!(before(&there, &b), ["a"]);
        assert!(before(&there, &a).is_empty());
        // Back into a chat of its own past, which isn't earlier than itself.
        let back = [switch(&a, &b), switch(&b, &a)];
        assert_eq!(before(&back, &a), ["b"]);
    }

    /// Prefrontal's own recordings: what its operation is asked and answers.
    #[test]
    fn prefrontals_recorded_answers_are_read() {
        let third = place("opencode2", "ses_third");
        let second = place("claude-code", "ses_second");
        for (name, now, earlier) in [
            ("never-switched", &second, &[][..]),
            ("one-switch", &second, &["ses_first"][..]),
            ("there-and-back", &second, &["ses_first"][..]),
            ("there-and-back", &third, &["ses_second", "ses_first"][..]),
        ] {
            let folder = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/prefrontal-chat-switches-v1"
            );
            let told = std::fs::read(format!("{folder}/{name}.json")).unwrap();
            let told: Value = serde_json::from_slice(&told).unwrap();
            assert_eq!(told["request"], request("agent_example_switches"));
            let answer = of(Ok(told["reply"].to_string().into_bytes())).unwrap();
            assert_eq!(before(&answer, now), earlier, "{name}");
        }
    }

    #[test]
    fn prefrontals_answer_names_the_switches_or_none() {
        let told = json!({"result": {"switches": [{
            "from": {"runner": "thalamus-harness", "harness": "opencode2", "session": "a"},
            "to": {"runner": "broca", "harness": "broca", "session": "b"},
            "committed_at_ms": 5}]}});
        let switches = of(Ok(told.to_string().into_bytes())).unwrap();
        assert_eq!(before(&switches, &place("broca", "b")), ["a"]);
        let refused = |code: &str| {
            let body = subc_protocol::ErrorBody::new(code, "no");
            of(Err(CallError::Module(body)))
        };
        assert!(refused("unknown_method").unwrap().is_empty());
        assert_eq!(refused("busy").unwrap_err().code, "provider_unavailable");
        let unclear = of(Ok(b"{}".to_vec()));
        assert_eq!(unclear.unwrap_err().code, "provider_unavailable");
    }
}
