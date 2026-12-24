//! The runners' own recordings, played event by event into a list and from it
//! into apps that open at every moment.

use std::path::PathBuf;

use occipital_chat_list::{Held, Taken};
use serde_json::json;

use super::live::Next;
use super::*;
use crate::broca_entries::{display_rows, rows, DisplayProfile};

mod random;

fn recorded(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-module/tests/data")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// One chat as its runner recorded it: the live events, and the history after
/// the last one.
struct Recording {
    name: String,
    events: Vec<Value>,
    history: Vec<Value>,
    profile: Option<DisplayProfile>,
}

impl Recording {
    fn thalamus(name: &str, profile: DisplayProfile) -> Self {
        let value: Value =
            serde_json::from_str(&recorded(&format!("thalamus-block-order-v1.4/{name}.json")))
                .unwrap();
        Self {
            name: name.to_owned(),
            events: value["live"].as_array().unwrap().clone(),
            history: value["read"]["messages"].as_array().unwrap().clone(),
            profile: Some(profile),
        }
    }

    fn antigravity() -> Self {
        let read = |name: &str| -> Value {
            let folder = "thalamus-antigravity-thinking-v1";
            serde_json::from_str(&recorded(&format!("{folder}/{name}.reply.json"))).unwrap()
        };
        let page = read("session-read-facts");
        let page = page.get("result").unwrap_or(&page);
        Self {
            name: "antigravity".into(),
            events: serde_json::from_value(read("session-subscribe-two-turns")).unwrap(),
            history: page["messages"].as_array().unwrap().clone(),
            profile: Some(DisplayProfile::Antigravity),
        }
    }

    fn broca(name: &str) -> Self {
        let folder = "broca-block-order-v1.3";
        let events = recorded(&format!("{folder}/{name}.subscribe.block_order.jsonl"));
        let page: Value = serde_json::from_str(&recorded(&format!(
            "{folder}/{name}.session_read.display_facts.json"
        )))
        .unwrap();
        Self {
            name: name.to_owned(),
            events: events
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect(),
            history: page["messages"].as_array().unwrap().clone(),
            profile: None,
        }
    }

    fn all() -> Vec<Self> {
        vec![
            Self::thalamus("opencode2", DisplayProfile::OpenCode2),
            Self::thalamus("claude-code", DisplayProfile::ClaudeCode),
            Self::thalamus("pi", DisplayProfile::Pi),
            Self::antigravity(),
            Self::broca("anthropic"),
            Self::broca("gemini"),
            Self::broca("openai_chat"),
            Self::broca("openai_responses"),
            Self::broca("openai_responses_no_summary"),
        ]
    }

    /// The stored messages an app's reader finds once the events up to `at`
    /// went out.
    fn stored(&self, at: usize) -> Vec<Message> {
        let finished = |mid: &Value| {
            self.events[..at].iter().any(|event| {
                event["event"]["type"] == "message_finished" && event["event"]["mid"] == *mid
            })
        };
        let entries: Vec<Value> = self
            .history
            .iter()
            .filter(|entry| finished(&entry["mid"]))
            .cloned()
            .collect();
        let rows = match self.profile {
            Some(profile) => display_rows(&entries, false, profile, &[]),
            None => rows(&entries, false),
        };
        let turn_of = |mid: &str| {
            let entry = entries.iter().find(|entry| entry["mid"] == mid)?;
            entry["run"]["run_id"].as_str().map(str::to_owned)
        };
        rows.unwrap()
            .into_iter()
            .map(|row| Message {
                facts: Facts {
                    turn: turn_of(&row.mid),
                    ..Facts::default()
                },
                row,
            })
            .collect()
    }

    /// Reads into `list` what the history held after `at` events.
    fn read(&self, list: &mut ChatList, at: usize) {
        let messages = self.stored(at);
        let last = messages.iter().filter_map(|message| message.row.ordinal);
        let last = last.max().unwrap_or(self.before());
        list.read(1, last, messages, true);
    }

    /// The number of the message before the recorded ones. Some recordings
    /// leave the person's message out.
    fn before(&self) -> u64 {
        self.history[0]["ordinal"].as_u64().unwrap() - 1
    }
}

/// What an app draws: each entry's name, place, version and content.
fn screen(held: &Held) -> Vec<Entry> {
    let runs = held.runs(View::Full);
    assert_eq!(runs.len(), 1, "an app at the chat's end holds one stretch");
    runs[0]
        .entries
        .iter()
        .map(|entry| (*entry).clone())
        .collect()
}

fn opened(list: &ChatList) -> Held {
    let mut held = Held::new();
    let answer = list.opened(View::Full, None, ENTRIES);
    // Over the wire, as an app gets it.
    let answer = serde_json::from_slice(&serde_json::to_vec(&answer).unwrap()).unwrap();
    assert_eq!(held.opened(&answer), Taken::Done);
    held
}

fn play(recording: &Recording, joined: usize) -> (ChatList, Vec<Vec<Entry>>) {
    let mut list = ChatList::new("log".into(), 100);
    list.last(recording.before());
    recording.read(&mut list, joined);
    list.change();
    let mut apps = vec![opened(&list)];
    let mut screens = Vec::new();
    for at in joined..recording.events.len() {
        let next = list.take(&recording.events[at]);
        if matches!(next, Next::Read | Next::Follow) {
            recording.read(&mut list, at + 1);
        }
        if let Some(change) = list.change() {
            let after = apps[0].resume(View::Full).unwrap().1;
            let notice = change.notice(list.log(), View::Full, after);
            for app in &mut apps {
                assert_eq!(app.noticed(&notice), Taken::Done);
            }
        }
        // Only sometimes, as it makes the next change work out everything.
        assert!(at % 3 != 0 || list.is_whole(), "{} {at}", recording.name);
        apps.push(opened(&list));
        let shown = screen(&apps[0]);
        for (index, app) in apps.iter().enumerate() {
            assert_eq!(
                screen(app),
                shown,
                "{}: event {at}, app {index}",
                recording.name
            );
        }
        screens.push(shown);
    }
    (list, screens)
}

/// Whenever an app opens the chat, it sees the same list; what stands on the
/// screen keeps its name and place; and what was live is what is stored.
#[test]
fn every_recording_gives_every_app_the_same_list() {
    for recording in Recording::all() {
        let (_, screens) = play(&recording, 0);
        let last = screens.last().unwrap();
        let mut places: HashMap<&str, &str> = HashMap::new();
        for pair in screens.windows(2) {
            let below = |entry: &&Entry| !entry.place.starts_with('~');
            let lowest = pair[0].iter().rfind(below);
            for new in pair[1].iter().filter(below) {
                let stood = pair[0].iter().any(|entry| entry.id == new.id);
                assert!(
                    stood || lowest.is_none_or(|lowest| new.place > lowest.place),
                    "{}: {} ({:?}) came in above {}",
                    recording.name,
                    new.id,
                    new.kind,
                    lowest.unwrap().id
                );
            }
        }
        for entry in screens
            .iter()
            .flatten()
            .filter(|entry| entry.kind != Kind::Call)
        {
            let (Some(text), Some(end)) = (
                entry.text(),
                last.iter().find(|stands| stands.id == entry.id),
            ) else {
                continue;
            };
            assert!(
                end.text().is_some_and(|end| end.starts_with(text)),
                "{}: {} showed {text:?}",
                recording.name,
                entry.id
            );
        }
        for entry in screens.iter().flatten() {
            let place = places.entry(&entry.id).or_insert(&entry.place);
            assert_eq!(*place, entry.place, "{}: {}", recording.name, entry.id);
            assert!(
                last.iter()
                    .any(|stands| stands.id == entry.id && stands.kind == entry.kind),
                "{}: {} was shown and is gone",
                recording.name,
                entry.id
            );
        }

        // Read from the store alone, the chat is the same but for the name of
        // a message that had another one while it was written.
        let mut fresh = ChatList::new("log".into(), 100);
        recording.read(&mut fresh, recording.events.len());
        fresh.change();
        let look = |entries: &[Entry]| -> Vec<Value> {
            entries
                .iter()
                .filter(|entry| entry.kind != Kind::Chat)
                .map(|entry| {
                    json!([
                        entry.place,
                        entry.turn,
                        entry.kind,
                        entry.state,
                        entry.text()
                    ])
                })
                .collect()
        };
        assert_eq!(
            look(last),
            look(&screen(&opened(&fresh))),
            "{}",
            recording.name
        );
        if std::env::var_os("LOUD").is_some() {
            println!("== {}", recording.name);
            for entry in last {
                println!("{}", serde_json::to_string(entry).unwrap());
            }
        }
    }
}

/// The answers an app gets for each recording, for the apps' own tests: the
/// first one, each notice, and what stands on the screen in the end.
#[test]
fn the_apps_samples_are_what_the_list_says() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-vectors/chat-list-draft-1");
    for recording in Recording::all() {
        let mut list = ChatList::new("log".into(), 100);
        list.last(recording.before());
        list.read(1, recording.before(), Vec::new(), true);
        list.change();
        let first = list.opened(View::Full, None, ENTRIES);
        let mut held = opened(&list);
        let mut notices = Vec::new();
        for (at, event) in recording.events.iter().enumerate() {
            if list.take(event) == Next::Read {
                recording.read(&mut list, at + 1);
            }
            if let Some(change) = list.change() {
                let after = held.resume(View::Full).unwrap().1;
                let notice = change.notice(list.log(), View::Full, after);
                held.noticed(&notice);
                notices.push(notice);
            }
        }
        let sample = json!({"opened": first, "notices": notices, "screen": screen(&held)});
        let text = serde_json::to_string_pretty(&sample).unwrap() + "\n";
        let path = folder.join(format!("{}.json", recording.name.replace('_', "-")));
        if std::env::var_os("OCCIPITAL_BLESS_VECTORS").is_some() {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(&path, text).unwrap();
        } else {
            let kept = std::fs::read_to_string(&path).unwrap();
            assert_eq!(kept, text, "{}", path.display());
        }
    }
}

