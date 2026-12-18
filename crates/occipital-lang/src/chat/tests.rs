use serde_json::{json, Value};

use super::*;

fn row(role: &str, parts: Value) -> Value {
    json!({"messageId": "m1", "role": role, "parts": parts})
}

fn kinds(items: &[Item]) -> Vec<(String, ItemKind)> {
    items
        .iter()
        .map(|item| (item.id.clone(), item.kind))
        .collect()
}

#[test]
fn who_said_what_follows_the_marks_and_the_parts() {
    use who::{speaker, Speaker};
    let person = row("user", json!([{"type": "text", "text": "Hi"}]));
    assert_eq!(speaker(&person, false), Speaker::Person);
    let mut relayed = person.clone();
    relayed["sentBy"] = json!({"agent": "agent_1"});
    assert_eq!(speaker(&relayed, false), Speaker::Other);
    // Only a host's reminder: nothing of the person's is left.
    let reminder = row(
        "user",
        json!([{"type": "text", "text": "<system-reminder>x</system-reminder>"}]),
    );
    assert_eq!(speaker(&reminder, false), Speaker::Other);
    let wake = json!({"messageId": "w", "role": "user", "notice": {}, "parts": []});
    assert_eq!(speaker(&wake, true), Speaker::AskAnswer);
    assert_eq!(speaker(&wake, false), Speaker::Other);
    let mut hand_off = person.clone();
    hand_off["handOff"] = json!(true);
    assert_eq!(speaker(&hand_off, false), Speaker::HandOff);
    assert_eq!(speaker(&row("assistant", json!([])), false), Speaker::Agent);
}

#[test]
fn an_agent_row_becomes_its_parts_with_stable_ids() {
    let reply = row(
        "assistant",
        json!([
            {"type": "reasoning", "order": 0, "partKey": "0", "text": "x"},
            {"type": "text", "order": 1, "partKey": "1", "text": "Checking."},
            {"type": "tool", "order": 2, "partKey": "2", "tool": "read", "callKey": "ck_1",
                "startedAtMs": 10, "finishedAtMs": 20, "outputBytes": 3},
            {"type": "tool", "partKey": "3", "tool": "bash"},
            {"type": "tool", "partKey": "4", "tool": "ask", "input": {"question": "Go?"}},
            {"type": "tool", "partKey": "5", "tool": "ask", "input": {"action": "list"}},
            {"type": "message", "partKey": "6", "text": "Done."},
            {"type": "injected", "host": true, "partKey": "7", "text": ""},
        ]),
    );
    let items = items(&reply, RowFacts::default());
    assert_eq!(
        kinds(&items),
        [
            ("m1#0".into(), ItemKind::Thinking),
            ("m1#1".into(), ItemKind::Commentary),
            ("ck_1".into(), ItemKind::Call),
            ("m1#k3".into(), ItemKind::Call),
            ("m1#k4".into(), ItemKind::Ask),
            ("m1#k5".into(), ItemKind::Call),
            ("m1#k6".into(), ItemKind::Say),
        ]
    );
    let read = items[2].call.as_ref().unwrap();
    assert!(!read.running && !read.failed);
    assert_eq!(
        (read.started_at_ms, read.finished_at_ms),
        (Some(10), Some(20))
    );
    // A call with no result yet still runs.
    assert!(items[3].call.as_ref().unwrap().running);
}

