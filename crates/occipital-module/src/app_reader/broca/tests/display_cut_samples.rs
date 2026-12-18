//! Third-Party Harnesses' display-form history with cut tool results
//! (`tests/data/thalamus-display-cut-v1/`, copied unchanged): Pi 1.10.0 and
//! OpenCode 2.5.1, with the shared result limit on and off, before and after a
//! restart, each page in the plain and the limited display form. Chat Views
//! reads display-form history only to give a person's row the app's message id
//! (`echo_client_message_ids`), so every page must still decode as the
//! contract's `DisplayPage` and keep its person's rows, whatever the cut adds
//! to a tool result's part.

use super::*;
use cortexkit_role_llm_runner::display::DisplayPage;

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-display-cut-v1")
}

#[test]
fn the_display_cut_samples_keep_their_checksums() {
    let sums = std::fs::read(data().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("0523a737"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(data().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 72);
}

/// Every page decodes, keeps its person's row, and, with the limit on, the
/// cut part is still there to read.
#[test]
fn every_display_cut_page_decodes_with_its_person_rows() {
    let mut names: Vec<String> = std::fs::read_dir(data())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    assert_eq!(names.len(), 72);
    for name in &names {
        let value: Value =
            serde_json::from_slice(&std::fs::read(data().join(name)).unwrap()).unwrap();
        let page: DisplayPage =
            serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(
            page.messages.iter().any(|entry| entry.row.role == "user"),
            "{name}"
        );
        let cut = value["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|entry| {
                entry["row"]["parts"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .any(|part| part.get("cut").is_some());
        assert_eq!(cut, name.starts_with("on-"), "{name}");
    }
}
