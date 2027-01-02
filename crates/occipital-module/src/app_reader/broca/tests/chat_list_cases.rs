//! The chat list as an app gets it: over a route, from the module's own
//! reader, kept by the app's rule.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::watch;

use occipital_chat_list::{Answer, Entry, Held, Kind, State, Taken, View};
use serde_json::{json, Value};
use subc_protocol::FrameType;

use occipital_app_reader::chat_list::stored::first_place;

use super::phone_app::{control, message, words, App, HERE};
use super::{describe_with, BROCA_RUNNER_MODULE_ID};
use crate::app_reader::chat_list::{READ, WATCH};
use crate::app_reader::ready::{self, Agents, Changes, Current};
use crate::display::daemon::CallFailure;
use std::sync::atomic::Ordering;

/// An app's screen with its watch.
struct Screen {
    held: Held,
    corr: u64,
    opened: bool,
    view: View,
    /// Every place each entry stood at.
    places: HashMap<String, Vec<String>>,
}

impl Screen {
    async fn open(app: &mut App, extra: Value) -> Self {
        let view = match extra["view"] == "simple" {
            true => View::Simple,
            false => View::Full,
        };
        let request = app.request(WATCH, extra);
        Self {
            held: Held::new(),
            corr: app.send(request).await,
            opened: false,
            view,
            places: HashMap::new(),
        }
    }

    /// Opens the watch again from what is held.
    async fn reopen(&mut self, app: &mut App) {
        let (log, after) = self.held.resume(self.view).expect("the chat's end is held");
        let extra = json!({ "log": log, "after": after });
        let request = app.request(WATCH, extra);
        self.corr = app.send(request).await;
        self.opened = false;
    }

    /// Takes what arrived for this watch, and says how many answers did.
    fn take(&mut self, arrived: &[(u64, FrameType, Value)]) -> usize {
        let mut count = 0;
        for (corr, ty, body) in arrived {
            if *corr != self.corr || *ty != FrameType::StreamData {
                continue;
            }
            let answer: Answer = serde_json::from_value(body.clone()).unwrap();
            let taken = match self.opened {
                true => self.held.noticed(&answer),
                false => self.held.opened(&answer),
            };
            assert_eq!(taken, Taken::Done, "{body}");
            self.opened = true;
            count += 1;
            for entry in self.entries() {
                let places = self.places.entry(entry.id.clone()).or_default();
                if places.last() != Some(&entry.place) {
                    places.push(entry.place.clone());
                }
            }
        }
        count
    }

    /// Asks, and takes what this screen's watch says before and after the reply.
    async fn ask(&mut self, app: &mut App, request: Value) -> Value {
        let corr = app.send(request).await;
        let arrived = app.settle().await;
        self.take(&arrived);
        let reply = arrived.into_iter().find(|(of, _, _)| *of == corr);
        reply.expect("a reply").2
    }

    fn entries(&self) -> Vec<Entry> {
        let runs = self.held.runs(self.view);
        runs.iter()
            .flat_map(|run| run.entries.iter().map(|entry| (*entry).clone()))
            .collect()
    }

    /// The words on the screen, from top to bottom.
    fn words(&self) -> Vec<String> {
        let entries = self.entries();
        let texts = entries.iter().filter_map(Entry::text);
        texts.map(str::to_owned).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn retry_unsent_watch() {
    let mut app = App::new("chat-list-retry-unsent-v3");
    let here = app.places.here.clone();
    here.sends_here.store(true, Ordering::SeqCst);
    let route = &here.route;
    let grant = |mode| json!({"modes":[mode],"interrupt":false,"owner":false});
    route
        .head_extra
        .lock()
        .unwrap()
        .insert("sender".into(), grant("idle_start"));
    *route.describe.lock().unwrap() = Some(super::describe_with(&[
        "transcript_reads",
        "read_display_facts",
        "live_events",
        "queue",
        "selected_turn",
    ]));
    let mut screen = Screen::open(&mut app, json!({})).await;
    let mut replay = Held::new();
    let mut version = 0;
    for (name, allowed) in [("opening.json", true), ("changed.json", false)] {
        if !allowed {
            route
                .head_extra
                .lock()
                .unwrap()
                .insert("sender".into(), grant("steer"));
            route.updated_at.fetch_add(10, Ordering::Relaxed);
            tokio::time::advance(std::time::Duration::from_secs(31)).await;
        }
        let arrived = app.settle().await;
        screen.take(&arrived);
        let chat = screen.held.chat().unwrap();
        assert_eq!(
            chat.content["sender"]["retryUnsent"].as_bool(),
            Some(allowed),
            "{chat:?}"
        );
        let (_, _, answer) = arrived
            .iter()
            .find(|(corr, _, body)| {
                *corr == screen.corr
                    && body["entries"]
                        .as_array()
                        .is_some_and(|entries| entries.iter().any(|e| e["id"] == "chat"))
            })
            .unwrap();
        let mut shown = super::chat_list_samples::steady(answer.clone());
        if !allowed {
            shown["after"] = json!(version);
            for entry in shown["entries"].as_array_mut().unwrap() {
                version += 1;
                entry["rev"] = json!(version);
            }
            shown["asOf"] = json!(version);
        }
        let decoded: Answer = serde_json::from_value(shown.clone()).unwrap();
        let taken = if allowed {
            replay.opened(&decoded)
        } else {
            replay.noticed(&decoded)
        };
        assert_eq!(taken, Taken::Done, "{shown}");
        assert_eq!(replay.chat().unwrap().content, chat.content);
        version = shown["asOf"].as_u64().unwrap();
        if allowed {
            // Same opening as a reader from before guarded retries would send.
            let mut older = shown.clone();
            let chat = older["entries"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|e| e["id"] == "chat")
                .unwrap();
            chat["content"]["sender"]
                .as_object_mut()
                .unwrap()
                .remove("retryUnsent");
            let mut legacy = Held::new();
            assert_eq!(
                legacy.opened(&serde_json::from_value(older.clone()).unwrap()),
                Taken::Done
            );
            assert!(legacy.chat().unwrap().content["sender"]
                .get("retryUnsent")
                .is_none());
            app.served
                .keep_file("older.json", serde_json::to_vec_pretty(&older).unwrap());
        }
        app.served
            .keep_file(name, serde_json::to_vec_pretty(&shown).unwrap());
    }
    app.served.check();
}

/// An open chat says that its new messages aren't backed up from this computer,
/// and stops saying it once the runner does. A value that can't be read costs
/// only itself, and one from a later version is passed on.
#[tokio::test(start_paused = true)]
async fn a_chat_says_while_its_backup_stands_still() {
    use super::{chat_list_samples::keep_in, session_facts::set_head};
    let file = cortexkit_role_llm_runner::vectors::file("head-backup.json").unwrap();
    let recorded: Value = serde_json::from_str(file).unwrap();
    let mut heads: Vec<(Option<&str>, Value)> = Vec::new();
    for answer in recorded["answers"].as_array().unwrap() {
        let backup = answer["answer"]["backup"].clone();
        let name = ["elsewhere", "stopped", "behind"]
            .into_iter()
            .find(|name| backup["state"] == *name);
        heads.push((name, backup));
    }
    assert_eq!(heads.iter().filter(|(name, _)| name.is_some()).count(), 3);
    heads.push((None, json!({"state": "a_later_state", "since_ms": 5})));
    for refused in recorded["refusals"].as_array().unwrap() {
        heads.push((None, refused["backup"].clone()));
    }
    // One chat of Third-Party Harnesses whose backup stops and goes on three times.
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/thalamus-head-backup-v1"
    );
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 8);
    for file in files {
        let head: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        super::super::head_meta(&head).unwrap();
        heads.push((None, head["backup"].clone()));
    }
    let mut app = App::new("chat-list-backup-v1");
    let here = app.places.here.clone();
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    for (name, backup) in heads {
        match backup.is_null() {
            true => drop(here.route.head_extra.lock().unwrap().remove("backup")),
            false => set_head(&here.route, "backup", backup.clone()),
        }
        here.route.updated_at.fetch_add(10, Ordering::Relaxed);
        tokio::time::advance(std::time::Duration::from_secs(31)).await;
        screen.take(&app.settle().await);
        let chat = screen.held.chat().unwrap();
        let shown = chat.content.get("backup").cloned();
        let since = backup["since_ms"].as_u64().filter(|since| *since > 0);
        let expected = match (backup["state"].as_str(), since) {
            (Some(state), Some(since)) if !state.is_empty() => {
                let mut expected = json!({"state": state, "sinceMs": since});
                if let Some(causes) = backup.get("causes") {
                    expected["causes"] = causes.clone();
                }
                Some(expected)
            }
            _ => None,
        };
        assert_eq!(shown, expected, "{backup}");
        if let Some(name) = name {
            keep_in("chat-list-backup-v1", name, &json!({"backup": shown}));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn effort_refusal_live_and_reopened() {
    use super::{chat_list_samples::keep_in, session_facts::set_head};
    let cases: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/thalamus-effort-unavailable-v1/effort.json"
    )))
    .unwrap();
    for name in ["confirmed", "missing"] {
        let case = &cases[name];
        let head = &case["session.head"];
        super::super::head_meta(head).unwrap();
        for causes in [
            &case["turn_ended"]["causes"],
            &case["run.status"]["error"]["detail"]["causes"],
            &case["run.result"]["error"]["detail"]["causes"],
        ] {
            assert_eq!(causes, &head["last_run_causes"]);
        }
        let mut sample = json!({});
        for phase in ["live", "reopened"] {
            let mut app = App::new("chat-list-effort-unavailable-v1");
            let place = app.switches();
            let route = &place.route;
            let id = &head["last_run_state"]["run_id"];
            *route.run_state.lock().unwrap() = json!({"state":"active","run_id":id});
            let mut screen = if phase == "live" {
                let mut live = Screen::open(&mut app, json!({})).await;
                live.take(&app.settle().await);
                assert_eq!(
                    live.held.chat().unwrap().content["lastRun"]["state"],
                    "active"
                );
                Some(live)
            } else {
                None
            };
            *route.run_state.lock().unwrap() = head["last_run_state"].clone();
            for key in ["last_run_error", "last_run_causes", "model"] {
                if let Some(value) = head.get(key) {
                    set_head(route, key, value.clone());
                }
            }
            let mut screen = match screen.take() {
                Some(live) => {
                    // Chat Views follows the runner subscription, not turn_ended.
                    route
                        .emit(control(
                            json!({"type":"run_finished","run_id":id,"reason":"error"}),
                        ))
                        .await;
                    live
                }
                None => Screen::open(&mut app, json!({})).await,
            };
            screen.take(&app.settle().await);
            let run = &screen.held.chat().unwrap().content["lastRun"];
            assert_eq!(run["runId"], *id);
            assert_eq!(run["state"], "error");
            let error = &run["error"];
            assert_eq!(error["class"], "permanent");
            if name == "confirmed" {
                assert_eq!(error["cause"], "effort_unavailable");
                assert_eq!(
                    error["detail"],
                    json!({"program":"opencode2","effort":"xhigh","provider":"anthropic-platform","model":"claude-opus-5-6"})
                );
            } else {
                assert!(error.get("cause").is_none() && error.get("detail").is_none());
            }
            sample[phase] = json!({"lastRun":run});
        }
        assert_eq!(sample["live"], sample["reopened"]);
        keep_in("chat-list-effort-unavailable-v1", name, &sample);
    }
}

