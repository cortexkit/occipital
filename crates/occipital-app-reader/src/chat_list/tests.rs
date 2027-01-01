//! The runners' own recordings, played event by event into a list and from it
//! into apps that open at every moment.

use std::path::PathBuf;

use occipital_chat_list::{Held, Taken};
use serde_json::json;

use super::live::Next;
use super::*;
use crate::broca_entries::{closed_rows, display_rows, rows, DisplayProfile};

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
    /// A message was stored while the feed was being opened again, so no event
    /// tells of it, and it's read with the next one.
    has_untold: bool,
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
            has_untold: false,
        }
    }

    fn antigravity() -> Self {
        let folder = "thalamus-antigravity-thinking-v1";
        Self::of_antigravity("antigravity", folder, "session-subscribe-two-turns")
    }

    /// Antigravity's feed with the order of its blocks: the thinking has one,
    /// though the stored message doesn't hold it.
    fn antigravity_in_order() -> Self {
        let folder = "thalamus-antigravity-ordered-feed-v1";
        Self::of_antigravity("antigravity in order", folder, "ordered-subscribe")
    }

    fn of_antigravity(name: &str, folder: &str, feed: &str) -> Self {
        let read = |name: &str| -> Value {
            serde_json::from_str(&recorded(&format!("{folder}/{name}.reply.json"))).unwrap()
        };
        let page = read("session-read-facts");
        let page = page.get("result").unwrap_or(&page);
        Self {
            name: name.into(),
            events: serde_json::from_value(read(feed)).unwrap(),
            history: page["messages"].as_array().unwrap().clone(),
            profile: Some(DisplayProfile::Antigravity),
            has_untold: false,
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
            has_untold: false,
        }
    }

    /// Calls on Claude Code: finished, failed, denied, never run because of the
    /// step limit, and stopped by the person.
    fn call_endings() -> Self {
        let read = |name: &str| -> Value {
            let file = format!("runner-pages-claude-code-v1/02-tool-outcomes/{name}.json");
            serde_json::from_str(&recorded(&file)).unwrap()
        };
        let page = read("session-read-media-refs");
        let page = page.get("result").unwrap_or(&page);
        let mut history = page["messages"].as_array().unwrap().clone();
        // Recorded before the runner named the words that Claude Code itself
        // puts into the message after a stop.
        for entry in &mut history {
            match entry["ordinal"].as_u64() {
                Some(14) => {
                    entry["host_parts"] = json!([{"part": "1", "host_code": "interrupted"}])
                }
                Some(16) => entry["host_parts"] = json!([{"part": "1"}]),
                _ => {}
            }
        }
        Self {
            name: "claude-code".into(),
            events: read("subscribe-frames")["subscriptions"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|watch| watch["frames"].as_array().unwrap().clone())
                .collect(),
            history,
            profile: Some(DisplayProfile::ClaudeCode),
            has_untold: true,
        }
    }

    /// Model Runner's recording of a step whose parts arrive in another order
    /// than its kinds suggest, or of a call that runs on after its step.
    fn broca_reads(folder: &str, events: &str, read: &str) -> Self {
        let events = recorded(&format!("{folder}/{events}"));
        let page: Value = serde_json::from_str(&recorded(&format!("{folder}/{read}"))).unwrap();
        Self {
            name: format!("{folder}/{read}"),
            events: events
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect(),
            history: page["result"]["messages"].as_array().unwrap().clone(),
            profile: None,
            has_untold: false,
        }
    }

    /// Recordings that the apps' samples don't hold. In `call-before-text`,
    /// left out here, the runner announces the step's blocks anew in another
    /// order, so its first name stands for the text and no longer for the call.
    fn others() -> Vec<Self> {
        let arrivals = [
            "call-only",
            "final-text-first",
            "reasoning-first",
            "text-first",
        ];
        let arrival = |case: &str| {
            Self::broca_reads(
                "broca-chat-arrival-order-v1.1",
                &format!("{case}.subscribe.jsonl"),
                &format!("{case}.session-read.json"),
            )
        };
        let mut others: Vec<Self> = arrivals.into_iter().map(arrival).collect();
        others.push(Self::broca_reads(
            "broca-running-pinned-call-v1",
            "session.subscribe.frames.jsonl",
            "session.read.completed.reply.json",
        ));
        // Its person allowed two modules to change their messages.
        others.push(Self::broca_reads(
            "broca-changed-by-v1",
            "session.subscribe.frames.jsonl",
            "session.read.reply.json",
        ));
        others
    }

    /// The model copied message numbers into its first reply, and its second one
    /// is nothing else (`tests/data/broca-numbered-reply-v1`, copied unchanged
    /// from Model Runner).
    ///
    /// The third reply is left out: it answers a message that the runner tells of
    /// only after that reply, though it stands above it.
    fn numbered_replies() -> Self {
        let mut recording = Self::broca_reads(
            "broca-numbered-reply-v1",
            "ordered.session.subscribe.frames.jsonl",
            "session.read.turn-ended.reply.json",
        );
        let third = json!("g0000000000000001.23");
        let mut events = recording.events.iter();
        let ends = events.position(|event| event["event"]["mid"] == third);
        recording.events.truncate(ends.unwrap());
        recording.history.truncate(4);
        recording
    }

    /// The person writes while a command runs, and the next step takes the
    /// message in (`tests/data/broca-joined-message-v1`, copied unchanged from
    /// Model Runner). The runner tells of the message before the first word of
    /// the reply to it.
    fn joined_message() -> Self {
        Self::broca_reads(
            "broca-joined-message-v1",
            "ordered.session.subscribe.frames.jsonl",
            "session.read.turn-ended.reply.json",
        )
    }

    /// A turn with three calls at once: one ended, and the person stopped the
    /// other two.
    fn stopped_calls() -> Self {
        Self {
            name: "model-runner".into(),
            ..Self::broca_reads(
                "broca-call-outcomes-v1.1/stopped",
                "session.subscribe.frames.jsonl",
                "session.read.2-turn-stopped.reply.json",
            )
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
        let last = self
            .history
            .iter()
            .rposition(|entry| finished(&entry["mid"]));
        let told = self.history.iter().enumerate().filter(|(index, entry)| {
            finished(&entry["mid"]) || self.has_untold && last.is_some_and(|last| *index < last)
        });
        let entries: Vec<Value> = told.map(|(_, entry)| entry.clone()).collect();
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

    /// The number of the message before the first one the events tell of. Some
    /// recordings begin after the person's message.
    fn before(&self) -> u64 {
        let told = |entry: &&Value| {
            self.events
                .iter()
                .any(|event| event["event"]["mid"] == entry["mid"])
        };
        let first = self.history.iter().find(told).unwrap();
        first["ordinal"].as_u64().unwrap() - 1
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
        assert_eq!(list.unsteady(), [], "{} {at}", recording.name);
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
    let all = Recording::all().into_iter().chain(Recording::others());
    let more = [
        Recording::antigravity_in_order(),
        Recording::numbered_replies(),
        Recording::joined_message(),
    ];
    for recording in all.chain(more) {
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

/// Third-Party Harnesses' recordings of an answer that the person stopped
/// halfway (`thalamus-stopped-reply-v2`): its words are never stored. They stay
/// readable, and only until the chat goes on. In Claude Code's second one, the
/// agent was writing them inside a call of the tool it talks through.
#[test]
fn a_stopped_answers_words_stay_until_the_chat_goes_on() {
    for (name, profile, words) in [
        ("opencode2", DisplayProfile::OpenCode2, "Half of an answer"),
        ("pi", DisplayProfile::Pi, "Half of an answer"),
        (
            "antigravity",
            DisplayProfile::Antigravity,
            "Held partial response.",
        ),
        (
            "claude-code-text",
            DisplayProfile::ClaudeCode,
            "The unfinished words.",
        ),
        (
            "claude-code-say",
            DisplayProfile::ClaudeCode,
            "The unfinished words",
        ),
    ] {
        let read = |file: &str| -> Value {
            let folder = "thalamus-stopped-reply-v2";
            serde_json::from_str(&recorded(&format!("{folder}/{name}-{file}.json"))).unwrap()
        };
        // All but Claude Code's leave out whether a frame was a display or a
        // control event.
        let envelope = |event: &Value| {
            if event
                .get("kind")
                .is_some_and(|_| name.starts_with("claude"))
            {
                return event.clone();
            }
            let kind = event["type"].as_str().unwrap();
            let is_words = kind.ends_with("_delta") || kind == "display_reset";
            json!({"kind": if is_words { "display" } else { "control" }, "event": event})
        };
        let page = read("read");
        let page = page.get("result").unwrap_or(&page);
        let live = match profile {
            DisplayProfile::ClaudeCode => read("live-frames"),
            _ => read("live-events"),
        };
        let recording = Recording {
            name: name.into(),
            events: live.as_array().unwrap().iter().map(envelope).collect(),
            history: page["messages"].as_array().unwrap().clone(),
            profile: Some(profile),
            has_untold: false,
        };
        let first = |event: &Value| event["event"]["type"] == "message_finished";
        let first = &recording.events.iter().find(|event| first(event)).unwrap()["event"]["mid"];
        let before = recording
            .history
            .iter()
            .find(|entry| entry["mid"] == *first);
        let before = before.unwrap()["ordinal"].as_u64().unwrap() - 1;

        let mut list = ChatList::new("log".into(), 100);
        list.last(before);
        list.live_mut().shows_stopped = true;
        list.live_mut().message_tool = Some("say".into());
        list.read(1, before, Vec::new(), true);
        list.change();
        let mut stopped = false;
        for (at, event) in recording.events.iter().enumerate() {
            if list.take(event) == Next::Read {
                let messages = recording.stored(at + 1);
                let last = messages
                    .iter()
                    .filter_map(|message| message.row.ordinal)
                    .max();
                list.read(1, last.unwrap_or(before), messages, true);
            }
            list.change();
            let event = &event["event"];
            if event["reason"] == "cancelled" {
                stopped = true;
            } else if event["type"] == "run_started" || event["type"] == "message_finished" {
                stopped = false;
            }
            let shown = screen(&opened(&list));
            let half = shown
                .iter()
                .find(|entry| entry.state == State::Stopped && entry.kind != Kind::Thinking);
            let half = half.and_then(|entry| entry.text());
            assert_eq!(half, stopped.then_some(words), "{name}: event {at}");
        }
    }
}

/// The answers an app gets for each recording, for the apps' own tests: the
/// first one, each notice, and what stands on the screen in the end.
#[test]
fn the_apps_samples_are_what_the_list_says() {
    for recording in Recording::all() {
        sample("chat-list-played-draft-7", &recording);
    }
    let states = |recording: &Recording| -> Vec<State> {
        let screen = sample("chat-list-stopped-call-v3", recording).into_iter();
        let stopped = json!("cancelled");
        let stopped = screen.filter(|entry| entry.content.get("unanswered") == Some(&stopped));
        stopped.map(|entry| entry.state).collect()
    };
    assert_eq!(states(&Recording::call_endings()), [State::Unanswered]);
    assert_eq!(states(&Recording::stopped_calls()), [State::Unanswered; 2]);
}

/// Plays the recording for an app that has the chat open, compares its file in
/// `set`, and returns its last screen.
fn sample(set: &str, recording: &Recording) -> Vec<Entry> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("test-vectors")
        .join(set);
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
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    if kept != text && std::env::var_os("OCCIPITAL_BLESS_VECTORS").is_some() {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, text).unwrap();
    } else {
        assert_eq!(kept, text, "{}", path.display());
    }
    screen(&held)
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
        crate::say::resolve(&mut row.display, false);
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
    list.read(1, 1, message(ended.clone()), true);
    list.change();
    let [a, b, c] = [&before[0], &before[1], &before[2]].map(String::as_str);
    let after = opened(&list);
    // The third call was on the screen before it began, so the notice of the
    // first one, which ended before that, comes in below it.
    let first = stored::rider_id(a, "aft", "n1");
    let second = stored::rider_id(c, "aft", "n2");
    let expected = [a, b, c, &first, &second];
    assert_eq!(ids(&after), expected);
    // A list that begins now goes by the times alone.
    let mut fresh = ChatList::new("log".into(), 1);
    for (key, send) in [("a", "n1"), ("c", "n2")] {
        fresh.call(key.into(), notice(send));
    }
    fresh.read(1, 1, message(ended), true);
    fresh.change();
    let expected = [a, b, &first, c, &second];
    assert_eq!(ids(&opened(&fresh)), expected);
    let shown = screen(&after);
    assert_eq!(shown[0].content["rode"], 1);
    assert!(shown[0].content.get("notices").is_none());
    assert_eq!(shown[3].kind, Kind::Arrival);
    assert_eq!(shown[3].content["rode"], a);
    // A harness switch can restart a sender's counter. Both calls must
    // keep their own notice even after a fresh read of the combined chat.
    fresh.call("c".into(), notice("n1"));
    fresh.change();
    let combined = screen(&opened(&fresh));
    let riders: Vec<_> = combined
        .iter()
        .filter(|e| e.kind == Kind::Arrival)
        .collect();
    assert_eq!(riders.len(), 2);
    assert_ne!(riders[0].id, riders[1].id);
    assert_eq!(riders[0].content["rode"], a);
    assert_eq!(riders[1].content["rode"], c);
    assert_eq!(shown[3].content["notice"]["sender"], "aft");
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
            results: Vec::new(),
            run: None,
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

fn passage(ordinal: u64, mid: &str, text: &str) -> Message {
    let entry = json!({"mid": mid, "ordinal": ordinal, "written_at": 1,
        "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}});
    Message {
        row: rows(&[entry], false).unwrap().remove(0),
        facts: Facts::default(),
    }
}

/// An agent without `say` speaks in all its plain text, stored and live. A reply
/// that names its method goes by that, and a turn from when the agent had `say`
/// keeps its notes.
#[test]
fn every_text_of_an_agent_without_say_is_for_the_person() {
    let speaks = |no_say: bool, method: Option<&str>, said: Option<bool>| {
        let mut message = passage(1, "m1", "I look at the config first.");
        message.facts.speaks_in_text = no_say;
        if let Some(method) = method {
            message.row.display["replyMethod"] = json!(method);
        }
        if let Some(said) = said {
            message.row.display[crate::turns::SAID] = json!(said);
        }
        let entry = super::stored::entries(&message.row, &message.facts).remove(0);
        assert_eq!(entry.simple, entry.content.contains_key("final"));
        entry.simple
    };
    for (no_say, method, said, expected) in [
        (true, None, None, true),
        (true, None, Some(false), true),
        (true, None, Some(true), false),
        (true, Some("say"), None, false),
        (false, None, None, false),
        (false, Some("text"), None, true),
    ] {
        assert_eq!(
            speaks(no_say, method, said),
            expected,
            "{no_say} {method:?} {said:?}"
        );
    }

    for (no_say, method, expected) in [
        (true, None, true),
        (true, Some("say"), false),
        (false, None, false),
    ] {
        let mut live = Live::default();
        live.speaks_in_text = no_say;
        let mut began = json!({"type": "run_started", "run_id": "r1"});
        if let Some(method) = method {
            began["reply_method"] = json!(method);
        }
        live.take(&json!({"kind": "control", "event": began}), 0);
        let words = json!({"type": "text_delta", "mid": "m1", "part": "0", "delta": "First."});
        live.take(&display(words), 0);
        let entry = live.entries().remove(0);
        assert_eq!(entry.simple, expected, "live: {no_say} {method:?}");
    }
}

/// A run says under which word its replies end, and a plan that changes in the
/// middle of it changes that for the words after it.
#[test]
fn live_words_end_by_the_word_of_their_run() {
    let mut live = Live::default();
    live.closing_word = Some("sent".into());
    let control = |event: Value| json!({"kind": "control", "event": event});
    let shown = |live: &mut Live, mid: &str| {
        let words = json!({"type": "text_delta", "mid": mid, "part": "0", "delta": "sent"});
        live.take(&display(words), 0);
        let entries = live.entries();
        let mut own = entries
            .iter()
            .filter(|entry| entry.message.as_deref() == Some(mid));
        own.next()
            .and_then(Entry::text)
            .unwrap_or_default()
            .to_owned()
    };
    live.take(
        &control(json!({"type": "run_started", "run_id": "r1", "turn_end_word": null})),
        0,
    );
    assert_eq!(shown(&mut live, "m1"), "sent");
    live.take(
        &control(json!({"type": "turn_end_word_changed", "turn_end_word": "sent"})),
        0,
    );
    assert_eq!(shown(&mut live, "m2"), "");
}

/// The runner says that it stored the newest message, and that was read, so the
/// next step shows from its first word on.
fn hears_of_the_newest(list: &mut ChatList) {
    list.take(&json!({"kind": "control", "event": {"type": "message_finished", "mid": "m1"}}));
    let newest = list.newest();
    list.live_mut().caught_up(newest);
}

fn display(event: Value) -> Value {
    json!({"kind": "display", "event": event})
}

/// What breaks the list's promise is noted once, for the log: a message that
/// comes in above another, and words that are stored under another name.
#[test]
fn what_does_not_stay_is_noted() {
    let noted = |list: &mut ChatList| -> Vec<(&str, String)> {
        list.change();
        let noted = list.unsteady().into_iter();
        noted.map(|entry| (entry.what, entry.id)).collect()
    };
    let mut list = ChatList::new("log".into(), 1);
    list.read(2, 2, vec![passage(2, "m2", "Second.")], true);
    assert_eq!(noted(&mut list), []);
    list.rewrite(1, 2, &HashSet::from([1]), vec![passage(1, "m1", "First.")]);
    let above = ("came in above another", "m1#k0".to_owned());
    assert_eq!(noted(&mut list), [above]);
    assert_eq!(noted(&mut list), []);

    hears_of_the_newest(&mut list);
    let words = json!({"type": "text_delta", "mid": "m3", "part": "0", "delta": "Third."});
    list.take(&display(words));
    assert_eq!(noted(&mut list), []);
    list.live_mut().forget();
    list.replayed();
    list.read(1, 3, vec![passage(3, "m9", "Third.")], true);
    let renamed = ("came back under another name", "m3#k0".to_owned());
    assert_eq!(noted(&mut list), [renamed]);
}

#[test]
fn saved_empty_thinking_does_not_move_a_call_but_late_words_do() {
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 1, vec![passage(1, "m1", "Earlier.")], true);
    hears_of_the_newest(&mut list);
    list.change();
    for event in [
        json!({"type":"block_started","mid":"m2","order":0,"part":"0","kind":"reasoning"}),
        json!({"type":"block_started","mid":"m2","order":1,"part":"1","kind":"tool_call","tool_call_id":"a","tool_name":"read"}),
        json!({"type":"tool_input_delta","mid":"m2","order":1,"part":"1","tool_call_id":"a","tool_name":"read","delta":"{}"}),
    ] {
        list.take(&display(event));
        list.change();
    }
    assert!(list.name(print("m2#1")).is_some());
    assert!(!list.name(print("m2#0")).is_some());
    assert!(list.unsteady().is_empty());
    let mut message = passage(2, "m2", "");
    message.row.display["parts"] = json!([{"type":"reasoning","text":"","order":0,"partKey":"0"},{"type":"tool","tool":"read","callId":"a","order":1,"partKey":"1"}]);
    list.read(2, 2, vec![message.clone()], true);
    list.change();
    assert!(list.name(print("m2#1")).is_some());
    assert!(list.name(print("m2#0")).is_some());
    assert!(list.unsteady().is_empty());
    message.row.display["parts"][0]["text"] = json!("Late words");
    list.rewrite(2, 2, &HashSet::from([2]), vec![message]);
    list.change();
    assert_eq!(
        list.unsteady()
            .iter()
            .map(|u| (&*u.id, u.what))
            .collect::<Vec<_>>(),
        [("m2#0", "came in above another")]
    );
}

/// Events that were on their way while their message was read already say
/// nothing new, and take nothing away.
#[test]
fn events_that_come_after_their_message_was_read() {
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 1, vec![passage(1, "m1", "All of it.")], true);
    list.change();
    let mut held = opened(&list);
    let before = screen(&held);
    for event in [
        json!({"type": "block_started", "mid": "m1", "order": 0, "kind": "text"}),
        json!({"type": "text_delta", "mid": "m1", "order": 0, "part": "0", "delta": "All "}),
        json!({"type": "tool_input_delta", "mid": "m1", "order": 1, "tool_call_id": "a",
            "tool_name": "say", "delta": "{"}),
        json!({"type": "block_started", "mid": "m1", "order": 2, "kind": "text"}),
    ] {
        assert_eq!(list.take(&display(event)), Next::Nothing);
        if let Some(change) = list.change() {
            let after = held.resume(View::Full).unwrap().1;
            held.noticed(&change.notice("log", View::Full, after));
        }
        assert_eq!(screen(&held), before);
    }
}

/// What a runner says of a send names no event, whether the member is missing or
/// `null`. The words being written stay.
#[test]
fn a_frame_that_names_no_event_takes_nothing_away() {
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 1, vec![passage(1, "m1", "Here.")], true);
    let words = json!({"type": "text_delta", "mid": "m2", "part": "0", "delta": "And "});
    list.take(&display(words));
    list.change();
    let before = screen(&opened(&list));
    let mut frame = json!({"kind": "control", "runner_event": "send_accepted"});
    assert_eq!(list.take(&frame), Next::Nothing);
    frame["event"] = Value::Null;
    assert_eq!(list.take(&frame), Next::Nothing);
    list.change();
    assert_eq!(screen(&opened(&list)), before);
}

/// A notice that rode a result becomes known only after a later call of the
/// step is on the screen. It comes in below that call.
#[test]
fn a_notice_known_late_pushes_nothing_down() {
    let time = |id: &str, from: u64, to: Option<u64>| {
        let mut time = json!({"tool_call_id": id, "call_key": id, "started_at": from});
        if let Some(to) = to {
            time["finished_at"] = json!(to);
            time["outcome"] = json!("ok");
        }
        time
    };
    let call = |id: &str| {
        json!({"type": "tool_call", "tool_call_id": id, "tool_name": "bash",
            "input": {"command": "ls"}})
    };
    let entry = json!({"mid": "m1", "ordinal": 1, "written_at": 1,
        "tool_times": [time("a", 1, Some(10)), time("b", 20, None)],
        "message": {"role": "assistant", "content": [call("a"), call("b")]}});
    let message = Message {
        row: rows(&[entry], false).unwrap().remove(0),
        facts: Facts::default(),
    };
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 1, vec![message], true);
    list.change();
    let shown = |list: &ChatList| -> Vec<String> {
        let entries = screen(&opened(list)).into_iter().map(|entry| entry.id);
        entries.filter(|id| id != "chat").collect()
    };
    let before = shown(&list);
    for (count, send) in ["n1", "n2"].into_iter().enumerate() {
        let notices: Vec<Value> = ["n1", "n2"][..=count]
            .iter()
            .map(|send| {
                json!({"sender": "aft", "sendId": send, "text": "Done.",
                "deliveredAs": "tool_result"})
            })
            .collect();
        let mut facts = Map::new();
        facts.insert("notices".into(), json!(notices));
        list.call("a".into(), facts);
        list.change();
        let after = shown(&list);
        assert_eq!(after[..2], before, "{after:?}");
        assert_eq!(
            after.last().unwrap(),
            &stored::rider_id(&before[0], "aft", send)
        );
    }
    assert!(list.is_whole());
}

/// The computer's clock was set back, so an app names a higher number than
/// this list has. It gets the newest entries, not only what is new: what went
/// meanwhile isn't known.
#[test]
fn a_number_from_a_clock_that_was_set_back() {
    let mut list = ChatList::new("log".into(), 10);
    list.read(1, 1, vec![passage(1, "m1", "Here.")], true);
    list.change();
    list.raise(1_000);
    list.change();
    let first = list.opened(View::Full, Some(("log", 1_000)), 30);
    assert_eq!(first.after, None);
    assert!(first.as_of > 1_000);
    let next = list.opened(View::Full, Some(("log", first.as_of)), 30);
    assert_eq!(next.after, Some(first.as_of));
}

/// A message that waited is delivered. It stays until its row was read, and
/// one that was refused goes at once.
#[test]
fn a_delivered_message_stays_until_it_is_stored() {
    let sent = |id: &str, state: State| {
        let mut entry = Entry::new(id, Kind::Person);
        entry.place = "~000000000000001".into();
        entry.state = state;
        entry
    };
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 1, vec![passage(1, "m1", "Here.")], true);
    list.waiting(vec![
        sent("c-1", State::Waiting),
        sent("c-2", State::Refused),
    ]);
    list.change();
    let ids = |list: &ChatList| -> Vec<String> {
        let entries = screen(&opened(list)).into_iter().map(|entry| entry.id);
        entries.filter(|id| id != "chat").collect()
    };
    assert!(list.waiting(Vec::new()), "a read is needed");
    list.change();
    assert_eq!(ids(&list), ["m1#k0", "c-1"]);
    let delivered = list.delivered();
    assert!(!list.waiting(Vec::new()));
    list.read(2, 2, vec![passage(2, "m2", "Read.")], false);
    list.arrived(&delivered);
    list.change();
    assert_eq!(ids(&list), ["m1#k0", "m2#k0"]);
}

