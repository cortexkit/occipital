//! A run whose call waits for a person, as Thalamus's runner tells of it,
//! copied unchanged with its README into `tests/data/thalamus-held-calls-v1/`.
//! The run still works: an app says that it waits and on what, and neither
//! feed takes the frames for lost events or for the run's end.

use super::*;
use occipital_app_reader::chat_list::live::{Live, Next};
use std::path::Path;

fn sample(name: &str) -> Value {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-held-calls-v1");
    serde_json::from_slice(&std::fs::read(folder.join(name)).unwrap()).unwrap()
}

#[tokio::test]
async fn a_run_with_a_held_call_waits_and_goes_on() {
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = sample("waiting-head-last-run-state.json");
    let app = super::session_facts::read_only(&route);
    let details = super::session_facts::details(&app).await;
    let run = &details["lastRun"];
    assert_eq!(run["state"], "active", "{details}");
    assert_eq!(run["awaits"]["reason"], "tool_held", "{details}");
    assert_eq!(run["awaits"]["party"], "runner", "{details}");

    let source = BrocaSource::new(resolved(), FakeRoute::new());
    let mut live = Live::default();
    for (name, next) in [
        ("waiting-control-event.json", Next::Nothing),
        ("waiting-display-event.json", Next::Head),
        ("answered-control-event.json", Next::Nothing),
    ] {
        let bytes = serde_json::to_vec(&sample(name)).unwrap();
        let frame = decode_subscription_frame(&bytes).unwrap();
        assert!(source.observe(frame.clone()), "{name}: the feed ended");
        assert_eq!(live.take(&frame, 0), next, "{name}");
        assert!(live.entries().is_empty(), "{name}");
    }
}