const BEFORE: [&str; 3] = [
    "Are the logs clean?",
    "I'll look.",
    "Please check the last hour, too.",
];

fn with(more: &[&str]) -> Vec<String> {
    let all = BEFORE.iter().chain(more);
    all.map(|text| (*text).to_owned()).collect()
}

fn store(app: &App, message: Value) {
    let route = &app.places.here.route;
    route.entries.lock().unwrap().push(message);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
}

/// A reply is written, stored, and followed by the next one. Each app sees the
/// same rows whenever it came, and no row moves.
#[tokio::test(start_paused = true)]
async fn a_reply_grows_and_stays_where_it_is() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    let mut first = Screen::open(&mut app, json!({})).await;
    first.take(&app.settle().await);
    assert_eq!(first.words(), with(&[]));
    assert!(first.held.chat().is_some());

    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    route
        .emit(control(json!({"type": "run_started", "run_id": "r1"})))
        .await;
    route.emit(words("m4", "The logs of the ")).await;
    first.take(&app.settle().await);
    assert_eq!(first.words(), with(&["The logs of the "]));
    let id = first.entries().last().unwrap().id.clone();

    // Another app opens the chat now, in the middle of the words.
    let mut second = Screen::open(&mut app, json!({})).await;
    second.take(&app.settle().await);
    assert_eq!(second.words(), first.words());

    route.emit(words("m4", "last hour are clean.")).await;
    let arrived = app.settle().await;
    assert_eq!((first.take(&arrived), second.take(&arrived)), (1, 1));
    let all = with(&["The logs of the last hour are clean."]);
    assert_eq!((first.words(), second.words()), (all.clone(), all.clone()));

    store(&app, message(4, "assistant", all.last().unwrap()));
    route
        .emit(control(json!({"type": "message_finished", "mid": "m4"})))
        .await;
    let arrived = app.settle().await;
    first.take(&arrived);
    second.take(&arrived);
    assert_eq!((first.words(), second.words()), (all.clone(), all));
    let last = first.entries().last().unwrap().clone();
    assert_eq!((last.id, last.state), (id, State::Settled));
    assert_eq!(first.entries(), second.entries());
    for screen in [&first, &second] {
        assert!(
            screen.places.values().all(|places| places.len() == 1),
            "{:?}",
            screen.places
        );
    }
}

/// What an app was told on a watch, in groups as they came.
type Heard = Vec<(&'static str, Vec<Value>)>;

fn heard(arrived: &[(u64, FrameType, Value)], corr: u64) -> Vec<Value> {
    arrived
        .iter()
        .filter(|(from, ..)| *from == corr)
        .map(|(.., body)| body.clone())
        .collect()
}

/// A run whose first message is stored, and whose second the person stops
/// halfway. Its app has taken everything up to the end of the run.
async fn stopped_halfway(app: &mut App) -> (Screen, Heard) {
    let route = app.places.here.route.clone();
    super::say_samples::talks_by_say(&route);
    let mut screen = Screen::open(app, json!({})).await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    let mut told = vec![("opened", heard(&arrived, screen.corr))];
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    route
        .emit(control(json!({"type": "run_started", "run_id": "r1"})))
        .await;
    route.emit(words("m4", "The first part.")).await;
    store(app, message(4, "assistant", "The first part."));
    route
        .emit(control(json!({"type": "message_finished", "mid": "m4"})))
        .await;
    route.emit(words("m5-cut", "The second part is")).await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    told.push(("written", heard(&arrived, screen.corr)));
    assert_eq!(
        screen.words(),
        with(&["The first part.", "The second part is"])
    );
    *route.run_state.lock().unwrap() = Value::Null;
    route.emit(reset()).await;
    route
        .emit(control(
            json!({"type": "run_finished", "run_id": "r1", "reason": "cancelled"}),
        ))
        .await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    told.push(("stopped", heard(&arrived, screen.corr)));
    (screen, told)
}

/// The runner withdraws the live words of the step it drops, as Model Runner
/// does at a stop before it says that the run ended, and before it sends a step
/// again.
fn reset() -> Value {
    json!({"kind": "display", "event": {"type": "display_reset"}})
}

/// A runner that doesn't promise to keep the unfinished part from the model:
/// it leaves every app at once, since the list can't say what it is.
#[tokio::test(start_paused = true)]
async fn a_reply_that_was_stopped_halfway_leaves() {
    let mut app = App::new("chat-list");
    let (first, _) = stopped_halfway(&mut app).await;
    assert_eq!(first.words(), with(&["The first part."]));
    let mut second = Screen::open(&mut app, json!({})).await;
    second.take(&app.settle().await);
    assert_eq!(second.words(), first.words());
}

/// A runner that promises it (`stopped_reply`): the unfinished part stays
/// readable, on another device as well, and goes when the chat goes on.
#[tokio::test(start_paused = true)]
async fn a_stopped_part_stays_until_the_chat_goes_on() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    promise_stopped_reply(&route);
    let (mut first, mut told) = stopped_halfway(&mut app).await;
    let all = with(&["The first part.", "The second part is"]);
    let states = |screen: &Screen| -> Vec<State> {
        let entries = screen.entries();
        let words = entries.iter().filter(|entry| entry.text().is_some());
        words.map(|entry| entry.state).skip(3).collect()
    };
    assert_eq!(first.words(), all);
    assert_eq!(states(&first), [State::Settled, State::Stopped]);
    let mut second = Screen::open(&mut app, json!({})).await;
    let arrived = app.settle().await;
    second.take(&arrived);
    told.push(("secondDeviceOpened", heard(&arrived, second.corr)));
    assert_eq!(second.words(), all);
    assert_eq!(states(&second), states(&first));

    store(&app, message(5, "user", "Do it another way."));
    route
        .emit(control(json!({"type": "message_finished", "mid": "m5"})))
        .await;
    route
        .emit(control(json!({"type": "run_started", "run_id": "r2"})))
        .await;
    route.emit(words("m6", "Then I'd")).await;
    let arrived = app.settle().await;
    first.take(&arrived);
    second.take(&arrived);
    told.push(("goesOn", heard(&arrived, first.corr)));
    told.push(("goesOnOnTheSecondDevice", heard(&arrived, second.corr)));
    let all = with(&["The first part.", "Do it another way.", "Then I'd"]);
    assert_eq!((first.words(), second.words()), (all.clone(), all));
    keep_stopped("stopped", told);
}

/// An agent talks to the person through `say`, so what they stop is most often
/// a message whose text is still being written into the call's arguments. Its
/// words stay readable like any others, and only where the runner promises that
/// no model gets a stopped reply's unfinished part.
#[tokio::test(start_paused = true)]
async fn a_message_stopped_while_it_was_written_stays_readable() {
    for promises in [true, false] {
        let mut app = App::new("chat-list");
        let route = app.places.here.route.clone();
        if promises {
            promise_stopped_reply(&route);
        }
        let mut screen = Screen::open(&mut app, json!({})).await;
        screen.take(&app.settle().await);
        *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
        let started = json!({"type": "run_started", "run_id": "r1", "reply_method": "say"});
        route.emit(control(started)).await;
        // Only the first piece names the tool.
        for (tool, delta) in [
            (json!("say"), r#"{"text":"One, two, "#),
            (Value::Null, "three, fo"),
        ] {
            let event = json!({"type": "tool_input_delta", "mid": "m4", "part": "0",
                "tool_call_id": "call-1", "tool_name": tool, "delta": delta});
            route.emit(json!({"kind": "display", "event": event})).await;
        }
        screen.take(&app.settle().await);
        let shown = |screen: &Screen| {
            let entries = screen.entries();
            let entry = entries
                .iter()
                .find(|entry| entry.message.as_deref() == Some("m4"));
            entry.map(|entry| (entry.kind, entry.state, entry.text().map(str::to_owned)))
        };
        let words = Some("One, two, three, fo".to_owned());
        let writing = Some((Kind::Say, State::Writing, words.clone()));
        assert_eq!(shown(&screen), writing);
        *route.run_state.lock().unwrap() = Value::Null;
        route.emit(reset()).await;
        let ended = json!({"type": "run_finished", "run_id": "r1", "reason": "cancelled"});
        route.emit(control(ended)).await;
        screen.take(&app.settle().await);
        let stopped = promises.then_some((Kind::Say, State::Stopped, words));
        assert_eq!(shown(&screen), stopped, "{promises}");
    }
}

/// The same as Model Runner tells it: the person's message begins the run, its
/// blocks are announced before their words, and the head is read again after the
/// end. The words are still there later on.
#[tokio::test(start_paused = true)]
async fn a_message_stopped_on_an_ordered_feed_stays_readable() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    promise_stopped_reply(&route);
    let mut screen = Screen::open(&mut app, json!({})).await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    let mut told = vec![("opened", heard(&arrived, screen.corr))];
    let display = |event: Value| json!({"kind": "display", "event": event});

    store(&app, message(4, "user", "Count slowly."));
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    for event in [
        control(json!({"type": "message_started", "mid": "m4"})),
        control(json!({"type": "message_finished", "mid": "m4"})),
        control(json!({"type": "run_started", "run_id": "r1", "reply_method": "say"})),
        control(json!({"type": "message_started", "mid": "g1.9"})),
        display(
            json!({"type": "block_started", "mid": "g1.9", "order": 0, "kind": "tool_call",
            "tool_call_id": "call-1", "name": "say"}),
        ),
        display(
            json!({"type": "tool_input_delta", "mid": "g1.9", "part": "0", "order": 0,
            "tool_call_id": "call-1", "tool_name": "say", "delta": "{\"text\":\"One, two, "}),
        ),
        display(
            json!({"type": "tool_input_delta", "mid": "g1.9", "part": "0", "order": 0,
            "tool_call_id": "call-1", "delta": "three, fo"}),
        ),
        // A notice that rode an earlier call says nothing about this message.
        control(
            json!({"type": "notice_delivered", "mid": "m1", "part": 0, "call_key": "ck_1",
            "send_id": "send-1", "sender": "prefrontal", "text": "A worker has finished."}),
        ),
    ] {
        route.emit(event).await;
    }
    let arrived = app.settle().await;
    screen.take(&arrived);
    told.push(("written", heard(&arrived, screen.corr)));
    let shown = |screen: &Screen| {
        let entries = screen.entries();
        let entry = entries
            .iter()
            .find(|entry| entry.message.as_deref() == Some("g1.9"));
        entry.map(|entry| (entry.kind, entry.state, entry.text().map(str::to_owned)))
    };
    let words = Some("One, two, three, fo".to_owned());
    assert_eq!(
        shown(&screen),
        Some((Kind::Say, State::Writing, words.clone()))
    );

    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "cancelled",
        "reason": "cancelled"});
    route.emit(reset()).await;
    let ended = json!({"type": "run_finished", "run_id": "r1", "reason": "cancelled"});
    route.emit(control(ended)).await;
    let status = json!({"type": "run_status", "run_id": "r1"});
    route.emit(display(status)).await;
    // A host may withdraw the words only after the end.
    route.emit(reset()).await;
    let mut stopped = Vec::new();
    for seconds in [1, 5, 9] {
        let arrived = app.quiet(Duration::from_secs(seconds)).await;
        screen.take(&arrived);
        stopped.extend(heard(&arrived, screen.corr));
        let kept = Some((Kind::Say, State::Stopped, words.clone()));
        assert_eq!(shown(&screen), kept, "after {seconds} s");
    }
    told.push(("stopped", stopped));

    store(&app, message(5, "user", "Thank you."));
    let next = json!({"type": "message_finished", "mid": "m5"});
    route.emit(control(next)).await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    told.push(("goesOn", heard(&arrived, screen.corr)));
    assert_eq!(shown(&screen), None);
    keep_stopped("say", told);
}

