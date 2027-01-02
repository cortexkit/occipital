use super::*;
use cortexkit_test_support::ScratchDir;

/// The files, opened as at startup, with every table a move copies. The records file from
/// before is there as well, as on a computer that was just updated.
pub(crate) struct Opened {
    pub main: crate::store::Store,
    pub shared: std::sync::Arc<SqliteStore>,
    pub display: std::sync::Arc<crate::display::store::DisplayStore>,
    pub notices: std::sync::Arc<crate::notices::NoticeStore>,
}

pub(crate) fn opened(dir: &ScratchDir) -> Opened {
    let descriptor = crate::store::tests::descriptor(dir);
    let main = crate::store::open(&descriptor).unwrap();
    crate::app_reader::send_store::Receipts::open(main.shared()).unwrap();
    let (file, steps) = (
        crate::display::store::OLD_FILE,
        crate::display::store::OLD_RECORDS_STEPS,
    );
    let root = main.data_root();
    drop(crate::display::store::open_file(&descriptor, root, "display", file, steps).unwrap());
    let display = crate::display::store::DisplayStore::open(&descriptor, main.data_root()).unwrap();
    let notices = crate::notices::NoticeStore::open(&descriptor, main.data_root()).unwrap();
    Opened {
        shared: main.shared(),
        main,
        display: std::sync::Arc::new(display),
        notices: std::sync::Arc::new(notices),
    }
}

impl Opened {
    pub(crate) fn files(&self) -> Files<'_> {
        let display = self.display.files();
        Files {
            records: display.records,
            old_records: display.old_records,
            details: display.details,
            old_details: display.old_details,
            notices: self.notices.file(),
            store: &self.shared,
        }
    }
}

fn runner_json(runner: &str) -> String {
    crate::display::store::principal_json(&Principal::Reserved {
        module_id: runner.into(),
    })
    .unwrap()
}

fn write(file: &SqliteStore, sql: &str, values: Vec<Sql>) {
    file.with_conn_fenced(|tx| tx.execute(sql, rusqlite::params_from_iter(values)))
        .unwrap();
}

fn text(text: &str) -> Sql {
    Sql::Text(text.into())
}

/// One row in every table for `session`, with a call minted by `runner`.
pub(crate) fn seed(files: &Files<'_>, session: &str, runner: &str, call: &str) {
    let aft = Principal::Reserved {
        module_id: "aft".into(),
    };
    let card = Card {
        runner: runner_json(runner),
        call_key: call.into(),
        stored: Stored {
            writer: aft,
            kind: cortexkit_role_tool_display::DisplayKind::Record,
            schema_pin: "tp1:bash:0123:1".into(),
            body: b"{\"ok\":true}".to_vec(),
            stored_at_ms: 2,
        },
    };
    files
        .records
        .with_conn_fenced(|tx| cards::insert(tx, &card))
        .unwrap();
    pin(files, session, runner, call, 1);
    seed_beside(files, session, runner, call, None);
}

/// Files `call` under `session`.
pub(crate) fn pin(files: &Files<'_>, session: &str, runner: &str, call: &str, at: i64) {
    let call = Pinned {
        runner: runner.into(),
        call_key: call.into(),
        session: session.into(),
        pin: "tp1:bash:0123:1".into(),
        seen_at_ms: at,
    };
    let kept = files
        .records
        .with_conn_fenced(|tx| pins::keep(tx, &call, true));
    assert!(kept.unwrap());
}

/// Forgets whose `call` is, as if no app had read it. Answers its pin.
pub(crate) fn unpin(files: &Files<'_>, call: &str) -> String {
    let forget = |tx: &rusqlite::Transaction<'_>| {
        let pin = "SELECT pin FROM display_call_pins WHERE call_key = ?1";
        let pin = tx.query_row(pin, [call], |row| row.get(0))?;
        tx.execute("DELETE FROM pins WHERE call_key = ?1", [call])?;
        Ok(pin)
    };
    files.records.with_conn_fenced(forget).unwrap()
}

/// [`seed`] with any key for the tool record, in the file from before. The samples in
/// `test-vectors/agent-data-v5` were recorded with keys that no real write has.
pub(crate) fn seed_with(files: &Files<'_>, session: &str, runner: &str, call: &str, card: Vec<u8>) {
    write(
        files.old_records.unwrap(),
        "INSERT INTO display_call_pins (runner, call_key, session, pin, seen_at_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![text(runner), text(call), text(session), text("tp1:bash:0123:1"), Sql::Integer(1)],
    );
    seed_beside(files, session, runner, call, Some(card));
}

