//! The tool display samples the apps pin, `phone-reader-tool-display-v12`. Its
//! README says what each file shows and what changed from v7. A test session
//! on the OpenCode 2 runner serves four calls with their keys and pins; the display store holds
//! the views and writes a provider would have sent. `served_samples` says how
//! the set is checked and rewritten. v2 was recorded the same way on the
//! runner's OpenCode 1 sessions, which no longer exist, and v1 differs from v2
//! only in the tool catalog digest its templates name.

use super::served_samples::{decoded, Served};
use super::*;
use crate::display::app::{ToolDisplay, DETAIL, RECORDS, RECORDS_WATCH, TEMPLATE, VIEWS};
use crate::display::store::{DisplayStore, ViewState};
use cortexkit_role_tool_display::{DisplayKind, DisplayWrite};
use cortexkit_role_tool_provider::views::{RecordSchema, ViewManifest};
use cortexkit_test_support::ScratchDir;
use subc_protocol::{FrameType, Principal};

/// Routes to the test session whatever its harness: here, OpenCode 2.
pub(super) struct AnyHarness(pub(super) Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for AnyHarness {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

/// A pin whose schema digest is `digit` 64 times, a lowercase hex digit.
pub(super) fn pin(tool: &str, digit: char) -> String {
    format!("tp1:{tool}:{}:1", digit.to_string().repeat(64))
}

pub(super) fn reserved(module: &str) -> Principal {
    Principal::Reserved {
        module_id: module.into(),
    }
}

/// The digest prefrontal's recorded `peer_send` view names, from before the
/// row rules.
const RECORDED_TOOL_CATALOG: &str =
    "sha256:fca1248f9ad2f6247c80fcb24fb139bd78605390c41e4b4c1de8df96a1e72ecb";

/// The tool catalog digest the sample templates name, the current one: the
/// catalog has no aliases until the apps' first release, so a template naming
/// any other digest is refused.
const SAMPLE_TOOL_CATALOG: &str =
    "sha256:91c70fc8da7937f8c1acfa4d7b41c0ac4a716fde3a224d14124b65bcaaedc0e1";

pub(super) fn template(profile: &str, source: &str) -> Value {
    assert_eq!(
        SAMPLE_TOOL_CATALOG.strip_prefix("sha256:"),
        Some(occipital_lang::Catalog::tool_templates_digest())
    );
    json!({
        "schema": "occipital.template/1",
        "profile": profile,
        "executionDialect": "1.0",
        "catalog": {"version": "1.1", "digest": SAMPLE_TOOL_CATALOG},
        "reads": [],
        "source": source,
    })
}

/// A provider's view: its record schema and its row and page templates.
pub(super) fn view(name: &str, fields: Value, row: &str, page: &str, revision: u64) -> Vec<u8> {
    let schema: RecordSchema =
        serde_json::from_value(json!({"name": name, "revision": 1, "fields": fields})).unwrap();
    let manifest = ViewManifest::new(
        schema,
        vec![],
        json!({"row": template("tool_row", row), "page": template("tool_page", page)}),
    )
    .with_template_revision(revision);
    serde_jcs::to_vec(&manifest).unwrap()
}

pub(super) fn input_schema(required: &str, properties: Value) -> Vec<u8> {
    serde_jcs::to_vec(&json!({"type": "object", "properties": properties, "required": [required]}))
        .unwrap()
}

pub(super) const BASH_ROW: &str = "<ToolHeader icon=\"terminal\" title={input.command}>\n<Slot width=\"short\" needs={view.completion ?? view.record}>\n<Badge text={(view.completion ?? view.record).outcome == \"held\" ? \"Running\" : (view.completion ?? view.record).exitCode == 0 ? \"Done\" : \"Failed\"} />\n</Slot>\n</ToolHeader>\n";
pub(super) const BASH_PAGE: &str = "<TextContent text={view.output ?? \"\"} />\n";
const EDIT_ROW: &str = "<ToolHeader icon=\"edit\" title={input.path} truncate=\"middle\">\n<Slot width=\"short\" needs={view.record}>\n<TextContent text={\"+\" + Text(view.record.added) + \" \u{2212}\" + Text(view.record.removed)} />\n</Slot>\n</ToolHeader>\n";
const EDIT_PAGE: &str = "<TextContent text={view.detail.diff ?? \"\"} />\n";

/// An OpenCode 2 answer with four calls, each served with its key and pin: a
/// command, an edit, a read whose provider has no view, and a call two
/// modules serve views for.
fn answer() -> Vec<Value> {
    let call = |id: &str, tool: &str, input: Value| {
        json!({"type": "tool", "id": id, "name": tool,
            "state": {"status": "completed", "input": input,
                "content": [{"type": "text", "text": "ok\n"}]}})
    };
    let times = |id: &str, key: &str, pin: String, at: u64| {
        json!({"tool_call_id": id, "started_at": at, "finished_at": at + 40,
            "call_key": key, "schema_pin": pin})
    };
    vec![json!({"mid": "msg_a", "ordinal": 1,
    "tool_times": [
        times("call_ls", "ck_ls", pin("bash", 'b'), 1_793_500_001_000),
        times("call_edit", "ck_edit", pin("edit", 'e'), 1_793_500_002_000),
        times("call_read", "ck_read", pin("read", 'a'), 1_793_500_003_000),
        times("call_two", "ck_two", pin("twice", 'd'), 1_793_500_004_000)
    ],
    "message": {"id": "msg_a", "type": "assistant",
        "time": {"created": 1_793_500_000_400_u64, "completed": 1_793_500_009_000_u64},
        "model": {"id": "claude-opus-5-5", "providerID": "anthropic"},
        "content": [
            call("call_ls", "bash", json!({"command": format!("ls {}", "-l ".repeat(700))})),
            call("call_edit", "edit", json!({"path": "src/main.rs", "old": "a", "new": "b"})),
            call("call_read", "read", json!({"path": "README.md"})),
            call("call_two", "twice", json!({"x": 1})),
            {"type": "text", "text": "Done."}
        ]}})]
}

/// The views and writes a provider would have sent for those calls.
fn seed(store: &DisplayStore) {
    let bash_input = input_schema("command", json!({"command": {"type": "string"}}));
    let edit_input = input_schema(
        "path",
        json!({"path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}}),
    );
    let kept = |writer: &str, pin: &str, state: ViewState| {
        store.keep_view(writer, pin, &state, "1.0", 1).unwrap();
    };
    let bash = ViewState::View {
        manifest: view(
            "aft.bash",
            json!({"exitCode": "integer"}),
            BASH_ROW,
            BASH_PAGE,
            1,
        ),
        input_schema: bash_input.clone(),
    };
    kept("aft", &pin("bash", 'b'), bash.clone());
    kept(
        "aft",
        &pin("edit", 'e'),
        ViewState::View {
            manifest: view(
                "aft.edit",
                json!({"added": "integer", "removed": "integer"}),
                EDIT_ROW,
                EDIT_PAGE,
                0,
            ),
            input_schema: edit_input,
        },
    );
    kept("aft", &pin("read", 'a'), ViewState::Unknown);
    kept("aft", &pin("twice", 'd'), bash.clone());
    kept("core", &pin("twice", 'd'), bash);

    let runner = reserved(THALAMUS_RUNNER_MODULE_ID);
    let write = |writer: &str, call: &str, kind: DisplayKind, pin: String, body: Value| {
        let write = DisplayWrite::new(
            runner.clone(),
            call,
            kind,
            pin,
            body.as_object().unwrap().clone(),
        );
        store.write(&reserved(writer), &write, 1).unwrap();
    };
    let done = json!({"durationMs": 40, "outcome": "success", "exitCode": 0});
    // The command was held: its record is stored, and its completion is
    // written later, while the watch is open (12 and 13).
    write(
        "aft",
        "ck_ls",
        DisplayKind::Record,
        pin("bash", 'b'),
        json!({"durationMs": 40, "outcome": "held"}),
    );
    // Another module's write for the same call: it serves no view of the
    // call's pin, so it never joins.
    write(
        "intruder",
        "ck_ls",
        DisplayKind::Record,
        pin("bash", 'b'),
        json!({"durationMs": 1, "outcome": "error", "reason": "forged"}),
    );
    write(
        "aft",
        "ck_edit",
        DisplayKind::Record,
        pin("edit", 'e'),
        json!({"durationMs": 12, "outcome": "success", "added": 1, "removed": 1}),
    );
    write(
        "aft",
        "ck_edit",
        DisplayKind::Detail,
        pin("edit", 'e'),
        json!({"diff": "@@ -1 +1 @@\n-a\n+b\n"}),
    );
    // Two modules serve a view of this call's pin and both wrote: neither joins.
    write(
        "aft",
        "ck_two",
        DisplayKind::Record,
        pin("twice", 'd'),
        done.clone(),
    );
    write(
        "core",
        "ck_two",
        DisplayKind::Record,
        pin("twice", 'd'),
        done,
    );
}

#[tokio::test]
async fn the_tool_display_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-tool-display-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    seed(&store);
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _task) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let tool = Arc::new(ToolDisplay::new(store.clone(), None, hints.clone()));

    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = answer();
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::ByHarness(Some(
                THALAMUS_RUNNER_MODULE_ID,
            ))))),
            Arc::new(AnyHarness(route)),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(tool);
    let mut served = Served::new("phone-reader-tool-display-v12", app);
    let session = json!({"session": "ses_head", "harness": "opencode2"});
    let request = |method: &str, extra: Value| {
        let mut params = session.clone();
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page names each call and its tool version; the command's row
    // input is shortened, the others are whole.
    let page_request = request(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let parts = &decoded(&page)["result"]["messages"][0]["parts"];
    assert_eq!(parts[0]["callKey"], "ck_ls", "{parts}");
    assert_eq!(parts[0]["inputTruncatedFields"], json!(["/command"]));
    assert_eq!(
        parts[1]["input"],
        json!({"path": "src/main.rs", "old": "a", "new": "b"})
    );
    served.keep("01-page-with-call-keys", &page_request, page);
    for _ in 0..1_000 {
        if store
            .call_pin(THALAMUS_RUNNER_MODULE_ID, "ck_two")
            .unwrap()
            .is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    // 02: a view with both templates' digests, a view of revision 0, a pin
    // whose provider has no view, one not fetched yet, and one two modules
    // serve.
    let all = [
        pin("bash", 'b'),
        pin("edit", 'e'),
        pin("read", 'a'),
        pin("new", 'c'),
        pin("twice", 'd'),
    ];
    let views_request = json!({"method": VIEWS, "params": {"pins": all}});
    let views = served.read(2, &views_request).await;
    let answers = &decoded(&views)["result"]["views"];
    let bash = &answers[pin("bash", 'b')];
    assert_eq!(bash["provider"], "aft", "{answers}");
    assert_eq!(bash["templateRevision"], 1);
    let row_digest = bash["row"].as_str().unwrap().to_owned();
    assert!(bash["page"].is_string());
    assert_eq!(answers[pin("read", 'a')], "unknown");
    assert_eq!(answers[pin("new", 'c')], "unavailable");
    assert_eq!(answers[pin("twice", 'd')], "unknown");
    served.keep("02-views", &views_request, views);

    // 03: a pin held at its kept revision is left out.
    let held_request = json!({"method": VIEWS, "params": {
        "pins": [pin("bash", 'b'), pin("edit", 'e')],
        "held": {pin("bash", 'b'): 1}}});
    let held = served.read(3, &held_request).await;
    let answers = decoded(&held)["result"]["views"].clone();
    assert!(answers.get(pin("bash", 'b')).is_none(), "{answers}");
    assert!(answers.get(pin("edit", 'e')).is_some());
    served.keep("03-views-held", &held_request, held);

    // 04: a template by its digest, in its canonical form.
    let template_request = json!({"method": TEMPLATE, "params": {"digest": row_digest}});
    let template = served.read(4, &template_request).await;
    let document = &decoded(&template)["result"]["template"];
    assert_eq!(
        occipital_registry::sha256_digest(&serde_jcs::to_vec(document).unwrap()),
        row_digest
    );
    served.keep("04-template", &template_request, template);

    // 05: records by call. The held command has its record and no completion
    // yet, the edit its record and a detail; the read, the twice-served call
    // and an unknown call are left out.
    let records_request = request(
        RECORDS,
        json!({"callKeys": ["ck_ls", "ck_edit", "ck_read", "ck_two", "ck_missing"]}),
    );
    let records = served.read(5, &records_request).await;
    let result = &decoded(&records)["result"];
    let calls = result["calls"].as_object().unwrap();
    assert_eq!(
        calls.keys().collect::<Vec<_>>(),
        ["ck_edit", "ck_ls"],
        "{result}"
    );
    assert_eq!(calls["ck_ls"]["record"]["outcome"], "held");
    assert!(calls["ck_ls"].get("completion").is_none(), "{result}");
    assert_eq!(calls["ck_ls"]["detail"], false);
    assert_eq!(calls["ck_edit"]["detail"], true);
    assert_eq!(result["loadingWindowMs"], 5_000);
    served.keep("05-records", &records_request, records);

    // 06: a call's detail, read on tap.
    let detail_request = request(DETAIL, json!({"callKey": "ck_edit"}));
    let detail = served.read(6, &detail_request).await;
    assert_eq!(
        decoded(&detail)["result"]["detail"]["diff"],
        "@@ -1 +1 @@\n-a\n+b\n"
    );
    served.keep("06-detail", &detail_request, detail);

    // 07: the records watch says it is listening, then names a call of the
    // session that got a new write.
    let watch_request = request(RECORDS_WATCH, json!({}));
    served.send(7, &watch_request).await;
    let (ty, open) = served.next(7, Duration::from_secs(5)).await.unwrap();
    assert_eq!(ty, FrameType::StreamData);
    assert_eq!(decoded(&open), json!({"callKeys": []}));
    let late = |runner: &str, call_key: &str| {
        json!({
            "runner": reserved(runner),
            "call_key": call_key,
            "kind": "record",
            "schema_pin": pin("read", 'a'),
            "body": {"durationMs": 3, "outcome": "success"},
        })
    };
    // A call this session's pages never carried, and the same key under
    // another runner, aren't this session's: the notice names neither.
    for (runner, call_key) in [
        (THALAMUS_RUNNER_MODULE_ID, "ck_elsewhere"),
        ("broca", "ck_read"),
        (THALAMUS_RUNNER_MODULE_ID, "ck_read"),
    ] {
        crate::display::write(
            Some(&crate::display::State::Open(store.clone())),
            None,
            Some(&hints),
            Some(reserved("aft")),
            &late(runner, call_key),
        )
        .await;
    }
    let (_, hint) = served.next(7, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&hint), json!({"callKeys": ["ck_read"]}));
    // A newer template revision kept for a pin.
    hints
        .send(crate::display::app::Hint::Pin(pin("bash", 'b')))
        .unwrap();
    let (_, revised) = served.next(7, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&revised), json!({"pins": [pin("bash", 'b')]}));
    // 12: the held command's completion is stored, and the watch names the
    // call only after the write has committed.
    crate::display::write(
        Some(&crate::display::State::Open(store.clone())),
        None,
        Some(&hints),
        Some(reserved("aft")),
        &json!({
            "runner": reserved(THALAMUS_RUNNER_MODULE_ID),
            "call_key": "ck_ls",
            "kind": "completion",
            "schema_pin": pin("bash", 'b'),
            "body": {"durationMs": 40, "outcome": "success", "exitCode": 0},
        }),
    )
    .await;
    let (_, completed) = served.next(7, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&completed), json!({"callKeys": ["ck_ls"]}));
    // 13: read again, the call has its record and its completion, and no
    // detail yet.
    let ls_request = request(RECORDS, json!({"callKeys": ["ck_ls"]}));
    let completed_read = served.read(13, &ls_request).await;
    let call = &decoded(&completed_read)["result"]["calls"]["ck_ls"];
    assert_eq!(call["record"]["outcome"], "held", "{call}");
    assert_eq!(call["completion"]["exitCode"], 0, "{call}");
    assert_eq!(call["detail"], false, "{call}");
    // 14: the command's detail is stored after its completion, and the watch
    // names the call again.
    crate::display::write(
        Some(&crate::display::State::Open(store.clone())),
        None,
        Some(&hints),
        Some(reserved("aft")),
        &json!({
            "runner": reserved(THALAMUS_RUNNER_MODULE_ID),
            "call_key": "ck_ls",
            "kind": "detail",
            "schema_pin": pin("bash", 'b'),
            "body": {"output": "README.md\nsrc\n"},
        }),
    )
    .await;
    let (_, detailed) = served.next(7, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&detailed), json!({"callKeys": ["ck_ls"]}));
    served.cancel(7);
    served.keep("07-records-watch-open", &watch_request, open);
    served.keep("08-records-watch-hint", &watch_request, hint);
    served.keep("09-records-watch-pins", &watch_request, revised);
    served.keep("12-records-watch-completion", &watch_request, completed);
    served.keep("13-records-after-completion", &ls_request, completed_read);
    served.keep("14-records-watch-detail", &watch_request, detailed);

    // 15: read again, the call now has a detail to read.
    let ls = served.read(15, &ls_request).await;
    let call = &decoded(&ls)["result"]["calls"]["ck_ls"];
    assert_eq!(call["record"]["outcome"], "held", "{call}");
    assert_eq!(call["completion"]["exitCode"], 0, "{call}");
    assert_eq!(call["detail"], true, "{call}");
    served.keep("15-records-after-detail", &ls_request, ls);

    // 10 and 11: refusals.
    let many: Vec<String> = (0..65)
        .map(|n| format!("tp1:t{n}:{}:1", "0".repeat(64)))
        .collect();
    let too_many = json!({"method": VIEWS, "params": {"pins": many}});
    served.send(9, &too_many).await;
    let (ty, refused) = served.next(9, Duration::from_secs(5)).await.unwrap();
    assert_eq!(
        ty,
        FrameType::Error,
        "{}",
        String::from_utf8_lossy(&refused)
    );
    served.keep("10-views-too-many-pins", &too_many, refused);
    let unknown_template =
        json!({"method": TEMPLATE, "params": {"digest": format!("sha256:{}", "0".repeat(64))}});
    served.send(10, &unknown_template).await;
    let (ty, refused) = served.next(10, Duration::from_secs(5)).await.unwrap();
    assert_eq!(
        ty,
        FrameType::Error,
        "{}",
        String::from_utf8_lossy(&refused)
    );
    served.keep("11-template-not-found", &unknown_template, refused);

    served.check();
}

