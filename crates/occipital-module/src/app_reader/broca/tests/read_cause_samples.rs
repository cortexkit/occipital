//! The sample set `phone-reader-read-cause-v1`: what the apps receive when a
//! runner can't serve a chat read for a moment and says why. The read still
//! reaches the app as `provider_unavailable`, which it retries, now with the
//! runner's reason as `detail.cause`, so the app can say "chats are still
//! unlocking after a restart" instead of "the computer can't be reached".
//!
//! Each reply is the error frame Occipital's real request handling sends, for
//! a runner refusing with the body named in its case. Broca's
//! `key_unavailable` body is the one it publishes in
//! `tests/data/broca-open-transient-1113/`.

use super::tool_display_samples::AnyHarness;
use super::*;

const SET: &str = "phone-reader-read-cause-v1";

fn transient(message: &str, detail: Value) -> subc_protocol::ErrorBody {
    subc_protocol::ErrorBody {
        code: "transient".into(),
        message: message.into(),
        detail: Some(detail),
    }
}

#[tokio::test]
async fn the_read_cause_samples_are_what_the_reader_serves() {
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
    let mut served = super::served_samples::Served::new(SET, app);
    let page = super::super::super::TRANSCRIPT_PAGE;
    let session = json!({"session": "ses_head"});
    let key = transient(
        "open failed: key_unavailable: the new storage's deployment key 1 has not loaded yet; retry once it has",
        json!({"cause": "key_unavailable", "class": "transient"}),
    );
    let cases = [
        (
            "01-page-key-unavailable",
            page,
            key.clone(),
            Some("key_unavailable"),
        ),
        (
            "02-details-key-unavailable",
            super::super::super::DETAILS,
            key,
            Some("key_unavailable"),
        ),
        (
            "03-page-credentials-unavailable",
            page,
            transient(
                "the credential vault's listing is unavailable",
                json!({"cause": "credentials_unavailable", "class": "transient"}),
            ),
            Some("credentials_unavailable"),
        ),
        (
            "04-page-no-cause",
            page,
            transient("try again", json!({"class": "transient"})),
            None,
        ),
        (
            "05-page-cause-not-a-code",
            page,
            transient("try again", json!({"cause": "Key Unavailable!"})),
            None,
        ),
    ];
    for (corr, (name, method, refusal, cause)) in (1..).zip(cases) {
        *route.refusal.lock().unwrap() = Some(refusal);
        let request = json!({"method": method, "params": session});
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
        assert_eq!(answer["code"], "provider_unavailable", "{name}: {answer}");
        match cause {
            Some(cause) => assert_eq!(answer["detail"], json!({"cause": cause}), "{name}"),
            None => assert!(answer.get("detail").is_none(), "{name}: {answer}"),
        }
        served.keep(name, &request, reply);
    }
    served.check();
}

/// The daemon refuses a route with `target_unavailable` when the module isn't
/// running, but also when too many routes are being opened at once.
#[test]
fn a_runner_that_is_off_is_told_from_a_busy_moment() {
    let refused = |code: &str, message: &str| {
        super::super::is_away(&subc_protocol::ErrorBody {
            code: code.into(),
            message: message.into(),
            detail: None,
        })
    };
    assert!(refused("target_unavailable", "module is stopped"));
    assert!(refused("module_reloading", "module is restarting"));
    assert!(refused("module_warming", "module isn't ready"));
    assert!(!refused(
        "target_unavailable",
        "too many route.open binds in flight"
    ));
    assert!(!refused("route_busy", "module is busy"));
}

/// The cause rides only a read the app retries: a refusal under a code of its
/// own keeps its own detail, or none.
#[test]
fn only_a_retried_read_carries_the_cause() {
    let read = |code: &str, op: ReadOp| {
        super::super::read_call_error(
            op,
            BROCA_RUNNER_MODULE_ID,
            CallError::Module(subc_protocol::ErrorBody {
                code: code.into(),
                message: "refused".into(),
                detail: Some(json!({"cause": "key_unavailable"})),
            }),
        )
    };
    let retried = read("transient", ReadOp::Read);
    assert_eq!(retried.code, "provider_unavailable");
    assert_eq!(retried.detail, Some(json!({"cause": "key_unavailable"})));
    for (code, op, expected) in [
        (
            "scope_owner_mismatch",
            ReadOp::Read,
            super::super::CHAT_NOT_READABLE,
        ),
        ("cursor_expired", ReadOp::Read, "cursor_expired"),
        ("unknown_session", ReadOp::Head, "session_unknown"),
        ("no_plan", ReadOp::PlanView, "no_plan"),
    ] {
        let refused = read(code, op);
        assert_eq!(refused.code, expected, "{code}");
        assert_eq!(refused.detail, None, "{code}");
    }
    let replied = super::super::result(json!({
        "code": "transient",
        "message": "open failed",
        "detail": {"cause": "key_unavailable", "class": "transient"},
    }))
    .unwrap_err();
    assert_eq!(replied.code, "provider_unavailable");
    assert_eq!(replied.detail, Some(json!({"cause": "key_unavailable"})));
}
