//! The sample set the desktop pins for a project removal,
//! `phone-reader-project-removal-v1`: each request sent through the app
//! reader's real serving path on the trusted desktop's route, with Agents and
//! Projects' and Agent Coordination's answers stood in for in the shapes
//! they serve.

use std::time::Duration;

use subc_protocol::{FrameType, Principal, RouteTarget};

use super::tests::{at, chats, done_chats, Chats};
use super::*;
use crate::app_reader::broca::tests::served_samples::Served;

const SET: &str = "phone-reader-project-removal-v1";

/// The trusted desktop's route, as the daemon stamps it.
fn desktop() -> crate::app_reader::RouteBinding {
    (
        Some(Principal::Direct),
        RouteTarget::ManagementSurface {
            module_id: crate::MODULE_ID.into(),
        },
        None,
        None,
        Some(subc_protocol::peer::OperatorApp::new(
            "alfonso-desktop",
            123,
        )),
    )
}

struct Sample {
    served: Served,
    corr: u64,
}

impl Sample {
    /// Send `method` with `params`, keep its one reply as `name`, and return
    /// it decoded.
    async fn keep(&mut self, name: &str, method: &str, params: Value) -> Value {
        self.corr += 1;
        let request = json!({"method": method, "params": params});
        self.served.send(self.corr, &request).await;
        let (ty, reply) = self
            .served
            .next(self.corr, Duration::from_secs(60))
            .await
            .unwrap();
        assert!(matches!(ty, FrameType::Response | FrameType::Error));
        let decoded: Value = serde_json::from_slice(&reply).unwrap();
        self.served
            .keep(&format!("{:02}-{name}", self.corr), &request, reply);
        decoded
    }
}

fn chats_of(sessions: &[&str]) -> Vec<Value> {
    sessions
        .iter()
        .map(|session| json!({"runner": "broca", "harness": "broca", "sessionId": session}))
        .collect()
}