/// `phone-reader-view-halves-v1`: views that pair their row with a wake record
/// for the same event (`half_of`, tool-provider 0.15.13), so the apps show and
/// hide the two together. Each view is one of the contract's own
/// `view-halves.json` cases that a reader keeps, as a provider serves it: a
/// sent peer message, an ask and its answer, a row paired with a notice of one
/// family, an unfamiliar kind, and a family where a writer must not put one.
/// The last two are passed on as written. A view without the member carries
/// no `halfOf`.
#[tokio::test]
async fn the_view_halves_samples_are_what_the_reader_serves() {
    let vectors: Value =
        serde_json::from_str(cortexkit_role_tool_provider::vectors::VIEW_HALVES_JSON).unwrap();
    let kept: Vec<Value> = vectors["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case.get("view").is_some() && case.get("reader_error_field").is_none())
        .map(|case| case["view"].clone())
        .collect();
    assert_eq!(kept.len(), 5, "{vectors}");

    let dir = ScratchDir::new("occipital-view-halves-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let input = input_schema("x", json!({"x": {"type": "string"}}));
    let tools = ["peer", "ask", "noted", "future", "family", "plain"];
    for (tool, view) in tools.iter().zip(kept.iter()) {
        let manifest: ViewManifest = serde_json::from_value(view.clone()).unwrap();
        let state = ViewState::View {
            manifest: serde_jcs::to_vec(&manifest).unwrap(),
            input_schema: input.clone(),
        };
        store
            .keep_view("prefrontal", &pin(tool, 'f'), &state, "1.0", 1)
            .unwrap();
    }
    // The first case without its member: an ordinary row.
    let mut ordinary = kept[0].clone();
    ordinary.as_object_mut().unwrap().remove("half_of");
    let ordinary: ViewManifest = serde_json::from_value(ordinary).unwrap();
    let plain = ViewState::View {
        manifest: serde_jcs::to_vec(&ordinary).unwrap(),
        input_schema: input,
    };
    store
        .keep_view("prefrontal", &pin("plain", 'f'), &plain, "1.0", 1)
        .unwrap();
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let tool = Arc::new(ToolDisplay::new(store.clone(), None, hints));
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::ByHarness(Some(
                THALAMUS_RUNNER_MODULE_ID,
            ))))),
            Arc::new(AnyHarness(FakeRoute::new())),
        ),
    )));
    app.set_tool_display(tool);
    let mut served = Served::new("phone-reader-view-halves-v1", app);

    let pins: Vec<String> = tools.iter().map(|tool| pin(tool, 'f')).collect();
    let request = json!({"method": VIEWS, "params": {"pins": pins}});
    let reply = served.read(1, &request).await;
    let answers = &decoded(&reply)["result"]["views"];
    for (tool, view) in tools.iter().zip(kept.iter()) {
        assert_eq!(
            answers[pin(tool, 'f')]["halfOf"],
            view["half_of"],
            "{answers}"
        );
    }
    assert!(
        answers[pin("plain", 'f')].get("halfOf").is_none(),
        "{answers}"
    );
    served.keep("01-views", &request, reply);
    served.check();
}

