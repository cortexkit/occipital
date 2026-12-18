//! The `chat-fold-v6` vectors: rows as Chat Views serves them, the items the
//! library makes of them, calls' words, and a chat folded change by change,
//! with the entries each change answers. The apps replay them to check their
//! calls into the library and what they draw from its answers.
//!
//! The rows are synthetic, in the shape Chat Views serves (the members the
//! fold reads and no others). Regenerate with `OCCIPITAL_BLESS_VECTORS=1`;
//! without it the test fails if a regeneration would change a byte.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::*;

const BLESS: &str = "OCCIPITAL_BLESS_VECTORS";
const SET: &str = "chat-fold-v6";

const README: &str = r#"# chat-fold-v6

What cortexkit-occipital-lang's `chat` module answers, for the apps to replay
through its C interface (`occ_chat_*`) or Swift wrappers. Every row is
synthetic, in the shape Chat Views serves.

This set is `chat-fold-v5` with one change. v1 to v5 stay published at
their tags but no longer read as this library answers.

- A row that speaks in text shows every text block at every level. A row
  speaks in text when its `replyMethod` is `text`, wherever it sits in its
  turn, so nothing waits for `turnFinal`. Each of its text parts with words
  is `final`, between calls as at the end, and a block with no words makes
  no item. A row with no `replyMethod` (older history) speaks in text only
  when the app marked it `turnFinal` and `turnSaid` is `false`, and then all
  its text parts with words are `final`. A row written under `say`, and an
  older row whose way of answering isn't known, keep their text as
  commentary. v5 made only the last text part of a turn's last row `final`.
- New cases: `items` adds `text-mid-turn`, `text-whitespace-only` and
  `unknown-mid-turn`, and `final-text-before-a-call` and
  `final-unknown-no-say` now answer `final` for every text part. `folds`
  adds one turn (words, a call, words, a call, words, a closing line)
  written under `text` and under `say`, at each of the four levels
  (`text-mode-*`, `say-mode-*`), the same turn with no method and
  `turnSaid: false` (`no-method-turn-said-false`), and live words standing
  as they stream (`text-mode-live`).

The v5 rules stay: `facts` carries `turnSaid`, the row's entry in Chat
Views' `turnSaid` map, absent while undecided. Notes with no work beside
them stand in place with no heading where commentary shows. Under
`stretches: hidden`, each kind the settings show stands where it happened,
as if Group were off.

When Chat Views names a held row in `turnEnds` or `turnSaid` for the first
time, an empty `matched` claim answer included, the app rebuilds that row's
items and sends them in `Change.messages`.

`cases.json` holds five lists:

- `items`: `{name, about, row, facts, items}`. `occ_chat_items(row, facts)`
  answers `items`.
- `words`: `{name, about, request, words}`. `occ_chat_call_words(request)`
  answers `words`.
- `folds`: `{name, about, level, settings, steps}`. Make a fold with
  `occ_chat_fold_new(settings)`; `level` names the level of the table
  (`occ_chat_levels`) the settings start from, and a case may change some
  of its kinds as the person can. Then for each step,
  `occ_chat_fold_update(fold, step.change)` answers `step.update`. An app
  replaying a step replaces its entries from `update.from` with
  `update.entries`, and moves the person's open or shut choice for each
  stretch in `update.renamed`, by the rule under `picks`.
- `quotes`: `{name, about, messages, hidden}`. `occ_chat_hidden_quotes`
  (Swift `Occipital.chatHiddenQuotes`) on `messages` answers `hidden`.
- `picks`: `{name, about, fold, step, before, picks, after}`: the open or
  shut choices the person made (`picks`, by stretch id) when the fold named
  by `fold` was at the entries `before` (the stretch ids it held), and the
  choices to keep after that fold's step `step`, whose `update.renamed` they
  follow. The fold holds no choices; the app moves them:

  1. A stretch whose id was a stretch before keeps the person's choice for
     it, if they made one.
  2. Otherwise it takes the choice of the first `renamed` entry naming it,
     which is the earliest stretch that joined it. When that stretch had no
     choice, the new one has none and shows as its level does, even when a
     later stretch that joined it had one.

  A stretch no entry names, and one gone from the chat, keeps no choice.

A call's item id is its call key, which a runner never repeats, so the fold
expects no two calls with one key. A part's item id is its message id and its
place (`#<order>`, or `#k<part key>` when the runner orders nothing).
"#;

fn settings(level: &str) -> Settings {
    Settings::level(level).unwrap_or_else(|| panic!("level {level}"))
}

fn person(id: &str, text: &str) -> Value {
    json!({"messageId": id, "role": "user", "parts": [{"type": "text", "partKey": "0", "text": text}]})
}

fn reply(id: &str, parts: Value) -> Value {
    json!({"messageId": id, "role": "assistant", "parts": parts})
}

/// A reply the app marked as ending its turn (`turnFinal`, from `turnEnds`).
fn final_row(id: &str, parts: Value) -> Value {
    let mut row = reply(id, parts);
    row["turnFinal"] = json!(true);
    row
}

/// `row` as a runner recording methods serves it, written under `method`.
fn with_method(method: &str, mut row: Value) -> Value {
    row["replyMethod"] = json!(method);
    row
}

fn tool(order: u64, key: &str, tool: &str, done: bool) -> Value {
    let mut part = json!({"type": "tool", "order": order, "partKey": order.to_string(),
        "callKey": key, "tool": tool, "startedAtMs": 1_000 + order});
    if done {
        part["finishedAtMs"] = json!(2_000 + order);
        part["outputBytes"] = json!(12);
    }
    part
}

/// `row`'s items, its replies written under the method `say` when `say`,
/// as a runner recording methods serves them.
fn items_of(row: &Value, say: bool) -> Vec<Item> {
    let mut row = row.clone();
    if say && row["role"] == "assistant" {
        row["replyMethod"] = json!("say");
    }
    items(&row, RowFacts::default())
}

fn read_words(paths: &[&str]) -> Words {
    call_words(
        "read",
        Some(&read_summary()),
        Some(&json!({"path": paths})),
        None,
    )
}

fn read_summary() -> Value {
    json!([{"verb": "Read", "now": "Reading", "one": "file", "many": "files",
        "same": "path", "what": {"field": "path", "form": "file_name"}, "kind": "read"}])
}