/// A row that speaks in text shows every text part with words, wherever it
/// sits in the turn. Whether it does is decided by how the row was written:
/// its recorded method, or with none, Chat Views' `turnSaid` on the row that
/// ends the turn.
#[test]
fn a_row_that_speaks_in_text_stands_every_text_part() {
    use ItemKind::{Call, Commentary, Final, TurnEnd};
    let mut reply = row(
        "assistant",
        json!([
            {"type": "text", "partKey": "0", "text": "Checking."},
            {"type": "tool", "partKey": "1", "tool": "read"},
            {"type": "text", "partKey": "2", "text": "All done."},
            {"type": "text", "partKey": "3", "text": "", "closingRemoved": true},
        ]),
    );
    let said = |turn_said| RowFacts {
        turn_said,
        ..RowFacts::default()
    };
    let kinds_of = |row: &Value, facts: RowFacts| -> Vec<ItemKind> {
        items(row, facts).iter().map(|item| item.kind).collect()
    };
    // A recorded `text` method speaks in text in every row of the turn,
    // whatever `turnSaid` says and before the turn's end is known.
    reply["replyMethod"] = json!("text");
    assert_eq!(
        kinds_of(&reply, said(Some(true))),
        [Final, Call, Final, TurnEnd]
    );
    // A `say` method never does.
    reply["replyMethod"] = json!("say");
    reply["turnFinal"] = json!(true);
    assert_eq!(
        kinds_of(&reply, said(Some(false))),
        [Commentary, Call, Commentary, TurnEnd]
    );
    // With no method recorded, only the row that ends a turn Chat Views
    // decided sent no `say` message speaks in text; an undecided one is never
    // guessed, and a row before the turn's end keeps its commentary.
    reply.as_object_mut().unwrap().remove("replyMethod");
    assert_eq!(
        kinds_of(&reply, said(Some(false))),
        [Final, Call, Final, TurnEnd]
    );
    for turn_said in [None, Some(true)] {
        assert_eq!(
            kinds_of(&reply, said(turn_said)),
            [Commentary, Call, Commentary, TurnEnd],
            "{turn_said:?}"
        );
    }
    reply["turnFinal"] = json!(false);
    assert_eq!(
        kinds_of(&reply, said(Some(false))),
        [Commentary, Call, Commentary, TurnEnd]
    );
    // A part with words left before its closing line still speaks, and a
    // block with no words yet stands as nothing.
    reply["replyMethod"] = json!("text");
    let mut cut = reply.clone();
    cut["parts"][2]["closingRemoved"] = json!(true);
    cut["parts"][0]["text"] = json!("  ");
    assert_eq!(kinds_of(&cut, RowFacts::default()), [Call, Final, TurnEnd]);
}

#[test]
fn arrivals_and_rows_with_nothing_of_anyone() {
    let wake = json!({"messageId": "w1", "role": "user", "notice": {}, "parts": []});
    assert_eq!(
        kinds(&items(&wake, RowFacts::default())),
        [("w1".into(), ItemKind::Arrival)]
    );
    let answer = items(
        &wake,
        RowFacts {
            answers_ask: true,
            ..RowFacts::default()
        },
    );
    assert_eq!(answer[0].kind, ItemKind::AskAnswer);
    let host_only = row(
        "user",
        json!([{"type": "injected", "host": true, "text": "[Request interrupted by user]"}]),
    );
    assert!(items(&host_only, RowFacts::default()).is_empty());
    assert!(items(
        &json!({"messageId": "t", "role": "tool", "parts": []}),
        RowFacts::default()
    )
    .is_empty());
}

fn summary() -> Value {
    json!([
        {"when": {"field": "action", "is": ["create", "update"]}, "verb": "Updated",
            "now": "Updating", "kind": "housekeeping"},
        {"verb": "Read", "now": "Reading", "one": "file", "many": "files",
            "same": "path", "what": {"field": "path", "form": "file_name"}, "kind": "read"},
    ])
}

#[test]
fn call_words_take_the_first_case_that_holds() {
    let read = call_words(
        "read",
        Some(&summary()),
        Some(&json!({"path": "src/chat/fold.rs"})),
        None,
    );
    assert_eq!(read.kind, WorkKind::Read);
    assert_eq!((read.verb.as_str(), read.now.as_str()), ("Read", "Reading"));
    assert_eq!(read.same, ["src/chat/fold.rs"]);
    assert_eq!(read.what.as_deref(), Some("fold.rs"));
    let updated = call_words(
        "board",
        Some(&summary()),
        Some(&json!({"action": "update"})),
        None,
    );
    assert_eq!(updated.kind, WorkKind::Housekeeping);
    assert!(updated.one.is_none());
    // While the call has no record, its start record decides.
    let running = call_words(
        "read",
        Some(&summary()),
        None,
        Some(&json!({"path": ["a/b", "c"]})),
    );
    assert_eq!(running.what.as_deref(), Some("b"));
    assert_eq!(running.what_more, 1);
    // No summary, or a kind this build doesn't know: other work, named by its tool.
    let plain = call_words("grep", None, None, None);
    assert_eq!(
        (plain.verb.as_str(), plain.kind),
        ("Used grep", WorkKind::Other)
    );
    let later = call_words(
        "x",
        Some(&json!([{"verb": "Did", "now": "Doing", "kind": "future"}])),
        None,
        None,
    );
    assert_eq!(later.kind, WorkKind::Other);
    assert_eq!(WorkKind::Message.level_kind(), "sent");
}