/// A step that the provider broke off is sent again from its beginning. The
/// words of the first try go once the runner says so or writes anew, and never
/// come back, also when the person stops the second try.
#[tokio::test(start_paused = true)]
async fn a_step_sent_again_keeps_nothing_of_the_first_try() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    promise_stopped_reply(&route);
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    let started = json!({"type": "run_started", "run_id": "r1"});
    route.emit(control(started)).await;
    route.emit(words("m4", "The logs are")).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&["The logs are"]));

    route.emit(reset()).await;
    let waits = json!({"type": "run_status", "run_id": "r1", "status": "provider_error"});
    let waits = json!({"kind": "display", "event": waits});
    route.emit(waits).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&[]));

    route.emit(words("m4", "I've read")).await;
    route.emit(reset()).await;
    route.emit(words("m4", "All is")).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&["All is"]));

    *route.run_state.lock().unwrap() = Value::Null;
    route.emit(reset()).await;
    let ended = json!({"type": "run_finished", "run_id": "r1", "reason": "cancelled"});
    route.emit(control(ended)).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&["All is"]));
}

/// A file of the sample set `chat-list-stopped-v4`.
fn keep_stopped(name: &str, told: Heard) {
    keep_told("chat-list-stopped-v4", name, told);
}

/// A file of a sample set. Its versions are counted from one, in their order,
/// and every time is the same, so that it stays the same whenever it's written.
fn keep_told(set: &str, name: &str, told: Heard) {
    const AT: u64 = 1_797_940_800_000;
    fn walk(value: &mut Value, change: &mut impl FnMut(&str, &mut Value)) {
        match value {
            Value::Object(object) => {
                for (name, value) in object {
                    change(name, value);
                    walk(value, change);
                }
            }
            Value::Array(values) => values.iter_mut().for_each(|value| walk(value, change)),
            _ => {}
        }
    }
    let is_version = |name: &str| ["rev", "asOf", "after"].contains(&name);
    let mut told: Value = told
        .into_iter()
        .map(|(name, answers)| (name.to_owned(), json!(answers)))
        .collect::<serde_json::Map<_, _>>()
        .into();
    let mut versions = std::collections::BTreeSet::new();
    walk(&mut told, &mut |name, value| {
        versions.extend(value.as_u64().filter(|_| is_version(name)));
    });
    walk(&mut told, &mut |name, value| match (name, value.as_u64()) {
        (_, Some(n)) if is_version(name) => *value = json!(versions.range(..=n).count()),
        ("atMs" | "acceptedAtMs" | "sinceMs", Some(_)) => *value = json!(AT),
        ("untilMs" | "endedAtMs", Some(_)) => *value = json!(AT + 600_000),
        ("place", _) if value.as_str().is_some_and(|at| at.starts_with("~0")) => {
            *value = json!(format!("~{AT:015}"));
        }
        _ => {}
    });
    super::chat_list_samples::keep_in(set, name, &told);
}

/// The unfinished part also stays while no app has the chat open: the next one gets
/// it, as long as the chat didn't go on.
#[tokio::test(start_paused = true)]
async fn a_stopped_part_stays_when_nobody_has_the_chat_open() {
    let mut app = App::new("chat-list");
    promise_stopped_reply(&app.places.here.route);
    let (screen, _) = stopped_halfway(&mut app).await;
    app.served.cancel(screen.corr);
    app.quiet(Duration::from_secs(70)).await;
    let mut later = Screen::open(&mut app, json!({})).await;
    later.take(&app.settle().await);
    let stands = with(&["The first part.", "The second part is"]);
    assert_eq!(later.words(), stands);
}

fn promise_stopped_reply(route: &super::FakeRoute) {
    let mut describe = route.describe.lock().unwrap();
    let groups = &mut describe.as_mut().expect("the runner describes itself")["capabilities"];
    match groups {
        Value::Array(groups) => groups.push(json!("stopped_reply")),
        groups => groups["stopped_reply"] = json!({}),
    }
}

/// The runner goes away during a reply, and the person writes meanwhile. The
/// app's watch stays, says that the chat isn't followed, and shows the message
/// waiting; when the runner is back, the reply it lost is gone and the new one
/// stands above the message.
#[tokio::test(start_paused = true)]
async fn a_runner_that_goes_away_and_comes_back() {
    let mut app = App::new("chat-list");
    let place = app.places.here.clone();
    let route = place.route.clone();
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    route.emit(words("m4", "The logs are ")).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&["The logs are "]));

    place.away(true);
    let feed = route.senders.lock().unwrap().last().unwrap().clone();
    let gone = super::ReadError::new("provider_unavailable", "Broca route lost");
    feed.send(Err(gone)).await.unwrap();
    screen.take(&app.settle().await);
    let send =
        json!({"clientMessageId": "c-1", "text": "And the hour before that?", "mode": "queue"});
    let send = app.request(crate::app_reader::SEND, send);
    app.send(send).await;
    let arrived = app.quiet(Duration::from_secs(12)).await;
    screen.take(&arrived);
    let chat = &screen.held.chat().unwrap().content;
    assert_eq!(
        chat.get("trouble"),
        Some(&json!("provider_unavailable")),
        "{chat:?}"
    );
    let entries = screen.entries();
    let waits = entries.last().unwrap();
    assert_eq!(
        (&*waits.id, waits.state),
        ("c-1", State::Waiting),
        "{arrived:?}"
    );

    assert_eq!(waits.text(), Some("And the hour before that?"));

    place.away(false);
    screen.take(&app.quiet(Duration::from_secs(8)).await);
    assert!(screen.held.chat().unwrap().content.get("trouble").is_none());
    route.emit(words("m5", "All clean.")).await;
    screen.take(&app.settle().await);
    let ids: Vec<String> = screen.entries().into_iter().map(|entry| entry.id).collect();
    assert_eq!(ids[3..], ["m5#k0", "c-1"], "{ids:?}");
}

/// A chat is opened when its turn runs already, as right after its agent changed
/// the harness. The first words of the answer come before the runner says that it
/// stored the message. The answer comes in below the message and stays there.
#[tokio::test(start_paused = true)]
async fn an_answer_comes_in_below_the_question_it_overtook() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    let send = json!({"clientMessageId": "c-1", "text": "Which hour?", "mode": "queue"});
    let send = app.request(crate::app_reader::SEND, send);
    app.send(send).await;
    app.settle().await;
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let ids = |screen: &Screen| -> Vec<String> {
        let entries = screen.entries().into_iter().skip(3);
        entries.map(|entry| entry.id).collect()
    };
    assert_eq!(ids(&screen), ["c-1"]);

    // The host put a line of its own before the message.
    store(&app, message(4, "assistant", "No response requested."));
    let mut asked = message(5, "user", "Which hour?");
    asked["client_message_id"] = json!("c-1");
    store(&app, asked);
    route.emit(words("m6", "The last ")).await;
    screen.take(&app.settle().await);
    let order = ["m4#k0", "c-1", "m6#k0"];
    assert_eq!(ids(&screen), order);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m5"})))
        .await;
    route.emit(words("m6", "one.")).await;
    screen.take(&app.settle().await);
    store(&app, message(6, "assistant", "The last one."));
    route
        .emit(control(json!({"type": "message_finished", "mid": "m6"})))
        .await;
    screen.take(&app.settle().await);
    assert_eq!(ids(&screen), order);
    assert_eq!(screen.places["m6#k0"], ["0000000006.00001"]);
}