fn item_cases() -> Vec<Value> {
    let mut wake = json!({"messageId": "w1", "role": "user", "notice": {"sender": "prefrontal"},
        "parts": [{"type": "text", "partKey": "0", "text": "[wake]"}]});
    let cases = vec![
        ("person", "The person's own message.", person("m1", "Did it pass?"), json!({})),
        (
            "person-host-only",
            "A user row holding only text a host wrote: nothing.",
            json!({"messageId": "m2", "role": "user", "parts": [
                {"type": "injected", "host": true, "partKey": "0", "text": "[Request interrupted by user]"}]}),
            json!({}),
        ),
        (
            "relayed",
            "Another agent's message relayed into the chat: an arrival.",
            json!({"messageId": "m3", "role": "user", "sentBy": {"agent": "agent_a1"},
                "parts": [{"type": "text", "partKey": "0", "text": "Done on my side."}]}),
            json!({}),
        ),
        ("wake", "A wake: an arrival.", wake.clone(), json!({})),
        (
            "wake-answer",
            "A wake whose record holds the person's answer to an ask.",
            {
                wake["messageId"] = json!("w2");
                wake
            },
            json!({"answersAsk": true}),
        ),
        (
            "reply",
            "An agent's step: reasoning, words to nobody, two calls (one with no key, still running), an ask it files and a message to the person.",
            with_method("say", reply("r1", json!([
                {"type": "reasoning", "order": 0, "partKey": "0", "text": "x"},
                {"type": "text", "order": 1, "partKey": "1", "text": "Reading the log."},
                tool(2, "ck_read", "read", true),
                {"type": "tool", "order": 3, "partKey": "3", "tool": "bash", "startedAtMs": 1003},
                {"type": "tool", "order": 4, "partKey": "4", "tool": "ask", "callKey": "ck_ask",
                    "input": {"question": "Ship it?"}, "finishedAtMs": 2004, "outputBytes": 2},
                {"type": "message", "order": 5, "partKey": "5", "callId": "call_say", "text": "It passed."},
            ]))),
            json!({}),
        ),
        (
            "final",
            "The row that ends a turn written under `text`: its text is `final`, and reasoning after it is still reasoning.",
            with_method("text", final_row("r2", json!([
                {"type": "text", "partKey": "0", "text": "It passed: 1,651 tests."},
                {"type": "reasoning", "partKey": "1", "text": "y"},
            ]))),
            json!({}),
        ),
        (
            "final-text-before-a-call",
            "Under `text`, every text part with words is `final`, before a call as after it; a part that only closed the turn is `turnEnd`.",
            with_method("text", final_row("r5", json!([
                {"type": "text", "partKey": "0", "text": "Running the gate."},
                tool(1, "ck_gate", "bash", true),
                {"type": "text", "partKey": "2", "text": "The gate passed."},
                {"type": "text", "partKey": "3", "text": "", "closingRemoved": true},
            ]))),
            json!({}),
        ),
        (
            "text-mid-turn",
            "A row written under `text` that doesn't end its turn (no `turnFinal`): its text is `final` all the same, so nothing waits for the turn's end.",
            with_method("text", reply("r14", json!([
                {"type": "text", "partKey": "0", "text": "Reading the log."},
                tool(1, "ck_log", "read", true),
            ]))),
            json!({}),
        ),
        (
            "text-whitespace-only",
            "Under `text`, a block with no words (only spaces and a newline) makes no item, so it never stands as an empty message.",
            with_method("text", reply("r15", json!([
                {"type": "text", "partKey": "0", "text": " \n"},
                tool(1, "ck_ls", "bash", true),
                {"type": "text", "partKey": "2", "text": "Listed."},
            ]))),
            json!({}),
        ),
        (
            "final-unknown-no-say",
            "A row recording no method that ends a turn Chat Views read whole and found no `say` message in: every text part with words is `final`.",
            final_row("r6", json!([
                {"type": "text", "partKey": "0", "text": "Checking."},
                tool(1, "ck_diff", "bash", true),
                {"type": "text", "partKey": "2", "text": "Two files changed."},
            ])),
            json!({"turnSaid": false}),
        ),
        (
            "unknown-mid-turn",
            "A row recording no method that doesn't end its turn: its way of answering isn't known, so its text stays commentary.",
            reply("r16", json!([{"type": "text", "partKey": "0", "text": "Checking."}])),
            json!({}),
        ),
        (
            "final-unknown-said",
            "A row recording no method whose turn sent a `say` message: its text is commentary.",
            final_row("r7", json!([{"type": "text", "partKey": "0", "text": "Logged it."}])),
            json!({"turnSaid": true}),
        ),
        (
            "final-unknown-undecided",
            "A row recording no method that Chat Views hasn't decided (no `turnSaid` entry): its text stays commentary.",
            final_row("r8", json!([{"type": "text", "partKey": "0", "text": "Logged it."}])),
            json!({}),
        ),
        (
            "final-say",
            "A row written under `say` answers through its messages: its text is commentary, whatever `turnSaid` says.",
            with_method("say", final_row("r9", json!([{"type": "text", "partKey": "0", "text": "Logged it."}]))),
            json!({"turnSaid": false}),
        ),
        (
            "closing-word",
            "A part Chat Views left only the closing line out of, marked `closingRemoved` with nothing left, and a reply that has the word among other words, which is not.",
            with_method("say", final_row("r3", json!([
                {"type": "text", "partKey": "0", "text": "", "closingRemoved": true},
                {"type": "text", "partKey": "1", "text": "The report was sent."},
            ]))),
            json!({}),
        ),
        (
            "unreadable",
            "A message that couldn't be read: it always shows.",
            json!({"messageId": "u1", "role": "assistant", "unreadable": true, "parts": []}),
            json!({}),
        ),
    ];
    cases
        .into_iter()
        .map(|(name, about, row, facts)| {
            let parsed: RowFacts = serde_json::from_value(facts.clone()).unwrap();
            json!({"name": name, "about": about, "row": row, "facts": facts,
                "items": items(&row, parsed)})
        })
        .collect()
}

/// The words cases `chat-fold-v3` adds after v2's.
fn more_words_cases() -> Vec<Value> {
    let request = json!({"tool": "read", "summary": read_summary(),
        "start": {"path": "README.md"},
        "record": {"durationMs": 4, "outcome": "success", "path": ["src/chat/fold.rs"]}});
    let words = call_words(
        "read",
        request.get("summary"),
        request.get("record"),
        request.get("start"),
    );
    vec![json!({"name": "record-over-start",
        "about": "A call holding both its start record and its record: the record decides the words.",
        "request": request, "words": words})]
}