/// A host stored two messages of the person in one, and the runner never says
/// what became of them. Neither waits any more.
#[test]
fn messages_stored_in_one_wait_no_more() {
    let sent = |id: &str| {
        let mut entry = Entry::new(id, Kind::Person);
        entry.place = "~000000000000001".into();
        entry.state = State::Unknown;
        entry
    };
    let mut together = passage(1, "m1", "");
    let two = json!([{"clientMessageId": "c-1"}, {"clientMessageId": "c-2"}]);
    for name in [crate::broca_entries::JOINED, "hostFrames"] {
        together.row.display = json!({"role": "user", "clientMessageId": "c-1", name: two});
        let mut list = ChatList::new("log".into(), 1);
        list.read(1, 1, vec![together.clone()], true);
        list.waiting(vec![sent("c-1"), sent("c-2"), sent("c-3")]);
        let mut stored = list.stored_waiting();
        stored.sort();
        assert_eq!(stored, ["c-1", "c-2"], "{name}");
    }
}

/// The first words of an answer can come before the runner says that it stored
/// the message they answer, and the host may have put a line of its own before
/// it. The answer shows once the history was read, below its message, and never
/// changes its place. So it is whether the turn is known from its start, from
/// the runner's head because the list was made while it ran, or not yet.
#[test]
fn an_answer_comes_in_below_its_question() {
    let sent = |id: &str, at: u64| {
        let mut entry = Entry::new(id, Kind::Person);
        entry.place = format!("~{at:015}");
        entry.state = State::Waiting;
        entry
    };
    let entry = json!({"mid": "m12", "ordinal": 12, "written_at": 1, "client_message_id": "c-1",
        "message": {"role": "user", "content": [{"type": "text", "text": "Which one?"}]}});
    let asked = Message {
        row: rows(&[entry], false).unwrap().remove(0),
        facts: Facts::default(),
    };
    let filler = passage(11, "m11", "No response requested.");
    let delta = |words: &str| {
        display(json!({"type": "text_delta", "mid": "m13", "part": "0", "delta": words}))
    };
    let control = |event: Value| json!({"kind": "control", "event": event});
    let started = control(json!({"type": "run_started", "run_id": "r1"}));
    let shown = |list: &mut ChatList| -> Vec<String> {
        list.change();
        // The host's own line does come in above the message that waited.
        let noted = list.unsteady();
        assert!(noted.iter().all(|entry| entry.id == "m11#k0"), "{noted:?}");
        let entries = screen(&opened(list)).into_iter().map(|entry| entry.id);
        entries.filter(|id| id != "chat").collect()
    };
    for turn in ["started", "joined", "unknown"] {
        for waits in ["queued", "delivered", "of a module"] {
            let mut list = ChatList::new("log".into(), 1);
            if turn == "joined" {
                list.live_mut().forget();
                list.live_mut().join(Some("r1".into()), None, None);
            }
            list.read(10, 10, vec![passage(10, "m10", "Before.")], true);
            let before: &[&str] = match waits {
                "of a module" => &["m10#k0"],
                _ => {
                    list.waiting(vec![sent("c-1", 5), sent("c-2", 6)]);
                    &["m10#k0", "c-1", "c-2"]
                }
            };
            assert_eq!(shown(&mut list), before);
            if waits == "delivered" {
                assert!(list.waiting(vec![sent("c-2", 6)]));
            }
            if turn == "started" {
                list.take(&started);
            }

            assert_eq!(list.take(&delta("The")), Next::Read, "{turn}, {waits}");
            assert_eq!(shown(&mut list), before, "{turn}, {waits}");
            list.take(&delta(" second"));
            assert_eq!(shown(&mut list), before, "{turn}, {waits}");
            list.read(11, 12, vec![filler.clone(), asked.clone()], false);
            let after: &[&str] = match waits {
                "of a module" => &["m10#k0", "m11#k0", "c-1", "m13#k0"],
                _ => &["m10#k0", "m11#k0", "c-1", "m13#k0", "c-2"],
            };
            assert_eq!(shown(&mut list), after, "{turn}, {waits}");

            // The runner's word of the message comes late, and the answer goes on.
            list.take(&started);
            let ended = json!({"type": "message_finished", "mid": "m12"});
            assert_eq!(list.take(&control(ended)), Next::Read);
            list.read(12, 12, vec![asked.clone()], false);
            assert_eq!(list.take(&delta(" one.")), Next::Words);
            assert_eq!(shown(&mut list), after, "{turn}, {waits}");
            let answer = passage(13, "m13", "The second one.");
            list.read(13, 13, vec![answer], false);
            assert_eq!(shown(&mut list), after, "{turn}, {waits}");
            assert!(list.is_whole());
        }
    }
}

