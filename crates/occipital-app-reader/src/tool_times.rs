//! A tool call's start and answer times, as a runner serves them beside a read
//! entry's `mid` when the read asks for display facts (llm-runner §4.7.1,
//! `session.read` with `include_display_facts`):
//! `tool_times: [{tool_call_id, started_at?, finished_at?, outcome?,
//! output_bytes?, unanswered?, call_key?, call_carrier?, schema_pin?, name?}]`.
//!
//! The app's tool part carries them as `startedAtMs`, `finishedAtMs`,
//! `unanswered`, `callKey` and `schemaPin`, each only when known. A runner
//! sends the key and pin only when it also declares `call_identity`: `callKey`
//! is the key a provider's display records are filed under, and `schemaPin`
//! names the tool version whose view draws the call.
//!
//! `outcome` and `output_bytes` come from a runner declaring `call_outcomes`,
//! which records how a call ended before it says so live (§4.7.2). A runner may
//! store the results of a step's calls together, when the slowest one ends, so
//! [`finish`] marks a call whose result isn't stored yet as ended from them.
//!
//! `name` is the tool's name as the runner names it to readers, the name its
//! live frames carry (§4.2). A runner sends it when the stored body names the
//! tool another way, as Antigravity's own steps name a plan tool by its MCP
//! name (`mcp_thalamus_echo` for `echo`). The row builder takes it in place of
//! the body's name with [`name`].
//!
//! `call_carrier` names another runner that minted the call's key, for a call
//! moved here from that runner with its history. The call's records and
//! notices are filed under that runner and the key, so the part carries it as
//! [`CALL_CARRIER`] for the module to read, which takes it off before the app
//! sees the part. The items stay raw JSON, so a malformed one drops only
//! itself and never the row.

use serde_json::{json, Value};

/// The tool part member that carries a moved call's `call_carrier` from the
/// row builder to the module, which reads it with [`call_identities`] and
/// removes it with [`take_carriers`] before serving the row.
pub const CALL_CARRIER: &str = "callCarrier";

/// The items an entry's `tool_times` member holds, or `None` when the entry
/// carries none: a read without the opt-in, or a runner that recorded nothing.
pub fn items(tool_times: Option<&Value>) -> Option<&[Value]> {
    tool_times
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .filter(|items| !items.is_empty())
}

/// Copy the item for call `call_id` onto an app tool part. A time is copied only
/// as a positive integer, and `unanswered`, `call_key` and `schema_pin` only as
/// non-empty strings, kept as the runner wrote them: anything else is left out,
/// never guessed.
pub fn apply(part: &mut Value, items: &[Value], call_id: &str) {
    let Some(item) = items.iter().find(|item| item["tool_call_id"] == call_id) else {
        return;
    };
    for (served, member) in [
        ("started_at", "startedAtMs"),
        ("finished_at", "finishedAtMs"),
    ] {
        if let Some(at) = item[served].as_u64().filter(|at| *at > 0) {
            part[member] = json!(at);
        }
    }
    for (served, member) in [
        ("unanswered", "unanswered"),
        ("call_key", "callKey"),
        ("call_carrier", CALL_CARRIER),
        ("schema_pin", "schemaPin"),
    ] {
        if let Some(text) = item[served].as_str().filter(|text| !text.is_empty()) {
            part[member] = json!(text);
        }
    }
}

/// Mark the tool part of call `call_id`, whose result isn't stored yet, as
/// ended when its item says how it ended: `outputBytes`, `isError` for an
/// error, and why a call that got no answer didn't (`unanswered`), as the
/// call's live end frame and its stored result do. Any outcome but `ok` and
/// `error` is such a reason, so it's `unanswered` when the item has none of its
/// own. The part has no output until the result is stored. An item without an
/// `outcome` leaves the part as it is: a time alone doesn't say whether the
/// call failed.
pub fn finish(part: &mut Value, items: &[Value], call_id: &str) {
    let Some(item) = items.iter().find(|item| item["tool_call_id"] == call_id) else {
        return;
    };
    let Some(outcome) = item["outcome"]
        .as_str()
        .filter(|outcome| !outcome.is_empty())
    else {
        return;
    };
    if let Some(bytes) = item["output_bytes"].as_u64() {
        part["outputBytes"] = json!(bytes);
    }
    match outcome {
        "ok" => {}
        "error" => part["isError"] = json!(true),
        reason => {
            if part.get("unanswered").is_none() {
                part["unanswered"] = json!(reason);
            }
        }
    }
}

