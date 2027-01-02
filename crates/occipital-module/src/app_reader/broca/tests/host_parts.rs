//! Text a host writes into a user message, such as Claude Code's
//! `[Request interrupted by user]` after a stop, is not the person's words. A
//! runner names those parts by key in the read's `host_parts` display fact
//! (runner contract 0.8.33), optionally with a code for a marker it matched
//! exactly. The apps get each as an `injected` part marked `host`, with its
//! `hostCode`, and its text stays out of the row's `text`, which the phone
//! draws the person's bubble from.
//!
//! A host can also write parts into a reply (runner contract 0.8.46): the
//! empty reasoning blocks that record that a fallback model answered. Those
//! are bookkeeping, not anyone's words, so the apps don't get them at all.
//! The runner's `model_fallback` fact names both models instead, and the row
//! carries it as `modelFallback` for a quiet note under the reply.

use super::*;
use cortexkit_role_llm_runner::vectors;
use std::path::Path;

fn vector(name: &str) -> Value {
    serde_json::from_str(vectors::file(name).unwrap()).unwrap()
}

/// The app row for one read entry of a Claude Code session.
fn row(entry: &Value) -> Value {
    broca_entries::display_rows(
        std::slice::from_ref(entry),
        false,
        broca_entries::DisplayProfile::ClaudeCode,
        &[],
    )
    .unwrap()
    .remove(0)
    .display
}

/// The contract's cases: in a user message, every host part becomes a host
/// `injected` part with its code, when it has one, and the row's text keeps
/// only the sender's words. The text of a coded part is kept too, as the
/// fallback for a code an app doesn't know. In a reply, a host part is left
/// out, and `model_fallback` reaches the row as `modelFallback` only when
/// the read names it: a boundary marker that doesn't parse names none. Since
/// runner contract 0.9.9 a fallback's reason may come without the provider's
/// refusal category, and still reaches the row.
#[test]
fn the_contract_cases_serve_host_parts_apart_from_the_persons_words() {
    let file = vector("display-host-codes.json");
    let cases = file["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 8);
    let mut fallbacks = 0;
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let row = row(&case["read"]);
        let reply = case["read"]["role"] == "assistant";
        let fallback = &case["row"]["model_fallback"];
        assert_eq!(fallback, &case["read"]["model_fallback"], "{name}");
        if fallback.is_null() {
            assert!(row.get("modelFallback").is_none(), "{name}: {row}");
        } else {
            fallbacks += 1;
            assert_eq!(&row["modelFallback"], fallback, "{name}: {row}");
        }
        let expected: Vec<Value> = case["row"]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| !(reply && part["host"] == true))
            .map(|part| {
                let mut app = if part["host"] == true {
                    json!({"type": "injected", "text": part["text"], "host": true})
                } else {
                    json!({"type": "text", "text": part["text"]})
                };
                if let Some(code) = part.get("host_code") {
                    app["hostCode"] = code.clone();
                }
                app
            })
            .collect();
        let served: Vec<Value> = row["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| {
                let mut part = part.clone();
                for key in ["partIndex", "partKey"] {
                    part.as_object_mut().unwrap().remove(key);
                }
                part
            })
            .collect();
        assert_eq!(served, expected, "{name}");
        let words: String = case["row"]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| part["host"] != true)
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect();
        assert_eq!(row["text"], words, "{name}");
    }
    // The parsed boundary marker and the runner's own record.
    assert_eq!(fallbacks, 3);
}

