//! The sample set `phone-reader-chat-not-readable-v3`: what the apps receive
//! when they read a chat whose plan doesn't let Occipital read it. The runner
//! refuses every read `scope_owner_mismatch`, which no retry can change, so
//! the app gets `chat_not_readable`, never `provider_unavailable`, stops
//! reading that chat and says it can't be shown.
//!
//! Each reply is the error frame Occipital's real request handling sends,
//! The watch and read of the chat list also carry a cause for translation.

use super::tool_display_samples::AnyHarness;
use super::*;

const SET: &str = "phone-reader-chat-not-readable-v3";

/// Thalamus's refusal of `session.head` for a session whose plan names no
/// readers, as Occipital's log recorded it on 29 Nov 2026.
fn thalamus_refusal() -> subc_protocol::ErrorBody {
    subc_protocol::ErrorBody {
        code: "scope_owner_mismatch".into(),
        message: "only the session's owner may do this".into(),
        detail: None,
    }
}

#[tokio::test]
async fn the_chat_not_readable_samples_are_what_the_reader_serves() {
    let route = FakeRoute::new();
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(
                BROCA_RUNNER_MODULE_ID,
                "broca",
            )))),
            Arc::new(AnyHarness(route.clone())),
        ),
    )));
    *route.refusal.lock().unwrap() = Some(thalamus_refusal());
    let mut served = super::served_samples::Served::new(SET, app);
    let session = json!({"session": "ses_head"});
    let requests = [
        (
            "01-page",
            super::super::super::TRANSCRIPT_PAGE,
            session.clone(),
        ),
        ("02-details", super::super::super::DETAILS, session.clone()),
        (
            "03-exact-read",
            super::super::super::TRANSCRIPT_PAGE,
            json!({"session": "ses_head", "messageOrdinal": 1}),
        ),
        (
            "04-chat-watch",
            super::super::super::chat_list::WATCH,
            session.clone(),
        ),
        (
            "05-chat-read",
            super::super::super::chat_list::READ,
            session.clone(),
        ),
    ];
    for (corr, (name, method, params)) in (1..).zip(requests) {
        let request = json!({"method": method, "params": params});
        served.send(corr, &request).await;
        let (ty, reply) = served
            .next(corr, std::time::Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            ty,
            subc_protocol::FrameType::Error,
            "{name}: {}",
            String::from_utf8_lossy(&reply)
        );
        let answer: Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(
            answer["code"],
            super::super::CHAT_NOT_READABLE,
            "{name}: {answer}"
        );
        if matches!(method, "session.chat_watch" | "session.chat_read") {
            assert_eq!(answer["detail"]["causes"][0]["code"], "chat_not_readable");
        } else {
            assert!(answer.get("detail").is_none(), "{name}: {answer}");
        }
        served.keep(name, &request, reply);
    }
    served.check();
}

/// The refusal reaches the app as `chat_not_readable` whether the runner's
/// daemon call fails with it or the runner's reply carries it, on every read;
/// any other refusal Occipital doesn't name still reads as the runner being
/// away.
#[test]
fn a_plan_that_names_no_reader_is_final_on_every_read() {
    for op in [
        ReadOp::Head,
        ReadOp::Read,
        ReadOp::History,
        ReadOp::Status,
        ReadOp::Describe,
        ReadOp::MediaRead,
        ReadOp::PlanView,
    ] {
        let read = |code: &str| {
            super::super::read_call_error(
                op,
                BROCA_RUNNER_MODULE_ID,
                CallError::Module(subc_protocol::ErrorBody {
                    code: code.into(),
                    message: "refused".into(),
                    detail: None,
                }),
            )
        };
        let refused = read("scope_owner_mismatch");
        assert_eq!(refused.code, super::super::CHAT_NOT_READABLE, "{op:?}");
        assert_eq!(refused.detail, None, "{op:?}");
        assert_eq!(read("scope_sender_mismatch").code, "provider_unavailable");
    }
    let replied = super::super::result(json!({
        "code": "scope_owner_mismatch",
        "message": "only the session's owner may do this",
    }))
    .unwrap_err();
    assert_eq!(replied.code, super::super::CHAT_NOT_READABLE);
    assert_eq!(replied.detail, None);
}
