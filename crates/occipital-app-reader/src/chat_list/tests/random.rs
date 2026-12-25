//! Random chats of a made-up runner whose reads come late. Its events and its
//! store are never in step: a message can be stored, and the next step begun,
//! before the list has read anything.

use super::*;

/// The numbers of one chat: the same ones for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    fn odds(&mut self, of: u64) -> bool {
        self.roll(of) == 0
    }
}

/// How the runner tells the blocks of a step.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tells {
    /// All of them before the first word.
    Together,
    /// Each one as it begins.
    OneByOne,
    /// Never: thinking, then text, then calls.
    Never,
}

/// What happens, in its order: the store changes, or an event is sent.
enum Happens {
    Stored(Value),
    /// A call of a stored reply got its times.
    Times(String, Value),
    Notice(String, Map<String, Value>),
    Event(Value),
}

struct Script {
    dice: Dice,
    tells: Tells,
    out: Vec<Happens>,
    ordinal: u64,
    clock: u64,
}

impl Script {
    fn event(&mut self, kind: &str, event: Value) {
        let sent = json!({"kind": kind, "event": event});
        self.out.push(Happens::Event(sent));
    }

    fn store(&mut self, mut entry: Value, turn: Option<&str>) -> String {
        self.ordinal += 1;
        let mid = entry["mid"].as_str().unwrap().to_owned();
        entry["ordinal"] = json!(self.ordinal);
        entry["written_at"] = json!(self.ordinal);
        if let Some(turn) = turn {
            entry["run"] = json!({"run_id": turn, "episode": "1", "final": false});
        }
        self.event("control", json!({"type": "message_started", "mid": mid}));
        self.out.push(Happens::Stored(entry));
        self.event("control", json!({"type": "message_finished", "mid": mid}));
        mid
    }

    fn person(&mut self, turn: Option<&str>) {
        let mid = format!("p{}", self.ordinal + 1);
        let text = format!("Question {}", self.ordinal + 1);
        self.store(
            json!({"mid": mid, "message": {"role": "user",
                "content": [{"type": "text", "text": text}]}}),
            turn,
        );
    }

    fn turn(&mut self, number: u64) {
        let turn = format!("run_{number}");
        if self.dice.odds(2) {
            self.person(Some(&turn));
            self.event("control", json!({"type": "run_started", "run_id": turn}));
        } else {
            self.event("control", json!({"type": "run_started", "run_id": turn}));
            self.person(Some(&turn));
        }
        for step in 0..=self.dice.roll(3) {
            self.step(&turn, &format!("r{number}-{step}"));
            // The person writes while the agent works.
            for _ in 0..self.dice.roll(3).saturating_sub(1) {
                self.person(Some(&turn));
            }
        }
        self.event(
            "control",
            json!({"type": "run_finished", "run_id": turn, "reason": "completed"}),
        );
    }

    fn step(&mut self, turn: &str, mid: &str) {
        let mut blocks: Vec<(&str, String)> = Vec::new();
        if self.dice.odds(2) {
            blocks.push(("reasoning", String::new()));
        }
        if self.dice.odds(2) {
            blocks.push(("text", String::new()));
        }
        for call in 0..self.dice.roll(4) {
            blocks.push(("tool_call", format!("{mid}-c{call}")));
        }
        if blocks.is_empty() {
            blocks.push(("text", String::new()));
        }
        let tells = self.tells;
        let announce = |script: &mut Self, order: usize, (kind, call): &(&str, String)| {
            let mut event = json!({"type": "block_started", "mid": mid, "order": order,
                "kind": kind});
            if *kind == "tool_call" {
                event["tool_call_id"] = json!(call);
                event["name"] = json!("work");
            }
            script.event("display", event);
        };
        if tells == Tells::Together {
            for (order, block) in blocks.iter().enumerate() {
                announce(self, order, block);
            }
        }
        let mut content = Vec::new();
        for (order, block) in blocks.iter_mut().enumerate() {
            if tells == Tells::OneByOne {
                announce(self, order, block);
            }
            let (kind, text) = block;
            let told = |script: &mut Self, mut event: Value| {
                event["mid"] = json!(mid);
                event["part"] = json!(order.to_string());
                if tells != Tells::Never {
                    event["order"] = json!(order);
                }
                script.event("display", event);
            };
            if *kind == "tool_call" {
                // Without orders, a call told by its input would pass one
                // that isn't, so such a runner tells none.
                if tells != Tells::Never && self.dice.odds(2) {
                    let event = json!({"type": "tool_input_delta", "delta": "{}",
                        "tool_call_id": text, "tool_name": "work"});
                    told(self, event);
                }
                content.push(json!({"type": "tool_call", "tool_call_id": text,
                    "tool_name": "work", "input": {}}));
                continue;
            }
            for word in 0..=self.dice.roll(3) {
                let delta = format!("{kind} {word} ");
                text.push_str(&delta);
                let event = json!({"type": format!("{kind}_delta"), "delta": delta});
                told(self, event);
            }
            content.push(json!({"type": kind, "text": text}));
        }
        let mut reply = json!({"mid": mid,
            "message": {"role": "assistant", "content": content}});
        let keys: Vec<String> = (0..blocks.len()).map(|at| at.to_string()).collect();
        reply["part_keys"] = json!(keys);
        if tells != Tells::Never {
            let orders: Vec<Value> = (0..blocks.len())
                .map(|order| json!({"part": order.to_string(), "order": order}))
                .collect();
            reply["part_orders"] = json!(orders);
        }
        self.store(reply, Some(turn));
        let calls: Vec<(usize, String)> = blocks
            .into_iter()
            .enumerate()
            .filter(|(_, (kind, _))| *kind == "tool_call")
            .map(|(order, (_, call))| (order, call))
            .collect();
        self.run(turn, mid, calls);
    }

