//! Naming every call of a chat for the move of its agent
//! ([`BrocaSource::name_calls`]).

use super::say_samples::{chat_of, OneChat, OneRoute, SESSION};
use super::tool_display_samples::{pin, reserved};
use super::*;
use crate::display::store::DisplayStore;
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_test_support::ScratchDir;

/// Message `ordinal`, written an hour after the one before, with one call.
/// Every seventh came here from another runner with its key.
fn worked(ordinal: u64) -> Value {
    let mut time = json!({"tool_call_id": "c", "started_at": 1, "finished_at": 2,
        "call_key": format!("ck_{ordinal}"), "schema_pin": pin("bash", 'b')});
    if ordinal.is_multiple_of(7) {
        time["call_carrier"] = json!("thalamus-harness");
    }
    json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
        "written_at": ordinal * 3_600_000, "tool_times": [time],
        "message": {"role": "assistant", "content": [{"type": "tool_call",
            "tool_call_id": "c", "tool_name": "bash", "input": {"command": "ls"}}]}})
}

/// The whole chat is read once, however long it is and though no app opened
/// it, and read again it costs only what came since. A chat is read back no
/// further than there are records.
#[tokio::test]
async fn every_call_of_a_chat_is_filed_under_it() {
    let dir = ScratchDir::new("occipital-name-calls");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let (_, route) = chat_of((1..=1_203).map(worked).collect(), false);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "read_display_facts",
    ]));
    let sources = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(OneChat))),
        Arc::new(OneRoute(route.clone())),
    );
    let chat = Address {
        reference: SessionRef {
            runner: "broca".into(),
            session: SESSION.into(),
        },
        harness: "broca".into(),
    };
    let reads = |route: &FakeRoute| {
        let calls = route.calls.lock().unwrap();
        calls
            .iter()
            .filter(|call| call["method"] == "session.read")
            .count()
    };
    let filed = |ordinal: u64| {
        let runner = match ordinal % 7 {
            0 => "thalamus-harness",
            _ => "broca",
        };
        let kept = store.call_pin(runner, &format!("ck_{ordinal}")).unwrap();
        kept.is_some_and(|(session, _)| session == SESSION)
    };
    let mut named = NamedCalls::default();
    SourceResolver::name_calls(&sources, &chat, 0, &mut named, &store)
        .await
        .unwrap();
    assert!((1..=1_203).all(filed));
    let first = reads(&route);

    route.entries.lock().unwrap().push(worked(1_204));
    SourceResolver::name_calls(&sources, &chat, 0, &mut named, &store)
        .await
        .unwrap();
    assert!(filed(1_204));
    assert_eq!(reads(&route), first + 1);

    // The oldest record is from about message 1,000.
    let dir = ScratchDir::new("occipital-name-calls-since");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    assert_eq!(store.oldest_record_ms().unwrap(), None);
    let oldest = 1_000 * 3_600_000;
    let write = DisplayWrite::new(
        reserved("broca"),
        "ck_1000",
        DisplayKind::Record,
        pin("bash", 'b'),
        serde_json::Map::new(),
    );
    store.write(&reserved("aft"), &write, oldest).unwrap();
    assert_eq!(store.oldest_record_ms().unwrap(), Some(oldest));
    let mut named = NamedCalls::default();
    SourceResolver::name_calls(&sources, &chat, oldest, &mut named, &store)
        .await
        .unwrap();
    let filed = |ordinal: u64| {
        let kept = store.call_pin("broca", &format!("ck_{ordinal}")).unwrap();
        kept.is_some()
    };
    assert!(filed(1_000) && filed(1_202) && !filed(1));
}

/// A quick session: no agent owns it, so Entorhinal has no record of it, and only
/// the caller knows which harness it runs in.
#[tokio::test]
async fn the_calls_of_an_unrecorded_chat_are_filed_too() {
    let dir = ScratchDir::new("occipital-name-calls-unrecorded");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let (_, route) = chat_of(vec![worked(1)], false);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "read_display_facts",
    ]));
    let sources = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(super::Lookup))),
        Arc::new(OneRoute(route)),
    );
    let chat = Address {
        reference: SessionRef {
            runner: THALAMUS_RUNNER_MODULE_ID.into(),
            session: SESSION.into(),
        },
        harness: "claude-code".into(),
    };
    let mut named = NamedCalls::default();
    SourceResolver::name_calls(&sources, &chat, 0, &mut named, &store)
        .await
        .unwrap();
    let kept = store.call_pin(THALAMUS_RUNNER_MODULE_ID, "ck_1").unwrap();
    assert!(kept.is_some_and(|(session, _)| session == SESSION));
}