/// Broca names a reply's host parts by served part key too, and leaves the
/// reasoning the model wrote after them in place.
#[test]
fn a_broca_reply_drops_its_host_parts_and_keeps_the_rest() {
    let entry = json!({"mid": "m1", "ordinal": 1, "part_keys": ["k-mark", "k-think", "k-text"],
        "message": {"role": "assistant", "content": [
            {"type": "reasoning", "text": "\u{2060}",
                "signature": "cortexkit-server-fallback-v1:claude-fable-5-2|claude-opus-4-8"},
            {"type": "reasoning", "text": "Checking the file first."},
            {"type": "text", "text": "Done."}]},
        "host_parts": [{"part": "k-mark", "host_code": "server_fallback"}],
        "model_fallback": {"requested": "claude-fable-5-2", "answered": "claude-opus-4-8"}});
    let row = broca_entries::rows(&[entry], false)
        .unwrap()
        .remove(0)
        .display;
    let kinds: Vec<&Value> = row["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| &part["type"])
        .collect();
    assert_eq!(kinds, ["reasoning", "text"], "{row}");
    assert_eq!(row["parts"][0]["text"], "Checking the file first.", "{row}");
    assert_eq!(row["parts"][0]["partIndex"], 1, "{row}");
    assert_eq!(
        row["modelFallback"],
        json!({"requested": "claude-fable-5-2", "answered": "claude-opus-4-8"})
    );
}

/// A `model_fallback` the contract refuses (repeated or empty ids), or one on
/// a message that isn't a reply, costs only the note: the message still reads
/// whole.
#[test]
fn a_fallback_fact_that_doesnt_hold_is_left_out() {
    for (role, fallback) in [
        ("assistant", json!({"requested": "m", "answered": "m"})),
        ("assistant", json!({"requested": "", "answered": "m"})),
        ("assistant", json!("m")),
        ("user", json!({"requested": "a", "answered": "b"})),
    ] {
        let entry = json!({"ordinal": 1, "mid": "m1", "role": role,
            "message": {"role": role, "content": [{"type": "text", "text": "Words."}]},
            "model_fallback": fallback});
        for row in [
            row(&entry),
            broca_entries::rows(std::slice::from_ref(&entry), false)
                .unwrap()
                .remove(0)
                .display,
        ] {
            assert_eq!(row["text"], "Words.", "{role} {fallback}: {row}");
            assert!(
                row.get("modelFallback").is_none(),
                "{role} {fallback}: {row}"
            );
        }
    }
}

/// A fact naming no part of the entry marks nothing, and a fact on an entry
/// that is neither a user message nor a reply is ignored.
#[test]
fn a_fact_marks_only_a_part_it_names() {
    for (role, key) in [("user", "missing"), ("assistant", "missing")] {
        let entry = json!({"ordinal": 1, "mid": "m1", "role": role,
            "message": {"role": role, "content": [{"type": "text", "text": "Words."}]},
            "host_parts": [{"part": key}]});
        let row = row(&entry);
        assert_eq!(row["parts"][0]["type"], "text", "{role}: {row}");
        assert_eq!(row["text"], "Words.", "{role}: {row}");
    }
}

/// Broca names its parts by served part key, and the same fact marks them.
#[test]
fn broca_entries_take_the_fact_by_part_key() {
    let entry = json!({"mid": "m1", "ordinal": 1, "part_keys": ["k-host", "k-words"],
        "message": {"role": "user", "content": [
            {"type": "text", "text": "[Request interrupted by user]\n"},
            {"type": "text", "text": "Go on."}]},
        "host_parts": [{"part": "k-host", "host_code": "interrupted"}]});
    let row = broca_entries::rows(&[entry], false)
        .unwrap()
        .remove(0)
        .display;
    assert_eq!(row["text"], "Go on.", "{row}");
    assert_eq!(
        (
            &row["parts"][0]["type"],
            &row["parts"][0]["host"],
            &row["parts"][0]["hostCode"]
        ),
        (&json!("injected"), &json!(true), &json!("interrupted"))
    );
}

/// OpenCode 2 writes some text into a conversation itself, as its own native
/// `synthetic` message, which the runner contract counts as host text whole:
/// it carries no `host_parts` fact. The apps get it in the shape of a person's
/// message that holds only host text: a `user` row with empty `text` whose
/// only part is a host `injected` part, with no code. The phone draws nothing
/// for that row and the desktop hides it, so the text is never anyone's words,
/// unless a code tells it what to say.
/// OpenCode 2's other native roles keep their names.
#[test]
fn an_opencode2_synthetic_message_is_host_text() {
    let entry = |kind: &str| {
        json!({"ordinal": 1, "mid": "m1",
            "message": {"id": "msg_1", "type": kind, "text": "Continue if you have next steps."}})
    };
    let row = |kind: &str| {
        broca_entries::display_rows(
            &[entry(kind)],
            false,
            broca_entries::DisplayProfile::OpenCode2,
            &[],
        )
        .unwrap()
        .remove(0)
        .display
    };
    let synthetic = row("synthetic");
    assert_eq!(
        (&synthetic["role"], &synthetic["text"]),
        (&json!("user"), &json!("")),
        "{synthetic}"
    );
    assert_eq!(
        synthetic["parts"],
        json!([{"type": "injected", "text": "Continue if you have next steps.",
            "host": true, "partIndex": 0, "partKey": "0"}])
    );
    for kind in ["system", "skill"] {
        let row = row(kind);
        assert_eq!(row["role"], kind, "{row}");
        assert_eq!(row["parts"][0]["type"], "text", "{row}");
    }
}

/// A `host_parts` fact on an OpenCode 2 `synthetic` message names a code for
/// the wording, such as `continued_after_interruption` for the fixed text
/// OpenCode writes to make the model go on after an interrupted reply. The
/// row stays host text either way; a fact naming no part of it adds nothing.
#[test]
fn an_opencode2_synthetic_message_takes_its_code_from_the_fact() {
    let text = "The previous response was interrupted. Continue from where you left off \
        without repeating completed content.";
    let row = |facts: Value| {
        let entry = json!({"ordinal": 1, "mid": "m1", "host_parts": facts,
            "message": {"id": "msg_1", "type": "synthetic", "text": text}});
        broca_entries::display_rows(
            &[entry],
            false,
            broca_entries::DisplayProfile::OpenCode2,
            &[],
        )
        .unwrap()
        .remove(0)
        .display
    };
    let coded = row(json!([{"part": "0", "host_code": "continued_after_interruption"}]));
    assert_eq!(
        (&coded["role"], &coded["text"]),
        (&json!("user"), &json!("")),
        "{coded}"
    );
    assert_eq!(
        coded["parts"],
        json!([{"type": "injected", "text": text, "host": true,
            "hostCode": "continued_after_interruption", "partIndex": 0, "partKey": "0"}])
    );
    for facts in [
        json!([]),
        json!([{"part": "7", "host_code": "continued_after_interruption"}]),
    ] {
        let row = row(facts);
        assert_eq!(row["parts"][0]["host"], true, "{row}");
        assert!(row["parts"][0].get("hostCode").is_none(), "{row}");
    }
}

/// In a real Claude Code session (Thalamus's recorded `runner-pages-claude-code-v1`
/// set, which `claude_code_pages` checks), the interrupt marker Claude Code
/// wrote before the person's next message leaves the bubble once the runner
/// names it.
#[test]
fn a_recorded_interrupt_marker_leaves_the_persons_bubble() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "tests/data/runner-pages-claude-code-v1/02-tool-outcomes/session-read-media-refs.json",
    );
    let read: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut entry = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["ordinal"] == 14)
        .unwrap()
        .clone();
    assert_eq!(
        entry["message"]["content"][1]["text"],
        "[Request interrupted by user]\n"
    );
    assert!(row(&entry)["text"]
        .as_str()
        .unwrap()
        .starts_with("[Request interrupted by user]"));
    entry["host_parts"] = json!([{"part": "1", "host_code": "interrupted"}]);
    let row = row(&entry);
    assert_eq!(row["text"], "Call echo, then wait for it.", "{row}");
    assert_eq!(row["parts"][0]["hostCode"], "interrupted", "{row}");
}

