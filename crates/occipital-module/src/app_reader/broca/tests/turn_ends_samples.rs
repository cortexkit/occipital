//! The sample set `phone-reader-turn-ends-v1`: which messages ended their
//! run, as `turnEnds` names them for an app that asks with `acceptTurnEnds`.
//! Its README says what each file shows.
//!
//! The runner attributes each message to its run (`run.final`, llm-runner
//! §6). While a run's end isn't stored its newest message reads `final:
//! false`, and when it is, that message reads `final: true` under the same
//! version. Every reply goes through the module's own handlers over a fake
//! Model Runner route.

use super::served_samples::{decoded, Served};
use super::*;
use crate::app_reader::resolve::Entorhinal;
use crate::app_reader::{AppReader, TRANSCRIPT_PAGE, TRANSCRIPT_WATCH};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-turn-ends-v1";

struct AnySession;

#[async_trait]
impl Entorhinal for AnySession {
    async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref", "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":"broca", "session":params["session"], "harness":"broca",
            "project_root": crate::test_paths::absolute("/workspace/project"), "network":"yes", "network_history":[]}}),
        )
    }
}

struct ReadRoutes(Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for ReadRoutes {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// A stored message of run `run`, `ended` when it is that run's last.
fn message(ordinal: u64, role: &str, text: &str, run: Option<(&str, bool)>) -> Value {
    let mut entry = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
        "message": {"role": role, "content": [{"type": "text", "text": text}]}});
    if let Some((run, ended)) = run {
        entry["run"] = json!({"run_id": run, "episode": "e1", "final": ended});
    }
    entry
}

/// Two finished runs and a third still running.
fn chat() -> Vec<Value> {
    vec![
        message(1, "user", "Check the build.", Some(("run_1", false))),
        message(2, "assistant", "The build passes.", Some(("run_1", true))),
        message(3, "user", "And the tests?", Some(("run_2", false))),
        message(4, "assistant", "All 40 pass.", Some(("run_2", true))),
        message(
            5,
            "user",
            "Write the release notes.",
            Some(("run_3", false)),
        ),
        message(6, "assistant", "Writing them now.", Some(("run_3", false))),
    ]
}

fn params(extra: Value) -> Value {
    let mut params =
        json!({"session": "alfonso:s1", "harness": "broca", "limit": 4, "acceptTurnEnds": true});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    params
}

fn claim(page: &Value) -> Value {
    let messages = page["messages"].as_array().unwrap();
    json!({"heldVersion": page["version"],
        "heldFloorMessageId": messages.first().unwrap()["messageId"],
        "sinceMessageId": messages.last().unwrap()["messageId"]})
}

/// Serve `request` as sample `name`, and return its result.
async fn read(served: &mut Served, corr: u64, name: &str, request: Value) -> Value {
    let reply = served.read(corr, &request).await;
    let result = decoded(&reply)["result"].clone();
    served.keep(name, &request, reply);
    result
}