#[test]
fn the_level_table_reads_and_each_level_has_every_kind() {
    let table = levels().unwrap();
    assert_eq!(table.levels.len(), 4);
    assert_eq!(table.default_level, "activity");
    for level in &table.levels {
        for kind in &table.kinds {
            assert!(
                level.defaults.contains_key(&kind.id),
                "{} {}",
                level.id,
                kind.id
            );
        }
    }
    let activity = Settings::level("activity").unwrap();
    assert_eq!(activity.stretches, Stretches::Collapsed);
    assert!(!activity.kind("thinking").show);
    assert!(Settings::level("nope").is_none());
}

fn item(id: &str, kind: ItemKind) -> Item {
    Item {
        id: id.into(),
        kind,
        message_id: id.split('#').next().unwrap_or(id).into(),
        call: None,
        of: None,
    }
}

fn call(id: &str, tool: &str) -> Item {
    Item {
        call: Some(CallItem {
            key: id.into(),
            tool: tool.into(),
            ..CallItem::default()
        }),
        ..item(id, ItemKind::Call)
    }
}

fn words(verb: &str, one: Option<(&str, &str)>, same: &[&str], kind: WorkKind) -> Words {
    Words {
        kind,
        verb: verb.into(),
        now: format!("{verb}ing"),
        one: one.map(|(one, _)| one.into()),
        many: one.map(|(_, many)| many.into()),
        same: same.iter().map(|thing| (*thing).into()).collect(),
        what: None,
        what_more: 0,
    }
}

fn work_settings() -> Settings {
    Settings::level("work").unwrap()
}

fn stretches(entries: &[Entry]) -> Vec<&Stretch> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Stretch(stretch) => Some(stretch),
            _ => None,
        })
        .collect()
}

#[test]
fn a_hidden_item_ends_nothing_and_a_queued_message_waits_at_the_end() {
    let mut fold = Fold::new(Settings::level("activity").unwrap());
    let update = fold.update(Change {
        replace: Some(vec![
            item("p", ItemKind::Person),
            call("c1", "read"),
            // Thinking is hidden at Activity, so it joins nothing apart.
            item("t#0", ItemKind::Thinking),
            item("q", ItemKind::Queued),
            call("c2", "read"),
            item("s#0", ItemKind::Say),
        ]),
        words: [
            (
                "c1".into(),
                words("Read", Some(("file", "files")), &["a"], WorkKind::Read),
            ),
            (
                "c2".into(),
                words("Read", Some(("file", "files")), &["b"], WorkKind::Read),
            ),
        ]
        .into(),
        ..Change::default()
    });
    assert_eq!(update.from, 0);
    let entries = fold.entries();
    assert_eq!(entries.len(), 4, "{entries:?}");
    let stretch = &stretches(entries)[0];
    assert_eq!(stretch.items, ["c1", "c2"]);
    assert_eq!(stretch.phrases, ["Read 2 files"]);
    assert_eq!(stretch.how, How::Line);
    assert_eq!(entries[3], Entry::Item { id: "q".into() });
}

#[test]
fn known_and_unknown_things_both_count() {
    let mut fold = Fold::new(work_settings());
    fold.update(Change {
        replace: Some(vec![
            call("c1", "read"),
            call("c2", "read"),
            call("c3", "read"),
            call("c4", "grep"),
        ]),
        words: [
            (
                "c1".into(),
                words("Read", Some(("file", "files")), &["a"], WorkKind::Read),
            ),
            (
                "c2".into(),
                words("Read", Some(("file", "files")), &["a"], WorkKind::Read),
            ),
            (
                "c3".into(),
                words("Read", Some(("file", "files")), &[], WorkKind::Read),
            ),
        ]
        .into(),
        ..Change::default()
    });
    let stretch = stretches(fold.entries())[0];
    // `a` once, the call that names nothing once, and the call with no
    // words under its tool's name.
    assert_eq!(stretch.phrases, ["Read 2 files", "Used grep"]);
}