/// The runner is switched off while the chat is open: the chat says which one
/// is missing, and the person's message waits. Later the person opens the chat
/// anew, when nothing here holds it any more. The app shows its copy, in which
/// the message still waits. It wasn't delivered, and the app learns it before
/// the watch is refused; the rest of its copy stays, and is right again with
/// the runner. The answers are the sample set `chat-list-runner-away-v2`.
#[tokio::test(start_paused = true)]
async fn a_chat_opened_while_its_runner_is_off() {
    let mut app = App::new("chat-list");
    let place = app.places.here.clone();
    let mut screen = Screen::open(&mut app, json!({})).await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    let mut told: Heard = vec![("opened", heard(&arrived, screen.corr))];

    place.off(true);
    let feed = place.route.senders.lock().unwrap().last().cloned().unwrap();
    let gone = super::ReadError::new("provider_unavailable", "Broca route lost");
    feed.send(Err(gone)).await.unwrap();
    let send =
        json!({"clientMessageId": "c-1", "text": "And the hour before that?", "mode": "queue"});
    let send = app.request(crate::app_reader::SEND, send);
    app.send(send).await;
    let arrived = app.quiet(Duration::from_secs(12)).await;
    screen.take(&arrived);
    told.push(("runnerOff", heard(&arrived, screen.corr)));
    let last = |screen: &Screen| {
        let last = screen.entries().pop().unwrap();
        (last.id.clone(), last.state)
    };
    assert_eq!(last(&screen), ("c-1".into(), State::Waiting));
    let away = json!({"cause": "runner_away", "runner": BROCA_RUNNER_MODULE_ID});
    let chat = &screen.held.chat().unwrap().content;
    assert_eq!(chat["trouble"], "provider_unavailable", "{chat:?}");
    assert_eq!(chat["troubleDetail"], away, "{chat:?}");

    app.served.cancel(screen.corr);
    app.quiet(Duration::from_secs(70)).await;
    app.reader.chats.forget();
    let queue = app.receipts.queue().clone();
    queue
        .unsent(HERE, "c-1", "runner_unavailable", None, since_epoch_ms())
        .unwrap();

    screen.reopen(&mut app).await;
    let arrived = app.quiet(Duration::from_secs(40)).await;
    assert_eq!(screen.take(&arrived), 1, "{arrived:?}");
    let (refusal, first) = arrived.split_last().unwrap();
    told.push(("openedAgain", heard(first, screen.corr)));
    assert_eq!(last(&screen), ("c-1".into(), State::Refused));
    assert_eq!(screen.words(), with(&["And the hour before that?"]));
    // Its words can be read, too, to write it anew.
    let words = app.request(READ, json!({"text": "c-1", "from": 4}));
    let corr = app.send(words).await;
    let replies = app.quiet(Duration::from_secs(40)).await;
    let reply = replies.iter().find(|(of, _, _)| *of == corr).unwrap();
    assert_eq!(
        reply.2["result"]["text"], "the hour before that?",
        "{reply:?}"
    );
    let (_, end, refused) = refusal;
    assert_eq!(*end, FrameType::Error, "{arrived:?}");
    assert_eq!(refused["code"], "provider_unavailable");
    assert_eq!(refused["detail"], away);
    told.push(("thenRefused", vec![refused.clone()]));

    // An app without a copy of the chat has nothing to put it on.
    let mut new = Screen::open(&mut app, json!({})).await;
    let arrived = app.quiet(Duration::from_secs(40)).await;
    assert_eq!(new.take(&arrived), 0, "{arrived:?}");

    place.off(false);
    store(&app, message(4, "assistant", "All clean."));
    screen.reopen(&mut app).await;
    let arrived = app.quiet(Duration::from_secs(8)).await;
    screen.take(&arrived);
    told.push(("runnerBack", heard(&arrived, screen.corr)));
    assert_eq!(
        screen.words(),
        with(&["All clean.", "And the hour before that?"])
    );
    assert_eq!(last(&screen), ("c-1".into(), State::Refused));
    assert!(screen.held.chat().unwrap().content.get("trouble").is_none());
    keep_told("chat-list-runner-away-v2", "runner-away", told);
}

fn since_epoch_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.unwrap().as_millis() as i64
}

/// An app that was away gets only what came since, and one that scrolls up
/// gets the older messages without a gap, up to the chat's beginning.
#[tokio::test(start_paused = true)]
async fn coming_back_and_scrolling_up() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.entries.lock().unwrap() = (1..=250)
        .map(|ordinal| message(ordinal, "assistant", &format!("Line {ordinal}")))
        .collect();
    let mut screen = Screen::open(&mut app, json!({ "count": 20 })).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words().len(), 20);
    app.served.cancel(screen.corr);

    store(&app, message(251, "assistant", "Line 251"));
    route
        .emit(control(json!({"type": "message_finished", "mid": "m251"})))
        .await;
    app.settle().await;
    screen.reopen(&mut app).await;
    let arrived = app.settle().await;
    assert_eq!(screen.take(&arrived), 1);
    let first = arrived.iter().find(|(corr, ..)| *corr == screen.corr);
    // The new line and the chat's state.
    assert_eq!(first.unwrap().2["entries"].as_array().unwrap().len(), 2);
    assert_eq!(screen.words().len(), 21);

    let mut reads = 0;
    while let Some(before) = screen.held.runs(View::Full)[0].stretch.from.clone() {
        let request = app.request(READ, json!({ "before": before, "count": 70 }));
        let openings = screen.held.openings();
        let (_, reply) = app.ask(request).await;
        let answer: Answer = serde_json::from_value(reply["result"].clone()).unwrap();
        assert_eq!(screen.held.read(&answer, openings), Taken::Done, "{reply}");
        assert_eq!(screen.held.runs(View::Full).len(), 1);
        reads += 1;
        assert!(reads < 10);
    }
    let lines: Vec<String> = (1..=251).map(|line| format!("Line {line}")).collect();
    assert_eq!(screen.words(), lines);
    assert_eq!(reads, 4);

    // Around one far up, for an app that holds nothing of it.
    let request = app.request(READ, json!({ "around": "m40", "count": 10 }));
    let (_, reply) = app.ask(request).await;
    let answer: Answer = serde_json::from_value(reply["result"].clone()).unwrap();
    let found: Vec<&str> = answer.entries.iter().filter_map(Entry::text).collect();
    assert!(found.contains(&"Line 40"), "{found:?}");
    assert_eq!(answer.entries[0].kind, Kind::Passage);

    // Names: one that stands there, and one nobody ever sent.
    let request = app.request(READ, json!({ "ids": ["m40#k0", "c-never"] }));
    let (_, reply) = app.ask(request).await;
    assert_eq!(reply["result"]["entries"][0]["content"]["text"], "Line 40");
    assert_eq!(reply["result"]["neverSeen"], json!(["c-never"]));
}

/// A person jumps to a message far above what the chat's reader holds, and
/// reads on downwards until the hole is closed.
#[tokio::test(start_paused = true)]
async fn jumping_up_and_reading_down() {
    let mut app = App::new("chat-list");
    let lines: Vec<String> = (1..=600).map(|line| format!("Line {line}")).collect();
    *app.places.here.route.entries.lock().unwrap() = (1..=600)
        .map(|ordinal| message(ordinal, "assistant", &format!("Line {ordinal}")))
        .collect();
    let mut jumped = Held::new();
    let request = app.request(WATCH, json!({ "count": 20 }));
    let watch = app.send(request).await;
    let arrived = app.settle().await;
    let first = arrived.iter().find(|(corr, ..)| *corr == watch).unwrap();
    jumped.opened(&serde_json::from_value(first.2.clone()).unwrap());
    let request = app.request(READ, json!({ "after": "0000000036", "count": 10 }));
    let (_, reply) = app.ask(request).await;
    assert!(reply["result"].is_object(), "{reply}");
    jumped.read(&serde_json::from_value(reply["result"].clone()).unwrap(), 1);
    let mut reads = 0;
    while jumped.runs(View::Full).len() > 1 {
        let after = jumped.runs(View::Full)[0].stretch.before.clone().unwrap();
        let request = app.request(READ, json!({ "after": after, "count": 60 }));
        let (_, reply) = app.ask(request).await;
        assert!(reply["result"].is_object(), "{reply}");
        jumped.read(&serde_json::from_value(reply["result"].clone()).unwrap(), 1);
        reads += 1;
        assert!(reads < 20, "{:?}", jumped.runs(View::Full));
    }
    let runs = jumped.runs(View::Full);
    let shown: Vec<&str> = runs[0]
        .entries
        .iter()
        .filter_map(|entry| entry.text())
        .collect();
    let from = lines.iter().position(|line| line == shown[0]).unwrap();
    assert!((30..40).contains(&from), "{}", shown[0]);
    assert_eq!(shown, lines[from..]);
}

/// The person takes back a message that didn't arrive: it goes from every
/// screen, with its words. So does one that waits, and only that one.
#[tokio::test(start_paused = true)]
async fn taking_back_a_refused_message() {
    let mut app = App::new("chat-list");
    app.places.here.away(true);
    app.write("c-refused", "One").await;
    app.write("c-waits", "Two").await;
    app.places
        .here
        .route
        .unavailable
        .store(false, Ordering::Relaxed);
    let queue = app.receipts.queue().clone();
    let now = since_epoch_ms();
    assert!(queue
        .unsent(HERE, "c-refused", "not_sent", None, now)
        .is_ok());
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let last = |screen: &Screen| -> Vec<(String, State)> {
        let entries = screen.entries().into_iter();
        entries
            .filter(|entry| entry.place.starts_with('~') && entry.kind != Kind::Chat)
            .map(|entry| (entry.id, entry.state))
            .collect()
    };
    let waits = ("c-waits".to_owned(), State::Waiting);
    let refused = ("c-refused".to_owned(), State::Refused);
    let before = last(&screen);
    assert!(
        before.contains(&waits) && before.contains(&refused),
        "{before:?}"
    );

    let ids = json!({ "ids": ["c-refused", "c-never"] });
    let take = app.request(crate::app_reader::TAKE_BACK, ids);
    let reply = screen.ask(&mut app, take).await;
    assert_eq!(
        reply["result"],
        json!({"gone": ["c-refused", "c-never"], "stays": {}})
    );
    assert_eq!(last(&screen), [waits]);
    let words = app.receipts.kept_words();
    assert_eq!(words, ["c-waits"]);

    let take = app.request(crate::app_reader::TAKE_BACK, json!({ "ids": ["c-waits"] }));
    let reply = screen.ask(&mut app, take).await;
    assert_eq!(reply["result"], json!({"gone": ["c-waits"], "stays": {}}));
    assert_eq!(last(&screen), []);
}

/// A message that waits is taken back while its runner is off. It goes from the
/// screen at once: nobody delivered it, and no stored row will come.
#[tokio::test(start_paused = true)]
async fn taking_back_while_the_runner_is_off() {
    let mut app = App::new("chat-list");
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let before = screen.words();
    app.places.here.off(true);
    let route = app.places.here.route.clone();
    let feed = route.senders.lock().unwrap().last().cloned().unwrap();
    let gone = super::ReadError::new("provider_unavailable", "Broca route lost");
    feed.send(Err(gone)).await.unwrap();
    let send = json!({"clientMessageId": "c-1", "text": "Hello", "mode": "queue"});
    let send = app.request(crate::app_reader::SEND, send);
    screen.ask(&mut app, send).await;
    assert_eq!(screen.words().len(), before.len() + 1);
    let copy = screen.held.clone();

    let take = app.request(crate::app_reader::TAKE_BACK, json!({"ids": ["c-1"]}));
    let reply = screen.ask(&mut app, take).await;
    assert_eq!(reply["result"], json!({"gone": ["c-1"], "stays": {}}));
    assert_eq!(screen.words(), before);

    // Another device didn't have the chat open. In its copy the message waits.
    app.served.cancel(screen.corr);
    app.quiet(Duration::from_secs(70)).await;
    app.reader.chats.forget();
    screen.held = copy;
    assert_eq!(screen.words().len(), before.len() + 1);
    screen.reopen(&mut app).await;
    let arrived = app.quiet(Duration::from_secs(40)).await;
    assert_eq!(screen.take(&arrived), 1, "{arrived:?}");
    assert_eq!(screen.words(), before);
}

