//! The sample set `phone-reader-tool-picture-v1`: a tool page that draws the
//! picture its call returned. A call's result lists the files it returned
//! under the tool part's `media` on an exact read; the app builds the page's
//! `view.media` from that list, one `{id, mime, bytes, width?, height?}` per
//! file with `id` the file's `sha256`; `Picture media` names an `id`; and the
//! app fetches the picture with `session.media` by that digest. Its README
//! says what each file shows.
//!
//! The provider and its view are made up for the set (`example`, tool
//! `screenshot`): no provider's view draws `Picture` yet. Everything else is
//! Chat Views' real path: the view is fetched and checked as any provider's,
//! its records go through `display.write`, and the chat is a Broca chat whose
//! runner serves tool files as references.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::tool_display_samples::reserved;
use super::*;
use crate::display::app::{ToolDisplay, RECORDS, TEMPLATE, VIEWS};
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;

const SET: &str = "phone-reader-tool-picture-v1";
const WRITER: &str = "example";

/// The row: the window's name, and how the call ended once its record
/// arrives.
const ROW: &str = "<ToolHeader icon=\"window\" title={input.window}>\n<Slot width=\"short\" needs={view.record}>\n<Badge text={view.record.outcome} />\n</Slot>\n</ToolHeader>\n";

/// The page: the first picture the call returned, by its id in `view.media`.
/// A call that returned none names an id no file has, so the app's quiet
/// line for a missing picture shows.
const PAGE: &str = "export const shot = First(view.media ?? [])\n\n<Picture media={shot == null ? \"none\" : shot.id} />\n";

fn template(profile: &str, source: &str) -> Value {
    let digest = include_str!("../../../../../occipital-lang/catalog/catalog-tool-v1.1.digest");
    json!({"schema": "occipital.template/1", "profile": profile, "executionDialect": "1.0",
        "catalog": {"version": "1.1", "digest": format!("sha256:{}", digest.trim())},
        "reads": [], "source": source})
}

fn view() -> ViewEntry {
    serde_json::from_value(json!({
        "record_schema": {"name": "example/screenshot", "revision": 1,
            "fields": {"window": "label"}},
        "reads": [],
        "template": {"row": template("tool_row", ROW), "page": template("tool_page", PAGE)},
        "template_revision": 1,
        "tool": {"name": "screenshot", "semantics": 1, "input_schema": {
            "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
            "properties": {"window": {"type": "string",
                "description": "The window to take a picture of"}},
            "required": ["window"]}}
    }))
    .unwrap()
}

/// The tool's pin, which its view's tool recomputes to.
fn the_pin() -> String {
    let ViewEntry::Manifest(view) = view() else {
        unreachable!()
    };
    view.tool.as_ref().unwrap().schema_pin().unwrap()
}

struct Example;

#[async_trait]
impl Providers for Example {
    async fn modules(&self) -> Result<std::collections::HashMap<String, ModuleFacts>, String> {
        Ok([(
            WRITER.to_owned(),
            ModuleFacts {
                version: "0.1.0+sample".into(),
                serves_views: true,
            },
        )]
        .into())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        assert_eq!(writer, WRITER);
        Ok(vec![])
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        assert_eq!(writer, WRITER);
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = if *pin == the_pin() {
                        view()
                    } else {
                        ViewEntry::Unknown
                    };
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

/// A 48 by 24 PNG, wider than tall, as a window's picture is.
fn picture() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
    let mut png = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::from_fn(48, 24, |x, y| {
        Rgb([(x * 5) as u8, (y * 10) as u8, 200])
    }))
    .write_to(&mut png, ImageFormat::Png)
    .unwrap();
    png.into_inner()
}

