//! The chat list as an app gets it: over a route, from the module's own
//! reader, kept by the app's rule.

use std::collections::HashMap;
use std::time::Duration;

use occipital_chat_list::{Answer, Entry, Held, Kind, State, Taken, View};
use serde_json::{json, Value};
use subc_protocol::FrameType;

use super::event_cases::{control, message, words, App, HERE};
use crate::app_reader::chat_list::{READ, WATCH};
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
/// screen, with its words. One that still waits stays.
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
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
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

    let ids = json!({ "ids": ["c-refused", "c-waits", "c-never"] });
    let take = app.request(crate::app_reader::TAKE_BACK, ids);
    let (_, reply) = app.ask(take).await;
    assert_eq!(reply["result"], json!({ "gone": ["c-refused", "c-never"] }));
    screen.take(&app.settle().await);
    assert_eq!(last(&screen), [waits]);
    let words = app.receipts.words(HERE, 1).unwrap();
    assert_eq!(words.keys().collect::<Vec<_>>(), ["c-waits"]);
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
