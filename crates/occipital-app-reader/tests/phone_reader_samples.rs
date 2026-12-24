//! The phone pins the reader sample sets under `test-vectors/` by tag and checksum, so a
//! file that changes after it is published must fail here before anything else reads it.

use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// Every file in the set matches its line in the set's `SHA256SUMS`, every file is
/// listed there, and every `.json` file parses. A published set must also never carry
/// the recording machine's user name, so every home path in it is the redacted one.
fn verify_published_set(set: &str, expected_files: usize) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(set);
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).unwrap();
    let mut listed = Vec::new();
    for line in sums.lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest, "{name}");
        if name.ends_with(".json") {
            let _: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        }
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(
            text.matches("/Users/").count(),
            text.matches("/Users/user-redact/").count(),
            "{name}"
        );
        listed.push(name.to_string());
    }
    let mut present: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "SHA256SUMS" && name != "README.md")
        .collect();
    present.sort();
    listed.sort();
    assert_eq!(listed, present, "every sample file is listed in SHA256SUMS");
    assert_eq!(listed.len(), expected_files);
}

/// The part-key set is recorded from the module's handlers over a fake Broca route;
/// `the_part_key_samples_are_what_the_handlers_answer` in `thalamus-harness-module`
/// compares every reply with these files. Here every file must match its checksum.
#[test]
fn the_part_key_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-broca-v2-keys", 8);
}

#[test]
fn the_contract_valid_head_part_key_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-broca-v3-keys", 8);
}

#[test]
fn the_contract_valid_head_session_fact_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-session-facts-v2", 7);
}

/// The sets served once runners moved to llm-runner 0.8. `occipital-module`
/// serves each again and compares the bytes; here every file must match its
/// checksum.
#[test]
fn the_runner_0_8_samples_are_complete_and_their_checksums_verify() {
    for (set, files) in [
        ("phone-reader-broca-v4-keys", 8),
        ("phone-session-facts-v3", 7),
        ("phone-reader-empty-claim-v2", 8),
        ("phone-reader-pi-v2", 6),
        ("phone-reader-tool-times-v3", 4),
        ("phone-reader-tool-display-v4", 22),
        ("phone-reader-files-v1", 2),
        ("phone-uploads-prompt-v1", 24),
        ("phone-reader-files-v2", 10),
        ("phone-uploads-prompt-v2", 30),
        ("phone-reader-broca-renumber-v1", 6),
        ("phone-reader-opencode2-live-v1", 9),
        ("phone-session-tier-v1", 6),
        ("phone-reader-relayed-v1", 4),
        ("phone-reader-history-intake-v1", 6),
        ("phone-reader-host-unknown-v1", 8),
        ("phone-reader-stop-all-v1", 13),
    ] {
        verify_published_set(&format!("test-vectors/{set}"), files);
    }
}

#[test]
fn contract_valid_head_samples_change_only_the_opaque_activity_token() {
    for (old, new, changed_files) in [
        ("phone-session-facts-v1", "phone-session-facts-v2", 2),
        (
            "phone-reader-broca-v2-keys",
            "phone-reader-broca-v3-keys",
            1,
        ),
    ] {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-vectors");
        let old_sums = std::fs::read_to_string(root.join(old).join("SHA256SUMS")).unwrap();
        let mut changed = 0;
        for line in old_sums.lines() {
            let (_, name) = line.split_once("  ").unwrap();
            let before = std::fs::read(root.join(old).join(name)).unwrap();
            let after = std::fs::read(root.join(new).join(name)).unwrap();
            if before == after {
                continue;
            }
            let mut before: serde_json::Value = serde_json::from_slice(&before).unwrap();
            let mut after: serde_json::Value = serde_json::from_slice(&after).unwrap();
            for value in [&mut before, &mut after] {
                let reply = if value.get("result").is_some() {
                    &mut value["result"]
                } else {
                    value
                };
                let token = reply
                    .as_object_mut()
                    .unwrap()
                    .remove("activityToken")
                    .unwrap();
                assert!(token.as_str().unwrap().starts_with("broca-activity-"));
            }
            assert_eq!(before, after, "{old}/{name}: only activityToken may change");
            changed += 1;
        }
        assert_eq!(changed, changed_files, "{old} -> {new}");
    }
}

/// Sends refused because no account can serve them yet, held rather than failed. Its
/// README lists what each case shows; the module's send tests prove each app file.
#[test]
fn the_account_wait_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-account-wait-v1", 6);
}

/// The same, adding a queued send refused at its turn and a turn that ended on the
/// account, with the final code. Its README lists what each case shows; the
/// module's send and session-facts tests prove each app file.
#[test]
fn the_account_wait_v2_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-account-wait-v2", 17);
}

#[test]
fn the_capacity_wait_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-capacity-wait-v1", 6);
}

