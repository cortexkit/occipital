//! Part identities on the apps' transcript rows: `partKey`, `partIndex` and
//! `callId`. Magic Context keys its drop markers and summary ranges by them, so
//! they must be the stored message's own values, the same on every surface that
//! serves a row, and the same after the module restarts. Every reply here goes
//! through the module's own handlers over a fake Broca route.

use super::*;
use crate::app_reader::tests::serve;
use crate::app_reader::{resolve::Entorhinal, AppReader};
use crate::app_reader::{TRANSCRIPT_PAGE, TRANSCRIPT_WATCH};
use occipital_app_reader::broca_entries::{CALL_ID, PART_INDEX, PART_KEY};

const KEYS: &str = "phone-reader-broca-v4-keys";

/// Resolves whichever session it is asked for, with no network history, so every
/// row without a write time reads `unknown`.
struct AnySession;

#[async_trait]
impl Entorhinal for AnySession {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        assert_eq!(method, "agent.session_for_runner");
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref", "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":"broca", "session":params["session"], "harness":"broca",
            "project_root": crate::test_paths::absolute("/workspace/project"), "network":"yes", "network_history":[]}}),
        )
    }
}

/// Routes with no send path, as for a session this module only reads.
struct ReadRoutes(Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for ReadRoutes {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// A fresh module reader over `route`: nothing cached from an earlier reader.
fn reader(route: &Arc<FakeRoute>) -> Arc<AppReader> {
    Arc::new(AppReader::new(Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(AnySession))),
        Arc::new(ReadRoutes(route.clone())),
    ))))
}

fn parse(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

/// The session behind the key samples. `m41` holds encrypted reasoning, readable
/// reasoning, text, a tool call with its result in the same message, more text and
/// a second call whose result is stored in `m42`. The encrypted reasoning is never
/// shown, and a page read folds the first result into its call (a full read shows
/// it as its own part), so on a page the shown parts' `partIndex` values
/// (1, 2, 3, 5, 6) differ from their row positions (0 to 4).
fn keys_route() -> Arc<FakeRoute> {
    let route = FakeRoute::new();
    route
        .head_extra
        .lock()
        .unwrap()
        .insert("first_ordinal".into(), json!(40));
    *route.entries.lock().unwrap() = vec![
        json!({"mid":"m40", "ordinal":40, "message":{"role":"user", "content":[
            {"type":"text", "text":"What year is it, and what is in the worktree?"}]}}),
        json!({"mid":"m41", "ordinal":41, "message":{"role":"assistant", "content":[
            {"type":"redacted_reasoning", "data":"ZW5jcnlwdGVkIHJlYXNvbmluZw=="},
            {"type":"reasoning", "text":"The user wants the current year. Check the clock instead of guessing."},
            {"type":"text", "text":"Checking the clock."},
            {"type":"tool_call", "tool_call_id":"call_date_1", "tool_name":"bash", "input":{"command":"date -u +%Y"}},
            {"type":"tool_result", "tool_call_id":"call_date_1", "output":"2026\n"},
            {"type":"text", "text":"It is 2026. Listing the worktree next."},
            {"type":"tool_call", "tool_call_id":"call_ls_2", "tool_name":"bash", "input":{"command":"ls"}}]}}),
        json!({"mid":"m42", "ordinal":42, "message":{"role":"tool", "content":[
            {"type":"tool_result", "tool_call_id":"call_ls_2", "output":"README.md\nsrc\n"}]}}),
        json!({"mid":"m43", "ordinal":43, "message":{"role":"assistant", "content":[
            {"type":"text", "text":"It is 2026, and the worktree holds README.md and src."}]}}),
    ];
    route
}

fn keys_params() -> Value {
    json!({"session":"alfonso:s1", "harness":"broca", "limit":4})
}

/// A claim on the newest page that holds only `m40`, so the reply's `newTurns`
/// carry `m41` to `m43`.
fn behind(version: &Value) -> Value {
    let mut request = json!({"session":"alfonso:s1", "harness":"broca"});
    request["claim"] =
        json!({"heldFloorMessageId":"m40", "sinceMessageId":"m40", "heldVersion":version});
    request
}

/// Each sample, by file name: the request the phone sends and the bytes the
/// module answers.
async fn key_samples() -> Vec<(String, Vec<u8>)> {
    let route = keys_route();
    let app = reader(&route);
    let newest_request = keys_params();
    let newest = serve(&app, TRANSCRIPT_PAGE, &newest_request).await;
    let version = parse(&newest)["result"]["version"].clone();
    let mut claim_request = behind(&version);
    claim_request["limit"] = json!(4);
    let claim = serve(&app, TRANSCRIPT_PAGE, &claim_request).await;
    let watch_request = behind(&version);
    let watch = serve(&app, TRANSCRIPT_WATCH, &watch_request).await;
    let full_request = json!({"session":"alfonso:s1", "harness":"broca", "messageOrdinal":41});
    let full = serve(&app, TRANSCRIPT_PAGE, &full_request).await;
    let mut samples = Vec::new();
    for (name, request, reply, kind) in [
        ("01-page-newest", newest_request, newest, "reply"),
        ("02-claim-behind", claim_request, claim, "reply"),
        ("03-watch-behind", watch_request, watch, "notice-1"),
        ("04-message-full", full_request, full, "reply"),
    ] {
        samples.push((
            format!("{name}.request.json"),
            serde_json::to_vec(&request).unwrap(),
        ));
        samples.push((format!("{name}.{kind}.json"), reply));
    }
    samples
}

/// The part key samples the apps pin, `phone-reader-broca-v4-keys`, are what the
/// handlers answer; `served_samples` says how the set is checked and rewritten.
#[tokio::test]
async fn the_part_key_samples_are_what_the_handlers_answer() {
    let mut served = super::served_samples::Served::new(KEYS, reader(&keys_route()));
    for (name, bytes) in key_samples().await {
        served.keep_file(&name, bytes);
    }
    served.check();
}

/// The row for `mid` among a reply's `messages` or `newTurns`.
fn row<'a>(reply: &'a Value, mid: &str) -> &'a Value {
    let body = reply.get("result").unwrap_or(reply);
    body["messages"]
        .as_array()
        .or_else(|| body["newTurns"].as_array())
        .unwrap()
        .iter()
        .find(|row| row["messageId"] == mid)
        .unwrap_or_else(|| panic!("{mid} in {reply}"))
}