fn words_cases() -> Vec<Value> {
    let board = json!([
        {"when": {"field": "action", "is": ["create", "update"]}, "verb": "Updated the board",
            "now": "Updating the board", "kind": "housekeeping"},
        {"verb": "Read the board", "now": "Reading the board", "kind": "housekeeping"},
    ]);
    let cases = vec![
        (
            "read",
            "A read: its record names two paths, so it counts each once and the moving line names the first by its file name.",
            json!({"tool": "read", "summary": read_summary(),
                "record": {"durationMs": 4, "outcome": "success", "path": ["src/chat/fold.rs", "src/chat.rs"]}}),
        ),
        (
            "start-record",
            "A running call with only its start record.",
            json!({"tool": "read", "summary": read_summary(), "start": {"path": "README.md"}}),
        ),
        (
            "when",
            "The first case whose `when` holds.",
            json!({"tool": "board", "summary": board.clone(), "record": {"action": "update"}}),
        ),
        (
            "when-else",
            "No `when` holds but a case without one does.",
            json!({"tool": "board", "summary": board, "record": {"action": "show"}}),
        ),
        (
            "no-summary",
            "A tool whose view has no summary: other work, worded with the tool's name.",
            json!({"tool": "grep"}),
        ),
    ];
    cases
        .into_iter()
        .map(|(name, about, request)| {
            let words = call_words(
                request["tool"].as_str().unwrap(),
                request.get("summary"),
                request.get("record"),
                request.get("start"),
            );
            json!({"name": name, "about": about, "request": request, "words": words})
        })
        .collect()
}

/// A fold case: its settings' level and each change with its update.
fn fold_case(name: &str, about: &str, level: &str, changes: Vec<Change>) -> Value {
    fold_case_with(name, about, level, settings(level), changes)
}

/// A fold case under `settings`: the settings of the level `level` names, or
/// those settings with some of the person's own changes on top.
fn fold_case_with(
    name: &str,
    about: &str,
    level: &str,
    settings: Settings,
    changes: Vec<Change>,
) -> Value {
    let mut fold = Fold::new(settings.clone());
    let steps: Vec<Value> = changes
        .into_iter()
        .map(|change| {
            let request = serde_json::to_value(&change).unwrap();
            json!({"change": request, "update": fold.update(change)})
        })
        .collect();
    json!({"name": name, "about": about, "level": level,
        "settings": settings, "steps": steps})
}

fn command_words(command: &str) -> Words {
    call_words(
        "bash",
        Some(
            &json!([{"verb": "Ran", "now": "Running", "one": "command", "many": "commands",
            "what": {"field": "command", "form": "text"}, "kind": "command"}]),
        ),
        Some(&json!({"command": command})),
        None,
    )
}

fn plan_words() -> Words {
    call_words(
        "todo",
        Some(
            &json!([{"verb": "Updated the plan", "now": "Updating the plan",
            "kind": "housekeeping"}]),
        ),
        Some(&json!({})),
        None,
    )
}

/// A notice that rode a call's result, as the app makes it: placed right
/// after its call among its message's items.
fn ride(id: &str, message_id: &str, call: &str) -> Item {
    Item {
        id: id.into(),
        kind: ItemKind::Ride,
        message_id: message_id.into(),
        call: None,
        of: Some(call.into()),
    }
}

/// `items` with each ride put right after the item of its call.
fn with_rides(items: Vec<Item>, rides: &[Item]) -> Vec<Item> {
    let mut out = Vec::new();
    for item in items {
        let id = item.id.clone();
        out.push(item);
        out.extend(
            rides
                .iter()
                .filter(|ride| ride.of.as_deref() == Some(&id))
                .cloned(),
        );
    }
    out
}

/// The cases `chat-fold-v2` adds: calls standing apart, rides, a change of
/// settings mid-chat, and several changes in one update.
fn more_fold_cases() -> Vec<Value> {
    let ask = person("p1", "Build and test it.");
    let step = reply(
        "r1",
        json!([
            tool(0, "ck_a", "read", true),
            tool(1, "ck_b", "bash", true),
            tool(2, "ck_c", "bash", true),
            tool(3, "ck_d", "read", true),
            tool(4, "ck_e", "todo", true)
        ]),
    );
    let words: BTreeMap<String, Words> = [
        ("ck_a".to_owned(), read_words(&["a.rs"])),
        ("ck_b".to_owned(), command_words("cargo build")),
        ("ck_c".to_owned(), command_words("cargo test")),
        ("ck_d".to_owned(), read_words(&["d.rs"])),
        ("ck_e".to_owned(), plan_words()),
    ]
    .into();
    let rides = [
        ride("ride-a", "r1", "ck_a"),
        ride("ride-b", "r1", "ck_b"),
        ride("ride-e", "r1", "ck_e"),
    ];
    let say = reply(
        "r2",
        json!([{"type": "message", "partKey": "0", "callId": "c", "text": "Built and tested."}]),
    );
    let chat = || {
        let mut items = items_of(&ask, true);
        items.extend(with_rides(items_of(&step, true), &rides));
        items.extend(items_of(&say, true));
        items
    };
    // The person's own choice on top of Work: commands show, each on its own.
    let mut apart = settings("work");
    if let Some(commands) = apart.kinds.get_mut("commands") {
        commands.group = false;
    }
    let mut cases = vec![fold_case_with(
        "apart-and-rides",
        "Work with commands set to show ungrouped: the two commands stand apart, between the reads' stretches. A ride follows its call: into the read's stretch, into the commands' apart entry, and nowhere for the plan update, which Work hides.",
        "work",
        apart.clone(),
        vec![Change {
            replace: Some(chat()),
            words: words.clone(),
            reaches_start: Some(true),
            ..Change::default()
        }],
    )];
    cases.push(fold_case_with(
        "settings-change",
        "The same chat, then the person picks Activity, then sets commands ungrouped again: each change of settings folds the whole chat again and answers from the first entry that changed.",
        "work",
        apart.clone(),
        vec![
            Change {
                replace: Some(chat()),
                words: words.clone(),
                reaches_start: Some(true),
                ..Change::default()
            },
            Change {
                settings: Some(settings("activity")),
                ..Change::default()
            },
            Change {
                settings: Some(apart.clone()),
                ..Change::default()
            },
        ],
    ));
    let running = reply(
        "r1",
        json!([
            tool(0, "ck_a", "read", true),
            tool(1, "ck_b", "bash", false)
        ]),
    );
    let queued = Item {
        id: "local-2".into(),
        kind: ItemKind::Queued,
        message_id: String::new(),
        call: None,
        of: None,
    };
    cases.push(fold_case(
        "several-at-once",
        "One update brings the step's stored row with its finished command and a new read, the command's words, the agent's message, a queued message from the person, and the end of the agent's work.",
        "activity",
        vec![
            Change {
                replace: Some(with_items(&[(&ask, true), (&running, true)])),
                words: [("ck_a".to_owned(), read_words(&["a.rs"]))].into(),
                reaches_start: Some(true),
                working: Some(true),
                ..Change::default()
            },
            Change {
                messages: vec![
                    MessageItems {
                        message_id: "r1".into(),
                        items: items_of(
                            &reply(
                                "r1",
                                json!([tool(0, "ck_a", "read", true),
                                    tool(1, "ck_b", "bash", true),
                                    tool(2, "ck_d", "read", true)]),
                            ),
                            true,
                        ),
                    },
                    MessageItems {
                        message_id: "r2".into(),
                        items: items_of(&say, true),
                    },
                ],
                append: vec![queued],
                words: [
                    ("ck_b".to_owned(), command_words("cargo build")),
                    ("ck_d".to_owned(), read_words(&["d.rs"])),
                ]
                .into(),
                working: Some(false),
                ..Change::default()
            },
        ],
    ));
    cases
}