/// Where the runner's word of the message comes first, as it should, the answer
/// shows from its first word on, without another read.
#[test]
fn an_answer_whose_question_was_read_shows_at_once() {
    let control = |event: Value| json!({"kind": "control", "event": event});
    let mut list = ChatList::new("log".into(), 1);
    list.read(10, 10, vec![passage(10, "m10", "Before.")], true);
    let ended = json!({"type": "message_finished", "mid": "m11"});
    assert_eq!(list.take(&control(ended)), Next::Read);
    list.read(11, 11, vec![passage(11, "m11", "A notice.")], false);
    list.take(&control(json!({"type": "run_started", "run_id": "r1"})));
    let words = json!({"type": "text_delta", "mid": "m12", "part": "0", "delta": "Seen."});
    assert_eq!(list.take(&display(words)), Next::Words);
    list.change();
    let entries = screen(&opened(&list));
    assert!(entries.iter().any(|entry| entry.id == "m12#k0"));
    // A later step of the same turn doesn't wait either.
    let words = json!({"type": "text_delta", "mid": "m13", "part": "0", "delta": "More."});
    assert_eq!(list.take(&display(words)), Next::Words);
}

/// Long messages that wait come cut, so that they fit into one answer together,
/// however many bytes their letters take.
#[test]
fn waiting_messages_fit_into_an_answer() {
    for (count, letter) in [(1, "a"), (3, "\n"), (40, "\u{1}")] {
        let text = letter.repeat(700 * 1024);
        let mut entry = Entry::new("c-1", Kind::Person);
        entry.content.insert("text".into(), json!(text));
        let parts = json!([{"type": "text", "text": text}]);
        entry.content.insert("parts".into(), parts);
        let mut waiting = vec![entry; count];
        fit_waiting(&mut waiting);
        let bytes = serde_json::to_vec(&waiting).unwrap().len();
        assert!((80_000..=600_000).contains(&bytes), "{count}: {bytes}");
        for entry in waiting {
            assert_eq!(entry.content["length"], text.len());
            assert!(!entry.text().unwrap().is_empty());
        }
    }
}