/// A run that ended because its key's account is out of credit
/// (`billing_exhausted`), then a permanent error naming no code. The sample
/// set's README lists what each case shows; the module's session-fact tests
/// prove each file.
#[test]
fn the_out_of_credit_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-out-of-credit-v1", 8);
}

/// A run Broca paused because its account is at its limit: its resume time on
/// details, the newest page and a claim, then the chat once it has finished.
/// The sample set's README lists what each case shows; the module's
/// session-fact tests prove each file.
#[test]
fn the_account_pause_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-account-pause-v1", 8);
}

/// What a session's model is given before the conversation, from the plan in
/// force, and each refusal. Each set's README lists what each case shows; the
/// module's request-context sample test proves each file of the newest set,
/// `v2`, which keeps `v1`'s files.
#[test]
fn the_request_context_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-request-context-v1", 20);
    verify_published_set("test-vectors/phone-reader-request-context-v2", 26);
}

/// A head's run held on a tool call, stopped with `session.stop`. Its README lists what
/// each case shows.
#[test]
fn the_held_stop_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-stop-held-v1", 6);
}

/// A run paused on a held call is offered Stop by the grant, the stop names that run and
/// answers `stopped`, and a different run is active after it.
#[test]
fn the_recorded_held_stop_ends_the_paused_run() {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-vectors/phone-reader-stop-held-v1");
    let read = |name: &str| -> serde_json::Value {
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(name)).unwrap()).unwrap();
        value.get("result").cloned().unwrap_or(value)
    };
    let before = read("60-held-details.json");
    assert_eq!(before["sender"]["interrupt"], true);
    assert_eq!(before["lastRun"]["state"], "paused");
    assert_eq!(before["lastRun"]["reason"], "tool_held");
    let run = before["lastRun"]["runId"].clone();
    assert_eq!(read("61-held-stop.request.json")["runId"], run);
    assert_eq!(
        read("61-held-stop.json"),
        serde_json::json!({"state": "stopped", "runId": run})
    );
    let after = read("62-held-details-after.json")["lastRun"].clone();
    assert_eq!(after["state"], "active");
    assert_ne!(after["runId"], run);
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

/// Broca's own tool event samples decode into the display lane's tool inputs,
/// with the call's key and tool version when the event names them and without
/// them when it doesn't.
#[test]
fn broca_0_7_tool_events_map_to_tool_starts_and_ends() {
    use occipital_app_reader::display_events::{map, DisplayInput};
    use serde_json::json;
    let identity = |input: Option<DisplayInput>, name: &str| match input {
        Some(DisplayInput::ToolStarted(start)) => {
            assert!(
                !start.call_id.is_empty() && !start.tool.is_empty(),
                "{name}"
            );
            Some((start.call_key, start.schema_pin))
        }
        Some(DisplayInput::ToolFinished(end)) => {
            assert!(!end.call_id.is_empty() && !end.outcome.is_empty(), "{name}");
            None
        }
        other => panic!("{name}: {other:?}"),
    };
    for file in [
        "tool_started.json",
        "tool_finished.json",
        "approved.tool_started.json",
        "approved.tool_finished.json",
        "tool_started.frame.json",
        "tool_finished.frame.json",
        "approved.tool_started.frame.json",
        "approved.tool_finished.frame.json",
    ] {
        for (name, value) in broca_0_7::samples(file) {
            let envelope = if file.ends_with(".frame.json") {
                value
            } else {
                json!({"kind":"control", "event":value})
            };
            if let Some((call_key, schema_pin)) = identity(map(&envelope), &name) {
                assert_eq!(
                    (call_key.as_deref(), schema_pin.as_deref()),
                    (
                        envelope["event"]["call_key"].as_str(),
                        envelope["event"]["schema_pin"].as_str()
                    ),
                    "{name}"
                );
            }
            let mut legacy = envelope;
            for field in ["call_key", "schema_pin"] {
                legacy["event"].as_object_mut().unwrap().remove(field);
            }
            if let Some(identity) = identity(map(&legacy), &name) {
                assert_eq!(identity, (None, None), "{name}: legacy tools have no pin");
            }
        }
    }
}

/// The v2 reply is stamped with catalog 1.0's current digest on the page and on
/// its exact read, its text holds the three components the apps draw natively,
/// and the user row carries no stamp.
#[test]
fn the_v2_head_reply_carries_the_current_catalog_digest() {
    verify_published_set("test-vectors/phone-reader-head-rich-v2", 6);
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-vectors/phone-reader-head-rich-v2");
    let read = |name: &str| -> serde_json::Value {
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(name)).unwrap()).unwrap();
        value["result"].clone()
    };
    let page = read("02-newest-page.json");
    let rows = page["messages"].as_array().unwrap();
    let reply = rows.iter().find(|row| row["ordinal"] == 2).unwrap();
    assert_eq!(reply["role"], "assistant");
    assert_eq!(
        reply["richUi"],
        serde_json::json!({
            "catalogDigest": "4e256f56bf6a6f69d85f0bd9a101fd53637784fd76f7e8c53447069fd1dd77f5",
            "dialect": "1.0"
        })
    );
    let text = reply["text"].as_str().unwrap();
    for tag in ["<Badge ", "<Callout ", "<Table "] {
        assert!(text.contains(tag), "{tag}");
    }
    let user = rows.iter().find(|row| row["ordinal"] == 1).unwrap();
    assert_eq!(user["role"], "user");
    assert!(user.get("richUi").is_none());
    let exact = read("03-exact-read.json");
    assert_eq!(exact["messages"][0]["ordinal"], 2);
    assert_eq!(exact["messages"][0]["richUi"], reply["richUi"]);
}

