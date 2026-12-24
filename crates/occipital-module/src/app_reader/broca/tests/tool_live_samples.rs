//! The sample set `phone-reader-tool-live-v2`: a command as it runs, with
//! the start record and the live output its provider writes, then its record
//! and detail when it ends (tool-display §3.2 and §4.1). Its README says what
//! each file shows. v2 is v1 with the view's row and page templates added,
//! so the set carries the template bytes its view names.
//!
//! A test chat on Model Runner holds one call that is still running, since
//! Model Runner stores a step before its calls run. Each write goes through
//! Chat Views' real `display.write`, as the provider would send it.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::{input_schema, pin, reserved, template};
use super::*;
use crate::display::app::{ToolDisplay, DETAIL, RECORDS, RECORDS_WATCH, TEMPLATE, VIEWS};
use crate::display::store::{DisplayStore, ViewState};
use cortexkit_role_tool_provider::views::{RecordSchema, ViewManifest};
use cortexkit_test_support::ScratchDir;
use subc_protocol::FrameType;

const SET: &str = "phone-reader-tool-live-v2";
const CALL: &str = "ck_test";

/// The row draws the command and, once the call ends, how it ended. The page
/// shows the output so far while it runs, then the whole output.
const ROW: &str = "<ToolHeader icon=\"terminal\" title={input.command}>\n<Slot width=\"short\" needs={view.record}>\n<Badge text={view.record.exitCode == 0 ? \"Done\" : \"Failed\"} />\n</Slot>\n</ToolHeader>\n";
const PAGE: &str = "<TextContent text={view.detail.output ?? view.live.output ?? \"\"} />\n";

fn session(method: &str, extra: Value) -> Value {
    let mut params = json!({"session": SESSION, "harness": "broca"});
    for (name, value) in extra.as_object().unwrap() {
        params[name] = value.clone();
    }
    json!({"method": method, "params": params})
}

async fn write(
    store: &Arc<DisplayStore>,
    hints: &broadcast::Sender<Hint>,
    kind: &str,
    body: Value,
) -> Value {
    let outcome = crate::display::write(
        Some(&crate::display::State::Open(store.clone())),
        None,
        Some(hints),
        Some(reserved("aft")),
        &json!({
            "runner": reserved("broca"),
            "call_key": CALL,
            "kind": kind,
            "schema_pin": pin("bash", 'b'),
            "body": body,
        }),
    )
    .await;
    let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
        panic!("{kind}: refused");
    };
    serde_json::from_slice(&reply).unwrap()
}

use crate::display::app::Hint;
use tokio::sync::broadcast;