    /// Runs the calls side by side; each can end before the others and bring
    /// a notice.
    fn run(&mut self, turn: &str, mid: &str, calls: Vec<(usize, String)>) {
        let mut running = Vec::new();
        for (_, call) in &calls {
            self.clock += 1 + self.dice.roll(3);
            let at = self.clock;
            let times = json!({"tool_call_id": call, "call_key": call, "started_at": at});
            self.out.push(Happens::Times(mid.to_owned(), times));
            self.event(
                "control",
                json!({"type": "tool_started", "mid": mid, "tool_call_id": call,
                    "call_key": call, "name": "work", "arguments": "{}", "started_at": at}),
            );
            running.push((call.clone(), at));
        }
        let mut results = Vec::new();
        while !running.is_empty() {
            let at = self.dice.roll(running.len() as u64) as usize;
            let (call, began) = running.remove(at);
            self.clock += 1 + self.dice.roll(3);
            let ended = self.clock;
            let times = json!({"tool_call_id": call, "call_key": call, "started_at": began,
                "finished_at": ended, "outcome": "ok", "output_bytes": 2});
            if self.dice.odds(3) {
                let mut facts = Map::new();
                let notice = json!({"sender": "aft", "sendId": call, "text": "Done.",
                    "deliveredAs": "tool_result"});
                facts.insert("notices".into(), json!([notice]));
                self.out.push(Happens::Notice(call.clone(), facts));
            }
            self.out.push(Happens::Times(mid.to_owned(), times));
            self.event(
                "control",
                json!({"type": "tool_finished", "mid": mid, "tool_call_id": call,
                    "call_key": call, "finished_at": ended, "outcome": "ok",
                    "output_bytes": 2}),
            );
            results.push(json!({"type": "tool_result", "tool_call_id": call,
                "output": {"kind": "text", "text": "ok"}, "is_error": false}));
        }
        if !results.is_empty() {
            let result = json!({"mid": format!("{mid}-out"),
                "message": {"role": "tool", "content": results}});
            self.store(result, Some(turn));
        }
    }
}

/// The runner's store.
#[derive(Default)]
struct Store {
    entries: Vec<Value>,
    calls: Vec<(String, Map<String, Value>)>,
}

impl Store {
    fn read(&self, list: &mut ChatList) {
        for (call, facts) in &self.calls {
            list.call(call.clone(), facts.clone());
        }
        let messages = rows(&self.entries, false)
            .unwrap()
            .into_iter()
            .map(|row| Message {
                facts: Facts {
                    turn: self
                        .entries
                        .iter()
                        .find(|entry| entry["mid"] == row.mid)
                        .and_then(|entry| entry["run"]["run_id"].as_str())
                        .map(str::to_owned),
                    ..Facts::default()
                },
                row,
            })
            .collect();
        list.read(1, self.entries.len() as u64, messages, true);
    }

    fn take(&mut self, happens: Happens) -> Option<Value> {
        match happens {
            Happens::Event(event) => return Some(event),
            Happens::Stored(entry) => self.entries.push(entry),
            Happens::Notice(call, facts) => self.calls.push((call, facts)),
            Happens::Times(mid, times) => {
                let entry = self.entries.iter_mut().find(|entry| entry["mid"] == mid);
                let entry = entry.unwrap();
                let mut held = entry["tool_times"].as_array().cloned().unwrap_or_default();
                held.retain(|held| held["tool_call_id"] != times["tool_call_id"]);
                held.push(times);
                entry["tool_times"] = json!(held);
            }
        }
        None
    }
}

