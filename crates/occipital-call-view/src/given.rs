//! A call as JSON, for the apps that call through C.
//!
//! The JSON is the call's members in camelCase, with `now`, `zone`, `names`,
//! `page` and `builderFirst` beside them. An app can be older or newer than
//! what it got the call from, so nothing in here is refused: a member that is
//! missing, unknown or of another type says nothing, and the page ends at
//! what the rest of the call tells.

use serde_json::{Map, Value};

use crate::{
    Call, CommandRow, Ending, LiveShell, Media, ModulePage, RawValue, ShellRow, Shown, Text, Zone,
    choose,
};

/// A call decoded from JSON, which a [`Call`] borrows from.
#[derive(Clone, Debug, Default)]
pub struct GivenCall {
    tool: String,
    input: RawValue,
    output: RawValue,
    status: Option<String>,
    is_error: Option<bool>,
    unanswered: Option<String>,
    started_at_ms: Option<u64>,
    finished_at_ms: Option<u64>,
    media: Vec<Media>,
    record: Option<Value>,
    completion: Option<Value>,
    detail: Option<Value>,
    runs: bool,
    counted: bool,
    author: Option<String>,
    author_id: Option<String>,
    reading_whole: bool,
    shell: Option<GivenShell>,
    now: u64,
    zone: Zone,
    names: Map<String, Value>,
    page: ModulePage,
    builder_first: bool,
}

#[derive(Clone, Debug)]
enum GivenShell {
    Awaited,
    Held(CommandRow, Text),
}

/// What to show for the call in `call_json`, as JSON. The only errors are of a
/// text that isn't JSON at all.
pub fn choose_json(call_json: &str) -> serde_json::Result<String> {
    let call: Value = serde_json::from_str(call_json)?;
    serde_json::to_string(&GivenCall::from_value(call).choose())
}

impl GivenCall {
    /// A `value` that is no object is a call that says nothing.
    pub fn from_value(value: Value) -> Self {
        let Value::Object(mut call) = value else {
            return Self::default();
        };
        Self {
            tool: string(&mut call, "tool").unwrap_or_default(),
            input: raw(call.remove("input")),
            output: raw(call.remove("output")),
            status: string(&mut call, "status"),
            is_error: call.get("isError").and_then(Value::as_bool),
            unanswered: string(&mut call, "unanswered"),
            started_at_ms: whole(&call, "startedAtMs"),
            finished_at_ms: whole(&call, "finishedAtMs"),
            media: match call.remove("media") {
                Some(Value::Array(files)) => files.into_iter().filter_map(media).collect(),
                _ => Vec::new(),
            },
            record: held(&mut call, "record"),
            completion: held(&mut call, "completion"),
            detail: held(&mut call, "detail"),
            runs: flag(&call, "runs"),
            counted: flag(&call, "counted"),
            author: string(&mut call, "author"),
            author_id: string(&mut call, "authorId"),
            reading_whole: flag(&call, "readingWhole"),
            shell: call.remove("shell").and_then(shell),
            now: whole(&call, "now").unwrap_or_default(),
            zone: call.get("zone").map(zone).unwrap_or_default(),
            names: match call.remove("names") {
                Some(Value::Object(names)) => names,
                _ => Map::new(),
            },
            page: match call.get("page").and_then(Value::as_str) {
                Some("reading") => ModulePage::Reading,
                Some("drawable") => ModulePage::Drawable,
                _ => ModulePage::None,
            },
            builder_first: flag(&call, "builderFirst"),
        }
    }