/// What was never delivered stays in the chat when its agent changes its
/// harness, with its words, until the person sends it again or takes it back.
/// Also what ends undelivered only after the switch, and also when prefrontal,
/// which knows of the switch, is restarting.
#[tokio::test(start_paused = true)]
async fn an_undelivered_message_stays_after_a_harness_switch() {
    let mut app = App::new("chat-list");
    app.places.here.away(true);
    app.write("c-refused", "One").await;
    app.write("c-ends-later", "Two").await;
    let queue = app.receipts.queue().clone();
    let now = since_epoch_ms();
    queue
        .unsent(HERE, "c-refused", "not_sent", None, now)
        .unwrap();
    let there = app.switches();
    let told = |app: &App, tells| {
        let asked = &app.places.tells_the_switch;
        asked.store(tells, Ordering::SeqCst);
    };
    told(&app, false);
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let refused = |screen: &Screen| -> Vec<(String, Option<String>)> {
        let entries = screen.entries().into_iter();
        entries
            .filter(|entry| entry.state == State::Refused)
            .map(|entry| (entry.id.clone(), entry.text().map(str::to_owned)))
            .collect()
    };
    let one = ("c-refused".to_owned(), Some("One".to_owned()));
    let two = ("c-ends-later".to_owned(), Some("Two".to_owned()));
    assert_eq!(refused(&screen), []);
    told(&app, true);
    tokio::time::advance(Duration::from_secs(3)).await;
    screen.take(&app.settle().await);
    assert_eq!(refused(&screen), std::slice::from_ref(&one));

    // The old chat gives up on the other one.
    queue
        .unsent(HERE, "c-ends-later", "runner_unavailable", None, now)
        .unwrap();
    let change = json!({"session": HERE, "harness": "broca", "ids": ["c-never"]});
    let change = app.request(crate::app_reader::TAKE_BACK, change);
    // The watch update may arrive before the take-back reply. Read both;
    // App::ask discards frames for other requests.
    screen.ask(&mut app, change).await;
    // Written in the same moment, they stand by their ids.
    assert_eq!(refused(&screen), [two.clone(), one]);
    assert_eq!(queue.list(HERE).unwrap(), None);

    // Why it wasn't delivered comes along.
    let entries = screen.entries();
    let ended = entries.iter().find(|entry| entry.id == "c-ends-later");
    assert_eq!(ended.unwrap().content["reason"], "runner_unavailable");

    let ids = json!({ "ids": ["c-refused"] });
    let take = app.request(crate::app_reader::TAKE_BACK, ids);
    let reply = screen.ask(&mut app, take).await;
    assert_eq!(reply["result"], json!({"gone": ["c-refused"], "stays": {}}));
    assert_eq!(refused(&screen), [two]);
    assert_eq!(there.got(), 0, "nothing is sent by itself");
}

/// The agent changed its harness, nobody opened its chat since, and it moves
/// to another computer, which knows nothing of the earlier chat. What was never
/// delivered there is brought along before the move takes the chat's rows.
#[tokio::test(start_paused = true)]
async fn a_move_finds_undelivered_messages_from_before_a_harness_switch() {
    use crate::chat_calls::Chats;
    let mut app = App::new("chat-list");
    app.places.here.away(true);
    app.write("c-refused", "One").await;
    let queue = app.receipts.queue().clone();
    let now = since_epoch_ms();
    queue
        .unsent(HERE, "c-refused", "not_sent", None, now)
        .unwrap();
    app.switches();
    let moved = crate::moves::payload::Session {
        runner: "thalamus-harness".into(),
        harness: "opencode2".into(),
        session: super::phone_app::THERE.into(),
    };
    app.reader.bring_undelivered(&moved).await.unwrap();
    assert_eq!(queue.list(HERE).unwrap(), None);
    let (brought, _) = queue.list(&moved.session).unwrap().unwrap();
    assert_eq!(brought[0]["clientMessageId"], "c-refused", "{brought}");
}

/// An alert knows only the key of the call that sent it. The read finds it
/// among what is held and far above, and says when the chat has no such call.
#[tokio::test]
async fn going_to_a_call_by_its_key() {
    let mut app = App::new("chat-list");
    let calls = |ordinal: u64| {
        let id = format!("call_{ordinal}");
        let mut entry = message(ordinal, "assistant", "Working.");
        entry["message"]["content"] = json!([{"type": "tool_call", "tool_call_id": id,
            "tool_name": "bash", "input": {"command": "ls"}}]);
        entry["tool_times"] = json!([{"tool_call_id": id, "started_at": 1, "finished_at": 2,
            "call_key": format!("ck_{ordinal}")}]);
        entry
    };
    *app.places.here.route.entries.lock().unwrap() = (1..=900)
        .map(|ordinal| match ordinal {
            40 | 890 => calls(ordinal),
            _ => message(ordinal, "assistant", &format!("Line {ordinal}")),
        })
        .collect();
    for (key, ordinal) in [("ck_890", 890), ("ck_40", 40)] {
        let request = app.request(READ, json!({"aroundCall": key, "count": 10}));
        let (_, reply) = app.ask(request).await;
        assert!(reply["result"].is_object(), "{key}: {reply}");
        let answer: Answer = serde_json::from_value(reply["result"].clone()).unwrap();
        let mut entries = answer.entries.iter();
        let call = entries.find(|entry| entry.content.get("callKey") == Some(&json!(key)));
        assert_eq!(call.unwrap().ordinal, Some(ordinal));
        assert_eq!(answer.stretches.len(), 1);
    }
    let request = app.request(READ, json!({"aroundCall": "ck_none"}));
    let (_, reply) = app.ask(request).await;
    assert_eq!(reply["result"]["neverSeen"], json!(["ck_none"]));
}

/// Reads as an app does, and gives the answer.
async fn read(app: &mut App, extra: Value) -> Answer {
    let request = app.request(READ, extra);
    let (_, reply) = app.ask(request).await;
    assert!(reply["result"].is_object(), "{reply}");
    serde_json::from_value(reply["result"].clone()).unwrap()
}

/// The runner can say where a message stands, as every real one can.
fn finds_by_name(app: &App) {
    let groups = [
        "transcript_reads",
        "read_display_facts",
        "live_events",
        "history_display",
    ];
    let describe = &app.places.here.route.describe;
    *describe.lock().unwrap() = Some(super::describe_with(&groups));
}

fn lines(from: u64, to: u64) -> Vec<Value> {
    (from..=to)
        .map(|at| message(at, "assistant", &format!("Line {at}")))
        .collect()
}

fn shown(from: u64, to: u64) -> Vec<String> {
    (from..=to).map(|at| format!("Line {at}")).collect()
}

fn ended(arrived: &[(u64, FrameType, Value)], corr: u64) -> bool {
    arrived
        .iter()
        .any(|(at, ty, _)| *at == corr && *ty == FrameType::StreamEnd)
}

/// More messages come in at once than one look at the chat's end covers. None
/// is missing, with the watch open and after nobody had the chat open.
#[tokio::test(start_paused = true)]
async fn many_messages_at_once_leave_no_hole() {
    for (held, more) in [(100, 9), (100, 180), (0, 9), (0, 130)] {
        let mut app = App::new("chat-list");
        let route = app.places.here.route.clone();
        *route.entries.lock().unwrap() = lines(1, held);
        let mut screen = Screen::open(&mut app, json!({})).await;
        screen.take(&app.settle().await);
        route
            .entries
            .lock()
            .unwrap()
            .extend(lines(held + 1, held + more));
        route.updated_at.fetch_add(10, Ordering::Relaxed);
        route
            .emit(control(json!({"type": "message_finished", "mid": "m"})))
            .await;
        screen.take(&app.settle().await);
        let first = (held + 1).saturating_sub(30).max(1);
        assert_eq!(screen.words(), shown(first, held + more), "{held} {more}");

        app.served.cancel(screen.corr);
        app.quiet(Duration::from_secs(90)).await;
        route
            .entries
            .lock()
            .unwrap()
            .extend(lines(held + more + 1, held + more + 150));
        route.updated_at.fetch_add(10, Ordering::Relaxed);
        screen.reopen(&mut app).await;
        screen.take(&app.settle().await);
        assert_eq!(
            screen.words(),
            shown(first, held + more + 150),
            "{held} {more}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn intake_keeps_the_first_page_until_the_end() {
    for hint in [true, false] {
        let mut app = App::new("chat-list");
        let route = app.places.here.route.clone();
        super::session_facts::set_head(&route, "history_intake", json!("running"));
        let mut screen = Screen::open(&mut app, json!({})).await;
        let arrived = app.settle().await;
        screen.take(&arrived);
        assert_eq!(
            screen.held.chat().unwrap().content["historyIntake"],
            "running"
        );
        let mut told: Heard = vec![("opened", heard(&arrived, screen.corr))];
        let end = if hint { 4 } else { 700 };
        route.entries.lock().unwrap().extend(lines(4, end));
        route
            .emit(control(
                json!({"type":"message_finished","mid":format!("m{end}")}),
            ))
            .await;
        // A watch sends a heartbeat every 20 seconds, so it is never quiet
        // for the full interval between two head checks.
        tokio::time::advance(Duration::from_secs(32)).await;
        let arrived = app.settle().await;
        assert!(!ended(&arrived, screen.corr));
        screen.take(&arrived);
        assert_eq!(screen.words(), BEFORE);
        if hint {
            app.places.here.sends_here.store(true, Ordering::SeqCst);
            let send = app.request(
                crate::app_reader::SEND,
                json!({
                    "clientMessageId":"waiting-1", "text":"Please go on.", "mode":"queue"
                }),
            );
            app.send(send).await;
            let arrived = app.settle().await;
            screen.take(&arrived);
            assert_eq!(screen.words(), with(&["Please go on."]));
            assert_eq!(screen.entries().last().unwrap().state, State::Waiting);
            told.push(("waiting", heard(&arrived, screen.corr)));
        }
        route.head_extra.lock().unwrap().remove("history_intake");
        if hint {
            route
                .emit(json!({"kind":"control","runner_event":"history_intake_ended"}))
                .await;
            let arrived = app.settle().await;
            screen.take(&arrived);
            told.push(("finished", heard(&arrived, screen.corr)));
            assert_eq!(screen.words().len(), 5);
            keep_told("chat-list-import-v2", "intake", told);
        } else {
            tokio::time::advance(Duration::from_secs(32)).await;
            let arrived = app.settle().await;
            assert!(ended(&arrived, screen.corr));
            screen.reopen(&mut app).await;
            screen.take(&app.settle().await);
            assert!(screen
                .entries()
                .iter()
                .any(|entry| entry.ordinal == Some(700)));
        }
        assert!(!screen
            .held
            .chat()
            .unwrap()
            .content
            .contains_key("historyIntake"));
    }
}

/// So many messages that the reader doesn't close the hole itself: the watch
/// ends, and the app opens it anew and knows that something is missing.
#[tokio::test(start_paused = true)]
async fn a_hole_is_never_hidden() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.entries.lock().unwrap() = lines(1, 50);
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    route.entries.lock().unwrap().extend(lines(51, 700));
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m700"})))
        .await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    assert!(ended(&arrived, screen.corr), "{arrived:?}");
    screen.reopen(&mut app).await;
    screen.take(&app.settle().await);
    let runs = screen.held.runs(View::Full);
    assert_eq!(runs.len(), 2);
    assert!(runs[0].old && !runs[1].old, "{runs:?}");
    let newest = runs[1].entries.iter().filter_map(|entry| entry.text());
    assert_eq!(
        newest.map(str::to_owned).collect::<Vec<_>>(),
        shown(671, 700)
    );
}

/// A place far above what the chat's reader holds is read upwards, page by
/// page, down to the chat's beginning.
#[tokio::test(start_paused = true)]
async fn reading_on_upwards_from_far_above() {
    let mut app = App::new("chat-list");
    finds_by_name(&app);
    *app.places.here.route.entries.lock().unwrap() = lines(1, 1_800);
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let around = read(&mut app, json!({"around": "m300", "count": 20})).await;
    assert_eq!(screen.held.read(&around, 1), Taken::Done);
    for _ in 0..20 {
        let runs = screen.held.runs(View::Full);
        assert_eq!(runs.len(), 2);
        let Some(before) = runs[0].stretch.from.clone() else {
            break;
        };
        let page = read(&mut app, json!({"before": before, "count": 60})).await;
        let stretch = &page.stretches[0];
        assert!(stretch.from.as_deref().unwrap_or("") < before.as_str());
        assert_eq!(screen.held.read(&page, 1), Taken::Done);
    }
    let runs = screen.held.runs(View::Full);
    let above = runs[0].entries.iter().filter_map(|entry| entry.text());
    let above: Vec<String> = above.map(str::to_owned).collect();
    assert_eq!(above, shown(1, above.len() as u64));
    assert!((300..320).contains(&above.len()), "{}", above.len());
}

/// The runner's history begins anew under another name while the chat is open.
/// The app never gets it under the old one.
#[tokio::test(start_paused = true)]
async fn another_history_never_comes_under_the_old_name() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let before = screen.words();
    let old = screen.held.resume(View::Full).unwrap().0.to_owned();
    // The same messages stand one lower now, behind a new first one.
    let mut entries = route.entries.lock().unwrap().clone();
    for (at, entry) in entries.iter_mut().enumerate() {
        entry["ordinal"] = json!(at + 2);
    }
    entries.insert(0, message(1, "assistant", "A new beginning"));
    entries[0]["mid"] = json!("m0");
    *route.entries.lock().unwrap() = entries;
    route.history.fetch_add(1, Ordering::Relaxed);
    route.updated_at.fetch_add(10, Ordering::Relaxed);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m3"})))
        .await;
    let arrived = app.settle().await;
    screen.take(&arrived);
    assert_eq!(screen.words(), before);
    assert!(ended(&arrived, screen.corr), "{arrived:?}");

    let mut again = Screen::open(&mut app, json!({})).await;
    again.take(&app.settle().await);
    assert_ne!(again.held.resume(View::Full).unwrap().0, old);
    assert_eq!(again.words().len(), before.len() + 1);
}