/// An answer to names holds as much as any other. An app looks for what is left
/// out where it stands.
#[test]
fn an_answer_to_names_has_a_limit() {
    let long = "a".repeat(100 * 1024);
    let messages = (1..=5).map(|at| passage(at, &format!("m{at}"), &long));
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 5, messages.collect(), true);
    list.change();
    let ids: Vec<String> = (1..=5).map(|at| format!("m{at}#k0")).collect();
    let (answer, rest) = list.named(&ids);
    assert_eq!((answer.entries.len(), rest.len()), (2, 0));
}

/// A message that joins the running turn stands above the reply to it from that
/// reply's first word on. In the runner's order of names it comes after it.
#[test]
fn a_joined_message_stands_above_its_reply() {
    let (_, screens) = play(&Recording::joined_message(), 0);
    let said = |screen: &Vec<Entry>| -> Vec<(Kind, String)> {
        let words = screen.iter().filter(|entry| entry.kind != Kind::Call);
        words
            .filter_map(|entry| Some((entry.kind, entry.text()?.to_owned())))
            .collect()
    };
    let replies: Vec<_> = screens
        .iter()
        .map(said)
        .filter(|said| said.last().is_some_and(|(_, text)| text.starts_with("The")))
        .collect();
    assert!(replies.len() > 1);
    for said in replies {
        assert_eq!(said.len(), 4, "{said:?}");
        assert_eq!(said[2].0, Kind::Person, "{said:?}");
        assert_eq!(said[3].0, Kind::Passage, "{said:?}");
    }
}