fn looks(held: &Held) -> Vec<Value> {
    screen(held)
        .iter()
        .filter(|entry| entry.kind != Kind::Chat)
        .map(|entry| {
            let rode = entry.content.get("rode");
            json!([
                entry.id,
                entry.place,
                entry.turn,
                entry.kind,
                entry.state,
                entry.text(),
                rode
            ])
        })
        .collect()
}

/// An app that opens the chat gets its newest entries, the end of what the
/// first app holds.
fn same(first: &[Value], other: &[Value], seed: u64, tells: Tells) {
    let from = first.len().saturating_sub(other.len());
    for (first, other) in first[from..].iter().zip(other) {
        assert_eq!(first, other, "seed {seed}, {tells:?}");
    }
    assert!(first.len() >= other.len(), "seed {seed}, {tells:?}");
}

fn play(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let tells = [Tells::Together, Tells::OneByOne, Tells::Never][dice.roll(3) as usize];
    let turns = 1 + dice.roll(3);
    let mut script = Script {
        dice,
        tells,
        out: Vec::new(),
        ordinal: 0,
        clock: 1_000,
    };
    for turn in 0..turns {
        script.turn(turn);
    }
    let (happens, mut dice) = (script.out, script.dice);
    let mut store = Store::default();
    let mut list = ChatList::new("log".into(), 100);
    store.read(&mut list);
    list.change();
    let mut app = opened(&list);
    // How many more events come before the read that is due.
    let mut due: Option<u64> = None;
    let mut checks = 0;
    let mut told = |list: &mut ChatList, app: &mut Held| {
        let before = screen(app);
        if let Some(change) = list.change() {
            let after = app.resume(View::Full).unwrap().1;
            let notice = change.notice(list.log(), View::Full, after);
            assert_eq!(app.noticed(&notice), Taken::Done);
        }
        assert_eq!(list.unsteady(), [], "seed {seed}, {tells:?}");
        checks += 1;
        // Only sometimes, as it makes the next change work out everything.
        assert!(checks % 3 != 0 || list.is_whole(), "seed {seed}");
        let shown = screen(app);
        same(&looks(app), &looks(&opened(list)), seed, tells);
        let low = before.iter().rfind(|entry| entry.kind != Kind::Chat);
        for new in shown.iter().filter(|entry| entry.kind != Kind::Chat) {
            let stood = before.iter().any(|entry| entry.id == new.id);
            assert!(
                stood || low.is_none_or(|low| new.place > low.place),
                "seed {seed}, {tells:?}: {} at {} came in above {} at {}",
                new.id,
                new.place,
                low.unwrap().id,
                low.unwrap().place
            );
        }
    };
    for happens in happens {
        let Some(event) = store.take(happens) else {
            continue;
        };
        match list.take(&event) {
            Next::Read => due = due.or(Some(dice.roll(6))),
            Next::Draw | Next::Words if dice.odds(2) => told(&mut list, &mut app),
            _ => {}
        }
        match due {
            Some(0) => {
                due = None;
                store.read(&mut list);
                told(&mut list, &mut app);
            }
            Some(more) => due = Some(more - 1),
            None => {}
        }
    }
    store.read(&mut list);
    told(&mut list, &mut app);
    let mut fresh = ChatList::new("log".into(), 100);
    store.read(&mut fresh);
    fresh.change();
    // A notice that became known late stands lower in the first list, which had
    // shown more by then.
    let anywhere = |held: &Held| {
        let mut looks = looks(held);
        for look in &mut looks {
            if look[0].as_str().is_some_and(|id| id.starts_with("rode/")) {
                look[1] = json!("anywhere in its step");
            }
        }
        looks.sort_by_key(Value::to_string);
        looks
    };
    let mut whole = Held::new();
    whole.opened(&fresh.opened(View::Full, None, MOST_ENTRIES));
    let (first, whole) = (anywhere(&app), anywhere(&whole));
    if whole.len() < MOST_ENTRIES {
        assert_eq!(first, whole, "seed {seed}, {tells:?}");
    }
}

#[test]
fn random_chats_read_late_are_the_stored_chat() {
    let chats = std::env::var("CHATS").map_or(300, |chats| chats.parse().unwrap());
    let first = std::env::var("SEED").map_or(1, |seed| seed.parse().unwrap());
    for seed in first..first + chats {
        play(seed);
    }
}
