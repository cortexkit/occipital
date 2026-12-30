use std::ptr;

use serde_json::json;

use super::*;
use crate::status::{OCC_INVALID_ARGUMENT, OCC_OK};
use crate::testing::{c, call, json};

/// Recordings of Chat Views' own answers: an opening, the notices after it and
/// the entries a screen has at the end.
const CHATS: [&str; 5] = [
    include_str!(
        "../../../occipital-app-reader/test-vectors/chat-list-played-draft-6/anthropic.json"
    ),
    include_str!(
        "../../../occipital-app-reader/test-vectors/chat-list-played-draft-6/claude-code.json"
    ),
    include_str!("../../../occipital-app-reader/test-vectors/chat-list-played-draft-6/gemini.json"),
    include_str!(
        "../../../occipital-app-reader/test-vectors/chat-list-played-draft-6/opencode2.json"
    ),
    include_str!("../../../occipital-app-reader/test-vectors/chat-list-played-draft-6/pi.json"),
];
const LIMITS: &str = r#"{"read": 30, "ahead": 20, "held": 400}"#;

/// An app that knows only what `occipital.h` says.
struct App {
    chat: *mut OccChatFollow,
    now: u64,
    rows: Vec<Value>,
}

impl App {
    fn new(kept: &str) -> Self {
        let mut chat = ptr::null_mut();
        let limits = c(LIMITS);
        // SAFETY: `kept` and `limits` outlive the call; `chat` is a valid out
        // pointer.
        let status =
            unsafe { occ_chat_follow_new(kept.as_ptr(), kept.len(), limits.as_ptr(), &mut chat) };
        assert_eq!(status, OCC_OK);
        Self {
            chat,
            now: 1_000,
            rows: Vec::new(),
        }
    }

    fn raw(&mut self, event: &Value, body: &[u8]) -> (i32, Option<String>) {
        self.now += 10;
        let event = c(&event.to_string());
        // SAFETY: the chat is live and used by this thread alone, and the
        // bytes outlive the call.
        call(|out| unsafe {
            occ_chat_follow_handle(
                self.chat,
                event.as_ptr(),
                body.as_ptr(),
                body.len(),
                self.now,
                out,
            )
        })
    }

    fn give(&mut self, event: Value, body: &Value) -> Value {
        let body = match body {
            Value::Null => String::new(),
            body => body.to_string(),
        };
        let (status, out) = self.raw(&event, body.as_bytes());
        assert_eq!(status, OCC_OK, "{event}");
        let out = json(&out.unwrap());
        self.cut(&out["drawing"]);
        out
    }

    /// Changes the rows as a drawing says.
    fn cut(&mut self, drawing: &Value) {
        let Some(cut) = drawing.get("cut") else {
            return;
        };
        let at = |value: &Value| value.as_u64().unwrap() as usize;
        let old = self.rows.clone();
        let new: Vec<Value> = cut["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let Some(same) = row.get("same") else {
                    return row["entry"].clone();
                };
                let mut entry = old[at(same)].clone();
                if let Some(more) = row.get("more") {
                    let words = entry["content"]["text"].as_str().unwrap_or_default();
                    let words = format!("{words}{}", more.as_str().unwrap());
                    entry["content"]["text"] = json!(words);
                }
                entry
            })
            .collect();
        let from = at(&cut["from"]);
        self.rows.splice(from..from + at(&cut["gone"]), new);
        let runs = drawing["runs"].as_array().unwrap();
        let of_runs: usize = runs.iter().map(|run| at(&run["rows"])).sum();
        assert_eq!(of_runs, self.rows.len());
    }

    fn keep(&self) -> String {
        // SAFETY: the chat is live and used by this thread alone.
        let (status, kept) =
            call(|out| unsafe { occ_chat_follow_keep(self.chat, 200, 512 * 1024, out) });
        assert_eq!(status, OCC_OK);
        kept.unwrap()
    }

    /// Shows the chat's end and answers the number of the watch.
    fn open(&mut self, view: &str) -> u64 {
        self.give(json!({"shows": {"view": view}}), &Value::Null);
        let out = self.give(json!({"watch": true}), &Value::Null);
        let ask = &out["asks"][0];
        assert_eq!(ask["method"], "session.chat_watch");
        assert_eq!(
            (&ask["watch"], &ask["need"]),
            (&json!(true), &json!("onScreen"))
        );
        ask["ask"].as_u64().unwrap()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // SAFETY: the chat came from `occ_chat_follow_new` and is freed once.
        unsafe { occ_chat_follow_free(self.chat) };
    }
}