/// Thalamus's recorded continuation rows (`thalamus-host-rows-v2`, real
/// OpenCode 2.2.3, copied unchanged): for each of the three fixed texts
/// OpenCode writes to make the model go on, the read's `host_parts` fact names
/// the projected part's key and its code, and the row reaches the apps as host
/// text carrying that code. The display row and the `tag_read` entry the set
/// also holds mark the same part with the same code. Thalamus's first
/// recording (`host-rows-v1`, not pinned) keyed the read fact `text`, the key
/// compaction uses for that part, which names no part the projection has, so
/// no code reached the apps.
#[test]
fn thalamus_recorded_continuation_rows_carry_their_codes() {
    use cortexkit_role_llm_runner::display::{self, DisplayPart, DisplayRow};
    use cortexkit_role_llm_runner::read::ReadMessage;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-host-rows-v2");
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).unwrap();
    // Fourteen samples and the README.
    assert_eq!(sums.lines().count(), 15);
    for line in sums.lines() {
        let (expected, name) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    let load = |name: String| -> Value {
        serde_json::from_slice(&std::fs::read(root.join(&name)).unwrap())
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    for code in [
        "continued_after_interruption",
        "continued_after_output_limit",
        "continued_after_restart",
    ] {
        let read = load(format!("{code}-read.json"));
        let row = broca_entries::display_rows(
            std::slice::from_ref(&read),
            false,
            broca_entries::DisplayProfile::OpenCode2,
            &[],
        )
        .unwrap()
        .remove(0)
        .display;
        let text = &read["message"]["text"];
        assert_eq!(
            (&row["role"], &row["text"]),
            (&json!("user"), &json!("")),
            "{code}: {row}"
        );
        assert_eq!(
            row["parts"],
            json!([{"type": "injected", "text": text, "host": true,
                "hostCode": code, "partIndex": 0, "partKey": "0"}]),
            "{code}"
        );
        // The runner's fact names a key the contract's own projection has.
        let entry: ReadMessage = serde_json::from_value(read.clone()).unwrap();
        let projected = display::project("opencode-v2", &entry.message, None).unwrap();
        let keys: Vec<&str> = projected.parts.iter().map(DisplayPart::part).collect();
        entry.check_host_parts("synthetic", &keys).unwrap();
        // Its display row and `tag_read` entry mark the same part alike.
        let shown: DisplayRow =
            serde_json::from_value(load(format!("{code}-display.json"))).unwrap();
        assert_eq!(
            (shown.parts[0].part(), shown.parts[0].host_code()),
            ("0", Some(code))
        );
        let tag = load(format!("{code}-tag-read.json"));
        assert_eq!(tag["entry"]["host_parts"], read["host_parts"], "{code}");
        assert_eq!((&tag["host_code"], &tag["part"]), (&json!(code), &json!(0)));
    }
}

/// The sample set `phone-reader-host-notes-v3`: an OpenCode 2 chat holding
/// Thalamus's three recorded continuation rows, unchanged but numbered from
/// ordinal 1 in their recorded order, served through Occipital's own handlers
/// as a phone's route reaches them. Each is a `user` row with empty `text` whose one part is a
/// host `injected` part carrying its code, so the apps can word each as their
/// own quiet note.
#[tokio::test]
async fn the_host_note_v3_samples_are_what_the_reader_serves() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/thalamus-host-rows-v2");
    // In the order the recording wrote them (ordinals 3, 5 and 9).
    let codes = [
        "continued_after_interruption",
        "continued_after_restart",
        "continued_after_output_limit",
    ];
    let mut recorded = 0;
    let chat: Vec<Value> = codes
        .iter()
        .enumerate()
        .map(|(index, code)| {
            let name = format!("{code}-read.json");
            let mut entry: Value =
                serde_json::from_slice(&std::fs::read(root.join(&name)).unwrap()).unwrap();
            let ordinal = entry["ordinal"].as_u64().unwrap();
            assert!(ordinal > recorded, "{name}");
            recorded = ordinal;
            entry["ordinal"] = json!(index + 1);
            entry
        })
        .collect();
    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = chat;
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::Hosts(
                THALAMUS_RUNNER_MODULE_ID,
                "opencode2",
            )))),
            Arc::new(super::tool_display_samples::AnyHarness(route)),
        ),
    )));
    let mut served = super::served_samples::Served::new("phone-reader-host-notes-v3", app);
    let request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": "ses_head", "harness": "opencode2", "limit": 50}});
    let reply = served.read(1, &request).await;
    let rows = super::served_samples::decoded(&reply)["result"]["messages"].clone();
    let shown: Vec<(Value, Value, Value)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row["parts"].as_array().unwrap().len(), 1, "{row}");
            let part = &row["parts"][0];
            assert_eq!(
                (&part["type"], &part["host"]),
                (&json!("injected"), &json!(true))
            );
            (
                row["role"].clone(),
                row["text"].clone(),
                part["hostCode"].clone(),
            )
        })
        .collect();
    let expected: Vec<(Value, Value, Value)> = codes
        .iter()
        .map(|code| (json!("user"), json!(""), json!(code)))
        .collect();
    assert_eq!(shown, expected);
    served.keep("01-page-host-notes", &request, reply);
    served.check();
}