/// Notes with no work beside them stand in place with no heading, where
/// commentary shows; with work beside them they join its stretch.
#[test]
fn notes_alone_stand_without_a_heading() {
    for level in ["work", "everything"] {
        let mut fold = Fold::new(Settings::level(level).unwrap());
        fold.update(Change {
            replace: Some(vec![
                item("p", ItemKind::Person),
                item("r#0", ItemKind::Commentary),
                item("r#1", ItemKind::Commentary),
                item("r#2", ItemKind::Say),
            ]),
            ..Change::default()
        });
        assert_eq!(
            fold.entries(),
            ["p", "r#0", "r#1", "r#2"].map(|id| Entry::Item { id: id.into() }),
            "{level}"
        );
    }
    let mut fold = Fold::new(work_settings());
    fold.update(Change {
        replace: Some(vec![item("r#0", ItemKind::Commentary), call("c1", "read")]),
        ..Change::default()
    });
    assert_eq!(stretches(fold.entries())[0].items, ["r#0", "c1"]);
    // Where commentary is hidden, notes alone show nowhere.
    let mut fold = Fold::new(Settings::level("activity").unwrap());
    fold.update(Change {
        replace: Some(vec![item("r#0", ItemKind::Commentary)]),
        ..Change::default()
    });
    assert!(fold.entries().is_empty());
}

/// A chat that hides its stretches still shows each kind the person turned
/// on, where it happened, as if Group were off; Group is kept for when
/// stretches show.
#[test]
fn hidden_stretches_show_the_kinds_turned_on_ungrouped() {
    let mut settings = Settings::level("conversation").unwrap();
    for kind in ["commentary", "reads"] {
        let shown = settings.kinds.get_mut(kind).unwrap();
        shown.show = true;
        assert!(shown.group, "{kind}");
    }
    let mut fold = Fold::new(settings);
    fold.update(Change {
        replace: Some(vec![
            item("p", ItemKind::Person),
            item("r#0", ItemKind::Commentary),
            call("c1", "read"),
            call("c2", "bash"),
            item("r#3", ItemKind::Say),
        ]),
        words: [(
            "c1".into(),
            words("Read", Some(("file", "files")), &["a"], WorkKind::Read),
        )]
        .into(),
        ..Change::default()
    });
    let entries = fold.entries();
    assert!(stretches(entries).is_empty(), "{entries:?}");
    assert_eq!(entries[1], Entry::Item { id: "r#0".into() });
    assert!(
        matches!(&entries[2], Entry::Apart { items, .. } if items == &["c1".to_owned()]),
        "{entries:?}"
    );
    // The command is a kind still hidden.
    assert_eq!(entries.len(), 4, "{entries:?}");
}

#[test]
fn a_ride_goes_where_its_call_went() {
    let mut ride = item("n1", ItemKind::Ride);
    ride.of = Some("c1".into());
    let mut fold = Fold::new(work_settings());
    fold.update(Change {
        replace: Some(vec![call("c1", "bash"), ride.clone()]),
        ..Change::default()
    });
    assert_eq!(stretches(fold.entries())[0].items, ["c1", "n1"]);
    // Where calls are hidden, so is what came with them.
    let mut hidden = work_settings();
    hidden.kinds.get_mut("other").unwrap().show = false;
    fold.update(Change {
        settings: Some(hidden),
        ..Change::default()
    });
    assert!(fold.entries().is_empty(), "{:?}", fold.entries());
}

#[test]
fn a_stretch_at_a_gap_or_an_unread_front_is_not_held_from_its_start() {
    let mut fold = Fold::new(work_settings());
    fold.update(Change {
        replace: Some(vec![
            call("c1", "read"),
            item("p", ItemKind::Person),
            call("c2", "read"),
            item("g", ItemKind::Gap),
            call("c3", "read"),
        ]),
        ..Change::default()
    });
    let held: Vec<bool> = stretches(fold.entries())
        .iter()
        .map(|stretch| stretch.start_held)
        .collect();
    assert_eq!(held, [false, true, false]);
    fold.update(Change {
        reaches_start: Some(true),
        ..Change::default()
    });
    assert!(stretches(fold.entries())[0].start_held);
}

#[test]
fn a_change_answers_only_what_changed_and_the_stretches_renamed() {
    let mut fold = Fold::new(work_settings());
    fold.update(Change {
        replace: Some(vec![
            call("c1", "read"),
            item("s#0", ItemKind::Say),
            call("c2", "read"),
        ]),
        ..Change::default()
    });
    // A new call joins the last stretch: only it changes.
    let update = fold.update(Change {
        append: vec![call("c3", "read")],
        ..Change::default()
    });
    assert_eq!(update.from, 2, "{update:?}");
    assert!(update.renamed.is_empty());
    // An older page joins the first stretch's front: the stretch is renamed.
    let update = fold.update(Change {
        prepend: vec![call("c0", "read")],
        ..Change::default()
    });
    assert_eq!(update.from, 0);
    assert_eq!(
        update.renamed,
        [Renamed {
            from: "run:c1".into(),
            to: "run:c0".into()
        }]
    );
}

