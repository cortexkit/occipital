//! The sample calls under `tests/calls`, each through the JSON edge. The apps
//! test their drawing against the same files.
//!
//! `OCCIPITAL_BLESS_VECTORS=1` writes what the crate now shows into the files,
//! in place of comparing them.

use std::{collections::BTreeSet, fs, path::Path, path::PathBuf};

use occipital_call_view::{GivenCall, choose_json, tools};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};

/// A sample's call and its answer, each as the file has it.
#[derive(Deserialize)]
struct Sample<'a> {
    #[serde(borrow)]
    call: &'a RawValue,
    #[serde(borrow, default)]
    shown: Option<&'a RawValue>,
}

fn samples(folder: &str) -> Vec<(String, PathBuf)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/calls")
        .join(folder);
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .map(|path| (path.file_stem().unwrap().to_str().unwrap().into(), path))
        .collect();
    files.sort();
    files
}

/// The sample's `shown`, after it was compared or written.
fn checked(name: &str, path: &Path) -> Value {
    let file = fs::read_to_string(path).unwrap();
    let sample: Sample<'_> = serde_json::from_str(&file).unwrap();
    let shown: Value = serde_json::from_str(&choose_json(sample.call.get()).unwrap()).unwrap();
    if std::env::var_os("OCCIPITAL_BLESS_VECTORS").is_some() {
        let call = serde_json::from_str(sample.call.get()).unwrap();
        let pretty = serde_json::to_string_pretty(&GivenCall::from_value(call).choose()).unwrap();
        let text = format!(
            "{{\n  \"call\": {},\n  \"shown\": {}\n}}\n",
            sample.call,
            pretty.replace('\n', "\n  ")
        );
        fs::write(path, text).unwrap();
    } else {
        let kept: Value = serde_json::from_str(sample.shown.expect(name).get()).unwrap();
        assert_eq!(shown, kept, "{name}");
    }
    shown
}

#[test]
fn every_tool_with_a_page_has_a_sample_that_its_builder_reads() {
    let samples = samples("");
    let named: BTreeSet<_> = samples.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(named, tools().collect(), "one sample for each tool");
    for (name, path) in &samples {
        let shown = checked(name, path);
        assert!(
            shown["view"]["head"]["title"].is_string(),
            "{name} ended at its plain fields"
        );
    }
}

#[test]
fn each_special_case_shows_what_its_sample_says() {
    let samples = samples("more");
    assert!(!samples.is_empty());
    for (name, path) in &samples {
        checked(name, path);
    }
}