/// The name the runner gives readers for call `call_id`, when its item has a
/// non-empty one.
pub fn name<'a>(items: &'a [Value], call_id: &str) -> Option<&'a str> {
    items
        .iter()
        .find(|item| item["tool_call_id"] == call_id)
        .and_then(|item| item["name"].as_str())
        .filter(|name| !name.is_empty())
}

/// Whether the runner says beside call `call_id`'s times that the model's
/// provider ran it, as it does on a page of closed rows (llm-runner §9.31.6).
pub fn provider_executed(items: &[Value], call_id: &str) -> bool {
    items
        .iter()
        .any(|item| item["tool_call_id"] == call_id && item["provider_executed"] == true)
}

/// A tool call as a page names it: its key, its tool version where the page
/// says it, and for a call moved from another runner, the runner that minted
/// the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallIdentity {
    pub call_key: String,
    pub schema_pin: Option<String>,
    pub carrier: Option<String>,
}

impl CallIdentity {
    /// A call of which only the key is known.
    pub fn named(call_key: String) -> Self {
        Self {
            call_key,
            schema_pin: None,
            carrier: None,
        }
    }

    /// What a part of a row says about its call, if it is one.
    pub fn of_part(part: &Value) -> Option<Self> {
        let member = |name: &str| part[name].as_str().map(str::to_owned);
        Some(Self {
            call_key: member("callKey")?,
            schema_pin: member("schemaPin"),
            carrier: member(CALL_CARRIER),
        })
    }
}

