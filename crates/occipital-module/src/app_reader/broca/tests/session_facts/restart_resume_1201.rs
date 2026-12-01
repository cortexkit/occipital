//! Broca's replies for runs a restart cut (`tests/data/broca-restart-resume-1201/`,
//! copied unchanged from Broca's serve layer). A run cut mid-reply now pauses
//! with reason `restart` and continues after the restart, sending the cut step
//! again; the third cut of one step ends it `interrupted` with `restart_loop`.
//! The chat's last run reads each as it comes, and the live frames of both
//! processes keep the feed: the cut reply is cleared by its `display_reset`, and
//! the re-sent step's words stream as any reply's.

use super::*;
use sha2::{Digest, Sha256};
use std::time::Duration;

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/broca-restart-resume-1201")
}

/// One of Broca's recorded replies, after checking it against the set's sums.
fn recorded(name: &str) -> Value {
    let sums = std::fs::read_to_string(data().join("SHA256SUMS")).unwrap();
    let (expected, _) = sums
        .lines()
        .filter_map(|line| line.split_once("  "))
        .find(|(_, file)| *file == name)
        .unwrap();
    let bytes = std::fs::read(data().join(name)).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), expected, "{name}");
    serde_json::from_slice(&bytes).unwrap()
}

/// The run as `session.head` names it: Broca's `run.status` body with the run's id.
fn head_run(name: &str) -> Value {
    let mut run = recorded(name);
    run["run_id"] = json!("r1");
    run
}

#[tokio::test]
async fn a_run_paused_for_a_restart_and_one_cut_three_times_read_as_the_runner_says() {
    let (route, app) = run_awaits_chat();
    let mut served =
        super::super::served_samples::Served::new("broca-restart-resume-1201", app.clone());

    // Paused for the restart: the wait is the runner's own, with no next time.
    let paused = head_run("01-paused.run_status.json");
    *route.run_state.lock().unwrap() = paused.clone();
    let details =
        super::super::served_samples::decoded(&served.read(1, &run_awaits_details()).await);
    let last = &details["result"]["lastRun"];
    assert_eq!(*last, expected_last_run(&paused), "{details}");
    assert_eq!(
        (&last["state"], &last["reason"], &last["awaits"]["reason"]),
        (&json!("paused"), &json!("restart"), &json!("restart"))
    );
    let newest = page(&app, params()).await;
    let watch = json!({"method": crate::app_reader::TRANSCRIPT_WATCH,
        "params": claim(&newest, "m20", "m21")});
    served.send(2, &watch).await;
    let (_, notice) = served.next(2, Duration::from_secs(5)).await.unwrap();
    let notice = super::super::served_samples::decoded(&notice);
    assert_eq!(notice.get("result").unwrap_or(&notice)["lastRun"], *last);
    served.cancel(2);

    // Cut three times: interrupted, with Broca's own code kept out of
    // `providerCode`, which carries only codes the contract names.
    let looped = head_run("06-restart-loop.run_status.json");
    *route.run_state.lock().unwrap() = looped;
    let details =
        super::super::served_samples::decoded(&served.read(3, &run_awaits_details()).await);
    let last = &details["result"]["lastRun"];
    assert_eq!(
        (&last["state"], &last["reason"]),
        (&json!("interrupted"), &json!("restart_loop")),
        "{details}"
    );
    assert!(last.get("awaits").is_none(), "{details}");
    assert!(last["error"].get("providerCode").is_none(), "{details}");
}

/// The sample set `phone-reader-restart-resume-v1`: the chat's details and a
/// transcript watch's notice for a run paused for a restart, then for one a
/// third cut ended. Its README says what each file shows.
#[tokio::test]
async fn the_restart_resume_samples_are_what_the_handlers_answer() {
    let (route, app) = run_awaits_chat();
    let mut served =
        super::super::served_samples::Served::new("phone-reader-restart-resume-v1", app.clone());
    let details = run_awaits_details();
    for (index, (name, file)) in [
        ("paused", "01-paused.run_status.json"),
        ("restart-loop", "06-restart-loop.run_status.json"),
    ]
    .into_iter()
    .enumerate()
    {
        *route.run_state.lock().unwrap() = head_run(file);
        let n = 1 + 2 * index;
        let corr = 10 + 2 * index as u64;
        let reply = served.read(corr, &details).await;
        served.keep(&format!("{n:02}-details-{name}"), &details, reply);
        let newest = page(&app, params()).await;
        let watch = json!({"method": crate::app_reader::TRANSCRIPT_WATCH,
            "params": claim(&newest, "m20", "m21")});
        served.send(corr + 1, &watch).await;
        let (_, notice) = served.next(corr + 1, Duration::from_secs(5)).await.unwrap();
        served.keep(&format!("{:02}-watch-{name}", n + 1), &watch, notice);
        served.cancel(corr + 1);
    }
    served.check();
}

/// Both processes' frames keep the feed. The cut process's two
/// `display_reset`s clear the live reply (one when the watch attaches, one
/// when Broca stops the run to shut down);
/// the restarted process streams the re-sent step's words.
#[test]
fn the_cut_and_the_resumed_process_frames_keep_the_feed() {
    use occipital_app_reader::display_events::{map, DisplayInput};
    for (side, resets, words) in [
        ("07-subscribe.cut-process.json", 2, ""),
        ("07-subscribe.resumed-process.json", 1, "the whole answer"),
    ] {
        let source = BrocaSource::new(resolved(), FakeRoute::new());
        let (mut seen_resets, mut seen_words) = (0, String::new());
        for (index, frame) in recorded(side).as_array().unwrap().iter().enumerate() {
            match normalize(frame.clone()).as_ref().and_then(map) {
                Some(DisplayInput::Reset) => seen_resets += 1,
                Some(DisplayInput::Delta { text, .. }) => seen_words.push_str(&text),
                _ => {}
            }
            assert!(
                source.observe(frame.clone()),
                "{side}:{index} ended the feed"
            );
        }
        assert_eq!(
            (seen_resets, seen_words.as_str()),
            (resets, words),
            "{side}"
        );
    }
}