/// An imported history without runs, longer than one read: a person's message
/// and an answer in turns. Every answer speaks to the person, also one that
/// ends where a read does.
#[tokio::test(start_paused = true)]
async fn an_answer_at_the_edge_of_a_read_is_in_the_simple_view() {
    let mut app = App::new("chat-list");
    let role = |at: u64| if at % 2 == 1 { "user" } else { "assistant" };
    let entries = (1..=204).map(|at| message(at, role(at), &format!("Line {at}")));
    *app.places.here.route.entries.lock().unwrap() = entries.collect();
    let mut shown = Vec::new();
    let mut before = None;
    loop {
        let mut ask = json!({"view": "simple", "count": 200});
        if let Some(before) = &before {
            ask["before"] = json!(before);
        }
        let page = read(&mut app, ask).await;
        let placed = page.entries.iter().filter(|entry| entry.ordinal.is_some());
        shown.extend(placed.map(|entry| entry.ordinal.unwrap()));
        before.clone_from(&page.stretches[0].from);
        if before.is_none() {
            break;
        }
    }
    shown.sort_unstable();
    assert_eq!(shown, (1..=204).collect::<Vec<u64>>());
}

/// The runner's history begins anew, and before the chat's reader has noticed, an
/// app asks for older messages. It gets nothing of the new history under the old
/// name, and may ask again.
#[tokio::test(start_paused = true)]
async fn a_page_of_another_history_is_refused() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.entries.lock().unwrap() = lines(1, 400);
    let mut screen = Screen::open(&mut app, json!({"count": 20})).await;
    screen.take(&app.settle().await);
    let begins = screen.held.runs(View::Full)[0].stretch.from.clone();
    *route.incarnation.lock().unwrap() = "inc-b".into();
    let mut begins = begins.unwrap();
    loop {
        let before = app.request(READ, json!({"before": begins, "count": 200}));
        let (_, reply) = app.ask(before).await;
        let Some(page) = reply.get("result") else {
            assert_eq!(reply["code"], "provider_unavailable", "{reply}");
            break;
        };
        // What was held already.
        let page: Answer = serde_json::from_value(page.clone()).unwrap();
        begins = page.stretches[0].from.clone().expect("a refusal first");
    }
}

/// More messages wait than a page's reply names. The list has all of them, and
/// none of them counts as delivered.
#[tokio::test(start_paused = true)]
async fn every_waiting_message_is_on_the_list() {
    let mut app = App::new("chat-list");
    app.places.here.away(true);
    let ids: Vec<String> = (10..35).map(|at| format!("c-{at}")).collect();
    for id in &ids {
        app.write(id, "Hello").await;
    }
    let queue = app.receipts.queue();
    assert_eq!(queue.all(HERE).unwrap().len(), ids.len());
    let mut words = app.reader.sends.words(HERE).await;
    words.retain(|id, _| ids.contains(id));
    assert_eq!(words.len(), ids.len());
    let listed = super::super::super::chat_list::waiting(&app.reader, HERE).await;
    assert_eq!(listed.unwrap().len(), ids.len());
}

/// An old message is rewritten while nobody looks at the end. Every app gets
/// the new words, and what is gone goes.
#[tokio::test(start_paused = true)]
async fn an_old_message_that_was_rewritten() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.entries.lock().unwrap() = lines(1, 180);
    let mut screen = Screen::open(&mut app, json!({"count": 200})).await;
    screen.take(&app.settle().await);
    let before = screen.held.runs(View::Full)[0].stretch.from.clone();
    if let Some(before) = before {
        let page = read(&mut app, json!({"before": before, "count": 200})).await;
        assert_eq!(screen.held.read(&page, 1), Taken::Done);
    }
    assert_eq!(screen.words().len(), 180);
    {
        let mut entries = route.entries.lock().unwrap();
        entries[19] = message(20, "assistant", "Other words");
        entries[29] = message(30, "assistant", "A new branch");
        entries[29]["mid"] = json!("m30-new");
    }
    route.history.fetch_add(1, Ordering::Relaxed);
    // A watch says something every 20 seconds, so it's never quiet for longer.
    for _ in 0..4 {
        screen.take(&app.quiet(Duration::from_secs(12)).await);
    }
    let words = screen.words();
    assert_eq!(words.len(), 180);
    assert_eq!((&*words[19], &*words[29]), ("Other words", "A new branch"));
}

/// Where the Simple view shows little, a page looks through a thousand messages
/// in two long reads. And a chat that nobody has open keeps only
/// its newest messages, without anyone losing what is on screen.
#[tokio::test(start_paused = true)]
async fn a_long_chat_with_little_to_show() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    super::say_samples::talks_by_say(&route);
    *route.entries.lock().unwrap() = lines(1, 3_000);
    let extra = json!({"view": "simple", "count": 50});
    let mut screen = Screen::open(&mut app, extra).await;
    screen.take(&app.settle().await);
    let heads = || {
        let calls = route.calls.lock().unwrap();
        calls
            .iter()
            .filter(|call| call["method"] == "session.head")
            .count()
    };
    let before = heads();
    let above = json!({"view": "simple", "before": first_place(1_500), "count": 50});
    let page = read(&mut app, above).await;
    assert_eq!(page.stretches[0].from, Some(first_place(501)));
    let asked = heads() - before;
    assert!(asked <= 6, "{asked}");

    let mut whole = Screen::open(&mut app, json!({"count": 200})).await;
    whole.take(&app.settle().await);
    let page = read(
        &mut app,
        json!({"before": first_place(2_901), "count": 200}),
    )
    .await;
    assert_eq!(whole.held.read(&page, 1), Taken::Done);
    let words = whole.words();
    assert!(words.len() > 250, "{}", words.len());
    for corr in [screen.corr, whole.corr] {
        app.served.cancel(corr);
    }
    app.quiet(Duration::from_secs(90)).await;
    assert_eq!(app.reader.chats.held(), [200]);

    let entry = message(3_001, "assistant", "Line 3001");
    route.entries.lock().unwrap().push(entry);
    whole.reopen(&mut app).await;
    whole.take(&app.settle().await);
    let mut after = words;
    after.push("Line 3001".to_owned());
    assert_eq!(whole.words(), after);
}

/// Two apps that ask for the same older entries at the same moment cost the
/// runner no more than one does.
#[tokio::test(start_paused = true)]
async fn two_apps_ask_for_the_same_older_entries() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    super::say_samples::talks_by_say(&route);
    *route.entries.lock().unwrap() = lines(1, 1_200);
    let mut screen = Screen::open(&mut app, json!({"view": "simple", "count": 50})).await;
    screen.take(&app.settle().await);
    let reads = || {
        let calls = route.calls.lock().unwrap();
        let reads = calls.iter().filter(|call| call["method"] == "session.read");
        reads
            .map(|call| call["params"]["from_ordinal"].as_u64())
            .collect::<Vec<_>>()
    };
    let before = reads().len();
    *route.read_takes.lock().unwrap() = Duration::from_millis(10);
    let above = json!({"view": "simple", "before": first_place(1_101), "count": 50});
    let asked = [
        app.send(app.request(READ, above.clone())).await,
        app.send(app.request(READ, above)).await,
    ];
    let answers = app.quiet(Duration::from_secs(5)).await;
    let from = |corr: u64| {
        let of = answers.iter().find(|(of, ..)| *of == corr);
        of.unwrap().2["result"]["stretches"][0]["from"].clone()
    };
    assert_eq!(from(asked[0]), from(asked[1]));
    let mut read = reads().split_off(before);
    let many = read.len();
    read.sort();
    read.dedup();
    // Each round also reads the few messages behind it, for calls that end there.
    assert!(many - read.len() < 10, "{many} {}", read.len());
    assert!(read.len() > 400, "{}", read.len());
}