/// Entries as they look: a version that changed nothing isn't handed over.
fn looks(entries: &[Value]) -> Vec<Value> {
    let look = |entry: &Value| {
        let mut entry = entry.clone();
        entry.as_object_mut().unwrap().remove("rev");
        entry
    };
    entries.iter().map(look).collect()
}

fn play(app: &mut App, chat: &Value) -> u64 {
    let ask = app.open("full");
    for notice in [&chat["opened"]]
        .into_iter()
        .chain(chat["notices"].as_array().unwrap())
    {
        app.give(json!({"notice": ask}), notice);
    }
    ask
}

#[test]
fn a_recorded_chat_ends_with_its_screen() {
    for chat in CHATS.map(json) {
        let mut app = App::new("");
        play(&mut app, &chat);
        assert_eq!(looks(&app.rows), looks(chat["screen"].as_array().unwrap()));
    }
}

#[test]
fn only_a_watched_end_can_confirm_delivery() {
    let chat = json(CHATS[0]);
    let mut app = App::new("");
    let ask = app.open("full");
    let opening = app.give(json!({"notice":ask}), &chat["opened"]);
    assert_eq!(opening["drawing"]["end"], json!({"log":"log","asOf":101}));
    let next = &chat["notices"][0];
    let out = app.give(json!({"notice":ask}), next);
    assert_eq!(out["drawing"]["end"]["asOf"], next["asOf"]);
    let kept = app.keep();
    let offline = app.give(json!({"connection":false}), &Value::Null);
    assert!(offline["drawing"].is_object());
    assert!(offline["drawing"].get("end").is_none());

    let mut saved = App::new(&kept);
    let shows = saved.give(json!({"shows":{"view":"full"}}), &Value::Null);
    assert!(shows["drawing"].get("end").is_none());
    let watch = saved.give(json!({"watch":true}), &Value::Null);
    let request = &watch["asks"][0];
    assert_eq!(request["members"]["after"], next["asOf"]);
    assert!(watch["drawing"].get("end").is_none());
    // Chat Views can send waiting messages on the old log before refusing the watch.
    let mut local = next.clone();
    local["after"] = next["asOf"].clone();
    local["asOf"] = json!(next["asOf"].as_u64().unwrap() + 1);
    local["entries"] = json!([{"id":"waiting","place":"~1","kind":"person","state":"waiting","rev":local["asOf"],"content":{"text":"hello"}}]);
    let out = saved.give(json!({"notice":request["ask"]}), &local);
    assert!(out["drawing"].is_object());
    assert!(out["drawing"].get("end").is_none());
}

#[test]
fn a_watch_missing_the_newest_stretch_has_no_end() {
    let mut app = App::new("");
    let ask = app.open("full");
    let mut opening = json(CHATS[0])["opened"].clone();
    opening["stretches"] = json!([{"before":"0000000003.00000"}]);
    let out = app.give(json!({"notice":ask}), &opening);
    assert!(out["drawing"].is_object());
    assert!(out["drawing"].get("end").is_none());
}

/// The kept copy is on the screen before anything was asked, and the watch
/// names what is held.
#[test]
fn a_kept_chat_stands_at_once() {
    let chat = json(CHATS[0]);
    let mut first = App::new("");
    play(&mut first, &chat);
    let mut app = App::new(&first.keep());
    app.give(json!({"shows": {"view": "full"}}), &Value::Null);
    assert_eq!(looks(&app.rows), looks(&first.rows));
    let out = app.give(json!({"watch": true}), &Value::Null);
    assert_eq!(out["asks"][0]["members"]["log"], chat["opened"]["log"]);
}

