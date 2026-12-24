//! Thalamus's `session.head` for Pi sessions once it reports the model's input
//! facts from Pi, recorded from its serve path and copied unchanged into
//! `tests/data/thalamus-pi-head-input-v2/` from the set Thalamus published for
//! its readers. A model that takes images lists their types; a text-only model
//! answers `attachments: "no"` with an empty `mime_types`; a model Pi knows
//! nothing about answers only `attachments: "unknown"`. Occipital reads these
//! facts to decide whether a file goes into the prompt or into the project.

use super::*;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-pi-head-input-v2")
}

fn head(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_pi_head_input_samples_keep_their_checksums() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), 4);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Each head passes the contract's rule, and the input facts the reader takes
/// from it say which files the model accepts: the listed image types for an
/// image model, none for a text-only one, and unknown, never "no", where Pi
/// reports nothing.
#[tokio::test]
async fn pi_heads_say_which_files_the_model_takes() {
    for (name, png, pdf) in [
        ("pi-image-session-head.json", Some(true), Some(false)),
        ("pi-text-session-head.json", Some(false), Some(false)),
        ("pi-unknown-session-head.json", None, None),
    ] {
        let head = head(name);
        head_meta(&head).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let route = FakeRoute::new();
        for member in ["input", "service_tier"] {
            let extra = (member.into(), head[member].clone());
            route.head_extra.lock().unwrap().extend([extra]);
        }
        let read = BrocaSource::new(resolved(), route).head().await.unwrap();
        assert_eq!(read.service_tier.as_deref(), Some("standard"), "{name}");
        let input = read.input;
        assert_eq!(input.accepts("image/png"), png, "{name}");
        assert_eq!(input.accepts("application/pdf"), pdf, "{name}");
        assert_eq!(
            (input.max_image_bytes, input.max_image_dimension),
            (None, None),
            "{name}"
        );
    }
}
