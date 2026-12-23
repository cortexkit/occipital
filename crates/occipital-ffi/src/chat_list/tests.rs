use std::ptr;

use serde_json::{json, Value};

use super::*;
use crate::status::{OCC_INVALID_ARGUMENT, OCC_OK};
use crate::testing::{c, call, json};

/// One chat through the C entries, with its rows kept the way the app keeps
/// them.
struct App {
    list: *mut OccChatList,
    rows: Vec<Value>,
}

impl App {
    fn new(kept: &str) -> Self {
        let mut list = ptr::null_mut();
        let view = c("\"full\"");
        // SAFETY: every pointer is live for the call.
        let status =
            unsafe { occ_chat_list_new(kept.as_ptr(), kept.len(), view.as_ptr(), &mut list) };
        assert_eq!(status, OCC_OK);
        Self { list, rows: vec![] }
    }

    fn take(&mut self, source: Value, answer: Value) -> Value {
        let (source, answer) = (c(&source.to_string()), answer.to_string());
        // SAFETY: the list is live and used by this thread alone, and the
        // strings outlive the call.
        let (status, out) = call(|out| unsafe {
            occ_chat_list_take(
                self.list,
                source.as_ptr(),
                answer.as_ptr(),
                answer.len(),
                1_000,
                out,
            )
        });
        assert_eq!(status, OCC_OK);
        self.apply(json(&out.unwrap()))
    }

    fn show(&mut self, view: &str) -> Value {
        let view = c(&json!(view).to_string());
        // SAFETY: as above.
        let (status, out) =
            call(|out| unsafe { occ_chat_list_show(self.list, view.as_ptr(), out) });
        assert_eq!(status, OCC_OK);
        self.apply(json(&out.unwrap()))
    }

    fn keep(&self) -> String {
        // SAFETY: as above.
        let (status, out) = call(|out| unsafe { occ_chat_list_keep(self.list, 100, 100_000, out) });
        assert_eq!(status, OCC_OK);
        out.unwrap()
    }

    fn is_silent(&self, now_ms: u64) -> i32 {
        let mut out = -1;
        // SAFETY: as above, and `out` is a valid local.
        assert_eq!(
            unsafe { occ_chat_list_is_silent(self.list, now_ms, &mut out) },
            OCC_OK
        );
        out
    }

    /// Changes the app's rows by the drawing's cut.
    fn apply(&mut self, drawing: Value) -> Value {
        if let Some(cut) = drawing.get("cut") {
            let from = cut["from"].as_u64().unwrap() as usize;
            let gone = cut["gone"].as_u64().unwrap() as usize;
            let old = self.rows.clone();
            let rows = cut["rows"].as_array().unwrap().iter().map(|row| {
                if let Some(entry) = row.get("entry") {
                    return entry.clone();
                }
                let mut same = old[row["same"].as_u64().unwrap() as usize].clone();
                if let Some(more) = row.get("more") {
                    let text = same["content"]["text"].as_str().unwrap();
                    let text = format!("{text}{}", more.as_str().unwrap());
                    same["content"]["text"] = text.into();
                }
                same
            });
            let rows: Vec<Value> = rows.collect();
            self.rows.splice(from..from + gone, rows);
        }
        drawing
    }

    fn texts(&self) -> Vec<&str> {
        self.rows
            .iter()
            .map(|row| row["content"]["text"].as_str().unwrap())
            .collect()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // SAFETY: `list` came from `occ_chat_list_new` and is freed once.
        unsafe { occ_chat_list_free(self.list) };
    }
}

fn passage(id: &str, rev: u64, state: &str, text: &str) -> Value {
    json!({"id": id, "rev": rev, "kind": "passage", "place": id, "state": state,
        "content": {"text": text}})
}

fn opening(entries: &[Value]) -> Value {
    json!({"log": "a", "asOf": 10, "atMs": 5, "stretches": [{"from": "b"}], "entries": entries})
}

#[test]
fn growing_words_come_alone() {
    let mut app = App::new("");
    let first = app.take(
        json!("opened"),
        opening(&[
            passage("b", 1, "settled", "One"),
            passage("c", 2, "writing", "Two"),
        ]),
    );
    assert_eq!(first["taken"], "done");
    assert_eq!(first["atMs"], 5);
    assert_eq!(first["resume"], json!({"log": "a", "asOf": 10}));
    assert_eq!(app.texts(), ["One", "Two"]);
    let more = app.take(
        json!("noticed"),
        json!({"log": "a", "asOf": 11, "after": 10,
            "growth": [{"id": "c", "rev": 11, "onto": 2, "text": " and é"}]}),
    );
    assert_eq!(
        more["cut"],
        json!({"from": 1, "gone": 1, "rows": [{"same": 1, "more": " and é"}]})
    );
    assert_eq!(app.texts(), ["One", "Two and é"]);
    // The finished passage comes whole, although its words are the same.
    let finished = app.take(
        json!("noticed"),
        json!({"log": "a", "asOf": 12, "after": 11,
            "entries": [passage("c", 12, "settled", "Two and é")]}),
    );
    assert_eq!(finished["cut"]["rows"][0]["entry"]["rev"], 12);
    assert_eq!(app.texts(), ["One", "Two and é"]);
}