#[tokio::test]
async fn the_project_removal_samples_are_what_the_desktop_is_served() {
    // ses-a: a card, its output, three notices, a waiting-list line, a
    // delivered message's receipt and a message still being resent.
    // ses-b: the same without the last two. ses-c: only a message still
    // being resent.
    let c: Chats = chats();
    c.held("ses-a", "msg-held");
    c.receipt_row("ses-a", "msg-done", 8);
    c.held("ses-c", "msg-c");
    let app = Arc::new(crate::app_reader::AppReader::default());
    app.set_removal(c.removal.clone());
    let mut sample = Sample {
        served: Served::new(SET, app).on_route(desktop()),
        corr: 0,
    };

    // 01: the preview of all three.
    let preview = sample
        .keep(
            "preview",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": chats_of(&["ses-a", "ses-b", "ses-c"])}),
        )
        .await;
    let digest = preview["result"]["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        preview["result"]["groups"][1],
        json!({"group": "send_records", "chats": 3, "held": 2, "records": 3})
    );

    // 02: before Chat Views has found the receipt.
    let status = sample
        .keep("status-no-receipt", STATUS, json!({"removalId": "rm-1"}))
        .await;
    assert_eq!(status["result"]["state"], "no_receipt");

    // 03: the receipt names the review with both groups, and Agent
    // Coordination's chat group is still pending.
    c.receipt("rm-1", &digest, &[DISPLAY, SEND_RECORDS]);
    c.settle(
        "rm-1",
        json!([{"group": "quick_sessions", "status": "pending"}]),
    );
    c.removal.pass().await.unwrap();
    let status = sample
        .keep("status-waiting", STATUS, json!({"removalId": "rm-1"}))
        .await;
    assert_eq!(status["result"]["state"], "waiting");

    // 04: Agent Coordination deleted ses-a and ses-c and kept ses-b. ses-a
    // loses both groups except its message still being resent; ses-c's held
    // message stays too; ses-b keeps everything.
    c.settle("rm-1", done_chats(&["ses-a", "ses-c"]));
    c.removal.pass().await.unwrap();
    let status = sample
        .keep(
            "status-done-one-chat-kept",
            STATUS,
            json!({"removalId": "rm-1"}),
        )
        .await;
    assert_eq!(
        status["result"]["groups"],
        json!([
            {"group": "display", "selected": true, "state": "done",
             "deleted": 5, "alreadyGone": 0, "changed": 0, "kept": 5},
            {"group": "send_records", "selected": true, "state": "done",
             "deleted": 2, "alreadyGone": 0, "changed": 0, "kept": 1},
        ])
    );

    // 05 and 06: a review of ses-b, whose waiting-list line moves on before
    // the removal. Only `send_records` is selected; the line stays with its
    // message, and the cards are untouched.
    at(30);
    let preview = sample
        .keep(
            "preview-one-chat",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": chats_of(&["ses-b"])}),
        )
        .await;
    let digest = preview["result"]["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    c.write(
        &c.opened.shared,
        "UPDATE harness_app_send_queue SET state = 'unknown' WHERE session = 'ses-b'",
        vec![],
    );
    c.receipt("rm-2", &digest, &[SEND_RECORDS]);
    c.settle("rm-2", done_chats(&["ses-b"]));
    c.removal.pass().await.unwrap();
    let status = sample
        .keep("status-changed-line", STATUS, json!({"removalId": "rm-2"}))
        .await;
    assert_eq!(status["result"]["groups"][1]["changed"], 1);

    // 07 and 08: a review whose removal Agent Coordination answers with a
    // verdict: nothing is deleted.
    at(40);
    let preview = sample
        .keep(
            "preview-again",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": chats_of(&["ses-b"])}),
        )
        .await;
    let digest = preview["result"]["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    c.receipt("rm-3", &digest, &[DISPLAY, SEND_RECORDS]);
    c.settle(
        "rm-3",
        json!([{"group": "worker_chats", "status": "review_mismatch"}]),
    );
    c.removal.pass().await.unwrap();
    let status = sample
        .keep("status-verdict", STATUS, json!({"removalId": "rm-3"}))
        .await;
    assert_eq!(status["result"]["groups"][0]["state"], "none_removed");

    // 09: only `display` selected while the chats aren't settled: the
    // unselected group waits too, and reports `none_removed` once they are.
    at(50);
    let preview = sample
        .keep(
            "preview-display-only",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": chats_of(&["ses-b"])}),
        )
        .await;
    let digest = preview["result"]["reviewDigest"]
        .as_str()
        .unwrap()
        .to_owned();
    c.receipt("rm-5", &digest, &[DISPLAY]);
    c.settle(
        "rm-5",
        json!([{"group": "quick_sessions", "status": "pending"}]),
    );
    c.removal.pass().await.unwrap();
    let status = sample
        .keep(
            "status-display-only-waiting",
            STATUS,
            json!({"removalId": "rm-5"}),
        )
        .await;
    assert_eq!(
        status["result"]["groups"][1],
        json!({"group": "send_records", "selected": false, "state": "waiting",
               "deleted": 0, "alreadyGone": 0, "changed": 0, "kept": 0})
    );

    // 11: a receipt naming a review this computer no longer holds.
    c.receipt("rm-4", &"e".repeat(64), &[DISPLAY]);
    c.removal.pass().await.unwrap();
    let status = sample
        .keep(
            "status-review-expired",
            STATUS,
            json!({"removalId": "rm-4"}),
        )
        .await;
    assert_eq!(status["result"]["state"], "review_expired");

    // 12: a chat holding only a message still being resent: nothing a
    // removal deletes.
    let preview = sample
        .keep(
            "preview-held-only",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": chats_of(&["ses-c"])}),
        )
        .await;
    assert_eq!(
        preview["result"]["groups"][1],
        json!({"group": "send_records", "chats": 1, "held": 1, "records": 0})
    );

    // 13 and 14: refusals: an empty list, and an unknown computer id.
    let refused = sample
        .keep(
            "preview-empty",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": []}),
        )
        .await;
    assert_eq!(refused["code"], "invalid_params", "{refused}");
    *c.fake.computer.lock().unwrap() = None;
    let refused = sample
        .keep(
            "preview-computer-unknown",
            PREVIEW,
            json!({"projectId": "pj-1", "chats": chats_of(&["ses-b"])}),
        )
        .await;
    assert_eq!(refused["code"], "computer_unknown", "{refused}");
    sample.served.check();
}

/// The set `chats-forget-v1`: what Agent Coordination hears when it deletes a chat.
#[tokio::test(start_paused = true)]
async fn the_forget_samples_are_what_agent_coordination_is_served() {
    let c: Chats = chats();
    let app = Arc::new(crate::app_reader::AppReader::default());
    app.set_removal(c.removal.clone());
    let mut route = desktop();
    route.0 = Some(Principal::Reserved {
        module_id: "prefrontal".into(),
    });
    route.4 = None;
    let mut sample = Sample {
        served: Served::new("chats-forget-v1", app).on_route(route),
        corr: 0,
    };
    let ask = json!({"chats": [{"runner": "broca", "harness": "broca", "session": "ses-a"}]});
    c.reads_for(Duration::from_secs(22));
    let reply = sample.keep("still-reading", FORGET, ask.clone()).await;
    assert_eq!(reply["code"], "provider_unavailable", "{reply}");
    let reply = sample.keep("deleted", FORGET, ask.clone()).await;
    let outcome = |reply: &Value| reply["result"]["forgotten"][0]["outcome"].clone();
    assert_eq!(outcome(&reply), "deleted", "{reply}");
    let reply = sample.keep("asked-again", FORGET, ask).await;
    assert_eq!(outcome(&reply), "already_gone", "{reply}");
    let reply = sample.keep("no-chats", FORGET, json!({"chats": []})).await;
    assert_eq!(reply["code"], "invalid_params", "{reply}");
    sample.served.check();
}
