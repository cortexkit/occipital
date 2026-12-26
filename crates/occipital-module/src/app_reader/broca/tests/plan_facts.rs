//! A session's plan facts (`super::super::super::message_tool`) when a later
//! plan read fails: the answer last read stands in, and the log says so.

use super::*;

/// The plan the runner serves first: prefrontal's `say` and the closing word.
fn plan() -> Value {
    json!({"generation": 4, "applied_at_ms": 1_794_400_000_000_u64,
        "system": {"text": "Talk to the person through say."},
        "tools": [{"name": "say", "description": "Send the person a message.",
            "input_schema": {"type": "object"}, "provider": "prefrontal"}],
        "turn_end_word": "sent",
        "as_planned": true})
}

/// Once the kept answer is past its freshness, a refused read serves that
/// answer, and logs it once for the session and code, not on every read.
#[tokio::test]
async fn a_failed_plan_read_logs_that_the_older_answer_stands_in() {
    let log = crate::test_tracing::Lines::default();
    let _guard = crate::test_tracing::enter(log.clone());
    let route = FakeRoute::new();
    *route.describe.guard() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plans",
        "plan_view",
        "live_events",
        "read_display_facts",
    ]));
    *route.plan_view.guard() = Some(Ok(plan()));
    let mut chat = resolved();
    chat.reference.session = "plan-facts-stale".into();
    let source = BrocaSource::new(chat, route.clone());
    assert!(
        source.describe().await.is_some(),
        "the fake runner describes itself"
    );
    let facts = source.read_plan_facts(None).await.unwrap();
    assert_eq!(facts.turn_end_word.as_deref(), Some("sent"));
    assert_eq!(log.count(STALE, "plan-facts-stale"), 0);

    let slot = source.message_tool.guard().clone();
    let aged = std::time::Instant::now()
        .checked_sub(crate::app_reader::message_tool::FRESH + Duration::from_secs(1))
        .unwrap();
    if let Some((at, _)) = slot.guard().as_mut() {
        *at = aged;
    }
    *route.plan_view.guard() = Some(Err(ReadError::new("transient", "the runner is busy")));
    for _ in 0..3 {
        let facts = source.read_plan_facts(None).await.unwrap();
        assert_eq!(facts.turn_end_word.as_deref(), Some("sent"));
    }
    assert_eq!(log.count(STALE, "plan-facts-stale"), 1);
    let line = log.find(STALE, "plan-facts-stale").unwrap();
    assert!(line.contains("transient"), "{line}");
}

/// A plan read the runner holds costs a page or `session.details` only
/// [`PLAN_WAIT`]: with an answer kept it stands in, and with none the page's
/// rows stay as they are and no message tool is named.
#[tokio::test(start_paused = true)]
async fn a_plan_read_the_runner_holds_waits_only_plan_wait() {
    let route = FakeRoute::new();
    *route.describe.guard() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "plans",
        "plan_view",
        "live_events",
        "read_display_facts",
    ]));
    *route.plan_view.guard() = Some(Ok(plan()));
    route.plan_view_stalls.store(true, Ordering::Relaxed);
    let mut chat = resolved();
    chat.reference.session = "plan-facts-held".into();
    let source = BrocaSource::new(chat, route.clone());
    assert!(source.describe().await.is_some());

    let started = tokio::time::Instant::now();
    assert_eq!(source.message_tool().await, None);
    assert_eq!(started.elapsed(), PLAN_WAIT);
    // The next question of the same read doesn't wait for it once more.
    assert_eq!(source.message_tool().await, None);
    assert_eq!(started.elapsed(), PLAN_WAIT);
    tokio::time::advance(PLAN_WAIT).await;

    // An answer read before stands in once it is past its freshness.
    route.plan_view_stalls.store(false, Ordering::Relaxed);
    let facts = source.read_plan_facts(Some(PLAN_WAIT)).await.unwrap();
    assert_eq!(facts.turn_end_word.as_deref(), Some("sent"));
    let slot = source.message_tool.guard().clone();
    if let Some((at, _)) = slot.guard().as_mut() {
        *at = std::time::Instant::now()
            .checked_sub(crate::app_reader::message_tool::FRESH + Duration::from_secs(1))
            .unwrap();
    }
    route.plan_view_stalls.store(true, Ordering::Relaxed);
    let started = tokio::time::Instant::now();
    assert_eq!(source.message_tool().await, Some("say"));
    assert_eq!(started.elapsed(), PLAN_WAIT);
}

/// The line a refused read logs when the older answer stands in.
const STALE: &str = "the session's plan can't be read now; pages draw by the answer last read";
