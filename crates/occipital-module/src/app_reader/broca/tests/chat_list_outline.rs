//! The Simple view's older pages, read by what the runner says its messages are,
//! against the same pages read whole. Both have to hold the same entries.

use std::ops::Range;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use cortexkit_role_llm_runner::outline::{self, Covered, Fact, Message, OutlineRequest};
use serde_json::{json, Value};

use super::chat_list_world::Dice;
use super::simple_samples::{call, chat, entry, hand_off, person, wake, VOICE};
use super::{describe_with, ReadError};
use crate::app_reader::{chat_list, AppReader};

/// The facts of a message in Model Runner's shape.
fn fact(entry: &Value) -> Message {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let blocks = || entry["message"]["content"].as_array().into_iter().flatten();
    let words = blocks().filter(|block| block["type"] == "text");
    let length = words.map(|block| block["text"].as_str().unwrap().len() as u64);
    let mut fact = Message::new(
        entry["ordinal"].as_u64().unwrap(),
        entry["mid"].as_str().unwrap(),
        entry["message"]["role"].as_str().unwrap(),
        length.sum(),
    );
    fact.sender = text(&entry["sender"]);
    fact.notice = entry["notice"] == true;
    fact.reply_method = serde_json::from_value(entry["reply_method"].clone()).unwrap_or(None);
    fact.run_mark = entry["run"]["run_id"].as_str().map(outline::mark);
    fact.is_final = entry["run"]["final"] == true;
    fact.joined = entry["joined_sends"]
        .as_array()
        .map(|sends| sends.len() as u64);
    fact.send_mark = entry["send_id"].as_str().map(outline::mark);
    fact.client_mark = entry["client_message_id"].as_str().map(outline::mark);
    for block in blocks().filter(|block| block["type"] == "tool_call") {
        let name = block["tool_name"].as_str().unwrap();
        let mut times = entry["tool_times"].as_array().into_iter().flatten();
        let time = times.find(|time| time["tool_call_id"] == block["tool_call_id"]);
        let failed = time.is_some_and(|time| time["outcome"] == "error");
        if !fact.calls.iter().any(|call| call.name == name) {
            fact.calls.push(outline::CallCount::new(name, 0));
        }
        for call in fact.calls.iter_mut().filter(|call| call.name == name) {
            call.count += 1;
            call.failed += u64::from(failed);
        }
    }
    for notice in entry["notices"].as_array().into_iter().flatten() {
        let word = |name: &str| notice[name].as_str().unwrap();
        let send = outline::mark(word("send_id"));
        let length = word("text").len() as u64;
        fact.notices
            .push(outline::NoticeMark::new(word("sender"), send, length));
    }
    fact
}

/// How many messages the fake runner looks at for one outline.
const LOOKED: usize = 90;

/// What the fake runner answers to `session.outline`, a few hundred messages at a
/// time.
pub(super) fn outline(version: u64, entries: &[Value], params: &Value) -> Result<Value, ReadError> {
    let request: OutlineRequest = serde_json::from_value(params.clone()).unwrap();
    let end = request.before_ordinal.unwrap_or(u64::MAX);
    if request
        .before_ordinal
        .is_some_and(|end| end > entries.len() as u64)
    {
        return Err(ReadError::new("unknown_ordinal", "no such message yet"));
    }
    let number = |entry: &Value| entry["ordinal"].as_u64().unwrap();
    let facts = entries.iter().rev().filter(|entry| number(entry) < end);
    let facts = facts.map(|entry| Fact::Message(fact(entry)));
    let bounds = entries.first().zip(entries.last());
    let bounds = bounds.map(|(first, last)| Covered::new(number(first), number(last)));
    let page = outline::page(facts, &request, bounds, LOOKED, version, "inc-a").unwrap();
    Ok(serde_json::to_value(page).unwrap())
}

/// What it answers to a read by numbers, a few at a time.
pub(super) fn exactly(version: u64, entries: &[Value], params: &Value) -> Result<Value, ReadError> {
    let asked: Vec<u64> = serde_json::from_value(params["ordinals"].clone()).unwrap();
    let mut messages = Vec::new();
    for at in &asked {
        let found = entries.iter().find(|entry| entry["ordinal"] == *at);
        let found = found.ok_or_else(|| ReadError::new("unknown_ordinal", "no such message"))?;
        messages.push(found.clone());
    }
    let most = messages.len().min(7);
    messages.truncate(most);
    Ok(
        json!({"messages": messages, "next_ordinal": asked.get(most),
        "history_version": version, "incarnation": "inc-a"}),
    )
}