/// (`partKey`, `partIndex`, `callId`) of each part, `null` where absent.
fn identities(row: &Value) -> Vec<(Value, Value, Value)> {
    row["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| {
            (
                part[PART_KEY].clone(),
                part[PART_INDEX].clone(),
                part[CALL_ID].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn page_claim_and_watch_serve_the_same_part_identities() {
    let samples: BTreeMap<_, _> = key_samples().await.into_iter().collect();
    let page = parse(&samples["01-page-newest.reply.json"]);
    let claim = parse(&samples["02-claim-behind.reply.json"]);
    let notice = parse(&samples["03-watch-behind.notice-1.json"]);
    let shown = identities(row(&page, "m41"));
    assert_eq!(
        shown,
        [
            (json!("1"), json!(1), Value::Null),
            (json!("2"), json!(2), Value::Null),
            (json!("3"), json!(3), json!("call_date_1")),
            (json!("5"), json!(5), Value::Null),
            (json!("6"), json!(6), json!("call_ls_2")),
        ]
    );
    for (surface, reply) in [("claim", &claim), ("watch", &notice)] {
        for mid in ["m41", "m42", "m43"] {
            assert_eq!(row(reply, mid), row(&page, mid), "{surface} {mid}");
        }
    }
    let calls: Vec<_> = row(&page, "m41")["toolCalls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call[CALL_ID].clone())
        .collect();
    assert_eq!(calls, [json!("call_date_1"), json!("call_ls_2")]);
    // The full read shows the folded result as its own part, on its call's id.
    let full = parse(&samples["04-message-full.reply.json"]);
    assert_eq!(
        identities(row(&full, "m41")),
        [
            (json!("1"), json!(1), Value::Null),
            (json!("2"), json!(2), Value::Null),
            (json!("3"), json!(3), json!("call_date_1")),
            (json!("4"), json!(4), json!("call_date_1")),
            (json!("5"), json!(5), Value::Null),
            (json!("6"), json!(6), json!("call_ls_2")),
        ]
    );
}

#[tokio::test]
async fn a_message_keeps_its_part_identities_across_rereads_and_a_fresh_reader() {
    let first = reader(&keys_route());
    let before = parse(&serve(&first, TRANSCRIPT_PAGE, &keys_params()).await);
    let again = parse(&serve(&first, TRANSCRIPT_PAGE, &keys_params()).await);
    // A restarted module: a new reader and a new route over the same stored session.
    let restarted = reader(&keys_route());
    let after = parse(&serve(&restarted, TRANSCRIPT_PAGE, &keys_params()).await);
    for mid in ["m40", "m41", "m42", "m43"] {
        assert_eq!(row(&again, mid), row(&before, mid), "re-read {mid}");
        assert_eq!(row(&after, mid), row(&before, mid), "restart {mid}");
    }
    assert_eq!(identities(row(&after, "m41"))[3].1, json!(5));
}

/// The time a reply was stored is its completion time. Where the runner stored
/// none, it's unknown.
#[tokio::test]
async fn a_reply_is_complete_when_it_was_stored() {
    let route = keys_route();
    for entry in route.entries.lock().unwrap().iter_mut().take(2) {
        entry["written_at"] = json!(1_792_938_364_557_i64);
    }
    let reply = parse(&serve(&reader(&route), TRANSCRIPT_PAGE, &keys_params()).await);
    let stored = row(&reply, "m41");
    assert_eq!(stored["createdAtMs"], 1_792_938_364_557_i64, "{stored}");
    assert_eq!(stored["completedAtMs"], 1_792_938_364_557_i64, "{stored}");
    assert!(stored.get("completion").is_none(), "{stored}");
    let unknown = row(&reply, "m43");
    assert!(unknown.get("completedAtMs").is_none(), "{unknown}");
    assert_eq!(unknown["completion"], "unknown", "{unknown}");
    for (mid, role) in [("m40", "user"), ("m42", "tool")] {
        let other = row(&reply, mid);
        assert_eq!(other["role"], role);
        assert!(other.get("completedAtMs").is_none(), "{other}");
        assert!(other.get("completion").is_none(), "{other}");
    }
}
