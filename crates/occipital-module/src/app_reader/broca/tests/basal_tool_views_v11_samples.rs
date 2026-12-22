//! Automations' (Basal's) `basal-tool-views-v1.1` captures, copied unchanged
//! with their checksums into `tests/data/basal-tool-views-v1.1/` (commit
//! `1905461e` on the main branch of `cortexkit/basal`): v1's views with summary words added at the same pins and
//! template revision, and v1's writes byte for byte. Each view goes through
//! the checks a fetched view passes, which keep a view's summary only when it
//! follows its rules, and each call is worded from the summary Chat Views
//! serves and the record Basal wrote, as the apps word it.

use super::say_samples::{OneChat, OneRoute, SESSION};
use super::*;
use crate::display::app::{ToolDisplay, VIEWS};
use crate::display::store::DisplayStore;
use crate::display::views::{ModuleFacts, Providers};
use cortexkit_role_tool_provider::catalog::CatalogTool;
use cortexkit_role_tool_provider::views::{ViewEntry, ViewsReply, ViewsRequest};
use cortexkit_test_support::ScratchDir;
use occipital_lang::chat::{call_words, WorkKind};
use std::path::{Path, PathBuf};

const CODEMODE: &str =
    "tp1:codemode:30a862f90a3a50d71e4d33f7c96a5b171bce128bc6a864f0ca68b117e220119e:1";
const FLOW: &str = "tp1:flow:0495edd026837798a2a042d0fc3f21fe556edae807c90a12ed910ab48ee26162:1";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/basal-tool-views-v1.1")
}

fn recorded(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root().join(name)).unwrap()).unwrap()
}

#[test]
fn the_basal_v11_samples_keep_their_checksums() {
    let sums = std::fs::read(root().join("SHA256SUMS")).unwrap();
    assert!(format!("{:x}", Sha256::digest(&sums)).starts_with("d3a20dbad2a1013f"));
    let sums = String::from_utf8(sums).unwrap();
    assert_eq!(sums.lines().count(), 3);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
}

/// The sample set `phone-reader-basal-tool-views-v2`: v1's chat, calls and
/// records, served from this recording, so each view now carries its summary
/// words. Its README says what changed.
#[tokio::test]
async fn the_basal_v2_samples_are_what_the_reader_serves() {
    super::basal_tool_views_samples::serve_samples(
        "basal-tool-views-v1.1",
        "phone-reader-basal-tool-views-v2",
        CODEMODE,
        false,
    )
    .await;
}

/// Basal as Chat Views reaches it, answering with the recorded views.
pub(super) struct Basal(pub(super) ViewsReply, pub(super) &'static str);

#[async_trait]
impl Providers for Basal {
    async fn modules(&self) -> Result<std::collections::HashMap<String, ModuleFacts>, String> {
        Ok([(
            "basal".to_owned(),
            ModuleFacts {
                version: self.1.into(),
                serves_views: true,
            },
        )]
        .into())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        assert_eq!(writer, "basal");
        Ok(vec![])
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        assert_eq!(writer, "basal");
        Ok(ViewsReply::new(
            request
                .pins
                .iter()
                .map(|pin| {
                    let entry = self.0.views.get(pin).cloned().unwrap_or(ViewEntry::Unknown);
                    (pin.clone(), entry)
                })
                .collect(),
        ))
    }
}

/// Every served pin is kept with its summary as Basal wrote it, and each call
/// reads as the words Basal settled: programs run, flows checked, previewed
/// and changed, each counted under its kind.
#[tokio::test]
async fn basal_v11_views_keep_their_summary_words() {
    let dir = ScratchDir::new("occipital-basal-v11");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    let answer: ViewsReply = serde_json::from_value(recorded("tool-views.json")).unwrap();
    let pins: Vec<String> = recorded("tool-views.json")["views"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|pin| pin.starts_with("tp1:"))
        .cloned()
        .collect();
    assert_eq!(pins.len(), 6);
    let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
    let (views, _fetcher) = crate::display::views::start(
        store.clone(),
        Arc::new(Basal(answer, "0.1.0+1905461e")),
        Some(hints.clone()),
    );
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OneChat))),
            Arc::new(OneRoute(FakeRoute::new())),
        ),
    )));
    app.set_tool_display(Arc::new(ToolDisplay::new(
        store.clone(),
        Some(views.clone()),
        hints.clone(),
    )));
    for pin in &pins {
        views.want("basal", pin);
        for _ in 0..2_000 {
            if store.view("basal", pin).unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    let params = json!({"session": SESSION, "harness": "broca", "pins": pins});
    let reply = crate::app_reader::tests::serve(&app, VIEWS, &params).await;
    let served: Value = serde_json::from_slice(&reply).unwrap();
    let served = &served["result"]["views"];
    let written = recorded("tool-views.json");
    for pin in &pins {
        assert_eq!(
            served[pin]["summary"], written["views"][pin]["summary"],
            "{pin}: {}",
            served[pin]
        );
    }

    let inline = recorded("display-writes-inline.json");
    let record = |key: &str| -> Value {
        inline
            .as_array()
            .unwrap()
            .iter()
            .find(|write| write["arguments"]["call_key"] == key)
            .map(|write| write["arguments"]["body"].clone())
            .unwrap()
    };
    let words = |tool: &str, pin: &str, record: &Value| {
        call_words(tool, Some(&served[pin]["summary"]), Some(record), None)
    };
    let program = words("codemode", CODEMODE, &record("program-ok"));
    assert_eq!(
        (program.kind, program.verb.as_str(), program.now.as_str()),
        (WorkKind::Command, "Ran", "Running")
    );
    assert_eq!(program.one.as_deref(), Some("program"));
    let checked = words("flow", FLOW, &record("flow-list"));
    assert_eq!(
        (checked.kind, checked.verb.as_str()),
        (WorkKind::Housekeeping, "Checked flows")
    );
    let changed = words("flow", FLOW, &record("flow-enable"));
    assert_eq!(
        (changed.kind, changed.verb.as_str()),
        (WorkKind::Edit, "Changed")
    );
    assert_eq!(changed.same, ["fixture-flow"]);
    let previewed = words(
        "flow",
        FLOW,
        &json!({"action": "dry_run", "flow_id": "fixture-flow"}),
    );
    assert_eq!(
        (previewed.kind, previewed.verb.as_str()),
        (WorkKind::Read, "Previewed")
    );
}