/// A reply that was only a copied message number is stored without words. It
/// leaves nothing on the screen, and no number ever stands there.
#[test]
fn a_reply_that_was_only_a_number_shows_nothing() {
    let (_, screens) = play(&Recording::numbered_replies(), 0);
    for entry in screens.iter().flatten() {
        let text = entry.text().unwrap_or("-");
        assert!(!text.contains('§') && !text.trim().is_empty(), "{entry:?}");
    }
    let said = screens.last().unwrap().iter();
    let said = said.filter(|entry| entry.kind == Kind::Passage);
    let said: Vec<_> = said.filter_map(Entry::text).collect();
    let first = "The entry doesn't exist yet, see  and section 12.5.";
    assert_eq!(said, [first]);
}

/// A model may begin its words with the number of the message it writes, as it
/// was shown on others. A runner stores them without, so they never show it
/// while they are written either.
#[test]
fn a_copied_message_number_never_shows_in_live_words() {
    let cases: [(&[&str], &[&str]); 6] = [
        (
            &["§", "57", "481§", " ", "The entry", " doesn't exist"],
            &["", "", "", "", "The entry", "The entry doesn't exist"],
        ),
        (&["\n§1§ §2§ Two"], &["Two"]),
        (&["§12§ sent"], &[""]),
        // What the person may read as it is.
        (&["§5", " BGB says"], &["", "§5 BGB says"]),
        (&["§§ 5, 6"], &["§§ 5, 6"]),
        (&["See §12§."], &["See §12§."]),
    ];
    for (deltas, expected) in cases {
        let mut list = ChatList::new("log".into(), 1);
        list.live_mut().closing_word = Some("sent".into());
        list.read(1, 1, vec![passage(1, "m1", "Here.")], true);
        hears_of_the_newest(&mut list);
        for (delta, expected) in deltas.iter().zip(expected) {
            list.take(&display(
                json!({"type": "text_delta", "mid": "m2", "part": "0", "delta": delta}),
            ));
            list.change();
            let entries = screen(&opened(&list));
            let words = entries.iter().find(|entry| entry.id == "m2#k0");
            let words = words.and_then(Entry::text).unwrap_or_default();
            assert_eq!(words, *expected, "{deltas:?}");
        }
    }
}