/// The identity of every tool part in a row's display form that carries a key,
/// in part order.
pub fn call_identities(display: &Value) -> Vec<CallIdentity> {
    display["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "tool")
        .filter_map(|part| {
            Some(CallIdentity {
                call_key: part["callKey"].as_str()?.to_owned(),
                schema_pin: part["schemaPin"].as_str().map(str::to_owned),
                carrier: part[CALL_CARRIER].as_str().map(str::to_owned),
            })
        })
        .collect()
}

/// Remove [`CALL_CARRIER`] from every part of a row's display form. The apps
/// ask for a call's records and notices by its key alone, and this module
/// finds the runner they're filed under.
pub fn take_carriers(display: &mut Value) {
    for part in display["parts"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        part.remove(CALL_CARRIER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_identities_come_only_from_tool_parts_with_a_key() {
        let display = json!({"parts": [
            {"type": "tool", "callKey": "ck_1", "schemaPin": "tp1:a:00:1"},
            {"type": "tool", "callKey": "ck_2"},
            {"type": "text", "callKey": "ck_3", "schemaPin": "tp1:b:00:1"},
            {"type": "tool", "callKey": "ck_4", "schemaPin": "tp1:c:00:1"}
        ]});
        let identity = |key: &str, pin: &str, carrier: Option<&str>| CallIdentity {
            call_key: key.into(),
            schema_pin: Some(pin.to_owned()).filter(|pin| !pin.is_empty()),
            carrier: carrier.map(str::to_owned),
        };
        assert_eq!(
            call_identities(&display),
            [
                identity("ck_1", "tp1:a:00:1", None),
                identity("ck_2", "", None),
                identity("ck_4", "tp1:c:00:1", None)
            ]
        );
        assert!(call_identities(&json!({})).is_empty());
        let mut moved = json!({"parts": [
            {"type": "tool", "callKey": "ck_1", "schemaPin": "tp1:a:00:1", "callCarrier": "thalamus-pi"},
            {"type": "text", "text": "hi"}
        ]});
        assert_eq!(
            call_identities(&moved),
            [identity("ck_1", "tp1:a:00:1", Some("thalamus-pi"))]
        );
        take_carriers(&mut moved);
        assert_eq!(
            moved,
            json!({"parts": [
                {"type": "tool", "callKey": "ck_1", "schemaPin": "tp1:a:00:1"},
                {"type": "text", "text": "hi"}
            ]})
        );
    }

    /// A call whose result isn't stored yet ends from the runner's facts, as
    /// its live end frame says it: an unknown outcome is why it got no answer,
    /// and the runner's own reason wins over it.
    #[test]
    fn a_call_without_a_stored_result_ends_from_its_outcome() {
        let served = json!([
            {"tool_call_id": "ok", "finished_at": 5, "outcome": "ok", "output_bytes": 6},
            {"tool_call_id": "error", "finished_at": 5, "outcome": "error", "output_bytes": 10},
            {"tool_call_id": "new", "finished_at": 5, "outcome": "paused", "output_bytes": 0},
            {"tool_call_id": "own", "finished_at": 5, "outcome": "cancelled", "output_bytes": 0,
                "unanswered": "not_executed"},
            {"tool_call_id": "time", "finished_at": 5, "output_bytes": 6},
            {"tool_call_id": "empty", "finished_at": 5, "outcome": ""},
            {"tool_call_id": "running", "started_at": 5}
        ]);
        let items = items(Some(&served)).unwrap();
        for (call, expected) in [
            ("ok", json!({"outputBytes": 6})),
            ("error", json!({"outputBytes": 10, "isError": true})),
            ("new", json!({"outputBytes": 0, "unanswered": "paused"})),
            (
                "own",
                json!({"outputBytes": 0, "unanswered": "not_executed"}),
            ),
            ("time", json!({})),
            ("empty", json!({})),
            ("running", json!({})),
            ("missing", json!({})),
        ] {
            let mut part = json!({});
            if call == "own" {
                part["unanswered"] = json!("not_executed");
            }
            finish(&mut part, items, call);
            assert_eq!(part, expected, "{call}");
        }
    }

    #[test]
    fn a_reader_name_is_taken_only_when_given() {
        let served = json!([
            {"tool_call_id": "a", "name": "echo"},
            {"tool_call_id": "b", "name": ""},
            {"tool_call_id": "c", "name": 7},
            {"tool_call_id": "d"}
        ]);
        let items = items(Some(&served)).unwrap();
        assert_eq!(name(items, "a"), Some("echo"));
        for call in ["b", "c", "d", "missing"] {
            assert_eq!(name(items, call), None, "{call}");
        }
    }

    #[test]
    fn only_known_facts_for_the_named_call_are_copied() {
        let served = json!([
            {"tool_call_id": "a", "started_at": 10, "finished_at": 25},
            {"tool_call_id": "b", "started_at": 0, "finished_at": "late", "unanswered": "interrupted"},
            {"tool_call_id": "c", "unanswered": "", "call_key": "", "schema_pin": 7},
            {"tool_call_id": "d", "call_key": "ck_1", "schema_pin": "tp1:bash:00:1"},
            {"tool_call_id": "e", "call_key": "ck_2", "call_carrier": "thalamus-pi"},
            "not an item"
        ]);
        let items = items(Some(&served)).unwrap();
        let mut part = json!({"type": "tool"});
        apply(&mut part, items, "a");
        assert_eq!(
            part,
            json!({"type": "tool", "startedAtMs": 10, "finishedAtMs": 25})
        );
        let mut part = json!({"type": "tool"});
        apply(&mut part, items, "b");
        assert_eq!(part, json!({"type": "tool", "unanswered": "interrupted"}));
        let mut part = json!({"type": "tool"});
        apply(&mut part, items, "d");
        assert_eq!(
            part,
            json!({"type": "tool", "callKey": "ck_1", "schemaPin": "tp1:bash:00:1"})
        );
        let mut part = json!({"type": "tool"});
        apply(&mut part, items, "e");
        assert_eq!(
            part,
            json!({"type": "tool", "callKey": "ck_2", "callCarrier": "thalamus-pi"})
        );
        for call in ["c", "missing"] {
            let mut part = json!({"type": "tool"});
            apply(&mut part, items, call);
            assert_eq!(part, json!({"type": "tool"}), "{call}");
        }
        assert!(super::items(None).is_none());
        assert!(super::items(Some(&json!([]))).is_none());
        assert!(super::items(Some(&json!({"a": 1}))).is_none());
    }
}
