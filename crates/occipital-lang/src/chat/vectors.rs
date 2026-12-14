//! The `chat-fold-v1` vectors: rows as Chat Views serves them, the items the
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
const SET: &str = "chat-fold-v1";

const README: &str = r#"# chat-fold-v1

What cortexkit-occipital-lang's `chat` module answers, for the apps to replay
through its C interface (`occ_chat_*`) or Swift wrappers. Every row is
synthetic, in the shape Chat Views serves.

`cases.json` holds three lists:

- `items`: `{name, about, row, facts, items}`. `occ_chat_items(row, facts)`
  answers `items`.
- `words`: `{name, about, request, words}`. `occ_chat_call_words(request)`
  answers `words`.
- `folds`: `{name, about, settings, steps}`. Make a fold with
  `occ_chat_fold_new(settings)`, where `settings` names a level of the table
  (`occ_chat_levels`) and is that level's kinds and stretch policy; then for
  each step, `occ_chat_fold_update(fold, step.change)` answers `step.update`.
  An app replaying a step replaces its entries from `update.from` with
  `update.entries`, and moves the person's open or shut choice for each
  stretch in `update.renamed`.
- `quotes`: `{name, about, messages, hidden}`. `hidden_quotes(messages)`
  (Rust only; the apps apply the same rule) answers `hidden`.

The fold cases cover what both apps found: a hidden item between two
stretches, a stretch of commentary alone, the person's queued message, a
stored answer followed by reasoning, a running call at the edge of the rows
an app holds, the bare closing word, things named and unnamed counted
together, a live block becoming its stored part, a Pi reply renamed while its
stretch is open, an older page joining the first stretch, and a late start
record changing a call's kind after the fold was rebuilt.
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

fn tool(order: u64, key: &str, tool: &str, done: bool) -> Value {
    let mut part = json!({"type": "tool", "order": order, "partKey": order.to_string(),
        "callKey": key, "tool": tool, "startedAtMs": 1_000 + order});
    if done {
        part["finishedAtMs"] = json!(2_000 + order);
        part["outputBytes"] = json!(12);
    }
    part
}

fn items_of(row: &Value, say: bool) -> Vec<Item> {
    items(
        row,
        RowFacts {
            say,
            answers_ask: false,
        },
    )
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
            reply("r1", json!([
                {"type": "reasoning", "order": 0, "partKey": "0", "text": "x"},
                {"type": "text", "order": 1, "partKey": "1", "text": "Reading the log."},
                tool(2, "ck_read", "read", true),
                {"type": "tool", "order": 3, "partKey": "3", "tool": "bash", "startedAtMs": 1003},
                {"type": "tool", "order": 4, "partKey": "4", "tool": "ask", "callKey": "ck_ask",
                    "input": {"question": "Ship it?"}, "finishedAtMs": 2004, "outputBytes": 2},
                {"type": "message", "order": 5, "partKey": "5", "callId": "call_say", "text": "It passed."},
            ])),
            json!({"say": true}),
        ),
        (
            "final",
            "The step Chat Views marks as ending its turn, for an agent without `say`: its text is the answer, its bare closing word is never shown, and reasoning after the answer is still reasoning.",
            {
                let mut row = reply("r2", json!([
                    {"type": "text", "partKey": "0", "text": "It passed: 1,651 tests."},
                    {"type": "reasoning", "partKey": "1", "text": "y"},
                ]));
                row["turnFinal"] = json!(true);
                row
            },
            json!({}),
        ),
        (
            "closing-word",
            "The bare closing word, marked `endsTurn`, and a reply that only contains the word, which is not marked.",
            {
                let mut row = reply("r3", json!([
                    {"type": "text", "partKey": "0", "text": "sent", "endsTurn": true},
                    {"type": "text", "partKey": "1", "text": "The report was sent."},
                ]));
                row["turnFinal"] = json!(true);
                row
            },
            json!({"say": true}),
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
    let mut fold = Fold::new(settings(level));
    let steps: Vec<Value> = changes
        .into_iter()
        .map(|change| {
            let request = serde_json::to_value(&change).unwrap();
            json!({"change": request, "update": fold.update(change)})
        })
        .collect();
    json!({"name": name, "about": about, "level": level,
        "settings": settings(level), "steps": steps})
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
            {"type": "text", "partKey": "2", "text": "sent", "endsTurn": true},
        ]),
    );
    answered["turnFinal"] = json!(true);
    let musing = reply(
        "r4",
        json!([
            {"type": "text", "partKey": "0", "text": "Looking."},
            {"type": "text", "partKey": "1", "text": "Still looking."},
        ]),
    );
    cases.push(fold_case(
        "answer-then-reasoning",
        "At Work, a stored answer followed by reasoning: the answer stands, the reasoning after it is its own stretch, the closing word shows nowhere, and words to nobody alone still say something.",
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

fn generate() -> BTreeMap<String, Vec<u8>> {
    let cases = json!({
        "items": item_cases(),
        "words": words_cases(),
        "folds": fold_cases(),
        "quotes": quote_cases(),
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
            .unwrap_or_else(|error| panic!("{name}: {error}; run the tests with {BLESS}=1"));
        assert!(
            on_disk == *bytes,
            "{name} differs from a regeneration; run the tests with {BLESS}=1 and review the result"
        );
    }
}

/// The cases say what their `about` says: each fold's last entries, checked
/// here by hand so a regeneration can't record a wrong answer.
#[test]
fn the_chat_vectors_say_what_they_claim() {
    let folds = fold_cases();
    let last = |name: &str| -> Vec<Value> {
        let case = folds.iter().find(|case| case["name"] == name).unwrap();
        let mut fold = Fold::new(settings(case["level"].as_str().unwrap()));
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
    assert_eq!(answer[1]["phrases"], json!(["Commented 2 times"]));
    assert_eq!(answer[2], json!({"type": "item", "id": "r3#k0"}));
    assert_eq!(answer[3]["phrases"], json!(["Thought"]));
    assert_eq!(answer.len(), 4);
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
}