/// The fold cases `chat-fold-v3` adds: stretches joining an existing one,
/// and joining a new one.
fn merge_fold_cases() -> Vec<Value> {
    let step = reply(
        "r1",
        json!([
            tool(0, "ck_a", "read", true),
            tool(1, "ck_b", "bash", true),
            tool(2, "ck_d", "read", true)
        ]),
    );
    let words: BTreeMap<String, Words> = [
        ("ck_0".to_owned(), read_words(&["z.rs"])),
        ("ck_a".to_owned(), read_words(&["a.rs"])),
        ("ck_b".to_owned(), command_words("cargo build")),
        ("ck_d".to_owned(), read_words(&["d.rs"])),
    ]
    .into();
    let mut apart = settings("work");
    if let Some(commands) = apart.kinds.get_mut("commands") {
        commands.group = false;
    }
    let older = reply("r0", json!([tool(0, "ck_0", "read", true)]));
    vec![
        fold_case_with(
            "merge-existing",
            "Work with commands apart holds two reads' stretches with the command between; at Activity they join the first stretch, whose id stays.",
            "work",
            apart.clone(),
            vec![
                Change {
                    replace: Some(with_items(&[(&person("p1", "Build it."), true), (&step, true)])),
                    words: words.clone(),
                    reaches_start: Some(true),
                    ..Change::default()
                },
                Change {
                    settings: Some(settings("activity")),
                    ..Change::default()
                },
            ],
        ),
        fold_case_with(
            "merge-new",
            "The same step without the person's message; then one change brings an older page whose read joins the front, and Activity: both reads' stretches join a new one.",
            "work",
            apart,
            vec![
                Change {
                    replace: Some(items_of(&step, true)),
                    words: words.clone(),
                    reaches_start: Some(false),
                    ..Change::default()
                },
                Change {
                    prepend: items_of(&older, true),
                    settings: Some(settings("activity")),
                    reaches_start: Some(true),
                    ..Change::default()
                },
            ],
        ),
    ]
}

/// Where the person's choices go when stretches join (the rule in
/// [`README`]): a stretch keeps its own choice; a new one takes the choice
/// of the first `renamed` entry naming it, or none.
fn carry_picks(before: &[String], renamed: &[Value], picks: &Value) -> Value {
    let mut after = serde_json::Map::new();
    let kept: Vec<&str> = before.iter().map(String::as_str).collect();
    for (id, pick) in picks.as_object().unwrap() {
        if kept.contains(&id.as_str()) && !renamed.iter().any(|entry| entry["from"] == **id) {
            after.insert(id.clone(), pick.clone());
        }
    }
    for entry in renamed {
        let to = entry["to"].as_str().unwrap();
        let first = renamed.iter().find(|other| other["to"] == to).unwrap();
        if after.contains_key(to) || !std::ptr::eq(first, entry) {
            continue;
        }
        if let Some(pick) = picks.get(entry["from"].as_str().unwrap()) {
            after.insert(to.to_owned(), pick.clone());
        }
    }
    Value::Object(after)
}

