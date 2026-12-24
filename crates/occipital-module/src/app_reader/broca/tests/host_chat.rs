//! A chat that a given harness hosts, on a runner that says it orders its
//! blocks or doesn't, and a recorded answer served as its history.

use super::say_samples::{OneRoute, SESSION};
use super::*;

/// Entorhinal's record of the one chat, which Thalamus hosts as `harness`.
pub(super) struct HostChat(pub(super) &'static str);

#[async_trait]
impl Entorhinal for HostChat {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        assert_eq!(params["session"], SESSION, "{method}");
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":THALAMUS_RUNNER_MODULE_ID, "session":SESSION, "harness":self.0,
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

/// A chat Thalamus hosts as `harness`, on a runner declaring `block_order`.
pub(super) fn host_chat(
    harness: &'static str,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    chat_of(Arc::new(HostChat(harness)))
}

fn chat_of(
    entorhinal: Arc<dyn Entorhinal>,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(ordered_describe());
    route.entries.lock().unwrap().clear();
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(entorhinal)),
            Arc::new(OneRoute(route.clone())),
        ),
    )));
    (app, route)
}

/// Serve `read`, a recorded `session.read` answer, as the chat's history.
pub(super) fn store(route: &FakeRoute, read: &Value) {
    *route.entries.lock().unwrap() = read["messages"].as_array().unwrap().clone();
    route
        .history
        .store(read["history_version"].as_u64().unwrap(), Ordering::Relaxed);
    *route.incarnation.lock().unwrap() = read["incarnation"].as_str().unwrap().to_owned();
}

/// A chat Thalamus hosts as `harness`, on a runner that doesn't order that
/// harness's blocks, as it doesn't Antigravity's.
pub(super) fn plain_chat(
    harness: &'static str,
) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let (app, route) = host_chat(harness);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "live_events",
        "read_display_facts",
        "live_ids",
    ]));
    (app, route)
}

/// A `role.describe` answer that declares what every chat here is read with,
/// and `block_order`.
fn ordered_describe() -> Value {
    describe_with(&[
        "live_events",
        "read_display_facts",
        "live_ids",
        "block_order",
    ])
}