fn seed_beside(
    files: &Files<'_>,
    session: &str,
    runner: &str,
    call: &str,
    old_card: Option<Vec<u8>>,
) {
    let old_card = old_card.map(|card| (files.old_records.unwrap(), card));
    let detail = (files.details, format!("{call}-detail").into_bytes());
    for (file, key) in old_card.into_iter().chain([detail]) {
        write(
            file,
            "INSERT INTO display_writes (key, writer, runner, call_key, kind, schema_pin, body, stored_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            vec![
                Sql::Blob(key),
                text(&runner_json("aft")),
                text(&runner_json(runner)),
                text(call),
                text("record"),
                text("tp1:bash:0123:1"),
                Sql::Blob(b"{\"ok\":true}".to_vec()),
                Sql::Integer(2),
            ],
        );
    }
    write(
        files.notices,
        "INSERT INTO notices (runner, call_key, sender, send_id, session, text, delivered_as, speaks_for, position, seen_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        vec![text(runner), text(call), text("prefrontal"), text(&format!("{session}-ride")), text(session), text("note"), text("tool_result"), Sql::Null, Sql::Integer(0), Sql::Integer(3)],
    );
    write(
        files.notices,
        "INSERT INTO wake_records (session, sender, send_id, runner, body, written_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        vec![text(session), text("prefrontal"), text(&format!("{session}-wake")), text(runner), Sql::Blob(b"{}".to_vec()), Sql::Integer(4)],
    );
    write(
        files.notices,
        "INSERT INTO notice_records (session, sender, send_id, runner, body, written_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        vec![text(session), text("aft"), text(&format!("{session}-notice")), text(runner), Sql::Blob(b"{}".to_vec()), Sql::Integer(4)],
    );
    write(
        files.notices,
        "INSERT INTO sends (runner, session, mid, sender, send_id, seen_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        vec![text(runner), text(session), text(&format!("{session}-mid")), text("prefrontal"), text(&format!("{session}-wake")), Sql::Integer(5)],
    );
    write(
        files.store,
        "INSERT INTO harness_app_send_queue (session, client_message_id, harness, send_id, accepted_at, steer_until, state, reason, ended_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        vec![text(session), text(&format!("{session}-msg")), text("broca"), text(&format!("{session}-send")), Sql::Integer(6), Sql::Null, text("unsent"), text("host_refused"), Sql::Integer(7)],
    );
    write(
        files.store,
        "INSERT INTO harness_app_send_wait (session, client_message_id, runner_code, retry_after_ms, cause) VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![text(session), text(&format!("{session}-msg")), text("host_refused"), Sql::Null, text("attachment_unreadable")],
    );
    write(
        files.store,
        "INSERT INTO harness_app_send_words (session, client_message_id, text, parts, sent_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![text(session), text(&format!("{session}-msg")), text("Is it ready?"), text("[]"), Sql::Integer(6)],
    );
}