/// Every subscription begins with a reset. What an earlier one told of stands
/// until this one had time to tell of it again.
#[test]
fn the_reset_that_begins_a_subscription_withdraws_nothing() {
    for shows_stopped in [true, false] {
        let mut list = ChatList::new("log".into(), 1);
        list.live_mut().shows_stopped = shows_stopped;
        list.read(1, 1, vec![passage(1, "m1", "Here.")], true);
        hears_of_the_newest(&mut list);
        let delta =
            |words: &str| json!({"type": "text_delta", "mid": "m2", "part": "0", "delta": words});
        list.take(&display(delta("All ")));
        list.change();
        list.live_mut().forget();
        list.take(&display(json!({"type": "display_reset"})));
        list.read(1, 1, vec![passage(1, "m1", "Here.")], true);
        let words = |list: &mut ChatList| -> Vec<String> {
            list.change();
            let entries = screen(&opened(list)).into_iter();
            entries
                .filter_map(|entry| entry.text().map(str::to_owned))
                .collect()
        };
        assert_eq!(words(&mut list), ["Here.", "All "], "{shows_stopped}");
        list.take(&display(delta("All is")));
        list.replayed();
        assert_eq!(words(&mut list), ["Here.", "All is"], "{shows_stopped}");
    }
}

/// The unfinished part of a stopped answer stands until the chat goes on, also
/// for an app that starts anew. A message on the waiting list that is stored
/// already doesn't say that it does; only one that isn't.
#[test]
fn a_stopped_part_stands_until_a_new_message_waits() {
    let sent = |id: &str| {
        let mut entry = Entry::new(id, Kind::Person);
        entry.place = "~000000000000001".into();
        entry.state = State::Waiting;
        entry
    };
    let entry = json!({"mid": "m1", "ordinal": 1, "written_at": 1, "client_message_id": "c-1",
        "message": {"role": "user", "content": [{"type": "text", "text": "Count."}]}});
    let message = Message {
        row: rows(&[entry], false).unwrap().remove(0),
        facts: Facts::default(),
    };
    let mut list = ChatList::new("log".into(), 1);
    list.live_mut().shows_stopped = true;
    list.read(1, 1, vec![message], true);
    let control = |event: Value| json!({"kind": "control", "event": event});
    list.take(&control(json!({"type": "run_started", "run_id": "r1"})));
    list.take(&display(
        json!({"type": "text_delta", "mid": "m2", "part": "0", "delta": "One, tw"}),
    ));
    list.take(&control(
        json!({"type": "run_finished", "run_id": "r1", "reason": "cancelled"}),
    ));
    list.read(2, 1, Vec::new(), false);
    let states = |held: &Held| -> Vec<(String, State)> {
        let entries = screen(held).into_iter();
        let entries = entries.filter(|entry| entry.id != "chat");
        entries.map(|entry| (entry.id, entry.state)).collect()
    };
    let stored = ("c-1".to_owned(), State::Settled);
    let part = ("m2#k0".to_owned(), State::Stopped);
    let both = [stored.clone(), part];
    list.waiting(vec![sent("c-1")]);
    list.change();
    let held = opened(&list);
    assert_eq!(states(&held), both);

    // An app that starts anew has all but that part on its disk, and gets it
    // though its number is as new as the list's.
    let mut again = Held::from_kept(&held.keep(10, 100_000)).unwrap();
    assert_eq!(states(&again), both[..1]);
    let answer = list.opened(View::Full, again.resume(View::Full), ENTRIES);
    assert_eq!(answer.after, Some(answer.as_of));
    assert_eq!(again.opened(&answer), Taken::Done);
    assert_eq!(states(&again), both);

    list.waiting(vec![sent("c-1"), sent("c-2")]);
    list.change();
    let next = ("c-2".to_owned(), State::Waiting);
    assert_eq!(states(&opened(&list)), [stored, next]);
}

/// A chat that is open for weeks: what is kept for its calls doesn't grow with
/// all the calls there ever were.
#[test]
fn what_is_kept_for_calls_stays_small() {
    let mut list = ChatList::new("log".into(), 1);
    for at in 1..=6_000_u64 {
        let (mid, id) = (format!("m{at}"), format!("call-{at}"));
        for event in [
            json!({"type": "tool_started", "mid": mid, "tool_call_id": id, "call_key": id,
                "name": "bash", "started_at": 1}),
            json!({"type": "tool_finished", "mid": mid, "tool_call_id": id, "finished_at": 2}),
        ] {
            list.take(&json!({"kind": "control", "event": event}));
        }
        let entry = json!({"mid": mid, "ordinal": at, "written_at": 1,
            "tool_times": [{"tool_call_id": id, "call_key": id, "started_at": 1,
                "finished_at": 2, "outcome": "ok"}],
            "message": {"role": "assistant", "content": [{"type": "tool_call",
                "tool_call_id": id, "tool_name": "bash", "input": {}}]}});
        let row = rows(&[entry], false).unwrap().remove(0);
        let facts = Facts::default();
        list.call(id, Map::from_iter([("record".into(), json!({"n": at}))]));
        list.read(at, at, vec![Message { row, facts }], at == 1);
    }
    assert!(list.calls.len() <= HELD + 1, "{}", list.calls.len());
    assert!(list.live().kept() <= 1_000, "{}", list.live().kept());
}