#[tokio::test]
async fn the_tool_live_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-tool-live-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let schema: RecordSchema = serde_json::from_value(json!({
        "name": "aft.bash", "revision": 1,
        "fields": {"description": "label", "exitCode": "integer"}
    }))
    .unwrap();
    let manifest = ViewManifest::new(
        schema,
        vec![],
        json!({"row": template("tool_row", ROW), "page": template("tool_page", PAGE)}),
    )
    .with_template_revision(1);
    store
        .keep_view(
            "aft",
            &pin("bash", 'b'),
            &ViewState::View {
                manifest: serde_jcs::to_vec(&manifest).unwrap(),
                input_schema: input_schema("command", json!({"command": {"type": "string"}})),
            },
            "1.0",
            1,
        )
        .unwrap();
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _task) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let hints = broadcast::channel(crate::display::app::HINTS).0;
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = vec![
        json!({"mid": "m1", "ordinal": 1, "written_at": 1_793_500_000_000_u64,
            "message": {"role": "user", "content": [{"type": "text", "text": "Run the tests."}]}}),
        json!({"mid": "m2", "ordinal": 2, "written_at": 1_793_500_001_000_u64,
            "tool_times": [{"tool_call_id": "call_test", "started_at": 1_793_500_001_000_u64,
                "call_key": CALL, "schema_pin": pin("bash", 'b')}],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": "call_test", "tool_name": "bash",
                "input": {"command": "cargo test"}}]}}),
    ];
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route)),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(Arc::new(ToolDisplay::new(
        store.clone(),
        None,
        hints.clone(),
    )));
    let mut served = Served::new(SET, app);

    // 01: the page holds the running call with its key and pin.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let part = &decoded(&page)["result"]["messages"][1]["parts"][0];
    assert_eq!(part["callKey"], CALL, "{part}");
    served.keep("01-page", &page_request, page);
    for _ in 0..1_000 {
        if store.call_pin("broca", CALL).unwrap().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    // 02: the view: its page reads the live output while there's no detail.
    let views_request = json!({"method": VIEWS, "params": {"pins": [pin("bash", 'b')]}});
    let views = served.read(2, &views_request).await;
    let view = decoded(&views)["result"]["views"][pin("bash", 'b')].clone();
    assert!(
        view["row"].is_string() && view["page"].is_string(),
        "{view}"
    );
    served.keep("02-views", &views_request, views);
    // 12 and 13: the row and page templates the view names, by digest.
    for (corr, name, slot) in [
        (12, "12-template-row", "row"),
        (13, "13-template-page", "page"),
    ] {
        let template_request = json!({"method": TEMPLATE, "params": {"digest": view[slot]}});
        let template = served.read(corr, &template_request).await;
        assert!(decoded(&template)["result"]["template"]["source"].is_string());
        served.keep(name, &template_request, template);
    }

    // 03: a watch that reads live output says it is listening.
    let watch_request = session(RECORDS_WATCH, json!({"acceptLive": true}));
    served.send(3, &watch_request).await;
    let (ty, open) = served.next(3, Duration::from_secs(5)).await.unwrap();
    assert_eq!(ty, FrameType::StreamData);
    assert_eq!(decoded(&open), json!({"callKeys": []}));
    served.keep("03-watch-open", &watch_request, open);

    // 04: the provider's start record arrives, and the watch names the call.
    let start = json!({"description": "Run the module tests"});
    assert_eq!(
        write(&store, &hints, "start", start.clone()).await,
        json!({"result": "stored"})
    );
    let (_, started) = served.next(3, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&started), json!({"callKeys": [CALL]}));
    served.keep("04-watch-start", &watch_request, started);

    // 05: while the call has no record, its start record is served as `start`.
    let records_request = session(RECORDS, json!({"callKeys": [CALL]}));
    let records = served.read(5, &records_request).await;
    let call = &decoded(&records)["result"]["calls"][CALL];
    assert_eq!(call["start"], start, "{call}");
    assert!(call.get("record").is_none(), "{call}");
    assert_eq!(call["detail"], false, "{call}");
    served.keep("05-records-running", &records_request, records);

    // 06: live output arrives twice inside one gathering window, and the
    // watch names only the newest `seq`. A watch that doesn't ask for live
    // output hears nothing of it. That watch opens only now: `Served::next`
    // reads one request's frames and drops others', so two watches told of
    // the same write would race for each other's notices.
    let plain_request = session(RECORDS_WATCH, json!({}));
    served.send(4, &plain_request).await;
    let (_, plain_open) = served.next(4, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&plain_open), json!({"callKeys": []}));
    for (seq, output) in [
        (1, "running 12 tests\n"),
        (2, "running 12 tests\ntest a ... ok\n"),
    ] {
        assert_eq!(
            write(
                &store,
                &hints,
                "live",
                json!({"seq": seq, "output": output})
            )
            .await,
            json!({"result": "stored"})
        );
    }
    // On a slow machine the second write can miss the window, and the watch
    // then names `seq` 1 first. It always names the newest in the end.
    let grown = loop {
        let (_, grown) = served.next(3, Duration::from_secs(5)).await.unwrap();
        match decoded(&grown)["liveSeq"].as_u64() {
            Some(2) => break grown,
            Some(1) => continue,
            _ => panic!("{}", String::from_utf8_lossy(&grown)),
        }
    };
    assert_eq!(decoded(&grown), json!({"callKey": CALL, "liveSeq": 2}));
    served.keep("06-watch-live", &watch_request, grown);
    assert!(served.next(4, Duration::from_millis(600)).await.is_none());
    served.cancel(4);

    // 07: the call's detail read is its live output so far, with its `seq`.
    let detail_request = session(DETAIL, json!({"callKey": CALL}));
    let live = served.read(7, &detail_request).await;
    assert_eq!(decoded(&live)["result"], decoded_live());
    served.keep("07-detail-live", &detail_request, live);
    // A page that shows this output already names its `seq`.
    for (at, after, expected) in [(71, 2, json!({"unchanged": true})), (72, 1, decoded_live())] {
        let request = session(DETAIL, json!({"callKey": CALL, "after": after}));
        assert_eq!(
            decoded(&served.read(at, &request).await)["result"],
            expected
        );
    }

    // 08 and 09: the command ends; its record replaces the start record.
    let record = json!({"durationMs": 61_200, "outcome": "success", "exitCode": 0,
        "description": "Run the module tests"});
    assert_eq!(
        write(&store, &hints, "record", record.clone()).await,
        json!({"result": "stored"})
    );
    let (_, ended) = served.next(3, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&ended), json!({"callKeys": [CALL]}));
    served.keep("08-watch-record", &watch_request, ended);
    let records = served.read(9, &records_request).await;
    let call = &decoded(&records)["result"]["calls"][CALL];
    assert_eq!(call["record"], record, "{call}");
    assert!(call.get("start").is_none(), "{call}");
    served.keep("09-records-ended", &records_request, records);

    // 10 and 11: the detail takes the live output's place. A live write that
    // arrives late is answered `already_stored`, kept nowhere and announced
    // to no one.
    let output = "running 12 tests\ntest a ... ok\ntest result: ok. 12 passed\n";
    assert_eq!(
        write(&store, &hints, "detail", json!({"output": output})).await,
        json!({"result": "stored"})
    );
    let (_, detailed) = served.next(3, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&detailed), json!({"callKeys": [CALL]}));
    served.keep("10-watch-detail", &watch_request, detailed);
    assert_eq!(
        write(&store, &hints, "live", json!({"seq": 3, "output": output})).await,
        json!({"result": "already_stored"})
    );
    assert!(served.next(3, Duration::from_millis(600)).await.is_none());
    let detail = served.read(11, &detail_request).await;
    assert_eq!(
        decoded(&detail)["result"],
        json!({"detail": {"output": output}})
    );
    served.keep("11-detail", &detail_request, detail);
    served.cancel(3);
    served.check();
}

fn decoded_live() -> Value {
    json!({"live": {"seq": 2, "output": "running 12 tests\ntest a ... ok\n"}})
}