#[test]
fn an_unchanged_chat_has_no_cut() {
    let mut app = App::new("");
    app.take(
        json!("opened"),
        opening(&[passage("b", 1, "settled", "One")]),
    );
    let quiet = app.take(
        json!("noticed"),
        json!({"log": "a", "asOf": 11, "after": 10}),
    );
    assert_eq!(quiet.get("cut"), None);
    assert_eq!(quiet["resume"]["asOf"], 11);
    assert_eq!(app.is_silent(1_000), 0);
    assert_eq!(app.is_silent(100_000), 1);
}

#[test]
fn rows_between_two_changes_stay_as_they_are() {
    let mut app = App::new("");
    let rows: Vec<Value> = ["b", "c", "d", "e", "f"]
        .iter()
        .map(|id| passage(id, 1, "settled", id))
        .collect();
    app.take(json!("opened"), opening(&rows));
    let changed = app.take(
        json!("noticed"),
        json!({"log": "a", "asOf": 11, "after": 10, "entries": [
            {"id": "c", "rev": 11, "kind": "passage", "state": "withdrawn"},
            passage("e", 11, "settled", "E"),
        ]}),
    );
    let cut = &changed["cut"];
    assert_eq!((&cut["from"], &cut["gone"]), (&json!(1), &json!(3)));
    assert_eq!(cut["rows"][0], json!({"same": 2}));
    assert_eq!(app.texts(), ["b", "d", "E", "f"]);
}

#[test]
fn a_kept_chat_stands_at_once_and_goes_on() {
    let mut app = App::new("");
    app.take(
        json!("opened"),
        opening(&[passage("b", 1, "settled", "One")]),
    );
    let mut later = App::new(&app.keep());
    let shown = later.show("full");
    assert_eq!(later.texts(), ["One"]);
    assert_eq!(shown["resume"], json!({"log": "a", "asOf": 10}));
    assert_eq!(shown["runs"][0]["rows"], 1);
    // Bytes that aren't in this form are nothing.
    assert_eq!(App::new("{}").keep(), "");
}

#[test]
fn the_chats_own_state_comes_when_it_changes() {
    let mut app = App::new("");
    let chat = |rev: u64| json!({"id": "chat", "rev": rev, "kind": "chat", "place": "~~"});
    let first = app.take(json!("opened"), opening(&[chat(3)]));
    assert_eq!(first["chat"]["rev"], 3);
    assert_eq!(first["runs"][0]["rows"], 0);
    let same = app.take(
        json!("noticed"),
        json!({"log": "a", "asOf": 11, "after": 10}),
    );
    assert_eq!(same.get("chat"), None);
    let next = app.take(
        json!("noticed"),
        json!({"log": "a", "asOf": 12, "after": 11, "entries": [chat(12)]}),
    );
    assert_eq!(next["chat"]["rev"], 12);
}

#[test]
fn an_answer_that_changes_nothing_says_why() {
    let mut app = App::new("");
    app.take(
        json!("opened"),
        opening(&[passage("b", 1, "settled", "One")]),
    );
    let page = |log: &str| json!({"log": log, "asOf": 9, "stretches": [{"before": "b"}]});
    assert_eq!(app.take(json!({"read": 0}), page("a"))["taken"], "late");
    assert_eq!(app.take(json!({"read": 1}), page("a"))["taken"], "done");
    assert_eq!(app.take(json!({"read": 1}), page("z"))["taken"], "otherLog");
    let hole = json!({"log": "a", "asOf": 20, "after": 19});
    assert_eq!(app.take(json!("noticed"), hole)["taken"], "missed");
    assert_eq!(app.texts(), ["One"]);
}

#[test]
fn what_isnt_an_answer_is_refused_and_changes_nothing() {
    let mut app = App::new("");
    app.take(
        json!("opened"),
        opening(&[passage("b", 1, "settled", "One")]),
    );
    let (source, bad) = (c("\"noticed\""), b"\xff{");
    // SAFETY: the list is live, and the buffers outlive the call.
    let (status, out) = call(|out| unsafe {
        occ_chat_list_take(app.list, source.as_ptr(), bad.as_ptr(), bad.len(), 0, out)
    });
    assert_eq!((status, out), (OCC_INVALID_ARGUMENT, None));
    assert_eq!(app.show("full").get("cut"), None);
    // SAFETY: a NULL list is refused, and freeing NULL does nothing.
    unsafe {
        let (status, _) = call(|out| occ_chat_list_keep(ptr::null_mut(), 1, 1, out));
        assert_eq!(status, OCC_INVALID_ARGUMENT);
        occ_chat_list_free(ptr::null_mut());
    }
}

/// A page back that says more than the watch has told stands there after the
/// next notice, without another call.
#[test]
fn an_early_page_waits_for_the_watch() {
    let mut app = App::new("");
    app.take(
        json!("opened"),
        opening(&[passage("b", 1, "settled", "One")]),
    );
    let page = json!({"log": "a", "asOf": 12, "stretches": [{"before": "b"}],
        "entries": [passage("a", 12, "settled", "Zero")]});
    assert_eq!(app.take(json!({"read": 1}), page)["taken"], "early");
    assert_eq!(app.texts(), ["One"]);
    let quiet = json!({"log": "a", "asOf": 12, "after": 10});
    assert_eq!(app.take(json!("noticed"), quiet)["taken"], "done");
    assert_eq!(app.texts(), ["Zero", "One"]);
}