/// A transcript watch's next notice, waiting past its slow sweep.
async fn notice(served: &mut Served, corr: u64) -> (Vec<u8>, Value) {
    let sweep = occipital_app_reader::transcript_watch::TRANSCRIPT_SWEEP;
    let (ty, bytes) = served.next(corr, sweep * 2).await.unwrap();
    assert_eq!(
        ty,
        FrameType::StreamData,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let notice = decoded(&bytes);
    (bytes, notice)
}

#[tokio::test(start_paused = true)]
async fn the_turn_ends_samples_are_what_the_reader_serves() {
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = chat();
    *route.run_state.lock().unwrap() = json!({"run_id": "run_3", "state": "active"});
    let app = Arc::new(AppReader::new(Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(AnySession))),
        Arc::new(ReadRoutes(route.clone())),
    ))));
    let mut served = Served::new(SET, app);

    // 01: the newest page names the ends among its rows: m4. Run 3 is still
    // going, so m6 isn't one yet.
    let page = json!({"method": TRANSCRIPT_PAGE, "params": params(json!({}))});
    let newest = read(&mut served, 1, "01-page", page).await;
    assert_eq!(newest["turnEnds"], json!(["m4"]), "{newest}");

    // 02: the page back names the end among its rows: m2.
    let back = json!({"method": TRANSCRIPT_PAGE,
        "params": params(json!({"beforeOrdinal": 3}))});
    let older = read(&mut served, 2, "02-page-back", back).await;
    assert_eq!(older["turnEnds"], json!(["m2"]), "{older}");

    // 03: without the opt-in, no reply carries the list.
    let mut plain = params(json!({}));
    plain.as_object_mut().unwrap().remove("acceptTurnEnds");
    let plain_page = read(
        &mut served,
        3,
        "03-page-without-opt-in",
        json!({"method": TRANSCRIPT_PAGE, "params": plain}),
    )
    .await;
    assert!(plain_page.get("turnEnds").is_none(), "{plain_page}");

    // 04: the app watches the page it holds. Run 3 ends: its last message, m6,
    // now reads `final: true`, under the same version. The watch's notice is
    // `matched` with no new rows, and names m6 because its claim covers it.
    let mut watch = json!({"method": TRANSCRIPT_WATCH,
        "params": params(json!({"claim": claim(&newest)}))});
    served.send(4, &watch).await;
    route.entries.lock().unwrap()[5] =
        message(6, "assistant", "Writing them now.", Some(("run_3", true)));
    *route.run_state.lock().unwrap() = json!({"run_id": "run_3", "state": "completed"});
    let (bytes, ended) = notice(&mut served, 4).await;
    assert_eq!(ended["claim"], "matched", "{ended}");
    assert_eq!(ended["newTurns"], json!([]), "{ended}");
    assert_eq!(ended["turnEnds"], json!(["m4", "m6"]), "{ended}");
    served.keep("04-watch-run-ended", &watch, bytes);
    served.cancel(4);

    // 05: an app that missed that notice comes back after another whole run.
    // Its claim names both ends in the range it covers, from the vouch (m5)
    // on: m6 among the rows it holds and m8 among the new ones. m4 is below
    // the vouch, so the list says nothing of it; the app keeps what it knew.
    route.entries.lock().unwrap().extend([
        message(7, "user", "Thanks.", Some(("run_4", false))),
        message(8, "assistant", "You're welcome.", Some(("run_4", true))),
    ]);
    *route.run_state.lock().unwrap() = json!({"run_id": "run_4", "state": "completed"});
    let caught_up = read(
        &mut served,
        5,
        "05-claim-missed-end-then-a-run",
        json!({"method": TRANSCRIPT_PAGE, "params": params(json!({"claim": claim(&newest)}))}),
    )
    .await;
    assert_eq!(caught_up["claim"], "matched", "{caught_up}");
    assert_eq!(caught_up["vouchedFromMessageId"], "m5", "{caught_up}");
    assert_eq!(caught_up["turnEnds"], json!(["m6", "m8"]), "{caught_up}");

    // 06: a held row changes in place, so the claim is `diverged`; its resync
    // and the rows from the vouch on carry the list.
    route.entries.lock().unwrap()[7] = message(
        8,
        "assistant",
        "You're very welcome.",
        Some(("run_4", true)),
    );
    let fresh_held = json!({"heldVersion": caught_up["version"],
        "heldFloorMessageId": "m5", "sinceMessageId": "m8"});
    let diverged = read(
        &mut served,
        6,
        "06-claim-diverged",
        json!({"method": TRANSCRIPT_PAGE, "params": params(json!({"claim": fresh_held}))}),
    )
    .await;
    assert_eq!(diverged["claim"], "diverged", "{diverged}");
    assert_eq!(diverged["turnEnds"], json!(["m6", "m8"]), "{diverged}");

    // 07: a rewrite. The history counter moves, and m6 is no longer the end
    // of its run: the run went on to m7, a message stored in its place. The
    // claim at the old version gets a fresh page with the list as it is now.
    route
        .history
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    {
        let mut entries = route.entries.lock().unwrap();
        entries.truncate(5);
        entries.push(message(
            6,
            "assistant",
            "Writing them now.",
            Some(("run_3", false)),
        ));
        entries.push(message(
            7,
            "assistant",
            "Here they are.",
            Some(("run_3", true)),
        ));
    }
    *route.run_state.lock().unwrap() = json!({"run_id": "run_3", "state": "completed"});
    let old_held = json!({"heldVersion": caught_up["version"],
        "heldFloorMessageId": "m5", "sinceMessageId": "m8"});
    watch["params"]["claim"] = old_held;
    let rewritten = read(
        &mut served,
        7,
        "07-claim-after-rewrite",
        json!({"method": TRANSCRIPT_PAGE, "params": watch["params"].clone()}),
    )
    .await;
    assert_ne!(rewritten["version"], caught_up["version"], "{rewritten}");
    assert_eq!(rewritten["turnEnds"], json!(["m4", "m7"]), "{rewritten}");

    // 08: a claim on the rewritten page. Nothing of the history before the
    // rewrite is named: m8, which that history ended a run with, is gone.
    let mut held = rewritten["resync"].clone();
    held["version"] = rewritten["version"].clone();
    let after_rewrite = read(
        &mut served,
        8,
        "08-claim-on-rewritten-page",
        json!({"method": TRANSCRIPT_PAGE,
            "params": params(json!({"claim": claim(&held)}))}),
    )
    .await;
    assert_eq!(after_rewrite["claim"], "matched", "{after_rewrite}");
    assert_eq!(
        after_rewrite["turnEnds"],
        json!(["m4", "m7"]),
        "{after_rewrite}"
    );

    // 09: a runner that doesn't attribute messages to runs. The list is left
    // out, which means unknown, not none.
    *route.entries.lock().unwrap() = chat()
        .into_iter()
        .map(|mut entry| {
            entry.as_object_mut().unwrap().remove("run");
            entry
        })
        .collect();
    route
        .history
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let unknown = read(
        &mut served,
        9,
        "09-page-runner-without-runs",
        json!({"method": TRANSCRIPT_PAGE, "params": params(json!({}))}),
    )
    .await;
    assert!(unknown.get("turnEnds").is_none(), "{unknown}");
    served.check();
}