const ANSWER: &str = "inbox-send_0000000000000002";

/// A chat of many turns, in which the Simple view shows few messages.
/// Each turn is as many numbers long as the second part says, and has told the
/// person something by `say` where the third says so.
fn turns(dice: &mut Dice, many: usize) -> (Vec<Value>, Vec<(Range<u64>, bool)>) {
    let mut told = Vec::new();
    let mut entries: Vec<Value> = Vec::new();
    while entries.len() < many {
        let run = format!("run_{}", entries.len());
        let method = [None, None, Some("say"), Some("text")][dice.roll(4) as usize];
        // History that came from elsewhere names no runs.
        let is_imported = entries.len() < many / 2;
        let has_say = method != Some("text") && dice.odds(2);
        let next = entries.len() as u64 + 1;
        entries.push(match dice.roll(7) {
            // A wake came first, and the person's message with it.
            6 => {
                let mut both = wake(next, &format!("inbox-send_{next}"));
                both["message"]["content"] =
                    json!([{"type": "text", "text": "A notice. My words."}]);
                both["joined_sends"] = json!([
                    {"part": 0, "start": 0, "end": 9, "sender": "prefrontal",
                        "send_id": format!("inbox-send_{next}"), "notice": true},
                    {"part": 0, "start": 10, "end": 19, "sender": "occipital",
                        "client_message_id": format!("app-{next}")}]);
                both
            }
            0 | 1 => person(next, &format!("Question {next}")),
            2 => wake(next, ANSWER),
            3 => hand_off(next, &format!("call_{next}"), &format!("Said {next}")),
            _ => wake(next, &format!("inbox-send_{next}")),
        });
        let steps = 1 + dice.roll(14);
        let mut tells = false;
        for step in 1..=steps {
            let at = entries.len() as u64 + 1;
            let ends = step == steps;
            let mut content = Vec::new();
            if ends || dice.odds(2) {
                let text = format!("Words of {at}.");
                content.push(json!({"type": "text", "text": text}));
            }
            let mut results = Vec::new();
            for slot in 0..if ends { 0 } else { 1 + dice.roll(3) } {
                let id = format!("c{at}_{slot}");
                let (tool, input) = match dice.roll(8) {
                    0 if has_say => ("say", json!({"text": format!("Told {id}.")})),
                    1 => ("ask", json!({"question": format!("Really {id}?")})),
                    2 => ("ask", json!({"action": "list"})),
                    _ => ("bash", json!({"command": id})),
                };
                content.push(call(&id, tool, input));
                let failed = dice.odds(5);
                tells |= tool == "say" && !failed;
                results.push(json!({"type": "tool_result", "tool_call_id": id,
                    "is_error": failed, "output": {"kind": "text", "text": "done"}}));
            }
            let times = results.iter().enumerate().map(|(slot, result)| {
                json!({"tool_call_id": result["tool_call_id"], "call_key": format!("k{at}_{slot}"),
                    "started_at": at * 1_000, "finished_at": at * 1_000 + 1 + slot as u64,
                    "outcome": if result["is_error"] == true { "error" } else { "ok" },
                    "output_bytes": 4})
            });
            let times: Vec<Value> = times.collect();
            let mut reply = entry(at, json!({"role": "assistant", "content": content}));
            if !is_imported {
                reply["run"] = json!({"run_id": run, "episode": "1", "final": ends});
            }
            if let Some(method) = method {
                reply["reply_method"] = json!(method);
            }
            if !times.is_empty() {
                reply["tool_times"] = json!(times);
            }
            entries.push(reply);
            if results.is_empty() {
                continue;
            }
            let mut stored = entry(at + 1, json!({"role": "tool", "content": results}));
            if !is_imported {
                stored["run"] = json!({"run_id": run, "episode": "1", "final": false});
            }
            if dice.odds(4) {
                let send = if dice.odds(3) {
                    ANSWER.into()
                } else {
                    format!("bash-{at}")
                };
                let sender = if send == ANSWER { "prefrontal" } else { "aft" };
                stored["notices"] = json!([{"part": 0, "call_key": format!("k{at}_0"),
                    "send_id": send, "sender": sender, "text": format!("Came with {at}."),
                    "delivered_as": "tool_result"}]);
            }
            entries.push(stored);
        }
        told.push((next..entries.len() as u64 + 1, tells));
    }
    (entries, told)
}