/// Output that an earlier build kept moves, counts and goes as that kept since.
#[test]
fn output_from_before_goes_along() {
    let dir = cortexkit_test_support::ScratchDir::new("moves-old-output");
    let descriptor = crate::store::tests::descriptor(&dir);
    let main = crate::store::open(&descriptor).unwrap();
    let old = crate::display::store::OLD_DETAILS_FILE;
    let steps = crate::display::store::OLD_DETAILS_STEPS;
    let namespace = "display-details";
    let file =
        crate::display::store::open_file(&descriptor, main.data_root(), namespace, old, steps);
    let file = file.unwrap();
    let aft = Principal::Reserved {
        module_id: "aft".into(),
    };
    let kind = cortexkit_role_tool_display::DisplayKind::Detail;
    let key = cards::key(&aft, &runner_json("broca"), "old-call", &kind).unwrap();
    write(
        &file,
        "INSERT INTO display_writes VALUES (?1, ?2, ?3, 'old-call', 'detail', 'tp1', ?4, 2)",
        vec![
            Sql::Blob(key),
            text(&runner_json("aft")),
            text(&runner_json("broca")),
            Sql::Blob(b"{\"out\":1}".to_vec()),
        ],
    );
    drop((file, main));
    let source = opened(&dir);
    pin(&source.files(), "s", "broca", "old-call", 1);
    let output = |files: &Files<'_>| -> Vec<Vec<Sql>> {
        let mut rows = Vec::new();
        let each = |(table, row): Row| {
            if table.name == "details" {
                rows.push(row);
            }
            Ok(())
        };
        files.export(&sessions(&["s"]), each).unwrap();
        rows
    };
    let moved = output(&source.files());
    assert_eq!(moved.len(), 1);

    let other = cortexkit_test_support::ScratchDir::new("moves-old-output-there");
    let there = opened(&other);
    let mut rows = Vec::new();
    let all = source.files().export(&sessions(&["s"]), |row| {
        rows.push(row);
        Ok(())
    });
    all.unwrap();
    assert_eq!(there.files().import(&rows).unwrap(), 2);
    assert_eq!(there.files().import(&rows).unwrap(), 0);
    assert_eq!(output(&there.files()), moved);

    for computer in [&source, &there] {
        let files = computer.files();
        let (found, _, _) = crate::removal::rows::count(&files, &sessions(&["s"]), 10).unwrap();
        assert_eq!((found.outputs, found.output_bytes), (1, 9));
        crate::removal::rows::delete_display(&files, &sessions(&["s"]), 10).unwrap();
        assert!(output(&files).is_empty());
        let left = "SELECT (SELECT count(*) FROM display_writes)";
        for (file, _) in files.details_files() {
            let left: i64 = file
                .with_conn(|conn| conn.query_row(left, [], |row| row.get(0)))
                .unwrap();
            assert_eq!(left, 0);
        }
    }
}

