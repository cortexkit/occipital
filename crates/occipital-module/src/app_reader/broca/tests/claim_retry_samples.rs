//! The claim-error samples the apps pin, `phone-reader-claim-retry-v3`. Its
//! README says what each file shows: a claim on a busy chat, one on a chat
//! whose stored history is being rewritten, and one this reader can't take.
//! They're served from a test Broca session, because a live one can't be made
//! to change between two reads on demand.
//! `served_samples` says how the set is checked and rewritten.

use super::served_samples::{decoded, Served};
use super::*;

#[tokio::test(start_paused = true)]
async fn the_claim_error_samples_are_what_the_reader_serves() {
    let route = FakeRoute::new();
    let (_, app) = serving(route.clone());
    let mut served = Served::new("phone-reader-claim-retry-v3", app);

    // The newest page the app holds, and the copy it was served.
    let page_request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": "alfonso:s1", "harness": "broca", "limit": 100,
            "acceptHeldCopy": true}});
    let page = served.read(1, &page_request).await;
    let held = decoded(&page)["result"].clone();
    let rows = held["messages"].as_array().unwrap();
    assert!(!rows.is_empty(), "{held}");
    served.keep("01-newest-page", &page_request, page);

    // A page lists its rows oldest first: the claim's floor is the oldest
    // held message, and it asks for what came after the newest.
    let mut claim_request = page_request.clone();
    claim_request["params"]["claim"] = json!({
        "heldVersion": held["version"],
        "heldFloorMessageId": rows[0]["messageId"],
        "sinceMessageId": rows.last().unwrap()["messageId"],
        "heldCopy": held["heldCopy"],
    });

    // The session changes between every two head reads while its history
    // holds, as during a run: the history's version vouches for the held rows,
    // so the claim gets its verdict from as many runner reads as when nothing
    // changes.
    let reads = || {
        let calls = route.calls.lock().unwrap();
        calls
            .iter()
            .filter(|call| call["method"] == "session.read")
            .count()
    };
    let before = reads();
    served.read(2, &claim_request).await;
    let quiet = reads() - before;
    route.churning.store(true, Ordering::Relaxed);
    let busy = served.read(3, &claim_request).await;
    assert_eq!(reads(), before + 2 * quiet);
    let result = &decoded(&busy)["result"];
    assert_eq!(result["claim"], "matched", "{result}");
    assert!(result.get("error").is_none());
    served.keep("02-claim-busy", &claim_request, busy);
    route.churning.store(false, Ordering::Relaxed);

    // The history is rewritten between the reader's own reads of it: the
    // retryable error frame.
    route.rewriting.store(true, Ordering::Relaxed);
    served.send(4, &claim_request).await;
    let (_, unstable) = served.next(4, Duration::from_secs(5)).await.unwrap();
    let error = decoded(&unstable);
    assert_eq!(error["code"], "observation_unstable", "{error}");
    served.keep("03-claim-unstable", &claim_request, unstable);

    // The same claim sent again once the rewrite is over: a verdict. The
    // history has another version, so it's the whole page again.
    route.rewriting.store(false, Ordering::Relaxed);
    let retried = served.read(5, &claim_request).await;
    let result = &decoded(&retried)["result"];
    assert_eq!(result["claim"], "cursor_expired", "{result}");
    assert!(result.get("error").is_none());
    served.keep("04-claim-retried", &claim_request, retried);

    // A claim this reader can't take: the terminal arm. Without
    // `sinceMessageId` it names no held message to answer from.
    let mut malformed = claim_request.clone();
    malformed["params"]["claim"]
        .as_object_mut()
        .unwrap()
        .remove("sinceMessageId");
    let refused = served.read(6, &malformed).await;
    let result = &decoded(&refused)["result"];
    assert_eq!(result["error"]["code"], "invalid_claim", "{result}");
    assert_eq!(result["error"]["terminal"], true);
    assert!(result.get("claim").is_none());
    served.keep("05-claim-refused", &malformed, refused);

    served.check();
}