/// The contract's samples for codes on native `synthetic` rows (runner
/// contract 0.8.48). The coded continuation reaches the apps as a person's
/// row of host text whose part carries the code. A `system` row the contract
/// refuses a code on keeps reading as before: its fact is left out, and its
/// text is shown as the system's own, with no host mark.
#[test]
fn the_contract_synthetic_cases_carry_their_codes() {
    let file = vector("display-synthetic-host-codes.json");
    let row = |entry: &Value| {
        broca_entries::display_rows(
            std::slice::from_ref(entry),
            false,
            broca_entries::DisplayProfile::OpenCode2,
            &[],
        )
        .unwrap()
        .remove(0)
        .display
    };
    let cases = file["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 1);
    for case in cases {
        let row = row(&case["read"]);
        let part = &case["row"]["parts"][0];
        assert_eq!(
            (&row["role"], &row["text"]),
            (&json!("user"), &json!("")),
            "{row}"
        );
        assert_eq!(
            row["parts"],
            json!([{"type": "injected", "text": part["text"], "host": true,
                "hostCode": part["host_code"], "partIndex": 0, "partKey": part["part"]}]),
            "{}",
            case["name"]
        );
    }
    let refused = file["invalid_cases"].as_array().unwrap();
    assert_eq!(refused.len(), 1);
    for case in refused {
        let row = row(&case["read"]);
        assert_eq!(row["role"], "system", "{row}");
        assert_eq!(row["text"], case["read"]["message"]["text"], "{row}");
        assert_eq!(row["parts"][0]["type"], "text", "{row}");
        assert!(row["parts"][0].get("host").is_none(), "{row}");
        assert!(row["parts"][0].get("hostCode").is_none(), "{row}");
    }
}

/// Claude Code writes `No response requested.` as a reply of its own when a chat
/// goes on after a stopped turn. Nobody said it, so no page shows it, and the
/// reply before it still ends its turn. Its words for a refused request show as its
/// own note, never as the agent's words.
#[tokio::test]
async fn a_hosts_filler_reply_is_left_out() {
    let filler = |parts: Value| {
        json!({"mid": "m3", "ordinal": 3, "created_at": 703, "message": {"role": "assistant",
            "content": [{"type": "text", "text": "No response requested."}]}, "host_parts": parts})
    };
    let coded = json!([{"part": "0", "host_code": "unanswered_filler"}]);
    for (parts, shown) in [
        (coded, vec!["m1", "m2", "m4"]),
        (json!([]), vec!["m1", "m2", "m3", "m4"]),
        (
            json!([{"part": "0", "host_code": "request_refused"}]),
            vec!["m1", "m2", "m3", "m4"],
        ),
        // Another thing that the host wrote leaves a reply that came back empty.
        (
            json!([{"part": "0", "host_code": "server_fallback"}]),
            vec!["m1", "m2", "m3", "m4"],
        ),
    ] {
        for harness in ["broca", "claude-code"] {
            let route = FakeRoute::new();
            *route.describe.lock().unwrap() = Some(describe_with(&["history_display"]));
            let say = |at: u64, role: &str, text: &str| {
                json!({"mid": format!("m{at}"), "ordinal": at, "created_at": 700 + at,
                    "message": {"role": role, "content": [{"type": "text", "text": text}]}})
            };
            *route.entries.lock().unwrap() = vec![
                say(1, "user", "Please look."),
                say(2, "assistant", "I looked."),
                filler(parts.clone()),
                say(4, "user", "Go on."),
            ];
            let chat = Resolved {
                harness: harness.into(),
                ..resolved()
            };
            let source = BrocaSource::new(chat, route);
            let head = source.head().await.unwrap();
            let page = source.newest_from(&head, 50).await.unwrap();
            let mids: Vec<&str> = page.rows.iter().map(|row| row.mid.as_str()).collect();
            assert_eq!(mids, shown, "{harness} {parts}");
            let is_refused = parts[0]["host_code"] == "request_refused";
            if is_refused {
                use occipital_app_reader::chat_list::stored;
                let entries = stored::entries(&page.rows[2], &stored::Facts::default());
                let [note] = &entries[..] else {
                    panic!("{harness} {entries:?}");
                };
                assert_eq!(note.kind, occipital_chat_list::Kind::Arrival, "{harness}");
                assert_eq!(note.content["text"], "No response requested.");
                assert_eq!(note.content["parts"][0]["hostCode"], "request_refused");
            }
            let ends = page.rows[1].display["_turnFinal"] == true;
            assert_eq!(ends, shown.len() == 3 || is_refused, "{harness} {parts}");
        }
    }
}