    pub fn choose(&self) -> Shown {
        choose(&Call {
            status: self.status.as_deref(),
            is_error: self.is_error,
            unanswered: self.unanswered.as_deref(),
            started_at_ms: self.started_at_ms,
            finished_at_ms: self.finished_at_ms,
            media: &self.media,
            record: self.record.as_ref(),
            completion: self.completion.as_ref(),
            detail: self.detail.as_ref(),
            runs: self.runs,
            counted: self.counted,
            author: self.author.as_deref(),
            author_id: self.author_id.as_deref(),
            reading_whole: self.reading_whole,
            shell: self.shell.as_ref().map(|shell| match shell {
                GivenShell::Awaited => ShellRow::Awaited,
                GivenShell::Held(row, text) => ShellRow::Held(LiveShell { row, text }),
            }),
            now: self.now,
            zone: self.zone,
            name_of: &|id| self.names.get(id)?.as_str().map(str::to_owned),
            page: self.page,
            builder_first: self.builder_first,
            ..Call::new(&self.tool, &self.input, &self.output)
        })
    }
}

type Members = Map<String, Value>;

fn string(members: &mut Members, name: &str) -> Option<String> {
    match members.remove(name)? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn flag(members: &Members, name: &str) -> bool {
    members.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// A count or a time. One written with a fraction counts too: not every
/// encoder writes a whole number as one.
fn whole(members: &Members, name: &str) -> Option<u64> {
    let value = members.get(name)?;
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|n| *n >= 0. && n.is_finite())
            .map(|n| n as u64)
    })
}

fn held(members: &mut Members, name: &str) -> Option<Value> {
    members.remove(name).filter(|value| !value.is_null())
}

fn raw(value: Option<Value>) -> RawValue {
    match value {
        Some(Value::Object(mut members)) => RawValue {
            text: match members.remove("text") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.into()),
                // An input can come as the object it is instead of its text. Its
                // members are then in alphabetical order.
                Some(value) => Some(value.to_string().into()),
            },
            bytes: whole(&members, "bytes"),
            shortened: flag(&members, "shortened"),
        },
        _ => RawValue::default(),
    }
}

fn media(value: Value) -> Option<Media> {
    let Value::Object(mut file) = value else {
        return None;
    };
    let pixels = |file: &Members, name| whole(file, name).and_then(|n| u32::try_from(n).ok());
    Some(Media {
        bytes: whole(&file, "bytes"),
        width: pixels(&file, "width"),
        height: pixels(&file, "height"),
        name: string(&mut file, "name"),
        mime: string(&mut file, "mime"),
        sha256: string(&mut file, "sha256"),
    })
}

fn shell(value: Value) -> Option<GivenShell> {
    let mut shell = match value {
        Value::String(word) if word == "awaited" => return Some(GivenShell::Awaited),
        Value::Object(shell) => shell,
        _ => return None,
    };
    let text = string(&mut shell, "text").unwrap_or_default();
    let Some(Value::Object(mut row)) = shell.remove("row") else {
        return None;
    };
    let state = string(&mut row, "state");
    let ending = (state.as_deref() == Some("ended")).then(|| {
        if let Some(code) = row.get("exitCode").and_then(Value::as_i64) {
            return Ending::Code(code);
        }
        match row.get("ending").and_then(Value::as_str) {
            Some("stopped") => Ending::Stopped,
            Some("timedOut") => Ending::TimedOut,
            _ => Ending::Unknown,
        }
    });
    Some(GivenShell::Held(
        CommandRow {
            running: state.as_deref() == Some("running"),
            ending,
            background: flag(&row, "background"),
            stopped_by_person: flag(&row, "stoppedByPerson"),
            started_at_ms: whole(&row, "startedAtMs"),
            ended_at_ms: whole(&row, "endedAtMs"),
            task_id: string(&mut row, "taskId")?,
        },
        text.into(),
    ))
}