#[test]
fn a_renamed_reply_keeps_its_stretch() {
    let mut fold = Fold::new(work_settings());
    fold.update(Change {
        replace: Some(vec![
            item("p", ItemKind::Person),
            item("live_1#0", ItemKind::Thinking),
            item("live_1#1", ItemKind::Commentary),
        ]),
        ..Change::default()
    });
    assert_eq!(stretches(fold.entries())[0].id, "run:live_1#0");
    let update = fold.update(Change {
        rekey: Some(Rekey {
            live_id: "live_1".into(),
            message_id: "m9".into(),
        }),
        ..Change::default()
    });
    assert_eq!(
        update.renamed,
        [Renamed {
            from: "run:live_1#0".into(),
            to: "run:m9#0".into()
        }]
    );
    // The stored row's items replace the live ones in place.
    fold.update(Change {
        messages: vec![MessageItems {
            message_id: "m9".into(),
            items: vec![item("m9#0", ItemKind::Thinking), call("c1", "read")],
        }],
        ..Change::default()
    });
    assert_eq!(stretches(fold.entries())[0].items, ["m9#0", "c1"]);
}

#[test]
fn late_words_can_move_a_call_out_of_its_stretch() {
    let mut fold = Fold::new(Settings::level("activity").unwrap());
    fold.update(Change {
        replace: Some(vec![
            item("p", ItemKind::Person),
            call("c1", "read"),
            call("c2", "todo"),
        ]),
        ..Change::default()
    });
    assert_eq!(stretches(fold.entries())[0].items, ["c1", "c2"]);
    // A start record says `c2` is housekeeping, which Activity hides.
    let update = fold.update(Change {
        words: [(
            "c2".into(),
            words("Updated", None, &[], WorkKind::Housekeeping),
        )]
        .into(),
        ..Change::default()
    });
    assert_eq!(update.from, 1);
    assert_eq!(stretches(fold.entries())[0].items, ["c1"]);
}

#[test]
fn stretches_draw_as_their_level_says() {
    let chat = vec![
        item("p1", ItemKind::Person),
        call("c1", "read"),
        item("p2", ItemKind::Person),
        call("c2", "read"),
    ];
    let hows = |level: &str, working: bool| {
        let mut fold = Fold::new(Settings::level(level).unwrap());
        fold.update(Change {
            replace: Some(chat.clone()),
            working: Some(working),
            ..Change::default()
        });
        stretches(fold.entries())
            .iter()
            .map(|stretch| stretch.how)
            .collect::<Vec<_>>()
    };
    assert_eq!(hows("conversation", false), []);
    assert_eq!(hows("activity", false), [How::Line, How::Line]);
    assert_eq!(hows("activity", true), [How::Line, How::Open]);
    assert_eq!(hows("work", false), [How::Line, How::Open]);
    assert_eq!(hows("everything", false), [How::Full, How::Full]);
}

#[test]
fn the_moving_line_names_what_the_call_acts_on() {
    assert_eq!(moving_line(None).now, "Thinking");
    let mut reading = words("Read", Some(("file", "files")), &[], WorkKind::Read);
    reading.now = "Reading".into();
    reading.what = Some("display.rs".into());
    reading.what_more = 2;
    let line = moving_line(Some(&reading));
    assert_eq!(line.now, "Reading");
    assert_eq!(line.what.as_deref(), Some("display.rs and 2 more"));
    reading.what = Some(format!("{}\n", "x".repeat(80)));
    reading.what_more = 0;
    let long = moving_line(Some(&reading)).what.unwrap();
    assert_eq!(long.chars().count(), 60);
    assert!(long.ends_with('…'));
}

#[test]
fn a_lone_answer_to_the_latest_message_shows_no_quote() {
    let person = |id: &str| Quoting {
        id: id.into(),
        person: true,
        message_id: id.into(),
        quotes: None,
    };
    let say = |id: &str, quotes: &str| Quoting {
        id: id.into(),
        person: false,
        message_id: id.into(),
        quotes: Some(quotes.into()),
    };
    // The answer to the latest message hides its quote; an answer to an
    // earlier one shows it.
    assert_eq!(
        hidden_quotes(&[person("p1"), person("p2"), say("s1", "p2"), say("s2", "p1")]),
        ["s1"]
    );
    // Two answers to the same message each show which one they answer.
    assert!(hidden_quotes(&[person("p1"), say("s1", "p1"), say("s2", "p1")]).is_empty());
}
