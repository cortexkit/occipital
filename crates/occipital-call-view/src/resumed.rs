//! A web search resumed after the person approved its spending. The search
//! that waited on the spending card ended refused, and the call that ran it
//! afterwards was given only the resume's id (`{"resume_id": …}`), never the
//! query. Only the resumed call's own record names the query, so an app asks
//! these rules whether a call is one, and words it from that record.

use serde_json::{Map, Value};

/// The tool a resumed search is a call of.
pub const TOOL: &str = "web_search";

/// Whether a call's input asks only to resume a search: it holds the
/// resume's id, a string, and nothing else. The row of such a call has no
/// query to show from its input.
pub fn resumes_only(input: &Map<String, Value>) -> bool {
    input.len() == 1 && input.get("resume_id").is_some_and(Value::is_string)
}

/// Whether `pin` names a web search's view: `tp1:web_search:<digest>:<revision>`,
/// or `tp2:…` where the tool names a version of its own.
/// A record served under another tool's view is not a search's record.
fn web_search_pin(pin: &str) -> bool {
    let mut parts = pin.split(':');
    let (Some("tp1" | "tp2"), Some(TOOL), Some(digest), Some(revision), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    !digest.is_empty()
        && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        && !revision.is_empty()
        && revision.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether the call pinned to `pin` with `input`, of which the chat cut
/// the fields `truncated`, is a resumed web search whose stored record may
/// name its query: its pin names a web search's view, and its whole input
/// asks only to resume.
pub fn is_resumed(pin: &str, input: &Map<String, Value>, truncated: &[String]) -> bool {
    web_search_pin(pin) && truncated.is_empty() && resumes_only(input)
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::*;

    const PIN: &str =
        "tp1:web_search:bb1cb93661317195944ef73b2ab7ac7a7821c50340ad1907e95ab9655e6729e1:2";

    fn input(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn only_an_input_that_asks_to_resume_alone_is_a_resumed_search() {
        let resume = input(json!({"resume_id": "rsm_sample"}));
        assert!(resumes_only(&resume));
        assert!(is_resumed(PIN, &resume, &[]));
        let of_a_version = PIN.replace("tp1:", "tp2:");
        assert!(is_resumed(&of_a_version, &resume, &[]));
        for other in [
            json!({"query": "weather stations"}),
            json!({"resume_id": "rsm_sample", "query": "weather stations"}),
            json!({"resume_id": 7}),
            json!({}),
        ] {
            assert!(!resumes_only(&input(other.clone())), "{other}");
            assert!(!is_resumed(PIN, &input(other.clone()), &[]), "{other}");
        }
        // A cut input may have held more than it shows.
        assert!(!is_resumed(PIN, &resume, &["/resume_id".into()]));
        for pin in [
            "tp1:code_search:3679ba1a9176b57ac0b1d211c5c63a63f49cc87eec690a690d8777328c244a7f:2",
            "tp1:web_search::2",
            "tp3:web_search:bb1c:2",
            "tp1:web_search:bb1c:",
            "tp1:web_search:not-hex:2",
            "tp1:web_search:bb1c:2:extra",
            "web_search",
        ] {
            assert!(!is_resumed(pin, &resume, &[]), "{pin}");
        }
    }
}
