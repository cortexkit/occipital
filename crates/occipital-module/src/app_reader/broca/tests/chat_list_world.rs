//! Chats in which everything happens at random: words, stored messages, calls
//! and their ends, records and files that come early or late, a module's
//! notices, a runner that goes away. A list that lived through it has to say
//! what a list says that is made afterwards.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};

use super::chat_list_samples::record;
use super::simple_samples::{call, chat, entry, person, wake, Chat};
use super::tool_display_samples::pin;
use crate::app_reader::{chat_list, AppReader};
use crate::display::app::Hint;

/// The numbers of one chat: the same ones for the same seed.
pub(super) struct Dice(u64);

impl Dice {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(super) fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    pub(super) fn odds(&mut self, of: u64) -> bool {
        self.roll(of) == 0
    }
}

struct World {
    c: Chat,
    dice: Dice,
    /// What is still to come for a call that is stored: its record, a notice
    /// with its result.
    later: Vec<Later>,
    log: Vec<String>,
    /// The history's version before any message was rewritten.
    rewritten: u64,
}

enum Later {
    Record(&'static str, String),
    Files(String),
    Notice(String),
}

const TOOLS: [(&str, char); 4] = [
    ("say", 's'),
    ("ask", 'a'),
    ("bash", 'b'),
    ("peer_send", 'c'),
];

impl World {
    async fn pause(&mut self) {
        let most = [1, 8, 40, 150][self.dice.roll(4) as usize];
        tokio::time::sleep(Duration::from_millis(self.dice.roll(most))).await;
    }

    async fn tell(&self, kind: &str, event: Value) {
        let senders = self.c.route.senders.lock().unwrap().clone();
        for sender in senders {
            let sent = json!({"kind": kind, "event": event});
            let _ = sender.try_send(Ok(sent));
        }
    }

    fn store(&mut self, make: impl FnOnce(u64) -> Value) -> (u64, String) {
        let mut entries = self.c.route.entries.lock().unwrap();
        let ordinal = entries.len() as u64 + 1;
        let made = make(ordinal);
        let mid = made["mid"].as_str().unwrap().to_owned();
        entries.push(made);
        self.c.route.updated_at.fetch_add(10, Ordering::Relaxed);
        (ordinal, mid)
    }

    fn change(&self, ordinal: u64, change: impl FnOnce(&mut Value)) {
        let mut entries = self.c.route.entries.lock().unwrap();
        change(&mut entries[ordinal as usize - 1]);
        self.c.route.updated_at.fetch_add(10, Ordering::Relaxed);
    }

    async fn stored(&mut self, make: impl FnOnce(u64) -> Value) -> (u64, String) {
        let (ordinal, mid) = self.store(make);
        self.log.push(format!("stored {ordinal}"));
        self.tell("control", json!({"type": "message_finished", "mid": mid}))
            .await;
        (ordinal, mid)
    }