/// `phone-reader-tool-tail-v7`: a command whose view declares its last output
/// lines as a completion-only field (`completion_fields`, `text_lines`,
/// tool-display 0.1.12). `display.views` serves the field in the view's
/// `recordSchema`, and `session.tool_records` serves the completion with the
/// lines as the provider wrote them, each with its text and optional tone.
#[tokio::test]
async fn the_tool_tail_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-tool-tail-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let schema: RecordSchema = serde_json::from_value(json!({
        "name": "aft.bash", "revision": 2, "fields": {"exitCode": "integer"},
        "completion_fields": {"tail": "text_lines"}
    }))
    .unwrap();
    let manifest = ViewManifest::new(
        schema,
        vec![],
        json!({"row": template("tool_row", BASH_ROW), "page": template("tool_page", BASH_PAGE)}),
    )
    .with_template_revision(1);
    let bash_pin = pin("bash", 't');
    store
        .keep_view(
            "aft",
            &bash_pin,
            &ViewState::View {
                manifest: serde_jcs::to_vec(&manifest).unwrap(),
                input_schema: input_schema("command", json!({"command": {"type": "string"}})),
            },
            "1.0",
            1,
        )
        .unwrap();
    let tail = json!([
        {"text": "running 12 tests"},
        {"text": "test result: ok. 12 passed; 0 failed", "tone": "muted"},
        {"text": "warning: 1 test took over 60 s", "tone": "danger"}
    ]);
    let completion = DisplayWrite::new(
        reserved(THALAMUS_RUNNER_MODULE_ID),
        "ck_test",
        DisplayKind::Completion,
        bash_pin.clone(),
        json!({"durationMs": 61_200, "outcome": "success", "exitCode": 0, "tail": tail})
            .as_object()
            .unwrap()
            .clone(),
    );
    store.write(&reserved("aft"), &completion, 1).unwrap();
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _task) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let tool = Arc::new(ToolDisplay::new(store.clone(), None, hints));

    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = vec![json!({"mid": "msg_a", "ordinal": 1,
        "tool_times": [{"tool_call_id": "call_test", "started_at": 1_793_500_001_000_u64,
            "finished_at": 1_793_500_062_200_u64, "call_key": "ck_test", "schema_pin": bash_pin}],
        "message": {"id": "msg_a", "type": "assistant",
            "time": {"created": 1_793_500_000_400_u64, "completed": 1_793_500_063_000_u64},
            "model": {"id": "claude-opus-5-5", "providerID": "anthropic"},
            "content": [{"type": "tool", "id": "call_test", "name": "bash",
                "state": {"status": "completed", "input": {"command": "cargo test"},
                    "content": [{"type": "text", "text": "test result: ok\n"}]}}]}})];
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::ByHarness(Some(
                THALAMUS_RUNNER_MODULE_ID,
            ))))),
            Arc::new(AnyHarness(route)),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(tool);
    let mut served = Served::new("phone-reader-tool-tail-v7", app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": "ses_head", "harness": "opencode2"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page names the call and its tool version, which joins its
    // completion to it.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    assert_eq!(
        decoded(&page)["result"]["messages"][0]["parts"][0]["callKey"],
        "ck_test"
    );
    served.keep("01-page", &page_request, page);
    for _ in 0..1_000 {
        if store
            .call_pin(THALAMUS_RUNNER_MODULE_ID, "ck_test")
            .unwrap()
            .is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    // 02: the view's record schema names the completion-only field.
    let views_request = json!({"method": VIEWS, "params": {"pins": [bash_pin]}});
    let views = served.read(2, &views_request).await;
    assert_eq!(
        decoded(&views)["result"]["views"][&bash_pin]["recordSchema"]["completion_fields"],
        json!({"tail": "text_lines"})
    );
    served.keep("02-views", &views_request, views);

    // 03: the completion carries the lines as written.
    let records_request = session(RECORDS, json!({"callKeys": ["ck_test"]}));
    let records = served.read(3, &records_request).await;
    assert_eq!(
        decoded(&records)["result"]["calls"]["ck_test"]["completion"]["tail"],
        tail
    );
    served.keep("03-records", &records_request, records);
    served.check();
}