/// Nobody has a long chat open when the runner changes one of its old messages,
/// which isn't held here any more. So nobody can say which one it was, and the
/// list gets another name: an app builds it anew instead of keeping old words.
#[tokio::test(start_paused = true)]
async fn an_old_message_that_was_rewritten_while_nobody_looked() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.entries.lock().unwrap() = lines(1, 400);
    let mut screen = Screen::open(&mut app, json!({"count": 200})).await;
    screen.take(&app.settle().await);
    for before in [first_place(301), first_place(201)] {
        read(&mut app, json!({"before": before, "count": 200})).await;
    }
    assert!(app.reader.chats.held()[0] > 200);
    let log = |screen: &Screen| screen.held.resume(View::Full).unwrap().0.to_owned();
    app.served.cancel(screen.corr);
    app.quiet(Duration::from_secs(90)).await;
    assert_eq!(app.reader.chats.held(), [200]);

    route.entries.lock().unwrap()[19] = message(20, "assistant", "Other words");
    route.history.fetch_add(1, Ordering::Relaxed);
    // What is held shows at once. The first look at the runner ends that watch, and
    // the app opens the chat anew.
    Screen::open(&mut app, json!({})).await;
    app.settle().await;
    let mut again = Screen::open(&mut app, json!({})).await;
    again.take(&app.settle().await);
    assert_ne!(log(&again), log(&screen));
}

/// What an app asks for by name is said to have never been there only when
/// that is sure.
#[tokio::test(start_paused = true)]
async fn an_entry_that_exists_is_never_called_unseen() {
    let mut app = App::new("chat-list");
    finds_by_name(&app);
    *app.places.here.route.entries.lock().unwrap() = lines(1, 400);
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let answer = read(&mut app, json!({"ids": ["m40#k0", "m9999#k0"]})).await;
    assert_eq!(answer.entries[0].text(), Some("Line 40"));
    assert_eq!(answer.entries.len(), 1);
    assert!(answer.never_seen.is_empty(), "{:?}", answer.never_seen);
    // The whole chat was looked through for this one.
    let answer = read(&mut app, json!({"around": "nobody"})).await;
    assert_eq!(answer.never_seen, ["nobody"]);
}

/// Going to a message brings it, though what follows it would fill an answer.
#[tokio::test(start_paused = true)]
async fn the_place_asked_for_is_in_the_answer() {
    let mut app = App::new("chat-list");
    finds_by_name(&app);
    let long = "x".repeat(100_000);
    let mut entries = lines(1, 400);
    for at in (41..=60).chain(381..=400) {
        entries[at as usize - 1] = message(at, "assistant", &long);
    }
    *app.places.here.route.entries.lock().unwrap() = entries;
    for name in ["m40", "m380"] {
        let answer = read(&mut app, json!({"around": name, "count": 30})).await;
        let is_it = |entry: &&Entry| entry.message.as_deref() == Some(name);
        let entry = answer.entries.iter().find(is_it);
        let entry = entry.unwrap_or_else(|| panic!("{name}: {:?}", answer.stretches));
        assert!(answer.stretches[0].covers(&entry.place));
    }
}

/// The rest of long words can be read wherever the message stands.
#[tokio::test(start_paused = true)]
async fn the_rest_of_long_words_far_above() {
    let mut app = App::new("chat-list");
    finds_by_name(&app);
    let long = "word ".repeat(40_000);
    let mut entries = lines(1, 400);
    entries[39] = message(40, "assistant", &long);
    *app.places.here.route.entries.lock().unwrap() = entries;
    let answer = read(&mut app, json!({"around": "m40", "count": 10})).await;
    let entry = answer.entries.iter().find(|entry| entry.id == "m40#k0");
    let entry = entry.unwrap();
    let start = entry.text().unwrap().len();
    assert!(start < long.len());
    let request = app.request(READ, json!({"text": "m40#k0", "from": start}));
    let (_, reply) = app.ask(request).await;
    assert_eq!(reply["result"]["text"], long[start..], "{reply}");
}

/// The connection breaks while words are written, and the first try to go on
/// fails after it was made. The words stay on the screen.
#[tokio::test(start_paused = true)]
async fn words_stay_while_there_is_trouble() {
    let mut app = App::new("chat-list");
    let place = app.places.here.clone();
    let route = place.route.clone();
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    route.emit(words("m4", "The logs are ")).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&["The logs are "]));
    // It can be subscribed to, and answers no read.
    route.unavailable.store(true, Ordering::Relaxed);
    let feed = route.senders.lock().unwrap().last().unwrap().clone();
    let gone = super::ReadError::new("provider_unavailable", "Broca route lost");
    feed.send(Err(gone)).await.unwrap();
    for _ in 0..12 {
        screen.take(&app.quiet(Duration::from_millis(100)).await);
        assert!(screen.words().len() >= 4, "{:?}", screen.words());
    }
}

/// A runner can end the live feed and ask to be followed anew while the chat
/// goes on, as Third-Party Harnesses does when Claude Code rewrites its newest
/// message. The words stay, the reply goes on, and the chat never says that
/// there is trouble.
#[tokio::test(start_paused = true)]
async fn a_feed_the_runner_wants_followed_anew_is_no_trouble() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    route.emit(words("m4", "The logs are ")).await;
    screen.take(&app.settle().await);
    let feed = route.senders.lock().unwrap().last().unwrap().clone();
    let anew = super::ReadError::new(super::REATTACH, "subscription source changed; reattach");
    feed.send(Err(anew)).await.unwrap();
    for at in 0..20 {
        // Followed again, the runner sends the open message from its start.
        if at == 5 {
            assert_eq!(route.attaches.load(Ordering::Relaxed), 2);
            route.emit(words("m4", "The logs are ")).await;
        }
        screen.take(&app.quiet(Duration::from_millis(100)).await);
        let chat = &screen.held.chat().unwrap().content;
        assert!(chat.get("trouble").is_none(), "{chat:?}");
        assert!(screen.words().len() >= 4, "{:?}", screen.words());
    }
    route.emit(words("m4", "clean.")).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words(), with(&["The logs are clean."]));
}

/// A turn that ended because its chat's scope ended for good, as Model Runner
/// recorded it (`broca-scope-ended-v1`): as an error with the code
/// `scope_ended`, and as it ended before, interrupted with that reason. The
/// call that waited never ran and stands there as failed.
#[tokio::test(start_paused = true)]
async fn a_turn_whose_scope_ended_says_why() {
    super::antigravity_samples::keeps_checksums("broca-scope-ended-v1", "f75ab1e6", 9);
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let recorded = |name: &str| {
        let file = folder.join("tests/data/broca-scope-ended-v1").join(name);
        std::fs::read_to_string(file).unwrap()
    };
    let run = "sample-scope-ended-run";
    let now = json!({"runId": run, "state": "error", "reason": "error",
        "awaits": {"party": "nobody", "sinceMs": 1_800_000_000_000u64},
        "error": {"class": "permanent", "providerCode": "scope_ended"}});
    let before = json!({"runId": run, "state": "interrupted", "reason": "scope_ended"});
    for (case, expected) in [("now", now), ("before", before)] {
        let mut app = App::new("scope-ended");
        let route = app.places.here.route.clone();
        let head: Value =
            serde_json::from_str(&recorded(&format!("{case}.session.head.reply.json"))).unwrap();
        let head = &head["result"];
        route.entries.lock().unwrap().clear();
        *route.run_state.lock().unwrap() = json!({"run_id": run, "state": "active"});
        let mut screen = Screen::open(&mut app, json!({})).await;
        screen.take(&app.settle().await);

        // The recording has no page, so its messages are built from the frames.
        let frames = recorded(&format!("{case}.session.subscribe.frames.jsonl"));
        let mut result = Value::Null;
        for frame in frames.lines() {
            let frame: Value = serde_json::from_str(frame).unwrap();
            if frame["unit"]["type"] == "tool_result" {
                result = frame["unit"]["result"].clone();
            }
            route.emit(frame).await;
        }
        result["type"] = json!("tool_result");
        let mut entries = vec![
            message(1, "user", "Look it up."),
            message(2, "assistant", ""),
            message(3, "tool", ""),
        ];
        entries[1]["message"]["content"] = json!([{"type": "tool_call",
            "tool_call_id": "look-up", "tool_name": "work", "input": {}}]);
        entries[2]["message"]["content"] = json!([result]);
        for (entry, id) in entries.iter_mut().zip(["5", "6", "10"]) {
            entry["mid"] = json!(format!("g0000000000000001.{id}"));
            entry["run"] = json!({"run_id": run, "episode": "e", "final": id == "10"});
        }
        *route.entries.lock().unwrap() = entries;
        *route.run_state.lock().unwrap() = head["last_run_state"].clone();
        if let Some(error) = head.get("last_run_error") {
            super::session_facts::set_head(&route, "last_run_error", error.clone());
        }
        screen.take(&app.settle().await);

        let chat = &screen.held.chat().unwrap().content;
        assert_eq!(chat["lastRun"], expected, "{case}");
        let runs = screen.held.runs(View::Full);
        let mut entries = runs.iter().flat_map(|run| run.entries.iter());
        let call = entries.find(|entry| entry.kind == Kind::Call).unwrap();
        assert_eq!(call.state, State::Failed, "{case}: {call:?}");
    }
}

/// After a restart a runner is asked for dozens of chats at once and turns most
/// away. Their apps aren't refused for it, since the chat asks again by itself;
/// only when that takes too long do they hear why.
#[tokio::test(start_paused = true)]
async fn a_busy_runner_is_asked_again_before_an_app_is_refused() {
    let busy = subc_protocol::ErrorBody {
        code: "transient".into(),
        message: "bounded runner queue full".into(),
        detail: None,
    };
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.refusal.lock().unwrap() = Some(busy.clone());
    let mut screen = Screen::open(&mut app, json!({})).await;
    let arrived = app.quiet(Duration::from_secs(3)).await;
    assert!(arrived.is_empty(), "{arrived:?}");
    *route.refusal.lock().unwrap() = None;
    screen.take(&app.quiet(Duration::from_secs(3)).await);
    assert!(!screen.entries().is_empty());

    let mut app = App::new("chat-list");
    *app.places.here.route.refusal.lock().unwrap() = Some(busy);
    Screen::open(&mut app, json!({})).await;
    let arrived = app.quiet(Duration::from_secs(30)).await;
    let (_, end, refused) = arrived.last().unwrap();
    assert_eq!(*end, FrameType::Error, "{arrived:?}");
    assert_eq!(refused["code"], "provider_unavailable");
}

