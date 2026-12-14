//! Thalamus declaring `block_order` on all three hosts (OpenCode 2.5.1, Pi
//! 1.10.0, Claude Code 2.1.346), recorded on the tree that turns it on,
//! without the test-only declaration override: each host's `role.describe`
//! and one stored ordered reply, copied unchanged with their checksums into
//! `tests/data/thalamus-block-order-declared-v1/`.
//!
//! Chat Views asks for the ordered feed only from a runner that declares
//! `block_order`, and serves each part of a stored reply with the `order` the
//! runner gave it, so an app replaces a live block with the stored part of the
//! same message and order. The sample set the apps pin is
//! `phone-reader-ordered-declared-v1`; its README says what each file shows.

use super::ordered_samples::{host_chat, ordered_page, reply_orders, store};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

const HOSTS: [&str; 3] = ["opencode2", "pi", "claude-code"];
const SET: &str = "phone-reader-ordered-declared-v1";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-block-order-declared-v1")
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_declared_block_order_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("933117e117579291"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 7);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// Each host's answer passes the check the reader caches it by, and declares
/// `block_order` with the groups the ordered feed relies on.
#[test]
fn every_host_declares_block_order() {
    for host in HOSTS {
        let describe = recorded(&format!("{host}-role.describe.json"));
        let checked = check_describe(&describe)
            .unwrap_or_else(|error| panic!("{host}: check_describe refused: {error:?}"));
        for group in ["block_order", "live_events", "read_display_facts"] {
            assert!(checked.declares(group), "{host}: {group}");
        }
    }
}

/// Each host's stored reply is served with every part's `order`, ascending,
/// through the real handlers, from a runner whose `role.describe` is the
/// recorded one.
#[tokio::test]
async fn the_declared_block_order_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    for (index, host) in HOSTS.into_iter().enumerate() {
        let (app, route) = host_chat(host);
        *route.describe.lock().unwrap() = Some(recorded(&format!("{host}-role.describe.json")));
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        store(
            &route,
            &runner_result(recorded(&format!("{host}-session.read.json"))).unwrap(),
        );
        let page = ordered_page(host);
        let reply = served.read(index as u64 + 1, &page).await;
        let orders = reply_orders(&reply);
        assert_eq!(orders.len(), 1, "{host}: {orders:?}");
        let orders: Vec<u64> = orders[0]
            .iter()
            .map(|order| order.unwrap_or_else(|| panic!("{host}: a part has no order")))
            .collect();
        assert!(
            orders.windows(2).all(|pair| pair[0] < pair[1]),
            "{host}: {orders:?}"
        );
        assert!(
            decoded(&reply)["result"]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["role"] == "assistant"),
            "{host}"
        );
        served.keep(&format!("{:02}-{host}-page", index + 1), &page, reply);
    }
    served.unwrap().check();
}