/// Tool calls' start and answer times on a chat's tool parts. Its README lists
/// what each reply shows; `occipital-module` checks v2's replies are still what
/// it serves. v1, recorded from an OpenCode 1 chat, stays published as it was.
#[test]
fn the_tool_times_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-tool-times-v1", 4);
    verify_published_set("test-vectors/phone-reader-tool-times-v2", 4);
}

/// A chat with no messages, claimed with `heldVersion` alone. Its README lists what
/// each reply shows; `occipital-module` checks the replies are still what it serves.
#[test]
fn the_empty_claim_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-empty-claim-v1", 8);
}

/// Paging back past a moved head's cut. Its README lists what each page shows.
#[test]
fn the_head_history_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-head-history-v1", 3);
}

/// The oldest numbered page starts at the cut and hands over a cursor, not an ordinal.
/// Older pages are unnumbered, oldest first, joined without gaps, and never claim the
/// start while a cursor remains.
#[test]
fn a_moved_head_pages_back_past_its_cut_by_cursor() {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-vectors/phone-reader-head-history-v1");
    let read = |name: &str| -> serde_json::Value {
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(name)).unwrap()).unwrap();
        value.get("result").cloned().unwrap_or(value)
    };
    let ids = |page: &serde_json::Value| -> Vec<String> {
        page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["messageId"].as_str().unwrap().to_owned())
            .collect()
    };
    let numbered = read("01-oldest-numbered-page.json");
    let ordinals: Vec<u64> = numbered["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["ordinal"].as_u64().unwrap())
        .collect();
    assert_eq!(ordinals, (5337..5400).collect::<Vec<_>>());
    assert!(numbered.get("nextBeforeOrdinal").is_none());
    assert!(numbered["nextBeforeCursor"].is_string());
    for name in [
        "02-before-cursor-page-1.json",
        "03-before-cursor-page-2.json",
    ] {
        let page = read(name);
        assert_eq!(page["messages"].as_array().unwrap().len(), 50, "{name}");
        assert!(
            page["messages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("ordinal").is_none()),
            "{name}"
        );
        assert!(page["nextBeforeCursor"].is_string(), "{name}");
        assert!(page.get("reachedStart").is_none(), "{name}");
    }
    let first = ids(&read("02-before-cursor-page-1.json"));
    let second = ids(&read("03-before-cursor-page-2.json"));
    assert!(first.last().unwrap().starts_with("msg_0cd8d2c7e001"));
    // OpenCode message ids sort by creation, so each older page ends before the next one starts.
    assert!(second.last().unwrap() < first.first().unwrap());
    assert!(first.last().unwrap() < &ids(&numbered)[0]);
}

/// Model names as the apps show them. Its README lists what each file shows.
#[test]
fn the_model_name_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-model-names-v1", 4);
}

/// A Pi chat as the apps read it. Its README lists what each reply shows;
/// `occipital-module` checks the replies are still what it serves.
#[test]
fn the_pi_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-pi-v1", 6);
}

/// What tool providers wrote for a chat's calls, as the apps read it. Its README
/// lists what each file shows. v3 is served from an OpenCode 2 chat, and
/// `occipital-module` checks it is still what it serves. v2, the same set from
/// an OpenCode 1 chat, and v1, an earlier v2 whose templates name an older tool
/// catalog digest, stay published as they were.
#[test]
fn the_tool_display_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-tool-display-v1", 22);
    verify_published_set("test-vectors/phone-reader-tool-display-v2", 22);
    verify_published_set("test-vectors/phone-reader-tool-display-v3", 22);
}

/// Tool calls on the live display lane. Its README lists what each file shows.
#[test]
fn the_tool_frame_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-tool-frames-v1", 8);
}

/// A message streamed under a `live_id` until its host stores it. Its README lists
/// what each file shows.
#[test]
fn the_live_id_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-reader-live-ids-v1", 8);
}

/// The person's commands through the relay and through the phone route; the
/// module's command tests prove what each file says.
#[test]
fn the_command_samples_are_complete_and_their_checksums_verify() {
    verify_published_set("test-vectors/phone-commands-v1", 36);
    verify_published_set("test-vectors/phone-commands-v2", 24);
}
