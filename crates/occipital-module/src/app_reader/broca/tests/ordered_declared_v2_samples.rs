//! Thalamus declaring `block_order` on all three hosts (OpenCode 2.5.1, Pi
//! 1.10.0, Claude Code 2.1.347), recorded again with its intake fix, copied
//! unchanged with their checksums into
//! `tests/data/thalamus-block-order-declared-v2.1/`.
//!
//! The runner orders only what it announced live. A message it took in as
//! history (adopted from another runner, or stored before the declaration)
//! has no `part_orders`, so Chat Views serves its parts with no `order`, and
//! the apps draw it as stored, with no live block to replace. Each host's
//! history read holds such an assistant reply, then a person's message and a
//! reply announced live, whose parts carry their orders. The sample set the
//! apps pin is `phone-reader-ordered-declared-v2`; its README says what each
//! file shows.

use super::ordered_samples::{host_chat, ordered_page, store};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};

const HOSTS: [&str; 3] = ["opencode2", "pi", "claude-code"];
const SET: &str = "phone-reader-ordered-declared-v2";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-block-order-declared-v2.1")
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_declared_block_order_v2_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("988dce489a7dc03b"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 10);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The orders of each part of each assistant row of a served page, in order.
fn assistant_orders(page: &[u8]) -> Vec<Vec<Option<u64>>> {
    decoded(page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "assistant")
        .map(|row| {
            row["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| part.get("order").and_then(Value::as_u64))
                .collect()
        })
        .collect()
}

/// For each host, the stored reply announced live is served with every part's
/// order, and a reply taken in as history with none, through the real
/// handlers, from a runner whose `role.describe` is the recorded one.
#[tokio::test]
async fn the_declared_block_order_v2_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    for host in HOSTS {
        for (case, read) in [
            ("page", format!("{host}-session.read.json")),
            ("history-page", format!("{host}-history-session.read.json")),
        ] {
            let (app, route) = host_chat(host);
            *route.describe.lock().unwrap() = Some(recorded(&format!("{host}-role.describe.json")));
            let served = match served.as_mut() {
                Some(served) => {
                    served.serve_with(app);
                    served
                }
                None => served.insert(Served::new(SET, app)),
            };
            store(&route, &runner_result(recorded(&read)).unwrap());
            let page = ordered_page(host);
            corr += 1;
            let reply = served.read(corr, &page).await;
            let orders = assistant_orders(&reply);
            let live = orders.last().expect("an assistant row");
            assert!(
                live.iter().all(Option::is_some),
                "{host} {case}: {orders:?}"
            );
            assert!(
                live.windows(2).all(|pair| pair[0] < pair[1]),
                "{host} {case}: {orders:?}"
            );
            if case == "history-page" {
                assert_eq!(orders.len(), 2, "{host}: {orders:?}");
                assert!(
                    !orders[0].is_empty() && orders[0].iter().all(Option::is_none),
                    "{host}: the reply taken in as history has no orders: {orders:?}"
                );
            } else {
                assert_eq!(orders.len(), 1, "{host}: {orders:?}");
            }
            served.keep(&format!("{corr:02}-{host}-{case}"), &page, reply);
        }
    }
    served.unwrap().check();
}