/// `phone-reader-peer-send-record-v3`: a reply sent with `peer_send` naming
/// only the message it answers (`reply_to_pmid`, no `agent`), in a chat whose
/// page doesn't hold the message it answers. The call's input names no
/// recipient, so the row learns who got it only from prefrontal's record,
/// which names the agent as `toAgent`. The view is prefrontal's own, as
/// Chat Views kept it from prefrontal (`tests/data/prefrontal-peer-send-view-1213/`);
/// the record has the shape prefrontal writes, with synthetic ids.
#[tokio::test]
async fn the_peer_send_record_samples_are_what_the_reader_serves() {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/prefrontal-peer-send-view-1213");
    let read = |name: &str| std::fs::read(data.join(name)).unwrap();
    let peer_pin =
        "tp2:peer_send:fd7251a7343b1b088bfa7dc3c1a8014b74a3083c4796b38b77f971772113e3ca:1";
    let dir = ScratchDir::new("occipital-peer-send-samples");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    store
        .keep_view(
            "prefrontal",
            peer_pin,
            &ViewState::View {
                // Prefrontal's recorded view names the catalog it was recorded
                // on; its row already keeps the row rules, so it is kept as
                // prefrontal re-declares it on the current catalog.
                manifest: String::from_utf8(read("manifest.json"))
                    .unwrap()
                    .replace(RECORDED_TOOL_CATALOG, SAMPLE_TOOL_CATALOG)
                    .into_bytes(),
                input_schema: read("input_schema.json"),
            },
            "1.0",
            1,
        )
        .unwrap();
    let record = json!({"durationMs": 281, "messageId": "pm_2222222222222222",
        "outcome": "success", "state": "sent", "toAgent": "agent_a1a1a1a1a1a1a1a1"});
    let write = DisplayWrite::new(
        reserved(THALAMUS_RUNNER_MODULE_ID),
        "ck_peer",
        DisplayKind::Record,
        peer_pin,
        record.as_object().unwrap().clone(),
    );
    store.write(&reserved("prefrontal"), &write, 1).unwrap();
    let slot = crate::display::call_pins::CallPinSlot::default();
    let (call_pins, _task) = crate::display::call_pins::start(store.clone(), None);
    let _ = slot.set(call_pins);
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let tool = Arc::new(ToolDisplay::new(store.clone(), None, hints));

    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = vec![json!({"mid": "msg_a", "ordinal": 1,
        "tool_times": [{"tool_call_id": "call_peer", "started_at": 1_793_500_001_000_u64,
            "finished_at": 1_793_500_001_281_u64, "call_key": "ck_peer", "schema_pin": peer_pin}],
        "message": {"id": "msg_a", "type": "assistant",
            "time": {"created": 1_793_500_000_400_u64, "completed": 1_793_500_002_000_u64},
            "model": {"id": "claude-opus-5-5", "providerID": "anthropic"},
            "content": [{"type": "tool", "id": "call_peer", "name": "peer_send",
                "state": {"status": "completed",
                    "input": {"message": "Thanks, that works.", "reply_to_pmid": "pm_1111111111111111"},
                    "content": [{"type": "text", "text": "queued pmid=pm_2222222222222222"}]}}]}})];
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::ByHarness(Some(
                THALAMUS_RUNNER_MODULE_ID,
            ))))),
            Arc::new(AnyHarness(route)),
        )
        .with_call_pins(slot),
    )));
    app.set_tool_display(tool);
    let mut served = Served::new("phone-reader-peer-send-record-v3", app);
    let session = |method: &str, extra: Value| {
        let mut params = json!({"session": "ses_head", "harness": "opencode2"});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        json!({"method": method, "params": params})
    };

    // 01: the page holds the call, with its key and pin, and its input names
    // only the message it answers.
    let page_request = session(super::super::super::TRANSCRIPT_PAGE, json!({"limit": 50}));
    let page = served.read(1, &page_request).await;
    let part = decoded(&page)["result"]["messages"][0]["parts"][0].clone();
    assert_eq!(part["callKey"], "ck_peer", "{part}");
    assert_eq!(part["schemaPin"], peer_pin);
    assert!(part["input"].get("agent").is_none(), "{part}");
    served.keep("01-page", &page_request, page);
    for _ in 0..1_000 {
        if store
            .call_pin(THALAMUS_RUNNER_MODULE_ID, "ck_peer")
            .unwrap()
            .is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    // 02: prefrontal's view of the pin, whose record names the recipient.
    let views_request = json!({"method": VIEWS, "params": {"pins": [peer_pin]}});
    let views = served.read(2, &views_request).await;
    let view = decoded(&views)["result"]["views"][peer_pin].clone();
    assert_eq!(view["provider"], "prefrontal", "{view}");
    assert_eq!(view["recordSchema"]["fields"]["toAgent"], "agent_id");
    let (row, page_template) = (
        view["row"].as_str().unwrap().to_owned(),
        view["page"].as_str().unwrap().to_owned(),
    );
    served.keep("02-views", &views_request, views);

    // 03 and 04: the row and page templates by digest.
    for (n, (name, digest)) in [
        ("03-template-row", row),
        ("04-template-page", page_template),
    ]
    .into_iter()
    .enumerate()
    {
        let request = json!({"method": TEMPLATE, "params": {"digest": digest}});
        let reply = served.read(3 + n as u64, &request).await;
        assert!(decoded(&reply)["result"]["template"].is_object(), "{name}");
        served.keep(name, &request, reply);
    }

    // 05: the record names the agent the reply went to.
    let records_request = session(RECORDS, json!({"callKeys": ["ck_peer"]}));
    let records = served.read(5, &records_request).await;
    assert_eq!(
        decoded(&records)["result"]["calls"]["ck_peer"]["record"],
        record
    );
    served.keep("05-records", &records_request, records);
    served.check();
}