pub(crate) fn sessions(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// Every row a move would carry for `session`.
pub(crate) fn exported(files: &Files<'_>, session: &str) -> Vec<(String, Vec<Sql>)> {
    let mut rows = Vec::new();
    files
        .export(&sessions(&[session]), |(table, values)| {
            rows.push((table.name.to_owned(), values));
            Ok(())
        })
        .unwrap();
    rows
}

/// The column lists name every column of each table, in a form a move can
/// insert, and the key its primary key. A column a migration adds later
/// fails this until the list carries it, so it is never left behind.
#[test]
fn every_table_lists_all_its_columns_and_its_key() {
    let dir = ScratchDir::new("moves-schema");
    let opened = opened(&dir);
    let files = opened.files();
    for table in TABLES {
        // A stream carries cards and pins in the form of `display.db`'s tables.
        let file = match table.file {
            File::Records => files.old_records.unwrap(),
            file => files.file(file),
        };
        let (columns, key): (Vec<String>, Vec<(i64, String)>) = file
            .with_conn(|conn| {
                let mut statement =
                    conn.prepare(&format!("PRAGMA table_info({})", table.sql_name))?;
                let rows: Vec<(String, i64)> = statement
                    .query_map([], |row| Ok((row.get(1)?, row.get(5)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                let columns = rows.iter().map(|(name, _)| name.clone()).collect();
                let mut key: Vec<(i64, String)> = rows
                    .into_iter()
                    .filter(|(_, pk)| *pk > 0)
                    .map(|(name, pk)| (pk, name))
                    .collect();
                key.sort();
                Ok((columns, key))
            })
            .unwrap();
        let mut listed: Vec<String> = table.columns.iter().map(|c| c.to_string()).collect();
        let mut found = columns.clone();
        listed.sort();
        found.sort();
        assert_eq!(listed, found, "{} columns", table.name);
        let key: Vec<String> = key.into_iter().map(|(_, name)| name).collect();
        assert_eq!(key, table.key, "{} key", table.name);
    }
}

/// A move carries exactly the moved session's rows, its tool records and
/// details chosen through its call pins; the receiver keeps what it already
/// holds; release on the source drops only the moved session's waiting
/// sends, which the receiver follows now.
#[test]
fn a_session_s_rows_export_and_import_whole() {
    let source_dir = ScratchDir::new("moves-source");
    let source = opened(&source_dir);
    let files = source.files();
    seed(&files, "moved", "broca", "moved-call");
    seed(&files, "stays", "broca", "stays-call");

    let mut carried = Vec::new();
    let counts = files
        .export(&sessions(&["moved"]), |row| {
            carried.push(row);
            Ok(())
        })
        .unwrap();
    assert_eq!(counts.values().sum::<u64>(), TABLES.len() as u64);
    assert!(counts.values().all(|n| *n == 1), "{counts:?}");
    for (table, values) in &carried {
        let text = format!("{values:?}");
        assert!(!text.contains("stays"), "{} carried {text}", table.name);
    }

    let receiver_dir = ScratchDir::new("moves-receiver");
    let receiver = opened(&receiver_dir);
    assert_eq!(
        receiver.files().import(&carried).unwrap(),
        TABLES.len() as u64
    );
    // A repeated import keeps every row as it is.
    assert_eq!(receiver.files().import(&carried).unwrap(), 0);
    assert_eq!(
        exported(&receiver.files(), "moved"),
        exported(&files, "moved")
    );

    // Only the moved session's waiting sends leave; its display rows stay.
    assert_eq!(files.delete_waiting_sends(&carried).unwrap(), 3);
    let left: Vec<String> = exported(&files, "moved")
        .into_iter()
        .map(|(table, _)| table)
        .collect();
    assert_eq!(
        left,
        [
            "call_pins",
            "records",
            "details",
            "notices",
            "wake_records",
            "notice_records",
            "sends"
        ]
    );
    assert_eq!(exported(&files, "stays").len(), TABLES.len());
}

/// A call minted by another runner and moved into the session (its pin names
/// that runner) still brings its records: they are chosen by the pin's
/// runner, not the session's.
#[test]
fn a_moved_in_call_s_records_follow_its_pin() {
    let dir = ScratchDir::new("moves-carrier");
    let opened = opened(&dir);
    let files = opened.files();
    seed(&files, "moved", "thalamus-harness", "imported-call");
    let rows = exported(&files, "moved");
    let records: Vec<_> = rows
        .iter()
        .filter(|(table, _)| table == "records")
        .collect();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].1[2], Sql::Text(runner_json("thalamus-harness")));
}

/// A message kept for a runner that was off isn't "waiting" at the new computer,
/// where nobody would send it: it says that it wasn't delivered. Here it stays
/// as it is, for a move that is broken off.
#[test]
fn a_kept_message_goes_along_as_undelivered() {
    let dir = ScratchDir::new("moves-kept");
    let opened = opened(&dir);
    let files = opened.files();
    for id in ["kept", "taken"] {
        write(
            files.store,
            "INSERT INTO harness_app_send_queue (session,client_message_id,harness,send_id,accepted_at,state) VALUES ('moved',?1,'broca',?1,8,'queued')",
            vec![text(id)],
        );
    }
    write(
        files.store,
        "INSERT INTO harness_app_send_retry (session, client_message_id, device, params, kept_at, give_up_at) VALUES ('moved', 'kept', NULL, '{}', 8, 600008)",
        vec![],
    );
    let told: Vec<_> = exported(&files, "moved")
        .into_iter()
        .map(|(_, row)| {
            (
                row[1].clone(),
                row[6].clone(),
                row[7].clone(),
                row[8].clone(),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            (
                text("kept"),
                text("unsent"),
                text("session_moving"),
                Sql::Integer(8)
            ),
            (text("taken"), text("queued"), Sql::Null, Sql::Null),
        ]
    );
}

/// What was said on a call stays for good at the new computer too, also when its
/// voice module has never run there.
#[test]
fn a_moved_call_s_words_are_kept_for_good() {
    let dir = ScratchDir::new("moves-call");
    let opened = opened(&dir);
    let files = opened.files();
    let table = table("notice_records").unwrap();
    // As their writers send them, and as this module stores them.
    let row = |sender: &str, view: &str| {
        let write = serde_json::json!({"kind": "notice", "runner": {"kind": "reserved",
            "module_id": "broca"}, "session": "moved", "send_id": "send-1",
            "body": {"view": view, "key": "k-1", "data": {"said": "Is it done?"}}});
        let writer = subc_protocol::Principal::Reserved {
            module_id: sender.into(),
        };
        let write: cortexkit_role_tool_display::NoticeWrite =
            serde_json::from_value(write).unwrap();
        let body = write.check(&writer).unwrap();
        let id = format!("{sender}-1");
        let row = vec![
            text("moved"),
            text(sender),
            text(&id),
            text("broca"),
            Sql::Blob(body),
            Sql::Integer(4),
        ];
        (table, row)
    };
    let rows = [row("colliculus", "call:1"), row("aft", "bash_finished:1")];
    files.import(&rows).unwrap();
    let kept: Vec<String> = files
        .notices
        .with_conn(|conn| {
            conn.prepare("SELECT sender FROM notice_records_kept")?
                .query_map([], |row| row.get(0))?
                .collect()
        })
        .unwrap();
    assert_eq!(kept, ["colliculus"]);
}

#[test]
fn import_follows_latest_session_but_keeps_payloads() {
    let dir = ScratchDir::new("moves-import-owner");
    let opened = opened(&dir);
    let files = opened.files();
    seed(&files, "s1", "broca", "call");
    let mut carried = Vec::new();
    files
        .export(&sessions(&["s1"]), |(table, mut row)| {
            if matches!(table.name, "call_pins" | "notices") {
                row[table.position("session")] = Sql::Text("s2".into());
                if table.name == "notices" {
                    row[table.position("text")] = Sql::Text("replacement".into());
                }
                carried.push((table, row));
            }
            Ok(())
        })
        .unwrap();
    files.import(&carried).unwrap();
    assert_eq!(
        opened.display.call_pin("broca", "call").unwrap().unwrap().0,
        "s2"
    );
    assert_eq!(
        opened.notices.for_call("broca", "s2", "call").unwrap()[0].text,
        "note"
    );
}

#[test]
fn unique_wakes_referenced_by_messages_and_notices_follow_the_session() {
    let dir = ScratchDir::new("moves-carried-wakes");
    let opened = opened(&dir);
    let files = opened.files();
    seed(&files, "s2", "broca", "call");
    files.notices.with_conn_fenced(|tx| tx.execute_batch("UPDATE wake_records SET session='old'; INSERT INTO wake_records SELECT session,sender,'s2-ride',runner,body,written_at_ms FROM wake_records")).unwrap();
    let wakes = || {
        exported(&files, "s2")
            .into_iter()
            .filter(|(table, _)| table == "wake_records")
            .count()
    };
    assert_eq!(wakes(), 2);
    files.notices.with_conn_fenced(|tx| tx.execute_batch("INSERT INTO wake_records SELECT 'older',sender,send_id,runner,body,written_at_ms FROM wake_records WHERE send_id='s2-ride'")).unwrap();
    assert_eq!(wakes(), 1);
}

/// A wake from the chat before a harness switch is drawn with a record that
/// another module keeps for that same chat. The record goes along with the
/// wake, and one of the same name kept for a third chat doesn't.
#[test]
fn the_record_a_carried_wake_points_at_goes_along() {
    let dir = ScratchDir::new("moves-pointed-record");
    let opened = opened(&dir);
    let files = opened.files();
    seed(&files, "s2", "broca", "call");
    files.notices.with_conn_fenced(|tx| tx.execute_batch(r#"
        DELETE FROM notice_records;
        UPDATE wake_records SET session='old', body=CAST('{"notice_record":{"writer":"aft","id":"rec-1"}}' AS BLOB);
        INSERT INTO notice_records VALUES('old','aft','rec-1','broca',CAST('{}' AS BLOB),1);
        INSERT INTO notice_records VALUES('other','aft','rec-1','broca',CAST('{}' AS BLOB),1);
        INSERT INTO notice_records VALUES('old','aft','rec-2','broca',CAST('{}' AS BLOB),1);
    "#)).unwrap();
    let records: Vec<_> = exported(&files, "s2")
        .into_iter()
        .filter(|(table, _)| table == "notice_records")
        .map(|(_, row)| [row[0].clone(), row[2].clone()])
        .collect();
    let text = |text: &str| Sql::Text(text.into());
    assert_eq!(records, [[text("old"), text("rec-1")]]);
}

#[test]
fn export_delivers_the_first_row_before_reading_the_next() {
    let dir = ScratchDir::new("moves-export-cursor");
    let opened = opened(&dir);
    let files = opened.files();
    seed(&files, "moved", "broca", "call");
    // The final table can supply its first row, but raises a SQLite integer
    // overflow if the exporter reads ahead to the second row.
    files.store.with_conn_fenced(|tx| tx.execute_batch("ALTER TABLE harness_app_send_wait RENAME TO real_wait; CREATE VIEW harness_app_send_wait AS SELECT * FROM real_wait UNION ALL SELECT session,client_message_id,runner_code,abs(-9223372036854775808),cause FROM real_wait")).unwrap();
    let result = files.export(&sessions(&["moved"]), |(table, _)| {
        if table.name == "send_waits" {
            Err("consumer stopped".into())
        } else {
            Ok(())
        }
    });
    assert!(result.unwrap_err().contains("consumer stopped"));
}
