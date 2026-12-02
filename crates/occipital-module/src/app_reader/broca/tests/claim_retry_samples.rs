//! The claim-error samples the apps pin, `phone-reader-claim-retry-v2`. Its
//! README says what each file shows. A claim read answers either a verdict
//! (`claim`) or an error in its result, `{error: {code, message, terminal},
//! diagnostics?}`; these are both error arms, served from a test Broca session
//! because a live one can't be made to move between two reads on demand.
//! `served_samples` says how the set is checked and rewritten.

use super::served_samples::{decoded, Served};
use super::*;

#[tokio::test]
async fn the_claim_error_samples_are_what_the_reader_serves() {
    let route = FakeRoute::new();
    let (_, app) = serving(route.clone());
    let mut served = Served::new("phone-reader-claim-retry-v2", app);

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

    // The session changes between every two head reads while its history holds,
    // as during a run, so neither of the reader's two observations of the page
    // holds still: the retryable arm.
    route.churning.store(true, Ordering::Relaxed);
    let unstable = served.read(2, &claim_request).await;
    let result = &decoded(&unstable)["result"];
    assert_eq!(result["error"]["code"], "observation_unstable", "{result}");
    assert_eq!(result["error"]["terminal"], false);
    assert!(result.get("claim").is_none());
    assert!(result.get("version").is_none());
    assert!(result.get("heldCopy").is_none());
    served.keep("02-claim-unstable", &claim_request, unstable);

    // The same claim sent again once the session holds still: a verdict, from
    // the copy the app still holds.
    route.churning.store(false, Ordering::Relaxed);
    let retried = served.read(3, &claim_request).await;
    let result = &decoded(&retried)["result"];
    assert_eq!(result["claim"], "matched", "{result}");
    assert!(result.get("error").is_none());
    served.keep("03-claim-retried", &claim_request, retried);

    // A claim this reader can't take: the terminal arm. Without
    // `sinceMessageId` it names no held message to answer from.
    let mut malformed = claim_request.clone();
    malformed["params"]["claim"]
        .as_object_mut()
        .unwrap()
        .remove("sinceMessageId");
    let refused = served.read(4, &malformed).await;
    let result = &decoded(&refused)["result"];
    assert_eq!(result["error"]["code"], "invalid_claim", "{result}");
    assert_eq!(result["error"]["terminal"], true);
    assert!(result.get("claim").is_none());
    served.keep("04-claim-refused", &malformed, refused);

    served.check();
}