/// Words too long for one answer come shortened, and the rest on demand.
#[test]
fn very_long_words_come_in_parts() {
    let whole = "wörter ".repeat(40_000);
    let entry = json!({"mid": "m1", "ordinal": 1, "written_at": 1,
        "message": {"role": "assistant", "content": [{"type": "text", "text": whole}]}});
    let row = rows(&[entry], false).unwrap().remove(0);
    let mut list = ChatList::new("log".into(), 1);
    let facts = Facts::default();
    list.read(1, 1, vec![Message { row, facts }], true);
    list.change();
    let held = opened(&list);
    let entry = screen(&held).remove(0);
    assert_eq!(entry.content["length"], whole.len());
    let mut text = entry.text().unwrap().to_owned();
    while text.len() < whole.len() {
        let (more, length) = list.words(&entry.id, text.len()).unwrap();
        assert!(!more.is_empty() && more.len() <= MOST_WORDS && length == whole.len());
        text.push_str(&more);
    }
    assert_eq!(text, whole);
}

/// Two calls run side by side. The first one to end brings a notice, which
/// stands below both; a call that begins later stands below the notice.
#[test]
fn a_notice_that_rode_a_result_stands_behind_what_had_begun() {
    let call = |id: &str, tool: &str| {
        json!({"type": "tool_call", "tool_call_id": id, "tool_name": tool,
            "input": {"text": "Hello."}})
    };
    let time = |id: &str, from: u64, to: Option<u64>| {
        let mut time = json!({"tool_call_id": id, "call_key": id, "started_at": from});
        if let Some(to) = to {
            time["finished_at"] = json!(to);
            time["outcome"] = json!("ok");
            time["output_bytes"] = json!(2);
        }
        time
    };
    let message = |times: Value| {
        let entry = json!({"mid": "m1", "ordinal": 1, "written_at": 1, "reply_method": "say",
            "tool_times": times,
            "message": {"role": "assistant",
                "content": [call("a", "bash"), call("b", "say"), call("c", "bash")]}});
        let row = rows(&[entry], false).unwrap().remove(0);
        let mut row = row;
        crate::say::resolve(&mut row.display);
        vec![Message {
            row,
            facts: Facts::default(),
        }]
    };
    let notice = |send: &str| {
        let mut facts = Map::new();
        let notice = json!({"sender": "aft", "sendId": send, "text": "Done.",
            "deliveredAs": "tool_result"});
        facts.insert("notices".into(), json!([notice]));
        facts
    };
    let ids = |held: &Held| -> Vec<String> {
        let shown = screen(held).into_iter();
        shown
            .map(|entry| entry.id)
            .filter(|id| id != "chat")
            .collect()
    };
    let mut list = ChatList::new("log".into(), 1);
    // Known before the call's end is: not shown yet.
    list.call("a".into(), notice("n1"));
    list.read(
        1,
        1,
        message(json!([time("a", 10, None), time("b", 11, None)])),
        true,
    );
    list.change();
    let before = ids(&opened(&list));
    assert!(
        before.iter().all(|id| !id.starts_with("rode/")),
        "{before:?}"
    );

    let ended = json!([
        time("a", 10, Some(20)),
        time("b", 11, Some(40)),
        time("c", 30, Some(50))
    ]);
    list.call("c".into(), notice("n2"));
    list.read(1, 1, message(ended), true);
    list.change();
    let [a, b, c] = [&before[0], &before[1], &before[2]].map(String::as_str);
    let after = opened(&list);
    let expected = [a, b, "rode/aft/n1", c, "rode/aft/n2"];
    assert_eq!(ids(&after), expected);
    let shown = screen(&after);
    assert_eq!(shown[0].content["rode"], 1);
    assert!(shown[0].content.get("notices").is_none());
    assert_eq!(shown[2].kind, Kind::Arrival);
    assert_eq!(shown[2].content["rode"], a);
    assert_eq!(shown[2].content["notice"]["sender"], "aft");
}

