//! The sample set `phone-reader-archived-v1`: what the apps receive for a
//! chat whose agent was archived. The runner here keeps the session held for
//! the archive and refuses every read and send `session_held_elsewhere`, now
//! naming the archive as `detail.archive` and no computer (llm-runner 0.10.6).
//! The refusal is final: the app says the agent is archived, keeps a send's
//! words as a draft, and neither retries nor looks the agent up on another
//! computer.
//!
//! Each reply is the error frame Occipital's real request handling sends,
//! `{code, message, detail}`, byte for byte what a phone receives:
//! - `01-page-archived` and `02-details-archived`: Broca's own refusal of a
//!   read (`agent_archive_1130/read-refused-archive.json`, recorded from
//!   Broca's serve path).
//! - `03-send-archived`: the runner contract's archive sample refusing a send.

use super::send_moved_samples::{runner_refusal, OneChat, Recorded};
use super::tool_display_samples::AnyHarness;
use super::*;
use crate::app_reader::send::Sender;
use crate::app_reader::send_store::Receipts;

const SET: &str = "phone-reader-archived-v1";

/// Broca's recorded refusal of a read of an archived agent's session.
const BROCA_READ: &str = include_str!("agent_archive_1130/read-refused-archive.json");

/// A refused request is the error frame the app receives.
async fn refused(
    served: &mut super::served_samples::Served,
    corr: u64,
    request: &Value,
) -> (Value, Vec<u8>) {
    served.send(corr, request).await;
    let (ty, reply) = served
        .next(corr, std::time::Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        ty,
        subc_protocol::FrameType::Error,
        "{}",
        String::from_utf8_lossy(&reply)
    );
    (serde_json::from_slice(&reply).unwrap(), reply)
}

#[tokio::test]
async fn the_archived_samples_are_what_the_reader_serves() {
    let broca: Value = serde_json::from_str(BROCA_READ).unwrap();
    let route = FakeRoute::new();
    *route.refusal.lock().unwrap() = Some(subc_protocol::ErrorBody {
        code: broca["code"].as_str().unwrap().into(),
        message: broca["message"].as_str().unwrap().into(),
        detail: broca.get("detail").cloned(),
    });
    let dir = tempfile::tempdir().unwrap();
    let receipts =
        Receipts::open(crate::store::tests::shared(&dir.path().join("store.db"))).unwrap();
    let runner = Arc::new(Recorded {
        reference: SessionRef {
            runner: BROCA_RUNNER_MODULE_ID.into(),
            session: "ses_head".into(),
        },
        sends: Mutex::new([runner_refusal(2)].into()),
    });
    let sender = Arc::new(Sender::with_clock(
        Arc::new(OneChat(runner)),
        Some(receipts),
        Arc::new(|| 1_794_950_000_000),
    ));
    let app = Arc::new(super::super::super::AppReader::with_sender(
        Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(
                BROCA_RUNNER_MODULE_ID,
                "broca",
            )))),
            Arc::new(AnyHarness(route)),
        )),
        sender,
    ));
    let mut served = super::served_samples::Served::new(SET, app);
    let archived = |answer: &Value, archive: &str| {
        assert_eq!(answer["code"], "session_held_elsewhere", "{answer}");
        assert_eq!(
            answer["message"], "this chat's agent is archived",
            "{answer}"
        );
        assert_eq!(answer["detail"], json!({"archive": archive}), "{answer}");
    };

    let page = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": "ses_head"}});
    let (answer, reply) = refused(&mut served, 1, &page).await;
    archived(&answer, "11112222333344445555666677778888");
    served.keep("01-page-archived", &page, reply);

    let details = json!({"method": super::super::super::DETAILS,
        "params": {"session": "ses_head"}});
    let (answer, reply) = refused(&mut served, 2, &details).await;
    archived(&answer, "11112222333344445555666677778888");
    served.keep("02-details-archived", &details, reply);

    let send = json!({"method": super::super::super::SEND, "params": {"session": "ses_head",
        "text": "Is the release ready?", "clientMessageId": "c-archived"}});
    let (answer, reply) = refused(&mut served, 3, &send).await;
    archived(&answer, "fedcba9876543210fedcba9876543210");
    served.keep("03-send-archived", &send, reply);
    served.check();
}