/// The choices that move under the merge cases.
fn pick_cases(folds: &[Value]) -> Vec<Value> {
    let step = |fold: &str| -> (Vec<String>, Vec<Value>) {
        let case = folds.iter().find(|case| case["name"] == fold).unwrap();
        let ids = |update: &Value| -> Vec<String> {
            update["entries"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|entry| entry["type"] == "stretch")
                .map(|entry| entry["id"].as_str().unwrap().to_owned())
                .collect()
        };
        (
            ids(&case["steps"][0]["update"]),
            case["steps"][1]["update"]["renamed"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )
    };
    [
        (
            "existing-keeps-its-own",
            "The joined-into stretch had the person's choice: it keeps it, whatever the stretch that joined it had.",
            "merge-existing",
            json!({"run:ck_a": "shut", "run:ck_d": "open"}),
        ),
        (
            "existing-takes-the-joiner",
            "The joined-into stretch had no choice: it takes the choice of the stretch that joined it.",
            "merge-existing",
            json!({"run:ck_d": "open"}),
        ),
        (
            "new-takes-the-earliest",
            "A new stretch takes the choice of the earliest stretch that joined it.",
            "merge-new",
            json!({"run:ck_a": "open", "run:ck_d": "shut"}),
        ),
        (
            "new-earliest-had-none",
            "The earliest stretch that joined a new one had no choice: the new one has none, though a later one had a choice.",
            "merge-new",
            json!({"run:ck_d": "shut"}),
        ),
    ]
    .into_iter()
    .map(|(name, about, fold, picks)| {
        let (before, renamed) = step(fold);
        let after = carry_picks(&before, &renamed, &picks);
        json!({"name": name, "about": about, "fold": fold, "step": 1,
            "before": before, "picks": picks, "after": after})
    })
    .collect()
}

fn with_items(rows: &[(&Value, bool)]) -> Vec<Item> {
    rows.iter()
        .flat_map(|(row, say)| items_of(row, *say))
        .collect()
}

fn fold_cases() -> Vec<Value> {
    let ask = person("p1", "Check the build.");
    let step = reply(
        "r1",
        json!([tool(0, "ck_1", "read", true),
        {"type": "reasoning", "order": 1, "partKey": "1", "text": "x"},
        tool(2, "ck_2", "read", true)]),
    );
    let words: BTreeMap<String, Words> = [
        ("ck_1".to_owned(), read_words(&["a.rs"])),
        ("ck_2".to_owned(), read_words(&["b.rs"])),
    ]
    .into();
    let say = reply(
        "r2",
        json!([{"type": "message", "partKey": "0", "callId": "c", "text": "Green."}]),
    );
    let queued = Item {
        id: "local-1".into(),
        kind: ItemKind::Queued,
        message_id: String::new(),
        call: None,
        of: None,
    };
    let mut cases = vec![fold_case(
        "hidden-between",
        "At Activity, thinking is hidden, so the reads on either side of it are one stretch, shut to its line.",
        "activity",
        vec![Change {
            replace: Some(with_items(&[(&ask, true), (&step, true), (&say, true)])),
            words: words.clone(),
            reaches_start: Some(true),
            ..Change::default()
        }],
    )];
    cases.push(fold_case(
        "queued",
        "The person's message waiting to be sent ends nothing and stands at the chat's end; once sent it is removed and the stored row joins.",
        "activity",
        vec![
            Change {
                replace: Some(with_items(&[(&ask, true)])),
                append: vec![queued],
                reaches_start: Some(true),
                working: Some(true),
                ..Change::default()
            },
            Change {
                messages: vec![MessageItems {
                    message_id: "r1".into(),
                    items: items_of(&step, true),
                }],
                words: words.clone(),
                ..Change::default()
            },
            Change {
                remove: vec!["local-1".into()],
                messages: vec![MessageItems {
                    message_id: "p2".into(),
                    items: items_of(&person("p2", "Also lint."), true),
                }],
                working: Some(false),
                ..Change::default()
            },
        ],
    ));
    let mut answered = reply(
        "r3",
        json!([
            {"type": "text", "partKey": "0", "text": "It passed."},
            {"type": "reasoning", "partKey": "1", "text": "y"},
            {"type": "text", "partKey": "2", "text": "", "closingRemoved": true},
        ]),
    );
    answered["turnFinal"] = json!(true);
    answered["replyMethod"] = json!("text");
    let musing = reply(
        "r4",
        json!([
            {"type": "text", "partKey": "0", "text": "Looking."},
            {"type": "text", "partKey": "1", "text": "Still looking."},
        ]),
    );
    cases.push(fold_case(
        "answer-then-reasoning",
        "At Work, a stored answer followed by reasoning: the answer stands, the reasoning after it is its own stretch, the closing word shows nowhere, and notes with no work beside them stand alone with no heading.",
        "work",
        vec![Change {
            replace: Some(with_items(&[(&ask, false), (&musing, false), (&answered, false)])),
            reaches_start: Some(true),
            ..Change::default()
        }],
    ));
    let running = reply(
        "r5",
        json!([
            tool(0, "ck_3", "read", true),
            tool(1, "ck_4", "bash", false)
        ]),
    );
    let gap = Item {
        id: "gap-1".into(),
        kind: ItemKind::Gap,
        message_id: String::new(),
        call: None,
        of: None,
    };
    cases.push(fold_case(
        "page-edge",
        "Rows that don't reach the chat's start, a gap, and a call still running while the agent works: the first and last stretches aren't held from their start, and the last is open.",
        "activity",
        vec![Change {
            replace: Some({
                let mut items = with_items(&[(&step, true), (&say, true)]);
                items.push(gap);
                items.extend(items_of(&running, true));
                items
            }),
            words: {
                let mut words = words.clone();
                words.insert("ck_3".into(), read_words(&["a.rs", "c.rs"]));
                words
            },
            working: Some(true),
            ..Change::default()
        }],
    ));
    let three = reply(
        "r6",
        json!([
            tool(0, "ck_5", "read", true),
            tool(1, "ck_6", "read", true),
            tool(2, "ck_7", "read", true),
            tool(3, "ck_11", "grep", true)
        ]),
    );
    cases.push(fold_case(
        "named-and-unnamed",
        "Two reads of one file and a read whose record names none count as two files; a call with no words counts under its tool's name.",
        "work",
        vec![Change {
            replace: Some(with_items(&[(&ask, true), (&three, true)])),
            words: [
                ("ck_5".to_owned(), read_words(&["a.rs"])),
                ("ck_6".to_owned(), read_words(&["a.rs"])),
                ("ck_7".to_owned(), read_words(&[])),
            ]
            .into(),
            reaches_start: Some(true),
            ..Change::default()
        }],
    ));
    let live = reply(
        "live_7",
        json!([
            {"type": "reasoning", "order": 0, "partKey": "0", "text": "z"},
            {"type": "text", "order": 1, "partKey": "1", "text": "Checking."},
        ]),
    );
    let stored = reply(
        "m7",
        json!([
            {"type": "reasoning", "order": 0, "partKey": "0", "text": "z"},
            {"type": "text", "order": 1, "partKey": "1", "text": "Checking."},
            tool(2, "ck_8", "read", true),
        ]),
    );
    cases.push(fold_case(
        "pi-rename",
        "A Pi reply streams under a live id while its stretch is open, is renamed when stored, then its stored row replaces its items in place.",
        "work",
        vec![
            Change {
                replace: Some(with_items(&[(&ask, true), (&live, true)])),
                reaches_start: Some(true),
                working: Some(true),
                ..Change::default()
            },
            Change {
                rekey: Some(Rekey {
                    live_id: "live_7".into(),
                    message_id: "m7".into(),
                }),
                ..Change::default()
            },
            Change {
                messages: vec![MessageItems {
                    message_id: "m7".into(),
                    items: items_of(&stored, true),
                }],
                words: [("ck_8".to_owned(), read_words(&["d.rs"]))].into(),
                ..Change::default()
            },
        ],
    ));
    let older = reply("r0", json!([tool(0, "ck_0", "read", true)]));
    cases.push(fold_case(
        "older-page",
        "The rows held start in a stretch; an older page joins its front, so the stretch is renamed, and the page reaches the chat's start.",
        "activity",
        vec![
            Change {
                replace: Some(with_items(&[(&step, true), (&say, true)])),
                words: words.clone(),
                ..Change::default()
            },
            Change {
                prepend: with_items(&[(&older, true)]),
                words: [("ck_0".to_owned(), read_words(&["z.rs"]))].into(),
                reaches_start: Some(true),
                ..Change::default()
            },
        ],
    ));
    let todo = reply(
        "r8",
        json!([
            tool(0, "ck_9", "read", true),
            tool(1, "ck_10", "todo", false)
        ]),
    );
    cases.push(fold_case(
        "late-start-record",
        "The fold is rebuilt (an app restart), then a start record arrives for a call already in it: it is housekeeping, which Activity hides, so its stretch shrinks.",
        "activity",
        vec![
            Change {
                replace: Some(with_items(&[(&ask, true), (&todo, true)])),
                words: [("ck_9".to_owned(), read_words(&["a.rs"]))].into(),
                reaches_start: Some(true),
                working: Some(true),
                ..Change::default()
            },
            Change {
                words: [(
                    "ck_10".to_owned(),
                    call_words(
                        "todo",
                        Some(&json!([{"verb": "Updated the plan", "now": "Updating the plan",
                            "kind": "housekeeping"}])),
                        None,
                        Some(&json!({})),
                    ),
                )]
                .into(),
                ..Change::default()
            },
        ],
    ));
    let noted = reply(
        "r10",
        json!([
            {"type": "text", "order": 0, "partKey": "0", "text": "Checking the gate."},
            {"type": "message", "order": 1, "partKey": "1", "callId": "s10", "text": "The gate is green."},
        ]),
    );
    cases.push(fold_case(
        "notes-alone",
        "At Everything, a note with no work beside it stands in place with no heading, then the message after it.",
        "everything",
        vec![Change {
            replace: Some(with_items(&[(&ask, true), (&noted, true)])),
            reaches_start: Some(true),
            ..Change::default()
        }],
    ));
    // A row recording no method that Chat Views hadn't decided when the app
    // first held it, later named in `turnSaid`: the app rebuilds its items.
    let old = person("p3", "What changed?");
    let ended = final_row(
        "r12",
        json!([{"type": "text", "partKey": "0", "text": "Two files changed."}]),
    );
    let decided = |turn_said| {
        items(
            &ended,
            RowFacts {
                turn_said: Some(turn_said),
                ..RowFacts::default()
            },
        )
    };
    for (name, turn_said, about) in [
        (
            "turn-said-false-arrives",
            false,
            "At Conversation, a turn's last row with no method is held undecided, so its text is hidden commentary; a later answer names it `false` in `turnSaid` (an empty `matched` claim can), and its rebuilt items make the text the turn's answer.",
        ),
        (
            "turn-said-true-arrives",
            true,
            "The same row named `true`: the turn sent a `say` message, so its text stays commentary and nothing shown changes.",
        ),
    ] {
        cases.push(fold_case(
            name,
            about,
            "conversation",
            vec![
                Change {
                    replace: Some({
                        let mut held = items(&old, RowFacts::default());
                        held.extend(items(&ended, RowFacts::default()));
                        held
                    }),
                    reaches_start: Some(true),
                    ..Change::default()
                },
                Change {
                    messages: vec![MessageItems {
                        message_id: "r12".into(),
                        items: decided(turn_said),
                    }],
                    ..Change::default()
                },
            ],
        ));
    }
    let mut shown = settings("conversation");
    for kind in ["commentary", "reads"] {
        if let Some(kind) = shown.kinds.get_mut(kind) {
            kind.show = true;
        }
    }
    let worked = reply(
        "r11",
        json!([
            {"type": "text", "order": 0, "partKey": "0", "text": "Reading the log."},
            tool(1, "ck_12", "read", true),
            tool(2, "ck_13", "bash", true),
            {"type": "message", "order": 3, "partKey": "3", "callId": "s11", "text": "Found it."},
        ]),
    );
    cases.push(fold_case_with(
        "hidden-stretches",
        "Conversation, with commentary and reads turned on and still grouped: its stretches are hidden, so the note stands alone and the read stands apart, each where it happened; the command, a kind still hidden, shows nowhere.",
        "conversation",
        shown,
        vec![Change {
            replace: Some(with_items(&[(&ask, true), (&worked, true)])),
            words: [
                ("ck_12".to_owned(), read_words(&["build.log"])),
                ("ck_13".to_owned(), command_words("make")),
            ]
            .into(),
            reaches_start: Some(true),
            ..Change::default()
        }],
    ));
    cases
}

fn quote_cases() -> Vec<Value> {
    let message = |id: &str, person: bool, quotes: Option<&str>| Quoting {
        id: id.into(),
        person,
        message_id: id.into(),
        quotes: quotes.map(str::to_owned),
    };
    [
        (
            "lone",
            "An answer to the person's latest message shows no quote; an answer to an earlier one does.",
            vec![
                message("p1", true, None),
                message("p2", true, None),
                message("s1", false, Some("p2")),
                message("s2", false, Some("p1")),
            ],
        ),
        (
            "shared",
            "Two answers to the same message each show which one they answer.",
            vec![
                message("p1", true, None),
                message("s1", false, Some("p1")),
                message("s2", false, Some("p1")),
            ],
        ),
    ]
    .into_iter()
    .map(|(name, about, messages)| {
        json!({"name": name, "about": about, "messages": messages, "hidden": hidden_quotes(&messages)})
    })
    .collect()
}

/// A turn's reply with words between two calls and a closing line, written
/// under `method`, as its stored row ending the turn.
fn worked_reply(id: &str, method: &str) -> Value {
    let text = |order: u64, words: &str| json!({"type": "text", "order": order, "partKey": order.to_string(), "text": words});
    let mut row = with_method(
        method,
        final_row(
            id,
            json!([
                text(0, "Reading the log."),
                tool(1, &format!("{id}_read"), "read", true),
                text(2, "The test times out. Fixing it."),
                tool(3, &format!("{id}_bash"), "bash", true),
                text(4, "Fixed: the suite passes."),
                {"type": "text", "order": 5, "partKey": "5", "text": "", "closingRemoved": true},
            ]),
        ),
    );
    if method == "say" {
        row["parts"][4] = json!({"type": "message", "order": 4, "partKey": "4",
            "callId": format!("{id}_say"), "text": "Fixed: the suite passes."});
    }
    row
}

/// The words of [`worked_reply`]'s two calls.
fn worked_words(id: &str) -> BTreeMap<String, Words> {
    [
        (format!("{id}_read"), read_words(&["test.log"])),
        (format!("{id}_bash"), command_words("cargo test")),
    ]
    .into()
}

/// The v6 cases: a turn written under `text` shows every text block at every
/// level, the same turn under `say` stays the control, an older row with no
/// method that ends a turn with no `say` message, and live words that stand
/// as soon as they arrive.
fn text_mode_fold_cases() -> Vec<Value> {
    let ask = person("p20", "Why does the build fail?");
    let mut cases = Vec::new();
    for (method, id) in [("text", "r20"), ("say", "r21")] {
        let reply = worked_reply(id, method);
        for level in ["conversation", "activity", "work", "everything"] {
            cases.push(fold_case(
                &format!("{method}-mode-{level}"),
                &match method {
                    "text" => format!("At {level}, a turn written under `text`: every text block with words stands, between its calls and before its closing line."),
                    _ => format!("At {level}, the same turn written under `say`: its text stays commentary, and its message stands."),
                },
                level,
                vec![Change {
                    replace: Some(with_items(&[(&ask, false), (&reply, false)])),
                    words: worked_words(id),
                    reaches_start: Some(true),
                    ..Change::default()
                }],
            ));
        }
    }
    let mut older = worked_reply("r22", "text");
    older.as_object_mut().unwrap().remove("replyMethod");
    let facts = RowFacts {
        turn_said: Some(false),
        ..RowFacts::default()
    };
    cases.push(fold_case(
        "no-method-turn-said-false",
        "At Conversation, an older row with no recorded method that ends a turn Chat Views found no `say` message in: all its text blocks stand.",
        "conversation",
        vec![Change {
            replace: Some({
                let mut listed = items_of(&ask, false);
                listed.extend(items(&older, facts));
                listed
            }),
            words: worked_words("r22"),
            reaches_start: Some(true),
            ..Change::default()
        }],
    ));
    // Live: the reply's blocks as they stream, before anything marks the
    // turn's end. Its first words stand at once; a block announced with no
    // words yet stands as nothing until they come.
    let live = |parts: Value| with_method("text", reply("r23", parts));
    let first = live(json!([
        {"type": "text", "order": 0, "partKey": "0", "text": "Reading"},
        tool(1, "r23_read", "read", false),
        {"type": "text", "order": 2, "partKey": "2", "text": ""},
    ]));
    let later = live(json!([
        {"type": "text", "order": 0, "partKey": "0", "text": "Reading the log."},
        tool(1, "r23_read", "read", true),
        {"type": "text", "order": 2, "partKey": "2", "text": "It times out"},
    ]));
    cases.push(fold_case(
        "text-mode-live",
        "At Conversation, live words written under `text` stand as they stream, while the call still runs; an announced block stands once its words arrive.",
        "conversation",
        vec![
            Change {
                replace: Some(with_items(&[(&ask, false), (&first, false)])),
                words: [("r23_read".to_owned(), read_words(&["test.log"]))].into(),
                reaches_start: Some(true),
                working: Some(true),
                ..Change::default()
            },
            Change {
                messages: vec![MessageItems {
                    message_id: "r23".into(),
                    items: items_of(&later, false),
                }],
                ..Change::default()
            },
        ],
    ));
    cases
}

/// The set's files: every case below, with the choices that move under its
/// merges.
fn generate() -> BTreeMap<String, Vec<u8>> {
    let mut folds = fold_cases();
    folds.extend(more_fold_cases());
    folds.extend(merge_fold_cases());
    folds.extend(text_mode_fold_cases());
    let picks = pick_cases(&folds);
    let mut words = words_cases();
    words.extend(more_words_cases());
    let cases = json!({
        "items": item_cases(),
        "words": words,
        "folds": folds,
        "quotes": quote_cases(),
        "picks": picks,
    });
    let mut text = serde_json::to_string_pretty(&cases).unwrap();
    text.push('\n');
    let mut files = BTreeMap::new();
    files.insert("cases.json".to_owned(), text.into_bytes());
    files.insert("README.md".to_owned(), README.as_bytes().to_vec());
    let mut sums = String::new();
    for (name, bytes) in &files {
        for byte in hmac_sha256::Hash::hash(bytes) {
            let _ = write!(sums, "{byte:02x}");
        }
        let _ = writeln!(sums, "  {name}");
    }
    files.insert("SHA256SUMS".to_owned(), sums.into_bytes());
    files
}

#[test]
fn the_chat_vectors_are_current() {
    let files = generate();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("vectors/{SET}"));
    if std::env::var_os(BLESS).is_some() {
        fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in &files {
            fs::write(dir.join(name), bytes).unwrap();
        }
        return;
    }
    for (name, bytes) in &files {
        let on_disk = fs::read(dir.join(name))
            .unwrap_or_else(|error| panic!("{SET}/{name}: {error}; run the tests with {BLESS}=1"));
        assert!(
            on_disk == *bytes,
            "{SET}/{name} differs from a regeneration; run the tests with {BLESS}=1 and review the result"
        );
    }
}