    /// A reply is written, stored, and its calls run.
    async fn step(&mut self) {
        let next = self.c.route.entries.lock().unwrap().len() as u64 + 1;
        let mid = entry(next, json!({"role": "assistant", "content": []}))["mid"].clone();
        let mut text = String::new();
        for word in 0..self.dice.roll(4) {
            let delta = format!("Word {next}-{word}. ");
            text.push_str(&delta);
            self.tell(
                "display",
                json!({"type": "text_delta", "mid": mid, "delta": delta}),
            )
            .await;
            self.pause().await;
        }
        let mut content = Vec::new();
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
        let mut calls = Vec::new();
        for at in 0..self.dice.roll(4) {
            let (tool, digit) = TOOLS[self.dice.roll(4) as usize];
            let id = format!("c{next}_{at}");
            let input = match tool {
                "say" => json!({"text": format!("Said {id}."), "level": "chat"}),
                "ask" => json!({"question": format!("Really {id}?")}),
                _ => json!({"message": id}),
            };
            content.push(call(&id, tool, input));
            calls.push((id, tool, digit));
        }
        let times = |done: usize| -> Value {
            let of = calls.iter().enumerate().map(|(at, (id, tool, digit))| {
                let mut times = json!({"tool_call_id": id, "call_key": format!("k_{id}"),
                    "started_at": next * 1_000 + 1, "schema_pin": pin(tool, *digit)});
                if at < done {
                    times["finished_at"] = json!(next * 1_000 + 2 + at as u64);
                    times["outcome"] = json!("ok");
                    times["output_bytes"] = json!(4);
                }
                times
            });
            of.collect()
        };
        let message = json!({"role": "assistant", "content": content});
        let say = calls.iter().any(|(_, tool, _)| *tool == "say");
        let (ordinal, _) = self
            .stored(|ordinal| {
                let mut made = entry(ordinal, message);
                made["run"] = json!({"run_id": "run_w", "episode": "1", "final": false});
                made["reply_method"] = json!(if say { "say" } else { "text" });
                if !calls.is_empty() {
                    made["tool_times"] = times(0);
                }
                made
            })
            .await;
        for (done, (id, tool, _)) in calls.iter().enumerate() {
            let key = format!("k_{id}");
            self.tell(
                "control",
                json!({"type": "tool_started", "mid": mid, "tool_call_id": id,
                "call_key": key, "name": tool, "arguments": "{}", "started_at": next * 1_000 + 1}),
            )
            .await;
            if self.dice.odds(2) {
                self.late(tool, &key);
            }
            self.pause().await;
            self.some_later().await;
            self.change(ordinal, |entry| entry["tool_times"] = times(done + 1));
            self.tell(
                "control",
                json!({"type": "tool_finished", "mid": mid, "tool_call_id": id,
                "call_key": key, "outcome": "ok", "output_bytes": 4,
                "finished_at": next * 1_000 + 2 + done as u64}),
            )
            .await;
            self.pause().await;
        }
        if calls.is_empty() {
            return;
        }
        let results: Vec<Value> = calls
            .iter()
            .map(|(id, ..)| {
                json!({"type": "tool_result", "tool_call_id": id, "is_error": false,
                    "output": {"kind": "text", "text": "done"}})
            })
            .collect();
        self.stored(|ordinal| entry(ordinal, json!({"role": "tool", "content": results})))
            .await;
        for (id, tool, _) in &calls {
            if self.dice.odds(2) {
                self.late(tool, &format!("k_{id}"));
            }
            if self.dice.odds(3) {
                self.later.push(Later::Notice(format!("k_{id}")));
            }
        }
    }

    fn late(&mut self, tool: &str, key: &str) {
        let is_there = |later: &Later| match later {
            Later::Record(_, held) | Later::Files(held) => held == key,
            Later::Notice(_) => false,
        };
        if self.later.iter().any(is_there) || self.log.iter().any(|line| line.ends_with(key)) {
            return;
        }
        self.later.push(match tool {
            "say" => Later::Files(key.to_owned()),
            "ask" => Later::Record("ask", key.to_owned()),
            "peer_send" => Later::Record("peer_send", key.to_owned()),
            _ => return,
        });
    }

    async fn some_later(&mut self) {
        while !self.later.is_empty() && self.dice.odds(2) {
            let at = self.dice.roll(self.later.len() as u64) as usize;
            self.one_later(at).await;
        }
    }

    async fn one_later(&mut self, at: usize) {
        let key = match self.later.swap_remove(at) {
            Later::Record(tool, key) => {
                let (digit, body) = match tool {
                    "ask" => (
                        'a',
                        json!({"action": "create", "askId": "ask_1111111111111111",
                        "durationMs": 200, "outcome": "success"}),
                    ),
                    _ => (
                        'c',
                        json!({"durationMs": 281, "messageId": "pm_2222222222222222",
                        "outcome": "success", "state": "sent",
                        "toAgent": "agent_a1a1a1a1a1a1a1a1"}),
                    ),
                };
                record(&self.c, tool, digit, &key, body);
                key
            }
            Later::Files(key) => {
                let file = json!({"kind": "file", "artifact": "art_0000000000000009",
                    "mime": "image/png", "name": "banner.png", "byteCount": 3_592});
                let write = super::say_video_samples::message_record(&key, vec![file]);
                let writer = subc_protocol::Principal::Reserved {
                    module_id: "prefrontal".into(),
                };
                self.c.store.write(&writer, &write, 1).unwrap();
                key
            }
            Later::Notice(key) => {
                self.log.push(format!("notice for {key}"));
                self.tell(
                    "control",
                    json!({"type": "notice_delivered", "mid": "m1", "part": 0,
                    "call_key": key, "send_id": format!("send_{key}"), "sender": "magic-context",
                    "text": format!("A notice for {key}."), "delivered_as": "tool_result"}),
                )
                .await;
                return;
            }
        };
        self.log.push(format!("kept for {key}"));
        let _ = self.c.hints.send(Hint::Write {
            runner: "broca".into(),
            call_key: key,
        });
    }