/// A call names the stored message that holds its result, where that is
/// another one than its own. What is known of a stored message, such as the
/// tokens it takes, can then be asked for.
#[test]
fn last_call_is_only_for_the_open_turn_and_never_replaces_running() {
    let mut list = ChatList::new("log".into(), 1);
    let chat = |list: &mut ChatList| {
        list.change();
        list.opened(View::Simple, None, 30)
            .entries
            .into_iter()
            .find(|e| e.kind == Kind::Chat)
            .unwrap()
            .content
    };
    let message = |n: u64, done: bool| {
        let id = format!("call{n}");
        let mut content = vec![
            json!({"type":"tool_call","tool_call_id":id,"tool_name":"bash","input":{"private":"words"}}),
        ];
        if done {
            content.push(json!({"type":"tool_result","tool_call_id":id,"output":{"kind":"text","text":"ok"}}));
        }
        let entry = json!({"mid":format!("m{n}"),"ordinal":n,"written_at":1,"message":{"role":"assistant","content":content},"tool_times":[{"tool_call_id":id,"call_key":id}]});
        let row = rows(&[entry], false).unwrap().remove(0);
        Message {
            row,
            facts: Facts {
                turn: Some("current".into()),
                ..Facts::default()
            },
        }
    };
    list.live_mut().join(Some("current".into()), None, None);
    list.read(1, 2, vec![message(1, true), message(2, true)], true);
    let state = chat(&mut list);
    assert_eq!(state["lastCall"]["callKey"], "call2");
    assert!(state["lastCall"].get("arguments").is_none());
    list.call(
        "call2".into(),
        Map::from_iter([("record".into(), json!({"description":"Reading"}))]),
    );
    assert_eq!(
        chat(&mut list)["lastCall"]["record"]["description"],
        "Reading"
    );
    list.read(3, 3, vec![message(3, false)], false);
    let state = chat(&mut list);
    assert!(state.contains_key("running") && !state.contains_key("lastCall"));
    list.read(3, 3, vec![message(3, true)], false);
    assert_eq!(chat(&mut list)["lastCall"]["callKey"], "call3");
    for turn in [None, Some("next".into())] {
        list.live_mut().join(turn, None, None);
        assert!(!chat(&mut list).contains_key("lastCall"));
    }
}

#[test]
fn a_call_names_the_message_that_holds_its_result() {
    let call = |id: &str| json!({"type": "tool_call", "tool_call_id": id, "tool_name": "bash", "input": {}});
    let result = |id: &str| {
        json!({"type": "tool_result", "tool_call_id": id,
            "output": {"kind": "text", "text": "ok"}, "is_error": false})
    };
    let entry = |ordinal: u64, role: &str, content: Value| {
        json!({"mid": format!("m{ordinal}"), "ordinal": ordinal, "written_at": 1,
            "message": {"role": role, "content": content}})
    };
    let entries = [
        entry(
            1,
            "assistant",
            json!([call("a"), result("a"), call("b"), call("c")]),
        ),
        entry(2, "tool", json!([result("b")])),
    ];
    let messages = rows(&entries, false).unwrap().into_iter();
    let messages = messages.map(|row| Message {
        row,
        facts: Facts::default(),
    });
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, 2, messages.collect(), true);
    list.change();
    let shown = screen(&opened(&list));
    let names: Vec<Option<&Value>> = shown[..3]
        .iter()
        .map(|entry| entry.content.get("resultMessage"))
        .collect();
    assert_eq!(names, [None, Some(&json!("m2")), None]);
}

/// `tests/data/thalamus-pre-tool-hooks-v1`, copied unchanged from Third-Party
/// Harnesses' recording: a provider denied the first call before it ran and
/// changed the second one's arguments. An app sees that the first was denied
/// and why, as it happens and once stored, in a list and on a page.
#[test]
fn a_call_that_a_check_denied_says_so_live_and_stored() {
    let read = |name: &str| -> Value {
        let file = recorded(&format!("thalamus-pre-tool-hooks-v1/{name}.reply.json"));
        serde_json::from_str(&file).unwrap()
    };
    let recording = Recording {
        name: "a denied call".into(),
        events: serde_json::from_value(read("session-subscribe")).unwrap(),
        history: read("session-read")["messages"].as_array().unwrap().clone(),
        profile: Some(DisplayProfile::OpenCode2),
        has_untold: false,
    };
    let calls = |entries: &[Entry]| -> Vec<Value> {
        let calls = entries.iter().filter(|entry| entry.kind == Kind::Call);
        calls.map(|entry| json!(entry.content)).collect()
    };
    let (_, screens) = play(&recording, 0);
    let ended = screens.iter().map(|screen| calls(screen));
    let ended = ended.flatten().filter(|call| call["finishedAtMs"].is_u64());
    let mut seen = 0;
    for call in ended {
        let is_first = call["callKey"]
            .as_str()
            .unwrap()
            .contains("msg_2a6a582b8001");
        let unanswered = call.get("unanswered").and_then(Value::as_str);
        assert_eq!(unanswered, is_first.then_some("denied"), "{call}");
        seen += 1;
    }
    assert!(seen > 2);
    let stored = calls(screens.last().unwrap());
    assert_eq!(stored[0]["isError"], true);
    let entries = display_rows(&recording.history, true, DisplayProfile::OpenCode2, &[]);
    let row = entries.unwrap().swap_remove(1);
    let result = &row.display["parts"][0];
    assert!(
        result.to_string().contains("This project keeps its files."),
        "{result}"
    );
}

/// The person stopped the turn while a command ran, on Model Runner and on
/// Claude Code (recorded by both). The stored call isn't a failed one: it has
/// no answer, and `unanswered` says who ended it. The calls that had ended by
/// then stay as they were.
#[test]
fn a_call_that_the_person_stopped_did_not_fail() {
    let calls = |file: &str, profile: Option<DisplayProfile>| -> Vec<(String, State, Value)> {
        let page: Value = serde_json::from_str(&recorded(file)).unwrap();
        let page = page.get("result").unwrap_or(&page);
        let messages = page["messages"].as_array().unwrap();
        let read = match profile {
            Some(profile) => display_rows(messages, false, profile, &[]).unwrap(),
            None => rows(messages, false).unwrap(),
        };
        let entries = read
            .iter()
            .flat_map(|row| stored::entries(row, &Facts::default()));
        entries
            .filter(|entry| entry.kind == Kind::Call)
            .map(|entry| {
                let tool = entry.content["tool"].as_str().unwrap().to_owned();
                let why = entry.content.get("unanswered").cloned();
                (tool, entry.state, why.unwrap_or_default())
            })
            .collect()
    };
    let call = |tool: &str, state: State, why: Value| (tool.to_owned(), state, why);
    let stopped = json!("cancelled");
    let found = calls(
        "broca-call-outcomes-v1.1/stopped/session.read.2-turn-stopped.reply.json",
        None,
    );
    assert_eq!(
        found[..2],
        [
            call("bash", State::Unanswered, stopped.clone()),
            call("read", State::Settled, Value::Null),
        ]
    );
    let found = calls(
        "runner-pages-claude-code-v1/02-tool-outcomes/session-read-media-refs.json",
        Some(DisplayProfile::ClaudeCode),
    );
    assert!(
        found.contains(&call("echo", State::Unanswered, stopped)),
        "{found:?}"
    );
    assert!(
        found.contains(&call("Bash", State::Failed, Value::Null)),
        "{found:?}"
    );
}

