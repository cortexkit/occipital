//! Third-Party Harnesses' stored reads with cut tool results
//! (`tests/data/thalamus-read-cut-v1/`, copied unchanged; runner contract
//! 0.10.40 wording): `session.read` with display facts on Pi 1.10.0 (idle and
//! in-flight, from ordinal 2) and OpenCode 2.5.1, for a result cut by bytes, by
//! lines, and an error result, each first and after a restart. The native
//! rows carry no cut counts: only the stored text, ending with the runner's
//! notice, and the error state. Through Chat Views' real handlers each call
//! reads as the model saw it, the same after the restart. The first reads are
//! the sample set `phone-reader-tool-result-cut-hosts-v1`.

use super::ordered_samples::{host_chat, store};
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "phone-reader-tool-result-cut-hosts-v1";
const NOTICE: &str = "[The runner cut this result: ";

fn data() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn read(name: &str) -> Value {
    let body: Value = serde_json::from_slice(
        &std::fs::read(data().join("thalamus-read-cut-v1").join(name)).unwrap(),
    )
    .unwrap();
    body.get("result").cloned().unwrap_or(body)
}

#[test]
fn the_read_cut_samples_keep_their_checksums() {
    let folder = data().join("thalamus-read-cut-v1");
    let sums = std::fs::read(folder.join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("8355ea33"));
    let mut count = 0;
    for line in String::from_utf8(sums).unwrap().lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(folder.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 18);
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

/// Serve `case`'s recording and return its call's part from an exact read of
/// the message holding it, keeping the page and the read when `keep` names
/// their first number.
async fn serve(served: &mut Served, case: &str, keep: Option<u64>) -> Value {
    let harness = if case.starts_with("pi-") {
        "pi"
    } else {
        "opencode2"
    };
    let (app, route) = host_chat(harness);
    let describe: Value = serde_json::from_slice(
        &std::fs::read(
            data()
                .join("thalamus-reply-method-v1")
                .join(format!("{harness}-role-describe.json")),
        )
        .unwrap(),
    )
    .unwrap();
    *route.describe.lock().unwrap() = Some(describe.get("result").cloned().unwrap_or(describe));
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
/// output ending with the runner's notice; a cut error stays failed and keeps
/// the notice. Each reads the same after the host restarted.
#[tokio::test]
async fn cut_results_read_as_the_model_saw_them_on_each_host() {
    let (app, _) = host_chat("pi");
    let mut served = Served::new(SET, app);
    let mut at = 1;
    for host in ["opencode2", "pi-idle", "pi-busy"] {
        for kind in ["bytes", "lines", "error"] {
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
            assert_eq!(part["isError"] == true, kind == "error", "{first}: {part}");
            let again = serve(&mut served, &format!("{host}-{kind}-restart"), None).await;
            for member in ["content", "isError", "outputBytes"] {
                assert_eq!(again[member], part[member], "{host}-{kind}: {member}");
            }
        }
    }
    served.check();
}