    async fn happens(&mut self) {
        match self.dice.roll(13) {
            0..=4 => self.step().await,
            5 | 6 => {
                self.stored(|ordinal| person(ordinal, &format!("Question {ordinal}")))
                    .await;
            }
            7 => {
                self.stored(|ordinal| wake(ordinal, "inbox-send_0000000000000002"))
                    .await;
            }
            8 => {
                self.log.push("the events broke off".into());
                let senders = std::mem::take(&mut *self.c.route.senders.lock().unwrap());
                for sender in senders {
                    let gone = super::ReadError::new("provider_unavailable", "Broca route lost");
                    let _ = sender.try_send(Err(gone));
                }
            }
            9 => {
                self.log.push("the runner was away".into());
                self.c.route.unavailable.store(true, Ordering::Relaxed);
                self.pause().await;
                self.c.route.unavailable.store(false, Ordering::Relaxed);
            }
            // Once in a chat: the second time, older messages are compared only
            // half a minute later.
            10 if self.c.route.history.load(Ordering::Relaxed) == self.rewritten => {
                let stored = self.c.route.entries.lock().unwrap().len() as u64;
                let ordinal = 1 + self.dice.roll(stored);
                self.log.push(format!("rewrote {ordinal}"));
                self.change(ordinal, |entry| {
                    let content = &mut entry["message"]["content"];
                    if content[0]["type"] == "text" {
                        content[0]["text"] = json!("It says something else now.");
                    }
                });
                self.c.route.history.fetch_add(1, Ordering::Relaxed);
            }
            _ => self.some_later().await,
        }
        self.pause().await;
    }
}

/// The chat as an app reads it, without what differs between two lists that
/// say the same.
async fn says(app: &std::sync::Arc<AppReader>) -> Vec<Value> {
    let ask = json!({"session": "alfonso:head", "harness": "broca", "count": 200});
    let Ok(answer) = chat_list::read(app, &ask).await else {
        return Vec::new();
    };
    let mut entries = answer["entries"].as_array().cloned().unwrap_or_default();
    entries.retain(|entry| entry["kind"] != "chat");
    for entry in &mut entries {
        entry.as_object_mut().unwrap().remove("rev");
        // A notice that came with a call's result keeps standing where it was
        // first shown: below what was on the screen of its step.
        if entry["id"].as_str().unwrap().starts_with("rode/") {
            entry["place"] = json!(&entry["place"].as_str().unwrap()[..10]);
        }
    }
    entries.sort_by_key(|entry| (entry["place"].to_string(), entry["id"].to_string()));
    entries
}

async fn live(seed: u64) {
    let c = chat(false, vec![person(1, "Is the page ready?")]).await;
    let mut world = World {
        c,
        dice: Dice::new(seed),
        later: Vec::new(),
        log: Vec::new(),
        rewritten: 0,
    };
    world.rewritten = world.c.route.history.load(Ordering::Relaxed);
    assert_eq!(says(&world.c.app).await.len(), 1);
    for _ in 0..14 {
        world.happens().await;
    }
    while !world.later.is_empty() {
        world.one_later(0).await;
    }
    let begun = std::time::Instant::now();
    let mut held = Vec::new();
    let mut fresh = Vec::new();
    while begun.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        held = says(&world.c.app).await;
        fresh = says(&world.c.reader()).await;
        if held == fresh {
            return;
        }
    }
    let of = |list: &[Value], other: &[Value]| -> String {
        let only = list.iter().filter(|entry| !other.contains(entry));
        only.map(|entry| format!("  {entry}\n")).collect()
    };
    panic!(
        "seed {seed}: {}\nonly in the list that lived:\n{}only in the new one:\n{}",
        world.log.join(", "),
        of(&held, &fresh),
        of(&fresh, &held)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_lived_through_it_says_what_a_new_one_says() {
    let from = std::env::var("CHAT_WORLD_FROM").map_or(1, |from| from.parse().unwrap());
    let many = std::env::var("CHAT_WORLD_MANY").map_or(12, |many| many.parse().unwrap());
    let chats: Vec<_> = (from..from + many)
        .map(|seed| tokio::spawn(live(seed)))
        .collect();
    let mut failed = Vec::new();
    for chat in chats {
        if let Err(error) = chat.await {
            failed.push(error.to_string());
        }
    }
    assert!(failed.is_empty(), "{} of {many} chats", failed.len());
}
