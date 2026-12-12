//! Where an upload goes is decided from what earlier reads of the session left
//! held, never by asking the runner while the app waits: the model's facts
//! from the last head, and the runner's description from whichever build it
//! was read on.

use super::*;
use crate::app_reader::{PromptAnswer, PromptFit};

fn taking_png(groups: &[&str]) -> Arc<FakeRoute> {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(groups));
    route.head_extra.lock().unwrap().insert(
        "input".into(),
        json!({"attachments": "yes", "mime_types": ["image/png"],
            "max_image_bytes": 5_000_000, "max_image_dimension": 8000}),
    );
    route
}

#[tokio::test]
async fn an_upload_answer_comes_from_what_earlier_reads_left_held() {
    let route = taking_png(&["attachments", "media_only_send"]);
    let source = BrocaSource::new(resolved(), route.clone());
    // Nothing read yet: not knowing isn't a no.
    assert_eq!(
        source.held_prompt_answer("image/png"),
        PromptAnswer::Unknown
    );

    source.head().await.unwrap();
    let fits = PromptAnswer::Fits(PromptFit {
        media_only: true,
        max_image_bytes: Some(5_000_000),
        max_image_dimension: Some(8000),
    });
    assert_eq!(source.held_prompt_answer("image/png"), fits);
    // The model's own list refuses a type it doesn't name.
    assert_eq!(
        source.held_prompt_answer("application/pdf"),
        PromptAnswer::Refused
    );

    // A runner now too busy to answer changes nothing: no call is made.
    route.stuck.store(true, Ordering::SeqCst);
    let calls = route.calls.lock().unwrap().len();
    // A new runner build doesn't drop the description already held either.
    *route.build.lock().unwrap() = Some("next-build".into());
    assert_eq!(source.held_prompt_answer("image/png"), fits);
    assert_eq!(route.calls.lock().unwrap().len(), calls);
}

/// A runner without the `attachments` group would drop a prompt file, so its
/// description sends the file to the project folder.
#[tokio::test]
async fn a_runner_that_takes_no_files_sends_the_upload_to_the_folder() {
    let route = taking_png(&[]);
    let source = BrocaSource::new(resolved(), route);
    source.head().await.unwrap();
    assert_eq!(
        source.held_prompt_answer("image/png"),
        PromptAnswer::Refused
    );
}

/// The model's facts alone can refuse a type, before the runner's description
/// has been read.
#[tokio::test]
async fn a_model_known_to_refuse_the_type_needs_no_description() {
    let route = taking_png(&["attachments"]);
    *route.describe.lock().unwrap() = None;
    let source = BrocaSource::new(resolved(), route);
    source.head().await.unwrap();
    assert_eq!(
        source.held_prompt_answer("application/pdf"),
        PromptAnswer::Refused
    );
    assert_eq!(
        source.held_prompt_answer("image/png"),
        PromptAnswer::Unknown
    );
}