/// The agents of this computer: one list, and a word when it changed.
struct OneAgent(Mutex<Vec<Current>>, watch::Sender<u64>);

struct Said(watch::Receiver<u64>, bool);

#[async_trait]
impl Agents for OneAgent {
    async fn current(&self) -> Result<Vec<Current>, CallFailure> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn changes(&self) -> Result<Box<dyn Changes>, CallFailure> {
        Ok(Box::new(Said(self.1.subscribe(), false)))
    }
}

#[async_trait]
impl Changes for Said {
    async fn next(&mut self) -> Option<()> {
        if std::mem::replace(&mut self.1, true) {
            self.0.changed().await.ok()?;
        }
        Some(())
    }
}

fn one_agent() -> Arc<OneAgent> {
    let chat = serde_json::from_value(json!({"harness": "broca", "session": HERE})).unwrap();
    Arc::new(OneAgent(Mutex::new(vec![chat]), watch::channel(0).0))
}

/// An agent's chat is read in before anybody opens it, without the words of a
/// reply. An app that opens it gets it from memory, while the runner can't even
/// be asked, and hears a reply's words from then on.
#[tokio::test(start_paused = true)]
async fn an_agents_chat_is_ready_before_anybody_opens_it() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.entries.lock().unwrap() = lines(1, 1_200);
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "transcript_reads",
        "read_display_facts",
        "live_events",
        "subscribe_lanes",
    ]));
    let agents = one_agent();
    let keeper = ready::start(app.reader.clone(), agents.clone());
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(*route.words.lock().unwrap(), [false]);
    let held = app.reader.chats.held();
    assert!(held[0] >= 1_000, "{held:?}");

    let more = message(1_201, "assistant", "Done meanwhile.");
    route.entries.lock().unwrap().push(more);
    route
        .emit(control(json!({"type": "message_finished", "mid": "m1201"})))
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    app.places.here.away(true);
    let mut screen = Screen::open(&mut app, json!({"count": 50})).await;
    screen.take(&app.settle().await);
    assert_eq!(screen.words().len(), 50);
    assert_eq!(screen.words().last().unwrap(), "Done meanwhile.");
    let first = screen.entries()[0].place.clone();
    let page = app.request(READ, json!({"before": first, "count": 200}));
    let (_, page) = app.ask(page).await;
    assert_eq!(page["result"]["entries"].as_array().unwrap().len(), 200);
    app.places.here.away(false);
    screen.take(&app.quiet(Duration::from_secs(5)).await);
    assert_eq!(*route.words.lock().unwrap(), [false, true]);

    // A minute after the last app closed it, it is followed without words again.
    app.served.cancel(screen.corr);
    app.quiet(Duration::from_secs(70)).await;
    assert_eq!(*route.words.lock().unwrap(), [false, true, false]);
    assert!(app.reader.chats.held()[0] >= 1_000);

    // An agent that is gone has its chat rest, as every other one.
    agents.0.lock().unwrap().clear();
    agents.1.send_replace(1);
    app.quiet(Duration::from_secs(70)).await;
    assert_eq!(app.reader.chats.held(), [200]);
    keeper.abort();
}

/// What stays ready of a long chat is what comes after its sealed part. Where
/// nothing is sealed, it is the newest messages and not the whole chat.
#[tokio::test(start_paused = true)]
async fn a_chat_stays_ready_down_to_its_sealed_part() {
    for (sealed, at_least) in [
        (None, 1_000),
        (Some(0), 1_000),
        (Some(2_900), 100),
        (Some(1_500), 1_500),
    ] {
        let app = App::new("chat-list");
        let route = app.places.here.route.clone();
        *route.entries.lock().unwrap() = lines(1, 3_000);
        if let Some(sealed) = sealed {
            let mut head = route.head_extra.lock().unwrap();
            head.insert("sealed_through".into(), json!(sealed));
        }
        *route.describe.lock().unwrap() = Some(describe_with(&[
            "transcript_reads",
            "read_display_facts",
            "live_events",
            "subscribe_lanes",
        ]));
        let keeper = ready::start(app.reader.clone(), one_agent());
        tokio::time::sleep(Duration::from_secs(5)).await;
        let held = app.reader.chats.held()[0];
        assert!(
            (at_least..at_least + 500).contains(&held),
            "{sealed:?}: {held}"
        );
        keeper.abort();
    }
}

/// A runner that can't leave out the words isn't followed for nobody.
#[tokio::test(start_paused = true)]
async fn a_chat_is_not_kept_ready_where_every_word_would_come() {
    let app = App::new("chat-list");
    let keeper = ready::start(app.reader.clone(), one_agent());
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(app.places.here.route.attaches.load(Ordering::Relaxed), 0);
    keeper.abort();
}

/// A notice that rode a call's result stands on an older page from its first read,
/// although the page itself brings it here. Nobody is told of it later: the page
/// isn't among the messages held.
#[tokio::test]
async fn an_older_page_shows_its_notices_at_once() {
    use super::simple_samples::{call, chat, entry, person};
    let mut entries = vec![entry(
        1,
        json!({"role": "assistant", "content": [call("c1", "bash", json!({"command": "make"}))]}),
    )];
    entries[0]["tool_times"] = json!([{"tool_call_id": "c1", "call_key": "k1",
        "started_at": 1_000, "finished_at": 1_001, "outcome": "ok", "output_bytes": 4}]);
    let output = json!({"kind": "text", "text": "done"});
    entries.push(entry(
        2,
        json!({"role": "tool", "content": [
            {"type": "tool_result", "tool_call_id": "c1", "is_error": false, "output": output}]}),
    ));
    entries[1]["notices"] = json!([{"part": 0, "call_key": "k1", "send_id": "bash-1",
        "sender": "aft", "text": "A command ended.", "delivered_as": "tool_result"}]);
    entries.extend((3..=3_000).map(|at| person(at, "Go on.")));
    let c = chat(true, entries).await;
    let ask = json!({"session": "alfonso:head", "harness": "broca", "count": 20,
        "before": first_place(10)});
    let page = crate::app_reader::chat_list::read(&c.app, &ask)
        .await
        .unwrap();
    let entries = page["entries"].as_array().unwrap();
    let texts: Vec<&Value> = entries
        .iter()
        .map(|entry| &entry["content"]["text"])
        .collect();
    assert!(texts.contains(&&json!("A command ended.")), "{texts:?}");
}

/// A runner tells a reader that joins while a tool runs the step's words again,
/// though their reply is stored by then. They show once, as they are stored.
#[tokio::test(start_paused = true)]
async fn the_words_of_a_stored_reply_told_again_show_once() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    store(&app, message(4, "assistant", "I look at the page."));
    {
        let mut entries = route.entries.lock().unwrap();
        let reply = entries.last_mut().unwrap();
        let content = reply["message"]["content"].as_array_mut().unwrap();
        content.insert(0, json!({"type": "reasoning", "text": "Where is it?"}));
        content.push(
            json!({"type": "tool_call", "tool_call_id": "c1", "tool_name": "bash",
            "input": {"command": "make"}}),
        );
        reply["tool_times"] = json!([{"tool_call_id": "c1", "call_key": "k1",
            "started_at": 4_000}]);
    }
    *route.run_state.lock().unwrap() = json!({"run_id": "r1", "state": "active"});
    let mut screen = Screen::open(&mut app, json!({})).await;
    screen.take(&app.settle().await);
    let delta = |kind: &str, part: &str, words: &str| {
        let event = json!({"type": kind, "mid": "m4", "part": part, "delta": words});
        json!({"kind": "display", "event": event})
    };
    for event in [
        reset(),
        delta("reasoning_delta", "0", "Where is it?"),
        delta("text_delta", "1", "I look at the page."),
    ] {
        route.emit(event).await;
    }
    screen.take(&app.settle().await);
    let of_reply = |screen: &Screen| -> Vec<(Kind, State)> {
        let entries = screen.entries();
        let own = entries
            .iter()
            .filter(|entry| entry.message.as_deref() == Some("m4"));
        own.map(|entry| (entry.kind, entry.state)).collect()
    };
    let once = [
        (Kind::Thinking, State::Settled),
        (Kind::Passage, State::Settled),
        (Kind::Call, State::Running),
    ];
    assert_eq!(of_reply(&screen), once);
    screen.take(&app.quiet(Duration::from_secs(5)).await);
    assert_eq!(of_reply(&screen), once);
}

/// What the Simple view shows of messages far up is kept once it was found. After
/// the runner changed a stored message it is read anew.
#[tokio::test(start_paused = true)]
async fn a_message_changed_far_up_is_read_anew() {
    let mut app = App::new("chat-list");
    let route = app.places.here.route.clone();
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "transcript_reads",
        "read_display_facts",
        "live_events",
        "history_display",
        "session_outline",
    ]));
    let mut entries = lines(1, 1_200);
    for at in (50..=1_200).step_by(50) {
        entries[at - 1] = message(at as u64, "user", &format!("Question {at}"));
    }
    *route.entries.lock().unwrap() = entries;
    let mut screen = Screen::open(&mut app, json!({"view": "simple", "count": 30})).await;
    screen.take(&app.settle().await);
    let above = json!({"view": "simple", "before": first_place(501), "count": 5});
    let words = |answer: &Answer| -> Vec<String> {
        let stored = answer
            .entries
            .iter()
            .filter(|entry| entry.ordinal.is_some());
        let words = stored.map(|entry| entry.content["text"].as_str().unwrap().to_owned());
        words.collect()
    };
    let outlines = || {
        let calls = route.calls.lock().unwrap();
        let asked = calls
            .iter()
            .filter(|call| call["method"] == "session.outline");
        asked.count()
    };
    let before = words(&read(&mut app, above.clone()).await);
    assert_eq!(before.last().unwrap(), "Question 500");
    let asked = outlines();
    assert!(asked > 0);
    assert_eq!(words(&read(&mut app, above.clone()).await), before);
    assert_eq!(outlines(), asked);

    route.entries.lock().unwrap()[499] = message(500, "user", "Another question");
    route.history.fetch_add(1, Ordering::Relaxed);
    // A watch says something every 20 seconds, so it's never quiet for longer.
    for _ in 0..10 {
        screen.take(&app.quiet(Duration::from_secs(12)).await);
    }
    let after = words(&read(&mut app, above).await);
    assert_eq!(after.last().unwrap(), "Another question");
    assert_eq!(after.len(), before.len());
}