/// The chat: the person's request, a call whose result returns a picture, and
/// a call whose result is text alone. The first result is a Broca `parts`
/// envelope holding a reference to the picture, as Broca stores a tool's
/// returned file.
fn entries(pin: &str, sha256: &str, bytes: usize) -> Vec<Value> {
    let entry = |ordinal: u64, message: Value, times: Option<Value>| {
        let mut entry = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
            "written_at": 1_000 * ordinal, "message": message});
        if let Some(times) = times {
            entry["tool_times"] = json!([times]);
        }
        entry
    };
    let call = |id: &str, window: &str| {
        json!({"role": "assistant", "content": [{"type": "tool_call", "tool_call_id": id,
            "tool_name": "screenshot", "input": {"window": window}}]})
    };
    let times = |id: &str, key: &str, ordinal: u64| {
        json!({"tool_call_id": id, "call_key": key, "schema_pin": pin,
            "started_at": 1_000 * ordinal, "finished_at": 1_000 * ordinal + 400})
    };
    let result = |id: &str, output: Value| {
        json!({"role": "tool", "content": [{"type": "tool_result", "tool_call_id": id,
            "output": output, "is_error": false}]})
    };
    vec![
        entry(
            1,
            json!({"role": "user", "content": [{"type": "text",
                "text": "Show me the build window and the log."}]}),
            None,
        ),
        entry(
            2,
            call("call_shot", "Build"),
            Some(times("call_shot", "call-shot", 2)),
        ),
        entry(
            3,
            result(
                "call_shot",
                json!({"kind": "parts", "parts": [
                    {"kind": "text", "text": "The Build window."},
                    {"kind": "media", "media": {"kind": "image", "mime": "image/png",
                        "sha256": sha256, "byte_size": bytes, "width": 48, "height": 24}}
                ]}),
            ),
            None,
        ),
        entry(
            4,
            call("call_none", "Log"),
            Some(times("call_none", "call-none", 4)),
        ),
        entry(
            5,
            result(
                "call_none",
                json!({"kind": "text", "text": "The Log window is closed."}),
            ),
            None,
        ),
    ]
}

/// The one tool part of an exact read's message.
fn tool_part(reply: &[u8]) -> Value {
    let result = decoded(reply)["result"].clone();
    assert_eq!(result["fullContent"], true, "{result}");
    let parts = result["messages"][0]["parts"].as_array().unwrap().clone();
    let tools: Vec<&Value> = parts.iter().filter(|part| part["type"] == "tool").collect();
    assert_eq!(tools.len(), 1, "{result}");
    tools[0].clone()
}