fn zone(value: &Value) -> Zone {
    let minutes = |name| {
        let minutes = value.get(name)?.as_i64()?;
        i32::try_from(minutes).ok()
    };
    match (minutes("now"), minutes("at")) {
        (Some(now), at) => Zone::Offsets {
            now,
            at: at.unwrap_or(now),
        },
        (None, Some(at)) => Zone::Offsets { now: at, at },
        (None, None) => Zone::Utc,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::choose_json;

    fn shown(call: Value) -> Value {
        serde_json::from_str(&choose_json(&call.to_string()).unwrap()).unwrap()
    }

    fn read(more: Value) -> Value {
        let mut call = json!({
            "tool": "read",
            "input": {"text": "{\"path\":\"station.rs\"}"},
            "output": {"text": "1: fn main() {}"},
        });
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        shown(call)
    }

    #[test]
    fn a_member_that_nobody_knows_or_of_another_type_changes_nothing() {
        let plain = read(json!({}));
        assert_eq!(plain["view"]["head"]["title"], "station.rs");
        for odd in [
            json!({"later": {"member": 1}}),
            json!({"status": 7, "isError": "no", "unanswered": [], "startedAtMs": "noon"}),
            json!({"status": "a_state_of_tomorrow"}),
            json!({"media": "none", "record": null, "completion": 3, "detail": []}),
            json!({"media": [7, {"mime": 1}]}),
            json!({"runs": "yes", "shell": "gone", "names": [], "author": {}}),
            json!({"shell": {"row": {"state": "running"}, "text": "no task"}}),
            json!({"page": "a page of tomorrow", "builderFirst": 1}),
            json!({"now": -5, "zone": "Berlin"}),
            json!({"zone": {"now": 9_000_000_000_u64, "at": 1e30}}),
        ] {
            assert_eq!(read(odd.clone()), plain, "{odd}");
        }
    }

    #[test]
    fn whatever_the_call_is_there_is_an_answer_and_no_error() {
        for (call, show) in [
            (json!({}), "nothing"),
            (json!(null), "nothing"),
            (json!(["read"]), "nothing"),
            (json!({"tool": 5, "input": {"text": "words"}}), "view"),
            (json!({"tool": "read", "input": "not an object"}), "nothing"),
            // The input as the object it is, instead of its text.
            (json!({"tool": "x", "input": {"text": {"a": 1}}}), "view"),
        ] {
            assert_eq!(shown(call.clone())["show"], show, "{call}");
        }
        assert!(choose_json("{\"tool\":").is_err());
    }

    /// The builders take answers apart by their framing, and any reader can
    /// have held only a part of one.
    #[test]
    fn no_builder_panics_on_an_answer_cut_anywhere() {
        let calls = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/calls");
        for file in std::fs::read_dir(calls).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|kind| kind != "json") {
                continue;
            }
            let sample: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for member in ["input", "output"] {
                let text = sample["call"][member]["text"].as_str().unwrap().to_owned();
                for (at, _) in text.char_indices() {
                    for part in [&text[..at], &text[at..]] {
                        let mut call = sample["call"].clone();
                        call[member] = json!({ "text": part });
                        choose_json(&call.to_string()).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn a_shell_row_says_how_its_command_ended() {
        let ended = |row: Value| {
            let shown = shown(json!({
                "tool": "bash", "input": {"text": "{\"command\":\"date -u\"}"},
                "shell": {"row": row, "text": "noon\n"},
            }));
            shown["view"]["head"]["outcome"]["label"].clone()
        };
        let task = "bash-0123456789abcdef";
        for (row, words) in [
            (
                json!({"taskId": task, "state": "ended", "exitCode": 0}),
                "Exit 0",
            ),
            (
                json!({"taskId": task, "state": "ended", "ending": "timedOut"}),
                "Timed out",
            ),
            (
                json!({"taskId": task, "state": "ended", "ending": "stopped"}),
                "Stopped",
            ),
            (
                json!({"taskId": task, "state": "ended", "ending": "of tomorrow"}),
                "Ended",
            ),
            (
                json!({"taskId": task, "state": "ended", "exitCode": 137, "stoppedByPerson": true}),
                "Stopped by you",
            ),
            (json!({"taskId": task, "state": "running"}), "Running"),
        ] {
            assert_eq!(ended(row.clone()), words, "{row}");
        }
        // One that a build server hasn't started says nothing yet.
        assert_eq!(
            ended(json!({"taskId": task, "state": "queued"})),
            Value::Null
        );
    }
}
