//! Automations' (Basal's) `basal-tool-views-v1.2` captures, copied unchanged
//! with their checksums into `tests/data/basal-tool-views-v1.2/`: a program
//! with a large result now counts as finished, and a second call of the same
//! tool, `codemode`, reads on in it. Such a read has a new optional record
//! field, `action`, and summary words of its own, so it isn't counted as
//! another program. The record schema and the views of older pins grow in
//! place, which these tests replay on a store that already keeps v1.1's.

use super::basal_tool_views_v11_samples::Basal;
use super::*;
use crate::display::store::{DisplayStore, ViewState};
use cortexkit_role_tool_provider::views::ViewsReply;
use cortexkit_test_support::ScratchDir;
use occipital_lang::chat::{call_words, WorkKind};
use std::path::Path;

const CODEMODE: &str =
    "tp1:codemode:cfa139269226539143dbd3db552293a2947df1f9340971dd18366fac4af11419:1";
const V11: &str = "basal-tool-views-v1.1";
const V12: &str = "basal-tool-views-v1.2";

fn recorded(data: &str, name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(data)
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_basal_v12_samples_keep_their_checksums() {
    super::antigravity_samples::keeps_checksums(V12, "b26df6d6049c56e7", 3);
}

/// The sample set `phone-reader-basal-tool-views-v3`: v2's chat with a program
/// whose result was large, a read that went on in it and one that found no
/// result. Its README says what changed.
#[tokio::test]
async fn the_basal_v3_samples_are_what_the_reader_serves() {
    super::basal_tool_views_samples::serve_samples(
        V12,
        "phone-reader-basal-tool-views-v3",
        CODEMODE,
        true,
    )
    .await;
}

/// Keep every pin of `data`'s answer, as a Basal of build `version` serves it.
async fn fetch(store: &Arc<DisplayStore>, data: &str, version: &'static str) {
    let answer = recorded(data, "tool-views.json");
    let pins: Vec<String> = answer["views"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|pin| pin.starts_with("tp1:") || pin.starts_with("tp2:"))
        .cloned()
        .collect();
    let basal = Basal(
        serde_json::from_value::<ViewsReply>(answer.clone()).unwrap(),
        version,
    );
    let (views, _fetcher) = crate::display::views::start(store.clone(), Arc::new(basal), None);
    for pin in &pins {
        let revision = &answer["views"][pin]["template_revision"];
        views.want("basal", pin);
        let mut kept = Value::Null;
        for _ in 0..2_000 {
            kept = view(store, pin);
            if kept["template_revision"] == *revision {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(kept["template_revision"], *revision, "{pin}");
        assert_eq!(kept["summary"], answer["views"][pin]["summary"], "{pin}");
        assert_eq!(
            kept["record_schema"], answer["views"][pin]["record_schema"],
            "{pin}"
        );
    }
}

/// Old pins already in the store and the two new pins get the same wording.
#[tokio::test]
async fn basal_v13_automations() {
    let data = "basal-tool-views-v1.3";
    super::antigravity_samples::keeps_checksums(data, "9154f26d43ed67cb", 3);
    let dir = ScratchDir::new("occipital-basal-v13");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    fetch(&store, V12, "0.1.0+result-reads").await;
    fetch(&store, data, "0.1.3+automations").await;
    let reply = recorded(data, "tool-views.json");
    let mut count = 0;
    for pin in reply["views"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|pin| pin.contains(":flow:"))
    {
        let kept = view(&store, pin);
        assert_eq!(kept["template_revision"], 2);
        for (action, verb) in [
            ("list", "Checked automations"),
            ("events", "Checked automations"),
            ("dry_run", "Previewed"),
            ("enable", "Changed"),
        ] {
            let record = json!({"action":action});
            let words = call_words("flow", Some(&kept["summary"]), Some(&record), None);
            assert_eq!(words.verb, verb);
            if verb != "Checked automations" {
                assert_eq!(words.one.as_deref(), Some("automation"));
                assert_eq!(words.many.as_deref(), Some("automations"));
            }
        }
        count += 1;
    }
    assert_eq!(count, 5);
    super::basal_tool_views_samples::serve_samples(
        data,
        "phone-reader-basal-tool-views-v4",
        CODEMODE,
        true,
    )
    .await;
}

/// The view kept for `pin`, or null.
fn view(store: &DisplayStore, pin: &str) -> Value {
    match store.view("basal", pin).unwrap() {
        Some(ViewState::View { manifest, .. }) => serde_json::from_slice(&manifest).unwrap(),
        _ => Value::Null,
    }
}

/// A computer that keeps v1.1's views takes v1.2's in their place, older pins
/// included. A call that read on is worded and counted as a read, and every
/// other call, one recorded before `action` existed too, as a program.
#[tokio::test]
async fn basal_v12_views_replace_the_kept_ones_and_word_result_reads() {
    let dir = ScratchDir::new("occipital-basal-v12");
    let descriptor = crate::store::tests::descriptor(&dir);
    let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
    fetch(&store, V11, "0.1.0+1905461e").await;
    fetch(&store, V12, "0.1.0+result-reads").await;

    let writes = recorded(V12, "display-writes-inline.json");
    let kept = view(&store, CODEMODE);
    let words = |key: &str| {
        let write = writes
            .as_array()
            .unwrap()
            .iter()
            .find(|write| write["arguments"]["call_key"] == key)
            .unwrap();
        let record = &write["arguments"]["body"];
        call_words("codemode", Some(&kept["summary"]), Some(record), None)
    };
    for read in ["result-read", "result-missing"] {
        let words = words(read);
        assert_eq!(
            (words.kind, words.verb.as_str(), words.now.as_str()),
            (WorkKind::Read, "Read", "Reading"),
            "{read}"
        );
        assert_eq!(words.one.as_deref(), Some("result part"));
        assert_eq!(words.many.as_deref(), Some("result parts"));
    }
    for program in ["program-ok", "program-large", "program-failed"] {
        let words = words(program);
        assert_eq!(
            (words.kind, words.verb.as_str()),
            (WorkKind::Command, "Ran"),
            "{program}"
        );
        assert_eq!(words.one.as_deref(), Some("program"));
    }
}
