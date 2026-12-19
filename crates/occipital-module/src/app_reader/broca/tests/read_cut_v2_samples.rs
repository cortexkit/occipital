//! Third-Party Harnesses' stored reads with cut tool results, re-recorded for
//! runner contract 0.10.43 (`tests/data/thalamus-read-cut-v2/`, copied
//! unchanged): the runner's note starts its own line, says "1 byte" for one
//! byte, and Claude Code 2.1.353 and Antigravity 1.5.29 join OpenCode 2.5.1
//! and Pi 1.10.0. Claude Code's cases are failed results cut to Claude Code's
//! own limit, a provider refusal that Claude Code receives as JSON, and a
//! refusal whose detail alone is past that limit, which becomes a fixed
//! message. Through Chat Views' real handlers each call reads as the model saw
//! it, the same after a restart where one was recorded. The first reads are
//! the sample set `phone-reader-tool-result-cut-hosts-v2`.

use super::ordered_samples::{host_chat, store};
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-tool-result-cut-hosts-v2";
const NOTICE: &str = "[The runner cut this result: ";
const RECORDING: &str = "thalamus-read-cut-v2";

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn read(name: &str) -> Value {
    let body: Value =
        serde_json::from_slice(&std::fs::read(data().join(RECORDING).join(name)).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_read_cut_v2_samples_keep_their_checksums() {
    let folder = data().join(RECORDING);
    let sums = std::fs::read(folder.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("3e0d1f95"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(folder.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 23);
}

/// The first tool part of a page or exact read, with its row's ordinal.
fn call(reply: &[u8]) -> (u64, Value) {
    let page = decoded(reply);
    let rows = page["result"]["messages"].as_array().unwrap().clone();
    assert!(
        rows.iter().all(|row| row["parts"]
            .as_array()
            .is_some_and(|parts| parts.iter().all(|part| part["type"] != "unreadable"))),
        "{page}"
    );
    rows.iter()
        .find_map(|row| {
            row["parts"]
                .as_array()?
                .iter()
                .find(|part| part["type"] == "tool")
                .map(|part| (row["ordinal"].as_u64().unwrap(), part.clone()))
        })
        .unwrap_or_else(|| panic!("no call: {page}"))
}

/// The harness a case's file name starts with.
fn harness(case: &str) -> &'static str {
    ["opencode2", "pi", "claude-code", "antigravity"]
        .into_iter()
        .find(|harness| case.starts_with(harness))
        .unwrap()
}

/// The host's recorded `role.describe`.
fn describe(harness: &str) -> Value {
    let path = if harness == "antigravity" {
        data().join("thalamus-antigravity-chat-v2/role-describe.json")
    } else {
        data()
            .join("thalamus-reply-method-v1")
            .join(format!("{harness}-role-describe.json"))
    };
    let describe: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    describe.get("result").cloned().unwrap_or(describe)
}

/// Serve `case`'s recording and return its call's part from an exact read of
/// the message holding it, keeping the page and the read when `keep` names
/// their first number.
async fn serve(served: &mut Served, case: &str, keep: Option<u64>) -> Value {
    let harness = harness(case);
    let (app, route) = host_chat(harness);
    *route.describe.lock().unwrap() = Some(describe(harness));
    store(&route, &read(&format!("{case}.json")));
    served.serve_with(app);
    let corr = keep.unwrap_or(90);
    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": harness, "limit": 20}});
    let reply = served.read(corr, &page).await;
    let (ordinal, _) = call(&reply);
    if let Some(at) = keep {
        served.keep(&format!("{at:02}-{case}-page"), &page, reply);
    }
    let exact = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "harness": harness, "messageOrdinal": ordinal}});
    let reply = served.read(corr + 1, &exact).await;
    let (_, part) = call(&reply);
    if let Some(at) = keep {
        served.keep(&format!("{:02}-{case}-exact", at + 1), &exact, reply);
    }
    part
}

/// A result cut by bytes or by lines reads as a call that succeeded, its
/// output ending with the runner's note on a line of its own; a cut error
/// stays failed and keeps the note. On Claude Code every case is a failed
/// result, and a refusal arrives as the JSON Claude Code received, so its note
/// sits inside that JSON. Each case recorded again after a restart reads the
/// same.
#[tokio::test]
async fn cut_results_read_as_the_model_saw_them_on_each_host_v2() {
    let cases: [(&str, &[&str], bool); 5] = [
        ("opencode2", &["bytes", "lines", "error"], true),
        ("pi-idle", &["bytes", "lines", "error"], false),
        ("pi-busy", &["bytes", "lines", "error"], false),
        (
            "claude-code",
            &["failed-11025", "failed-20000", "refusal", "fallback"],
            true,
        ),
        ("antigravity", &["bytes", "error"], false),
    ];
    let (app, _) = host_chat("pi");
    let mut served = Served::new(SET, app);
    let mut at = 1;
    for (host, kinds, restarts) in cases {
        for kind in kinds {
            let first = format!("{host}-{kind}-first");
            let part = serve(&mut served, &first, Some(at)).await;
            at += 2;
            let content = part["content"]
                .as_str()
                .unwrap_or_else(|| panic!("{first}: {part}"));
            assert!(
                content.contains(NOTICE),
                "{first}: {}",
                &content[content.len().saturating_sub(300)..]
            );
            let failed = host == "claude-code" || *kind == "error";
            assert_eq!(part["isError"] == true, failed, "{first}: {part}");
            if host != "claude-code" {
                assert!(
                    content.contains(&format!("\n{NOTICE}")),
                    "{first}: the note starts its own line"
                );
            }
            if *kind == "fallback" {
                assert!(
                    content.contains("The tool's error message was too long to show."),
                    "{first}: {content}"
                );
            }
            if restarts {
                let again = serve(&mut served, &format!("{host}-{kind}-restart"), None).await;
                for member in ["content", "isError", "outputBytes"] {
                    assert_eq!(again[member], part[member], "{host}-{kind}: {member}");
                }
            }
        }
    }
    served.check();
}

/// Every display-form page of `thalamus-display-cut-v2` decodes as the
/// contract's `DisplayPage` and keeps its person's rows, and with the limit on
/// the cut part is still there to read. Chat Views reads display-form history
/// only to give a person's row the app's message id.
#[test]
fn every_display_cut_v2_page_decodes_with_its_person_rows() {
    let folder = data().join("thalamus-display-cut-v2");
    let sums = std::fs::read(folder.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("c44f8355"));
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(folder.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    assert_eq!(names.len(), 80);
    for name in &names {
        let value: Value =
            serde_json::from_slice(&std::fs::read(folder.join(name)).unwrap()).unwrap();
        let page: cortexkit_role_llm_runner::display::DisplayPage =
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