/// The cases say what their `about` says: each fold's last entries, checked
/// here by hand so a regeneration can't record a wrong answer.
#[test]
fn the_chat_vectors_say_what_they_claim() {
    let mut folds = fold_cases();
    folds.extend(more_fold_cases());
    folds.extend(text_mode_fold_cases());
    let last = |name: &str| -> Vec<Value> {
        let case = folds.iter().find(|case| case["name"] == name).unwrap();
        let mut fold = Fold::new(serde_json::from_value(case["settings"].clone()).unwrap());
        let mut entries = Vec::new();
        for step in case["steps"].as_array().unwrap() {
            let change: Change = serde_json::from_value(step["change"].clone()).unwrap();
            let update = fold.update(change);
            assert_eq!(serde_json::to_value(&update).unwrap(), step["update"]);
            let from = update.from;
            entries.truncate(from);
            entries.extend(update.entries);
        }
        assert_eq!(entries, fold.entries());
        entries
            .iter()
            .map(|entry| serde_json::to_value(entry).unwrap())
            .collect()
    };
    let hidden = last("hidden-between");
    assert_eq!(hidden[1]["items"], json!(["ck_1", "ck_2"]));
    assert_eq!(hidden[1]["phrases"], json!(["Read 2 files"]));
    let queued = last("queued");
    assert_eq!(queued.last().unwrap()["id"], "p2");
    let answer = last("answer-then-reasoning");
    assert_eq!(answer[1], json!({"type": "item", "id": "r4#k0"}));
    assert_eq!(answer[2], json!({"type": "item", "id": "r4#k1"}));
    assert_eq!(answer[3], json!({"type": "item", "id": "r3#k0"}));
    assert_eq!(answer[4]["phrases"], json!(["Thought"]));
    assert_eq!(answer.len(), 5);
    let notes = last("notes-alone");
    assert_eq!(
        notes,
        ["p1", "r10#0", "r10#1"].map(|id| json!({"type": "item", "id": id}))
    );
    let decided = last("turn-said-false-arrives");
    assert_eq!(
        decided,
        ["p3", "r12#k0"].map(|id| json!({"type": "item", "id": id}))
    );
    let said = last("turn-said-true-arrives");
    assert_eq!(said, [json!({"type": "item", "id": "p3"})]);
    let hidden_stretches = last("hidden-stretches");
    assert_eq!(hidden_stretches[1], json!({"type": "item", "id": "r11#0"}));
    assert_eq!(hidden_stretches[2]["items"], json!(["ck_12"]));
    assert_eq!(hidden_stretches[3], json!({"type": "item", "id": "r11#3"}));
    assert_eq!(hidden_stretches.len(), 4);
    let edge = last("page-edge");
    assert_eq!(edge[0]["startHeld"], false);
    assert_eq!(edge.last().unwrap()["startHeld"], false);
    assert_eq!(edge.last().unwrap()["how"], "open");
    let named = last("named-and-unnamed");
    assert_eq!(named[1]["phrases"], json!(["Read 2 files", "Used grep"]));
    let older = folds
        .iter()
        .find(|case| case["name"] == "older-page")
        .unwrap();
    assert_eq!(
        older["steps"][1]["update"]["renamed"],
        json!([{"from": "run:ck_1", "to": "run:ck_0"}])
    );
    let late = last("late-start-record");
    assert_eq!(late[1]["items"], json!(["ck_9"]));
    let apart = last("apart-and-rides");
    assert_eq!(apart[1]["items"], json!(["ck_a", "ride-a"]));
    assert_eq!(apart[2]["type"], "apart");
    assert_eq!(apart[2]["items"], json!(["ck_b", "ride-b", "ck_c"]));
    assert_eq!(apart[3]["items"], json!(["ck_d"]));
    assert!(
        !apart
            .iter()
            .any(|entry| entry.to_string().contains("ride-e")),
        "a ride of a hidden call shows nowhere"
    );
    let changed = folds
        .iter()
        .find(|case| case["name"] == "settings-change")
        .unwrap();
    assert_eq!(changed["steps"][1]["update"]["from"], 1);
    assert_eq!(
        changed["steps"][1]["update"]["entries"][0]["items"],
        json!(["ck_a", "ck_b", "ck_c", "ck_d"])
    );
    assert_eq!(changed["steps"][2]["update"]["entries"], json!(apart[1..]));
    let several = last("several-at-once");
    assert_eq!(
        several[1]["phrases"],
        json!(["Read 2 files", "Ran 1 command"])
    );
    assert_eq!(several[1]["working"], false);
    assert_eq!(several[2]["id"], "r2#k0");
    assert_eq!(several[3]["id"], "local-2");

    // The v6 cases: under `text` every text block stands at every level, in
    // order around the calls; under `say` only the message does where
    // commentary is hidden.
    let stands = |entries: &[Value]| -> Vec<String> {
        entries
            .iter()
            .filter(|entry| entry["type"] == "item")
            .map(|entry| entry["id"].as_str().unwrap().to_owned())
            .collect()
    };
    for level in ["conversation", "activity", "work", "everything"] {
        assert_eq!(
            stands(&last(&format!("text-mode-{level}"))),
            ["p20", "r20#0", "r20#2", "r20#4"],
            "{level}"
        );
    }
    for level in ["conversation", "activity"] {
        assert_eq!(
            stands(&last(&format!("say-mode-{level}"))),
            ["p20", "r21#4"],
            "{level}"
        );
    }
    assert_eq!(
        stands(&last("no-method-turn-said-false")),
        ["p20", "r22#0", "r22#2", "r22#4"]
    );
    let live = folds
        .iter()
        .find(|case| case["name"] == "text-mode-live")
        .unwrap();
    let first = live["steps"][0]["update"]["entries"].as_array().unwrap();
    assert_eq!(stands(first), ["p20", "r23#0"]);
    assert_eq!(stands(&last("text-mode-live")), ["p20", "r23#0", "r23#2"]);

    // The v3 cases: one merge keeps the first stretch's id, the other names a
    // new stretch twice; the choices move by the rule; the record wins.
    folds.extend(merge_fold_cases());
    let existing = folds
        .iter()
        .find(|case| case["name"] == "merge-existing")
        .unwrap();
    assert_eq!(
        existing["steps"][1]["update"]["renamed"],
        json!([{"from": "run:ck_d", "to": "run:ck_a"}])
    );
    let new = folds
        .iter()
        .find(|case| case["name"] == "merge-new")
        .unwrap();
    assert_eq!(
        new["steps"][1]["update"]["renamed"],
        json!([{"from": "run:ck_a", "to": "run:ck_0"}, {"from": "run:ck_d", "to": "run:ck_0"}])
    );
    let picks = pick_cases(&folds);
    let after =
        |name: &str| picks.iter().find(|case| case["name"] == name).unwrap()["after"].clone();
    assert_eq!(after("existing-keeps-its-own"), json!({"run:ck_a": "shut"}));
    assert_eq!(
        after("existing-takes-the-joiner"),
        json!({"run:ck_a": "open"})
    );
    assert_eq!(after("new-takes-the-earliest"), json!({"run:ck_0": "open"}));
    assert_eq!(after("new-earliest-had-none"), json!({}));
    let words = more_words_cases();
    assert_eq!(words[0]["words"]["what"], "fold.rs");
    assert_eq!(words[0]["words"]["same"], json!(["src/chat/fold.rs"]));
}
