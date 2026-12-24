//! The apps pin the sample sets under `test-vectors/` by tag and checksum, so a file
//! that changes after it is published must fail here before anything else reads it.

use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// The files that describe a set. Few sets pin them.
const DESCRIPTIONS: [&str; 2] = ["README.md", "PROVENANCE.md"];

/// Every file in every set matches its line in the set's `SHA256SUMS`, is listed there,
/// and parses if it is a `.json` file. A set also never carries the recording machine's
/// user name, so every home path in it is the redacted one.
#[test]
fn every_published_set_is_complete_and_unchanged() {
    let sets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-vectors");
    for set in std::fs::read_dir(sets).unwrap() {
        let root = set.unwrap().path();
        let set = root.file_name().unwrap().to_string_lossy().into_owned();
        let sums = std::fs::read_to_string(root.join("SHA256SUMS"))
            .unwrap_or_else(|error| panic!("{set}: {error}"));
        let mut listed = Vec::new();
        for line in sums.lines() {
            let (digest, name) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(root.join(name)).unwrap();
            let is = format!("{:x}", Sha256::digest(&bytes));
            assert_eq!(is, digest, "{set}/{name}");
            if name.ends_with(".json") {
                let _: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            }
            let text = String::from_utf8_lossy(&bytes);
            assert_eq!(
                text.matches("/Users/").count(),
                text.matches("/Users/user-redact/").count(),
                "{set}/{name}"
            );
            if !DESCRIPTIONS.contains(&name) {
                listed.push(name.to_string());
            }
        }
        let mut present: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "SHA256SUMS" && !DESCRIPTIONS.contains(&name.as_str()))
            .collect();
        present.sort();
        listed.sort();
        assert_eq!(listed, present, "{set}");
    }
}

#[path = "fixtures/broca_0_7.rs"]
mod broca_0_7;

#[test]
fn broca_0_7_approved_read_keeps_tool_pairing_and_ignores_dispatch_metadata() {
    for (name, reply) in broca_0_7::samples("approved.session.read.json") {
        let entries = reply["result"]["messages"].as_array().unwrap();
        assert_eq!(
            entries[1]["tool_calls"][0]["call_key"],
            format!("{}:5", reply["result"]["lineage_id"].as_str().unwrap()),
            "{name}"
        );
        for full in [false, true] {
            let rows = occipital_app_reader::broca_entries::rows(entries, full).unwrap();
            assert_eq!(rows.len(), 4, "{name}");
            assert_eq!(rows[1].display["parts"][0]["tool"], "work", "{name}");
            assert_eq!(
                rows[1].display["parts"][0]["callId"], "approved-call",
                "{name}"
            );
            assert!(
                rows[1].display["parts"][0]["outputBytes"].as_u64().unwrap() > 0,
                "{name}"
            );
            if full {
                assert_eq!(rows[1].display["parts"][0]["isError"], false, "{name}");
                assert!(
                    rows[1].display.get("fullContentUnavailable").is_none(),
                    "{name}"
                );
            }
            for row in &rows {
                assert!(row.display.get("unreadable").is_none(), "{name}");
                assert!(!row.display.to_string().contains("call_key"), "{name}");
                assert!(!row.display.to_string().contains("schema_pin"), "{name}");
            }
            let mut legacy = entries.clone();
            legacy[1].as_object_mut().unwrap().remove("tool_calls");
            let old_rows = occipital_app_reader::broca_entries::rows(&legacy, full).unwrap();
            assert_eq!(
                serde_json::to_value(rows.iter().map(|r| &r.display).collect::<Vec<_>>()).unwrap(),
                serde_json::to_value(old_rows.iter().map(|r| &r.display).collect::<Vec<_>>())
                    .unwrap(),
                "{name}: attribution is intentionally not projected"
            );
        }
    }
}