#[tokio::test]
async fn the_tool_picture_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-tool-picture-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) =
        crate::display::views::start(store.clone(), Arc::new(Example), Some(hints.clone()));
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _pins) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let route = FakeRoute::new();
    let png = picture();
    let sha256 = route.hold_media("image/png", &png);
    let pin = the_pin();
    *route.entries.lock().unwrap() = entries(&pin, &sha256, png.len());
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "attachments",
        "transcript_reads",
        "media_refs",
        "tool_media_refs",
    ]));
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(route.clone())),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(Arc::new(ToolDisplay::new(
        store.clone(),
        Some(views.clone()),
        hints.clone(),
    )));
    let mut served = Served::new(SET, app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": SESSION, "harness": "broca"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the newest page holds both calls with their keys and the pin; a
    // row never carries the files.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let parts: Vec<Value> = decoded(&page)["result"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["parts"].as_array().cloned().unwrap_or_default())
        .filter(|part| part["type"] == "tool")
        .collect();
    assert_eq!(parts.len(), 2, "{parts:?}");
    for part in &parts {
        assert_eq!(part["schemaPin"], pin.as_str(), "{part}");
        assert!(part.get("media").is_none(), "{part}");
    }
    served.keep("01-page", &page_request, page);
    for key in ["call-shot", "call-none"] {
        for _ in 0..1_000 {
            if store.call_pin("broca", key).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    // The provider writes each call's record; the first write makes Chat
    // Views fetch the pin's view and check its templates.
    for (key, window) in [("call-shot", "Build"), ("call-none", "Log")] {
        let arguments = json!({"kind": "record", "call_key": key, "schema_pin": pin.as_str(),
            "runner": {"kind": "reserved", "module_id": "broca"},
            "body": {"outcome": "success", "durationMs": 400, "window": window}});
        let outcome = crate::display::write(
            Some(&crate::display::State::Open(store.clone())),
            Some(&views),
            Some(&hints),
            Some(reserved(WRITER)),
            &arguments,
        )
        .await;
        let subc_client_rs::HandlerOutcome::Response(reply) = outcome else {
            panic!("{key}: refused: {outcome:?}");
        };
        let reply: Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(reply["result"], "stored", "{key}: {reply}");
    }
    for _ in 0..2_000 {
        if store.view(WRITER, pin.as_str()).unwrap().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(
        matches!(
            store.view(WRITER, pin.as_str()).unwrap(),
            Some(crate::display::store::ViewState::View { .. })
        ),
        "the view was refused"
    );

    // 02: the view, with its row and page by digest.
    let views_request = json!({"method": VIEWS, "params": {"pins": [pin.as_str()]}});
    let reply = served.read(2, &views_request).await;
    let view = decoded(&reply)["result"]["views"][pin.as_str()].clone();
    assert_eq!(view["provider"], WRITER, "{view}");
    let (row, page) = (
        view["row"].as_str().unwrap().to_owned(),
        view["page"].as_str().unwrap().to_owned(),
    );
    served.keep("02-views", &views_request, reply);

    // 03 and 04: the row and page templates.
    for (corr, name, digest, source) in [
        (3, "03-template-row", &row, ROW),
        (4, "04-template-page", &page, PAGE),
    ] {
        let request = json!({"method": TEMPLATE, "params": {"digest": digest}});
        let reply = served.read(corr, &request).await;
        assert_eq!(
            decoded(&reply)["result"]["template"]["source"],
            source,
            "{name}"
        );
        served.keep(name, &request, reply);
    }

    // 05: both calls' records.
    let records_request = session(RECORDS, json!({"callKeys": ["call-shot", "call-none"]}));
    let reply = served.read(5, &records_request).await;
    let calls = decoded(&reply)["result"]["calls"].clone();
    assert_eq!(calls["call-shot"]["record"]["window"], "Build", "{calls}");
    assert_eq!(calls["call-none"]["record"]["window"], "Log", "{calls}");
    served.keep("05-records", &records_request, reply);

    // 06: the exact read of the call that returned the picture: its tool part
    // lists the picture under `media`, which the page's `view.media` is built
    // from.
    let shot_request = session(
        super::super::super::TRANSCRIPT_PAGE,
        json!({"messageOrdinal": 2}),
    );
    let reply = served.read(6, &shot_request).await;
    let part = tool_part(&reply);
    assert_eq!(part["callKey"], "call-shot", "{part}");
    assert_eq!(
        part["media"],
        json!([{"type": "file", "mime": "image/png", "sha256": sha256,
            "byteCount": png.len(), "width": 48, "height": 24}]),
        "{part}"
    );
    served.keep("06-exact-read-picture", &shot_request, reply);

    // 07: the exact read of the call that returned text alone: no `media`.
    let none_request = session(
        super::super::super::TRANSCRIPT_PAGE,
        json!({"messageOrdinal": 4}),
    );
    let reply = served.read(7, &none_request).await;
    let part = tool_part(&reply);
    assert_eq!(part["callKey"], "call-none", "{part}");
    assert!(part.get("media").is_none(), "{part}");
    served.keep("07-exact-read-no-picture", &none_request, reply);

    // 08 and 09: the picture `Picture` names, fetched by its digest: a
    // thumbnail, and the original from its first byte.
    let media = |size: &str| {
        session(
            super::super::super::MEDIA,
            json!({"sha256": sha256, "size": size}),
        )
    };
    let thumb_request = media("thumb");
    let reply = served.read(8, &thumb_request).await;
    let result = decoded(&reply)["result"].clone();
    assert_eq!(
        (&result["width"], &result["height"]),
        (&json!(48), &json!(24)),
        "{result}"
    );
    served.keep("08-media-thumb", &thumb_request, reply);
    let full_request = media("full");
    let reply = served.read(9, &full_request).await;
    let result = decoded(&reply)["result"].clone();
    assert_eq!(
        crate::base64::decode(result["data"].as_str().unwrap()).unwrap(),
        png
    );
    assert_eq!(result["offset"], 0, "{result}");
    served.keep("09-media-full", &full_request, reply);
    served.check();
}