/// The rows stay in the view they are in until the other one is held.
#[test]
fn a_change_of_view_keeps_the_rows_meanwhile() {
    let entry = |id: &str, n: u64, simple: bool| {
        json!({
            "id": id, "rev": n, "kind": "say", "place": format!("{n:010}.00000"),
            "simple": simple, "content": {"text": id},
        })
    };
    let mut app = App::new("");
    let ask = app.open("simple");
    let opening = json!({
        "log": "log", "view": "simple", "asOf": 2, "stretches": [{}],
        "entries": [entry("b", 2, true)],
    });
    app.give(json!({"notice": ask}), &opening);
    assert_eq!(app.rows.len(), 1);
    let out = app.give(json!({"shows": {"view": "full"}}), &Value::Null);
    assert!(out.get("drawing").is_none(), "{out}");
    let watch = &out["asks"][0];
    assert_eq!(watch["members"]["view"], "full");
    let ask = watch["ask"].as_u64().unwrap();
    let opening = json!({
        "log": "log", "view": "full", "asOf": 2, "stretches": [{}],
        "entries": [entry("a", 1, false), entry("b", 2, true)],
    });
    let out = app.give(json!({"notice": ask}), &opening);
    assert_eq!(out["drawing"]["view"], "full");
    let ids: Vec<&Value> = app.rows.iter().map(|row| &row["id"]).collect();
    assert_eq!(ids, ["a", "b"]);
}

/// A screen at the chat's end that names what it has in sight has a gap there
/// read. Without names, or without `atEnd` in an older app, nothing is wrong
/// with the form either.
#[test]
fn a_gap_in_sight_at_the_chats_end_is_asked_for() {
    let entry = |n: u64| {
        json!({
            "id": format!("e{n}"), "rev": n, "kind": "say", "place": format!("{n:010}.00000"),
            "content": {"text": "words"},
        })
    };
    let mut app = App::new("");
    let ask = app.open("full");
    let opening = json!({
        "log": "log", "view": "full", "asOf": 9, "stretches": [
            {"before": "0000000003.00000"}, {"from": "0000000007.00000"},
        ],
        "entries": [entry(1), entry(2), entry(7), entry(8), entry(9)],
    });
    app.give(json!({"notice": ask}), &opening);
    let shows = json!({"view": "full", "atEnd": true, "between": ["e2", "e9"]});
    let out = app.give(json!({"shows": shows}), &Value::Null);
    let asks = out["asks"].as_array().unwrap();
    assert!(
        asks.iter().any(|ask| ask["need"] == "onScreen"),
        "the gap between e2 and e7: {out}"
    );
}

#[test]
fn a_refusal_comes_back_as_it_was_given() {
    let mut app = App::new("");
    let ask = app.open("full");
    let refusal = json!({"refused": {"code": "chat_not_readable", "message": "no"}});
    let out = app.give(
        json!({"ended": {"ask": ask, "failure": refusal}}),
        &Value::Null,
    );
    assert_eq!(out["drawing"]["refused"], refusal);
}

/// What isn't an event is refused and leaves the chat as it was.
#[test]
fn an_unknown_event_changes_nothing() {
    let chat = json(CHATS[0]);
    let mut app = App::new("");
    play(&mut app, &chat);
    let before = app.keep();
    assert_eq!(app.raw(&json!({"nope": 1}), b"").0, OCC_INVALID_ARGUMENT);
    assert_eq!(app.keep(), before);
    // SAFETY: a NULL chat is refused before anything is read.
    let (status, _) = call(|out| unsafe {
        occ_chat_follow_handle(ptr::null_mut(), ptr::null(), ptr::null(), 0, 0, out)
    });
    assert_eq!(status, OCC_INVALID_ARGUMENT);
}

#[test]
fn the_header_names_the_send_limit() {
    let header = include_str!("../../include/occipital.h");
    let limit = occipital_chat_list::calls::MAX_SEND_BYTES;
    let define = format!("#define OCC_CHAT_MAX_SEND_BYTES {limit}\n");
    assert!(header.contains(&define));
}