/// A Pi step keeps the name it had while it was written, also in a list that
/// never saw it live: the runner keeps that name with the message.
#[test]
fn a_stored_step_keeps_its_first_name() {
    let mut recording = Recording::thalamus("pi", DisplayProfile::Pi);
    let (_, screens) = play(&recording, 0);
    let names = |entries: &[Entry]| -> Vec<String> {
        let shown = entries.iter().filter(|entry| entry.kind != Kind::Chat);
        shown.map(|entry| entry.id.clone()).collect()
    };
    let live = names(screens.last().unwrap());
    let mut first: HashMap<String, String> = HashMap::new();
    for event in &recording.events {
        let event = &event["event"];
        if let (Some(mid), Some(live)) = (event["mid"].as_str(), event["live_id"].as_str()) {
            first.insert(mid.to_owned(), live.to_owned());
        }
    }
    assert!(!first.is_empty());
    for entry in &mut recording.history {
        if let Some(live) = first.get(entry["mid"].as_str().unwrap()) {
            entry["live_id"] = json!(live);
        }
    }
    let mut fresh = ChatList::new("log".into(), 100);
    recording.read(&mut fresh, recording.events.len());
    fresh.change();
    assert_eq!(names(&screen(&opened(&fresh))), live);
}

/// `tests/data/thalamus-joined-sends-v1`, copied unchanged from Third-Party
/// Harnesses' recording: Claude Code stored two sends in one message, framed
/// inside a running turn and joined after it, and a Pi reply keeps the name it
/// streamed under.
#[test]
fn recorded_sends_in_one_message_are_entries_of_their_own() {
    let listed = |entries: &[Value], profile| -> Vec<(String, Kind, String)> {
        let mut list = ChatList::new("log".into(), 1);
        let (first, last) = (entries[0]["ordinal"].as_u64(), entries.last().unwrap());
        let messages = display_rows(entries, false, profile, &[]).unwrap();
        let messages = messages.into_iter().map(|row| Message {
            row,
            facts: Facts::default(),
        });
        let last = last["ordinal"].as_u64().unwrap();
        list.read(first.unwrap(), last, messages.collect(), true);
        list.change();
        let entries = screen(&opened(&list)).into_iter();
        entries
            .filter(|entry| entry.kind != Kind::Chat)
            .map(|entry| {
                let text = entry.text().unwrap_or_default().to_owned();
                (entry.id, entry.kind, text)
            })
            .collect()
    };
    let page = |name: &str| -> Vec<Value> {
        let file = recorded(&format!("thalamus-joined-sends-v1/{name}.json"));
        let page: Value = serde_json::from_str(&file).unwrap();
        page["messages"].as_array().unwrap().clone()
    };
    let words = |listed: &[(String, Kind, String)]| -> Vec<(Kind, String)> {
        let own = listed.iter().cloned();
        own.map(|(_, kind, text)| (kind, text)).collect()
    };
    let framed = listed(
        &page("claude-code-framed-session-read"),
        DisplayProfile::ClaudeCode,
    );
    assert_eq!(
        words(&framed),
        [
            (Kind::Person, "MID_TURN_FIRST".to_owned()),
            (Kind::Person, "MID_TURN_SECOND".to_owned()),
        ]
    );
    let joined = listed(
        &page("claude-code-joined-session-read"),
        DisplayProfile::ClaudeCode,
    );
    assert_eq!(
        words(&joined)[2..4],
        [
            (Kind::Person, "steer one".to_owned()),
            (Kind::Person, "steer two".to_owned()),
        ]
    );
    let names: HashSet<&String> = framed.iter().chain(&joined).map(|(id, ..)| id).collect();
    assert_eq!(names.len(), framed.len() + joined.len());

    let pi: Value =
        serde_json::from_str(&recorded("thalamus-joined-sends-v1/pi-live-name.json")).unwrap();
    let live = pi["message_started"]["event"]["live_id"].as_str().unwrap();
    let named = listed(&[pi["session_read_message"].clone()], DisplayProfile::Pi);
    assert_eq!(
        named,
        [(format!("{live}#0"), Kind::Passage, "PROBE_DONE".to_owned())]
    );
}