/// `tests/data/thalamus-sealed-pairs-v1.2`: an app that holds a chat finds
/// every entry under its old name when the messages are closed.
#[test]
fn a_closed_message_keeps_the_names_of_its_entries() {
    for (harness, profile) in [
        ("opencode2", DisplayProfile::OpenCode2),
        ("claude-code", DisplayProfile::ClaudeCode),
        ("pi", DisplayProfile::Pi),
        ("antigravity", DisplayProfile::Antigravity),
    ] {
        let names = |side: &str, profile: Option<DisplayProfile>| -> Vec<(String, String)> {
            let file = format!("thalamus-sealed-pairs-v1.2/{harness}/session-read.{side}.json");
            let page: Value = serde_json::from_str(&recorded(&file)).unwrap();
            let page = page.get("result").unwrap_or(&page);
            let messages = page["messages"].as_array().unwrap();
            let read = match profile {
                Some(profile) => display_rows(messages, false, profile, &[]),
                None => closed_rows(messages, false, &[]),
            };
            let read = read.unwrap().into_iter();
            let entries = read.flat_map(|row| stored::entries(&row, &Facts::default()));
            entries.map(|entry| (entry.id, entry.place)).collect()
        };
        assert_eq!(names("sealed", None), names("harness", Some(profile)));
    }
}

/// A message whose call fails leaves the screen as a message at once, and is
/// the failed call its stored row will be. One that succeeds stays.
#[test]
fn a_message_whose_call_fails_is_a_failed_call() {
    for (outcome, kind, state) in [
        ("ok", Kind::Say, State::Writing),
        ("error", Kind::Call, State::Failed),
        ("cancelled", Kind::Call, State::Unanswered),
    ] {
        let mut live = live::Live::default();
        live.message_tool = Some("say".into());
        let words = json!({"text": "This message is refused."}).to_string();
        for event in [
            json!({"kind": "display", "event": {"type": "tool_input_delta", "mid": "m5",
                "part": "0", "tool_call_id": "c", "tool_name": "say", "delta": words}}),
            json!({"kind": "control", "event": {"type": "tool_started", "mid": "m5",
                "tool_call_id": "c", "name": "say", "arguments": words, "started_at": 10}}),
        ] {
            live.take(&event, 0);
            assert_eq!(live.entries()[0].kind, Kind::Say);
        }
        live.take(
            &json!({"kind": "control", "event": {"type": "tool_finished", "mid": "m5",
                "tool_call_id": "c", "outcome": outcome, "output_bytes": 7, "finished_at": 20}}),
            0,
        );
        let entries = live.entries();
        assert_eq!(
            (entries[0].kind, entries[0].state),
            (kind, state),
            "{outcome}"
        );
    }
}

/// A run says how its agent talks, so a `say` is a message from its first
/// words, also before the chat's plan was read. Where neither the run nor the
/// plan says that this tool talks to the person, it's a call like any other.
#[test]
fn a_say_is_a_message_from_its_first_moment() {
    let play = |method: Value, plan: Option<&str>| -> Vec<Kind> {
        let mut live = live::Live::default();
        live.message_tool = plan.map(str::to_owned);
        let words = json!({"text": "On it."}).to_string();
        let events = [
            json!({"kind": "control", "event": {"type": "run_started", "run_id": "r",
                "reply_method": method}}),
            json!({"kind": "display", "event": {"type": "tool_input_delta", "mid": "m5",
                "part": "0", "tool_call_id": "c", "tool_name": "say", "delta": words}}),
            json!({"kind": "control", "event": {"type": "tool_started", "mid": "m5",
                "tool_call_id": "c", "name": "say", "arguments": words, "started_at": 10}}),
        ];
        let mut kinds = Vec::new();
        for event in events {
            live.take(&event, 0);
            kinds.extend(live.entries().iter().map(|entry| entry.kind));
        }
        kinds
    };
    assert_eq!(play(json!("say"), None), [Kind::Say, Kind::Say]);
    assert_eq!(play(Value::Null, Some("say")), [Kind::Say, Kind::Say]);
    assert_eq!(play(Value::Null, None), [Kind::Call, Kind::Call]);
}

/// The plan can be read only after the message's words came. They still show.
#[test]
fn a_message_known_late_shows_its_words() {
    let mut live = live::Live::default();
    let words = json!({"text": "On it."}).to_string();
    for event in [
        json!({"kind": "display", "event": {"type": "tool_input_delta", "mid": "m5",
            "part": "0", "tool_call_id": "c", "tool_name": "say", "delta": words}}),
        json!({"kind": "control", "event": {"type": "tool_started", "mid": "m5",
            "tool_call_id": "c", "name": "say", "arguments": words, "started_at": 10}}),
    ] {
        live.take(&event, 0);
    }
    live.message_tool = Some("say".into());
    let entries = live.entries();
    assert_eq!(
        (entries[0].kind, entries[0].text()),
        (Kind::Say, Some("On it."))
    );
}

/// A call to `ask` can also look an ask up or dismiss it, which its arguments
/// say. A page can leave them out, and the entry still tells the two apart.
#[test]
fn an_ask_is_told_by_the_whole_call() {
    let call = |id: &str, action: &str| {
        let input = json!({"a": "x".repeat(3_000), "action": action});
        json!({"type": "tool_call", "tool_call_id": id, "name": "ask", "input": input})
    };
    let entries = [
        json!({"mid": "m1", "ordinal": 1, "message": {"role": "assistant",
        "content": [call("a", "dismiss"), call("b", "create")]}}),
    ];
    let row = rows(&entries, false).unwrap().remove(0);
    let entries = stored::entries(&row, &Facts::default());
    let asks: Vec<(bool, bool)> = entries
        .iter()
        .map(|entry| (entry.simple, entry.content.contains_key("ask")))
        .collect();
    assert_eq!(asks, [(false, false), (true, true)]);
}

/// A long chat keeps its newest messages, as many as fit.
#[test]
fn a_chat_holds_as_much_as_fits() {
    let mut list = ChatList::new("log".into(), 1);
    // Words that can't be made smaller.
    let words = |at: u64| -> String {
        let word = |n: u64| {
            format!(
                "{:x}",
                (at * 10_000 + n).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            )
        };
        (0..4_000).map(word).collect()
    };
    for at in 1..=500 {
        let display = json!({"role": "assistant", "parts": [{"type": "text", "text": words(at)}]});
        let row = Row {
            mid: format!("m{at}"),
            ordinal: Some(at),
            written_at: None,
            display,
            results: vec![],
            run: None,
        };
        let message = Message {
            row,
            facts: Facts::default(),
        };
        list.read(at, at, vec![message], at == 1);
        list.change();
    }
    assert!(list.bytes <= HELD, "{}", list.bytes);
    assert!(list.count() > 200 && list.count() < 500, "{}", list.count());
    assert!(!list.from_start() && list.holds("m500") && !list.holds("m1"));
    let (page, _) = list.page(View::Full, None, 1);
    assert_eq!(page.entries[0].content["text"], words(500));
}