/// Every entry of the Simple view, read upwards in pages.
async fn walk(app: &Arc<AppReader>, count: usize) -> Vec<Value> {
    let mut entries: Vec<Value> = Vec::new();
    let mut before = Value::Null;
    loop {
        let mut ask = json!({"session": "alfonso:head", "harness": "broca", "view": "simple",
            "count": count});
        if !before.is_null() {
            ask["before"] = before.clone();
        }
        let answer = chat_list::read(app, &ask)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        let mut page = answer["entries"].as_array().unwrap().clone();
        page.retain(|entry| entry["kind"] != "chat");
        for entry in &mut page {
            entry.as_object_mut().unwrap().remove("rev");
        }
        page.append(&mut entries);
        entries = page;
        let from = answer["stretches"][0]["from"].clone();
        if from.is_null() {
            return entries;
        }
        assert!(
            before.is_null() || from.as_str() < before.as_str(),
            "{from} {before}"
        );
        before = from;
    }
}

const GROUPS: [&str; 6] = [
    "transcript_reads",
    "read_display_facts",
    "live_events",
    "notices",
    "plan_view",
    "history_display",
];

fn is_read(call: &Value) -> bool {
    call["method"] == "session.outline" || call["method"] == "session.read"
}

async fn same(seed: u64) {
    let mut dice = Dice::new(seed);
    let (entries, told) = turns(&mut dice, 900);
    // Half of the agents have no `say` now.
    let has_say = seed.is_multiple_of(2);
    let c = chat(has_say, entries).await;
    c.route.voice_fronts.lock().unwrap().insert(VOICE.into());
    let read = |groups: &[&str]| {
        *c.route.describe.lock().unwrap() = Some(describe_with(groups));
        c.route.read_entries.store(0, Ordering::Relaxed);
        c.reader()
    };
    // Words of a turn from when the agent had `say` are notes. A page knows that
    // only as far as it reads, and the two ways read differently far.
    let is_sure = |entry: &Value| {
        let at = entry["ordinal"].as_u64().unwrap();
        let in_told = told
            .iter()
            .any(|(turn, tells)| *tells && turn.contains(&at));
        has_say || entry["kind"] != "passage" || !in_told
    };
    let mut whole = walk(&read(&GROUPS), 30).await;
    whole.retain(is_sure);
    let with = [&GROUPS[..], &["session_outline"]].concat();
    let app = read(&with);
    let first = walk(&app, 30).await;
    // What was found once is the same when it isn't asked for again, whatever the
    // pages are.
    c.route.calls.lock().unwrap().clear();
    for count in [30, 7] {
        let again = walk(&app, count).await;
        assert!(again == first, "seed {seed}, {count}");
    }
    let asked = c.route.calls.lock().unwrap().iter().any(is_read);
    assert!(!asked, "seed {seed}");
    let mut chosen = first;
    chosen.retain(is_sure);
    let only = |list: &[Value], other: &[Value]| -> String {
        let only = list.iter().filter(|entry| !other.contains(entry));
        only.map(|entry| format!("  {entry}\n")).collect()
    };
    assert!(
        whole == chosen,
        "seed {seed}\nonly read whole:\n{}only by the outline:\n{}",
        only(&whole, &chosen),
        only(&chosen, &whole)
    );
    let has = |kind: &str, text: &str| {
        let mut entries = whole.iter();
        entries.any(|entry| entry["kind"] == kind && entry["content"]["text"] == text)
    };
    assert!(has("person", "My words."), "seed {seed}");
    assert!(whole.len() > 50, "seed {seed}: {}", whole.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_outline_finds_what_reading_everything_finds() {
    let many = std::env::var("CHAT_WORLD_MANY").map_or(8, |many| many.parse().unwrap());
    for seed in 1..=many {
        same(seed).await;
    }
}

/// Where the view shows one message in two hundred, a page costs a few outlines and
/// reads only what it shows.
#[tokio::test(start_paused = true)]
async fn a_page_reads_only_what_it_shows() {
    let work = |at: u64| {
        let mut step = entry(
            at,
            json!({"role": "assistant", "content": [
            {"type": "text", "text": "Working on it."},
            call(&format!("c{at}"), "bash", json!({"command": "make"}))]}),
        );
        step["reply_method"] = json!("say");
        step["run"] = json!({"run_id": "run_1", "episode": "1", "final": false});
        step
    };
    let entries = (1..=12_000).map(|at| match at % 200 {
        0 => person(at, &format!("Question {at}")),
        _ => work(at),
    });
    let c = chat(true, entries.collect()).await;
    let groups = [&GROUPS[..], &["session_outline"]].concat();
    *c.route.describe.lock().unwrap() = Some(describe_with(&groups));
    let page = |before: Value| {
        let app = c.app.clone();
        async move {
            let ask = json!({"session": "alfonso:head", "harness": "broca", "view": "simple",
                "count": 20, "before": before});
            chat_list::read(&app, &ask).await.unwrap()
        }
    };
    let words = |answer: &Value| -> Vec<u64> {
        let entries = answer["entries"].as_array().unwrap().iter();
        entries
            .filter_map(|entry| entry["ordinal"].as_u64())
            .collect()
    };
    let first = page(json!("0000011000.00000")).await;
    assert_eq!(
        words(&first),
        (35..55).map(|at| at * 200).collect::<Vec<_>>()
    );
    c.route.read_entries.store(0, Ordering::Relaxed);
    c.route.calls.lock().unwrap().clear();
    let second = page(first["stretches"][0]["from"].clone()).await;
    assert_eq!(
        words(&second),
        (15..35).map(|at| at * 200).collect::<Vec<_>>()
    );
    assert!(c.route.read_entries.load(Ordering::Relaxed) <= 30);
    let calls = c.route.calls.lock().unwrap().clone();
    let pages = calls
        .iter()
        .filter(|call| call["method"] == "session.outline")
        .count();
    assert!(pages <= (26 * 200_usize).div_ceil(LOOKED) + 1, "{pages}");

    // Going back to where somebody was asks for nothing.
    c.route.calls.lock().unwrap().clear();
    let again = page(first["stretches"][0]["from"].clone()).await;
    assert_eq!(again["entries"], second["entries"]);
    assert!(!c.route.calls.lock().unwrap().iter().any(is_read));
}

/// Where most of what is chosen turns out to hold nothing the view shows, here messages
/// that couldn't be sent, a page doesn't look for the rest in many small steps.
#[tokio::test(start_paused = true)]
async fn a_page_learns_how_many_messages_it_takes() {
    // An older runner doesn't say in the outline that a call failed.
    let (rounds, _) = refused_sends(false).await;
    // A page that the last one left enough for needs none.
    let (first, others) = rounds.split_first().unwrap();
    assert!(
        *first <= 2 && others.iter().all(|one| *one <= 1),
        "{rounds:?}"
    );
    // One that does has them passed over.
    let (rounds, read) = refused_sends(true).await;
    assert!(rounds.iter().all(|one| *one <= 1), "{rounds:?}");
    // With the newest hundred, which the chat holds.
    assert!(read <= 200, "{read}");
}

/// Reads three pages of a chat in which most messages hold only a `say` that couldn't be
/// sent, which its runner's outline says when `names_failed`. Returns how many rounds each
/// page took, and how many messages were read for them.
async fn refused_sends(names_failed: bool) -> (Vec<usize>, usize) {
    let entries = (1..=2_000).map(|at| match at % 10 {
        0 => person(at, &format!("Question {at}")),
        step if step % 2 == 1 => {
            let say = call(&format!("c{at}"), "say", json!({"text": "Not sent."}));
            let mut step = entry(at, json!({"role": "assistant", "content": [say]}));
            step["reply_method"] = json!("say");
            if names_failed {
                step["tool_times"] =
                    json!([{"tool_call_id": format!("c{at}"), "outcome": "error"}]);
            }
            step
        }
        _ => entry(
            at,
            json!({"role": "tool", "content": [{"type": "tool_result", "is_error": true,
                "tool_use_id": format!("c{}", at - 1), "content": "refused"}]}),
        ),
    });
    let c = chat(true, entries.collect()).await;
    let groups = [&GROUPS[..], &["session_outline"]].concat();
    *c.route.describe.lock().unwrap() = Some(describe_with(&groups));
    let mut before = json!("0000001500.00000");
    let mut rounds = Vec::new();
    let mut read = 0;
    for _ in 0..3 {
        c.route.calls.lock().unwrap().clear();
        c.route.read_entries.store(0, Ordering::Relaxed);
        let ask = json!({"session": "alfonso:head", "harness": "broca", "view": "simple",
            "count": 20, "before": before});
        let answer = chat_list::read(&c.app, &ask).await.unwrap();
        assert_eq!(answer["entries"].as_array().unwrap().len(), 20, "{answer}");
        before = answer["stretches"][0]["from"].clone();
        let calls = c.route.calls.lock().unwrap().clone();
        // A round looks, in several outlines if need be, and then reads what it chose.
        let asked = calls.iter().filter(|call| is_read(call));
        let asked: Vec<bool> = asked
            .map(|call| call["method"] == "session.outline")
            .collect();
        let turns = asked.windows(2).filter(|pair| pair[0] && !pair[1]);
        rounds.push(turns.count());
        read += c.route.read_entries.load(Ordering::Relaxed);
    }
    (rounds, read)
}

/// A runner that looks slowly through a chat doesn't keep a page waiting: it brings
/// what was found, and the app goes on above it until it has everything.
#[tokio::test(start_paused = true)]
async fn a_slow_look_back_answers_with_what_it_has() {
    let entries = (1..=4_000).map(|at| match at % 500 {
        0 => person(at, &format!("Question {at}")),
        _ => {
            let mut step = entry(at, json!({"role": "assistant", "content": []}));
            step["run"] = json!({"run_id": "run_1", "episode": "1", "final": false});
            step
        }
    });
    let c = chat(true, entries.collect()).await;
    let groups = [&GROUPS[..], &["session_outline"]].concat();
    *c.route.describe.lock().unwrap() = Some(describe_with(&groups));
    *c.route.read_takes.lock().unwrap() = Duration::from_millis(400);
    let mut before = json!("0000003900.00000");
    let mut found = Vec::new();
    for page in 0.. {
        let ask = json!({"session": "alfonso:head", "harness": "broca", "view": "simple",
            "count": 20, "before": before});
        let begun = tokio::time::Instant::now();
        let answer = chat_list::read(&c.app, &ask).await.unwrap();
        // The first one opens the chat, too.
        assert!(
            page == 0 || begun.elapsed() < Duration::from_secs(5),
            "{:?}",
            begun.elapsed()
        );
        // An answer that found nothing yet has no such member.
        let entries = answer["entries"].as_array().into_iter().flatten().rev();
        found.extend(entries.filter_map(|entry| entry["ordinal"].as_u64()));
        before = answer["stretches"][0]["from"].clone();
        if before.is_null() {
            assert!(page > 2, "{page}");
            break;
        }
    }
    assert_eq!(found, [3_500, 3_000, 2_500, 2_000, 1_500, 1_000, 500]);
}

/// A runner that declares the outline and then refuses it, as Thalamus 0.1.13 did
/// at first for every chat whose plan names its readers. Nothing may be missing, and
/// no page may be refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_outline_is_read_whole() {
    let (entries, _) = turns(&mut Dice::new(3), 900);
    let c = chat(true, entries).await;
    let read = |groups: &[&str]| {
        *c.route.describe.lock().unwrap() = Some(describe_with(groups));
        c.reader()
    };
    let whole = walk(&read(&GROUPS), 30).await;
    let with = [&GROUPS[..], &["session_outline"]].concat();
    for (op, code) in [
        ("session.outline", "scope_owner_mismatch"),
        ("session.outline", "invalid_params"),
        ("session.outline", "unknown_ordinal"),
    ] {
        let body = json!({"code": code, "message": "no"});
        let body = serde_json::from_value(body).unwrap();
        *c.route.refuses.lock().unwrap() = [(op, body)].into();
        c.route.calls.lock().unwrap().clear();
        let read = walk(&read(&with), 30).await;
        assert!(read == whole, "{code}: {} of {}", read.len(), whole.len());
        let calls = c.route.calls.lock().unwrap();
        assert!(calls.iter().any(|call| call["method"] == op), "{code}");
    }
}