/// A step that only closed its turn is an entry nobody draws, with its times;
/// one without anything is an empty reply. Instructions come shortened, and
/// the rest on demand.
#[test]
fn what_no_chat_draws_is_still_told() {
    let row = |ordinal: u64, display: Value| Message {
        row: Row {
            mid: format!("m{ordinal}"),
            ordinal: Some(ordinal),
            written_at: None,
            display,
        },
        facts: Facts::default(),
    };
    let long = "Do this. ".repeat(1_000);
    let closing = json!({"type": "text", "text": "", "partIndex": 0, "partKey": "0",
        "closingRemoved": true});
    let messages = vec![
        row(1, json!({"role": "system", "text": long, "parts": []})),
        row(
            2,
            json!({"role": "assistant", "text": "", "completedAtMs": 9, "parts": [closing]}),
        ),
        row(3, json!({"role": "assistant", "text": "", "parts": []})),
    ];
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 3, messages, true);
    list.change();
    let screen = screen(&opened(&list));
    let kinds: Vec<Kind> = screen.iter().map(|entry| entry.kind).collect();
    assert_eq!(kinds, [Kind::Instructions, Kind::Closing, Kind::Empty]);
    assert_eq!(screen[1].content["step"]["completedAtMs"], 9);
    let short = screen[0].text().unwrap();
    assert!(short.len() < 4_096 && long.starts_with(short));
    assert_eq!(screen[0].content["length"], long.len());
    let (rest, _) = list.words("m1", short.len()).unwrap();
    assert_eq!(format!("{short}{rest}"), long);
}
