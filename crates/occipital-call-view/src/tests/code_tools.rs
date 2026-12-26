//! Calls on files, code and background commands.

use serde_json::{Value, json};

use super::{Stored, is_plain, readable::rows};
use crate::*;

const TASK: &str = "bash-0123456789abcdef";

fn call(tool: &str, input: Value, content: Option<&str>, state: &str) -> Stored {
    Stored::of(json!({
        "type": "tool", "tool": tool, "arguments": input, "content": content, "status": state,
        "startedAtMs": 2000, "finishedAtMs": (state != "running").then_some(5042),
    }))
}

fn selected(part: &Stored, edit: impl FnOnce(&mut Stored)) -> Shown {
    let mut part = part.clone();
    edit(&mut part);
    choose(&Call {
        now: 6000,
        ..part.call()
    })
}

fn built(part: &Stored) -> View {
    let Shown::Built { view } = selected(part, |_| {}) else {
        panic!("Expected a tool-specific view")
    };
    assert!(view.head.is_some());
    assert!(view.action.is_none());
    super::readable::check(part, &view);
    view
}

fn shows_request(view: &View, tool: &str, asked: &str) -> bool {
    view.copy_text().is_some_and(|copy| copy.contains(asked))
        || (tool == "aft_zoom" && view.head.as_ref().is_some_and(|head| head.title == asked))
}

/// The call's result, which stands below any code the call itself had.
fn output(view: &View) -> Option<&str> {
    view.parts.iter().rev().find_map(|part| match part {
        Part::Output { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

pub(crate) fn cases() -> [(&'static str, Value, &'static str); 19] {
    [
        ("bash_status", json!({"taskId":TASK}), TASK),
        ("bash_watch", json!({"taskId":TASK,"timeoutMs":4000}), TASK),
        ("bash_kill", json!({"taskId":TASK}), TASK),
        (
            "bash_write",
            json!({"taskId":TASK,"input":["Read station", {"key":"enter"}]}),
            "Read station",
        ),
        ("read", json!({"path":"src/station.rs"}), "src/station.rs"),
        ("grep", json!({"pattern":"weather","path":"src"}), "weather"),
        ("aft_search", json!({"pattern":"wind"}), "wind"),
        (
            "ast_grep_search",
            json!({"pattern":"struct $STATION { $$$ }","lang":"rust"}),
            "struct $STATION { $$$ }",
        ),
        (
            "ast_grep_replace",
            json!({"pattern":"read($A)","rewrite":"observe($A)","lang":"rust","paths":["src"]}),
            "observe($A)",
        ),
        ("glob", json!({"pattern":"station-*.csv"}), "station-*.csv"),
        (
            "aft_outline",
            json!({"target":"src/observations.rs"}),
            "src/observations.rs",
        ),
        (
            "aft_zoom",
            json!({"batch":[{"target":"src/observations.rs","symbols":["wind"]}]}),
            "wind",
        ),
        (
            "aft_callgraph",
            json!({"op":"trace_data","path":"src/observations.rs","symbol":"wind","expression":"speed"}),
            "speed",
        ),
        (
            "aft_inspect",
            json!({"scope":"src/weather","sections":["duplicates"]}),
            "src/weather",
        ),
        ("aft_conflicts", json!({"path":"/sample"}), "/sample"),
        (
            "aft_import",
            json!({"op":"add","path":"src/weather.rs","module":"observations","names":["WIND"]}),
            "observations",
        ),
        (
            "aft_safety",
            json!({"op":"checkpoint","name":"daily-readings"}),
            "daily-readings",
        ),
        (
            "aft_delete",
            json!({"files":["old-reading.csv"]}),
            "old-reading.csv",
        ),
        (
            "aft_move",
            json!({"path":"src/daily.rs","destination":"src/weather/daily.rs"}),
            "src/weather/daily.rs",
        ),
    ]
}

#[test]
fn each_tool_keeps_unknown_output_unchanged_and_shows_what_was_asked() {
    let words = "The station saw two gusts.\n1) North\n2) South\n";
    for (tool, input, asked) in cases() {
        let view = built(&call(tool, input, Some(words), "completed"));
        assert_eq!(output(&view), Some(words), "{tool}");
        let copy = view.copy_text().unwrap();
        assert!(
            shows_request(&view, tool, asked) && copy.ends_with(words),
            "{tool}: {copy}"
        );
    }
}

#[test]
fn each_tool_can_show_running_and_declines_cut_input() {
    for (tool, input, asked) in cases() {
        let part = call(tool, input, None, "running");
        let view = built(&part);
        assert!(
            matches!(
                view.parts.first(),
                Some(Part::State {
                    kind: StateKind::Running,
                    ..
                })
            ),
            "{tool}"
        );
        assert!(
            view.head
                .as_ref()
                .unwrap()
                .outcome
                .as_ref()
                .unwrap()
                .running,
            "{tool}"
        );
        assert!(
            is_plain(&selected(&part, |part| part.input.shortened = true)),
            "{tool}"
        );
        assert!(
            is_plain(&selected(&part, |part| {
                part.input.text = Some("{\"path\":".into())
            })),
            "{tool}"
        );
        assert!(shows_request(&view, tool, asked), "{tool}");
    }
}

#[test]
fn a_failed_aft_call_puts_the_error_first() {
    let error = "The station is not readable.";
    for (tool, input, asked) in cases() {
        let view = built(&call(tool, input, Some(error), "error"));
        assert!(
            matches!(view.parts.first(), Some(Part::State { kind: StateKind::Failed, words, .. }) if words == error),
            "{tool}: expected refusal as the first part, got {:?}",
            view.parts.first()
        );
        assert_eq!(
            view.head.as_ref().unwrap().outcome.as_ref().unwrap().tone,
            Tone::Danger,
            "{tool}"
        );
        assert!(shows_request(&view, tool, asked), "{tool}");
    }
}

#[test]
fn another_modules_read_is_not_read_as_ours() {
    let part = call(
        "mcp__weather__read",
        json!({"path":"src/station.rs"}),
        Some("1: struct Station;"),
        "completed",
    );
    assert!(
        is_plain(&selected(&part, |_| {})),
        "a tool from another provider was taken for one of these"
    );
}

#[test]
fn read_requires_the_whole_body_to_be_numbered() {
    let valid = "  8: struct Station;\n  9: \n 10: impl Station {}\n";
    let args = json!({"path":"src/station.rs","startLine":8,"endLine":10});
    let view = built(&call(
        "mcp__aft__read",
        args.clone(),
        Some(valid),
        "completed",
    ));
    assert!(
        matches!(&view.parts[..], [Part::Lines { first: 8, lines, .. }] if lines == &["struct Station;", "", "impl Station {}"])
    );
    assert_eq!(
        view.copy_text().as_deref(),
        Some("src/station.rs\n8 struct Station;\n9 \n10 impl Station {}")
    );
    let unknown = "  8: struct Station;\n  9: \nLine ten was removed for this export.\n";
    let view = built(&call("read", args, Some(unknown), "completed"));
    assert_eq!(output(&view), Some(unknown));
    assert!(
        !view
            .parts
            .iter()
            .any(|part| matches!(part, Part::Lines { .. }))
    );
}

#[test]
fn long_reads_keep_their_numbers_and_distinguish_a_warning_from_a_cut() {
    let read = |text, args| built(&call("read", args, Some(text), "completed"));
    let args = json!({"path":"station.rs"});
    let warning = read("1: one\n(File is large; read a section.)", args.clone());
    assert!(matches!(
        &warning.parts[..],
        [Part::Lines {
            some_of_file: false,
            more: Some(_),
            ..
        }]
    ));
    let cut = read(
        "1: one\n... (output truncated at 50KB, read sections)\n\n(Showing lines 1-1 of 90. Read on.)",
        args.clone(),
    );
    assert!(matches!(
        &cut.parts[..],
        [Part::Lines {
            some_of_file: true,
            more: Some(_),
            ..
        }]
    ));
    let gap = "1: one\n2: two\n… 86 lines not shown\n89: last";
    let kept = read(gap, args);
    assert!(
        matches!(&kept.parts[..], [Part::LinesAt { rows, label, .. }] if rows.last().unwrap().0 == 89 && label == "Lines 1 to 2 and 89 to 89")
    );
    let outside = read(gap, json!({"path":"station.rs","limit":3}));
    assert_eq!(output(&outside), Some(gap));
}

#[test]
fn a_numbered_read_keeps_the_tool_cut_out_of_the_source() {
    let view = built(&call(
        "read",
        json!({"path":"station.rs"}),
        Some("1: … 17 lines not shown\n2: fn main() {}\n\n… 8 lines not shown\n"),
        "completed",
    ));
    assert!(
        matches!(view.parts.as_slice(), [Part::Lines { lines, more: Some(more), .. }]
        if lines == &["… 17 lines not shown", "fn main() {}"] && more == "… 8 lines not shown")
    );
}

#[test]
fn read_keeps_a_known_cut_and_distinguishes_folder_picture_and_file() {
    let part = call(
        "read",
        json!({"path":"stations.rs"}),
        Some("1: struct Station;\n"),
        "completed",
    );
    let Shown::Built { view } = selected(&part, |part| part.output.bytes = Some(100)) else {
        panic!("read")
    };
    assert!(matches!(
        &view.parts[..],
        [Part::Lines { more: Some(_), .. }]
    ));
    let view = built(&call(
        "read",
        json!({"path":"archive/"}),
        Some("daily.csv\nreadings/\n"),
        "completed",
    ));
    assert!(
        matches!(view.parts.last(), Some(Part::Rows(rows)) if rows.iter().map(|row| row.label.as_str()).eq(["daily.csv", "readings/"]))
    );
    let view = built(&call(
        "read",
        json!({"path":"captures/station.png"}),
        Some("An image of 600x540."),
        "completed",
    ));
    assert!(
        matches!(&view.parts[..], [Part::Picture(file)] if file.name == "station.png" && file.detail.as_deref() == Some("600 × 540") && file.sha256.is_none() && file.width == Some(600) && file.height == Some(540))
    );
}

#[test]
fn a_picture_reference_keeps_its_digest_and_size() {
    let part = Stored::of(json!({
        "type":"tool", "tool":"read", "status":"completed",
        "input":{"path":"captures/wide.png"},
        "content":"An image of 640x160.",
        "media":[{
            "type":"file", "mime":"image/png", "byteCount":4800,
            "sha256":"a94a8fe5ccb19ba61c4c0873d391e987982fbbd3",
            "width":640, "height":160
        }]
    }));
    let view = built(&part);
    assert!(matches!(
        &view.parts[..],
        [Part::Picture(file)]
            if file.sha256.as_deref() == Some("a94a8fe5ccb19ba61c4c0873d391e987982fbbd3")
                && file.width == Some(640)
                && file.height == Some(160)
                && file.detail.as_deref() == Some("PNG · 640 × 160 · 5 KB")
    ));
}

fn matches(view: &View) -> &[FileMatches] {
    view.parts
        .iter()
        .find_map(|part| match part {
            Part::Matches(files) => Some(files.as_slice()),
            _ => None,
        })
        .expect("file matches")
}

#[test]
fn grep_marks_case_sensitive_regex_matches_on_utf8_boundaries() {
    let body = "north.rs\n7: rain angle\n\nsouth.rs\n12: é sleet, sleeting, sleet, SLEET\n\nFound 2 matches across 2 files";
    let view = built(&call(
        "grep",
        json!({"pattern":r"^rain|sleet\b","path":"src","include":"*.rs"}),
        Some(body),
        "completed",
    ));
    let files = matches(&view);
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].lines[0].spans, vec![0..4]);
    let line = &files[1].lines[0];
    assert_eq!(line.spans.len(), 2);
    assert!(
        line.spans
            .iter()
            .all(|span| line.text.get(span.clone()) == Some("sleet"))
    );
    assert!(view.copy_text().unwrap().contains(line.text.as_str()));
    let body = "station.rs\n7: rain angle\n\nFound 1 match in 1 file [index: fallback; searched all 7 files directly]";
    for pattern in ["(", "a*", "R[A-Z]+"] {
        let view = built(&call(
            "grep",
            json!({"pattern":pattern}),
            Some(body),
            "completed",
        ));
        assert!(matches(&view)[0].lines[0].spans.is_empty(), "{pattern}");
        // How the tool found them is for the Fonso.
        assert!(!view.copy_text().unwrap().contains("index"));
    }
}

#[test]
fn an_unknown_grep_result_is_not_read_as_matches() {
    let unknown = "station.rs\n7: wind\n\nFound 2 matches in 1 file";
    let view = built(&call(
        "grep",
        json!({"pattern":"wind"}),
        Some(unknown),
        "completed",
    ));
    assert_eq!(
        output(&view),
        Some(unknown),
        "unknown framing must remain literal"
    );
}

#[test]
fn grep_accepts_a_summary_first_page_without_inventing_missing_rows() {
    let body = "3 lines in 1 file match; the first page shows 2.\nLines per file:\nstation.rs 3\n\nstation.rs\n7: wind\n9: wind\n\nFound 3 matches in 1 file\n\n(More lines; continue with offset=2.)\n\nshown 2 of 3 rows (cap) · narrow: offset, path, include";
    let view = built(&call(
        "grep",
        json!({"pattern":"wind"}),
        Some(body),
        "completed",
    ));
    assert_eq!(matches(&view)[0].lines.len(), 2);
    let words = view.copy_text().unwrap();
    assert!(words.contains("Shows the first 2 of 3 lines.") && words.contains("station.rs 3"));
    assert!(!words.contains("offset"), "{words}");
}

#[test]
fn ranked_search_keeps_total_and_shown_separate_and_does_not_mark_query() {
    let full = "forecast.rs\n9: pub fn rain() {}\n\nwind.rs\n3: fn rain() {}\n\n2 files match (2 matching lines); one result per file, definitions first.\n[interpreted_as: regex]\ntrigram: ready\nsemantic: ready";
    let view = built(&call(
        "aft_search",
        json!({"query":"Where is rain estimated?"}),
        Some(full),
        "completed",
    ));
    assert_eq!(matches(&view).len(), 2);
    assert!(
        matches(&view)
            .iter()
            .all(|file| file.lines[0].spans.is_empty())
    );
    let page = "forecast.rs\n9: pub fn rain() {}\n\n2 files match (2 matching lines); one result per file, definitions first.\n[interpreted_as: regex]\ntrigram: ready\nsemantic: ready\n\nshown 1 of 2 results (cap) · narrow: offset, topK, path, includeTests";
    let view = built(&call(
        "aft_search",
        json!({"pattern":"rain","topK":1}),
        Some(page),
        "completed",
    ));
    assert_eq!(matches(&view)[0].lines[0].spans, vec![7..11]);
    let words = view.copy_text().unwrap();
    assert!(words.contains("Shows 1 of 2 files."));
    assert!(
        !words.contains("trigram") && !words.contains("narrow"),
        "{words}"
    );
}

#[test]
fn glob_plural_and_singular_keep_result_order() {
    for (text, want) in [
        (
            "2 files matching *.csv\n\n/sample/wind.csv\n/sample/rain.csv",
            vec!["/sample/wind.csv", "/sample/rain.csv"],
        ),
        (
            "1 file matching *.csv\n\n/sample/wind.csv",
            vec!["/sample/wind.csv"],
        ),
    ] {
        let view = built(&call(
            "glob",
            json!({"path":"/sample","pattern":"*.csv"}),
            Some(text),
            "completed",
        ));
        assert!(
            matches!(view.parts.last(), Some(Part::Rows(rows)) if rows.iter().map(|row| row.label.as_str()).eq(want))
        );
    }
}

#[test]
fn outline_preserves_nested_symbols_at_their_own_positions() {
    let text =
        "station.rs\n  struct Station 5:9\n  .fn record(rain: f64) 18:23\n  impl Station 11:24\n";
    let view = built(&call(
        "aft_outline",
        json!({"target":"src/station.rs"}),
        Some(text),
        "completed",
    ));
    assert!(
        matches!(&view.parts[..], [Part::LinesAt { rows, .. }] if rows.iter().map(|(n, _)| *n).eq([5, 18, 11]))
    );
    assert!(view.copy_text().unwrap().contains(".fn record(rain: f64)"));
}

#[test]
fn zoom_keeps_a_single_symbols_context_lines_and_graph() {
    let args = json!({"batch":[{"target":"src/station.rs","symbols":"record"}],"callgraph":true});
    let text = "src/station.rs:5-6 [function record]\n\n4: \n5: fn record() {\n6: }\n7: \n\n──── calls_out\n  store (line 5)";
    let view = built(&call("aft_zoom", args, Some(text), "completed"));
    let head = view.head.as_ref().unwrap();
    assert_eq!(head.title, "record");
    assert_eq!(head.beside.as_deref(), Some("src/station.rs"));
    assert_eq!(head.outcome.as_ref().unwrap().label.as_ref(), "4 lines");
    assert!(matches!(
        view.parts.as_slice(),
        [Part::Facts(options), Part::LinesAt { path, label, rows, more: None },
         Part::Caption { label: calls, .. }, Part::Output { text, .. }]
        if options.len() == 1 && path == "src/station.rs" && label == "function record · lines 5 to 6"
            && rows.iter().map(|(n, line)| (*n, line.as_str())).eq([(4, ""), (5, "fn record() {"), (6, "}"), (7, "")])
            && calls == "CALLS" && text == "──── calls_out\n  store (line 5)"
    ));
}

const ZOOM_FILES: &str = "/abs/crates/core/src/panes/call_view/aft/files.rs";
const ZOOM_WORDS: &str = "/abs/crates/core/src/panes/words.rs";
const ZOOM_SPAN: &str = "/abs/crates/core/src/panes/call_view/aft/files.rs:305-309 [function span]\n\n304: \n305: fn span(text: &str) -> Option<(u64, u64)> {\n306:     let (from, to) = text.split_once(':')?;\n307:     let (from, to) = (number(from)?, number(to)?);\n308:     (from > 0 && to >= from).then_some((from, to))\n309: }\n310: ";
const ZOOM_STRINGS: &str = "/abs/crates/core/src/panes/call_view/aft/files.rs:418-422 [function strings]\n\n417: \n418: fn strings(value: &Value) -> bool {\n419:     value.as_array().is_some_and(|items| {\n420:         items.iter().all(Value::is_string)\n421:     })\n422: }\n423: ";
const ZOOM_TITLED: &str = "/abs/crates/core/src/panes/words.rs:47-51 [method titled]\n\n46: \n47:     /// In a chat card, a sentence goes over the words rather than beside\n48:     /// them.\n49:     pub fn titled(&self) -> bool {\n50:         self.title.is_some()\n51:     }\n52: }";

fn zoom_batch(answer: &str) -> View {
    built(&call(
        "aft_zoom",
        json!({"batch":[{"target":ZOOM_FILES,"symbols":["span","strings"]},{"target":ZOOM_WORDS,"symbols":"titled"}],"contextLines":1,"callgraph":true}),
        Some(answer),
        "completed",
    ))
}

#[test]
fn zoom_reads_several_symbols_in_answer_order() {
    let answer = format!("{ZOOM_SPAN}\n\n\n{ZOOM_STRINGS}\n\n{ZOOM_TITLED}");
    let view = zoom_batch(&answer);
    let cards: Vec<_> = view
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::LinesAt {
                path,
                label,
                rows,
                more: None,
            } => Some((
                path.as_str(),
                label.as_str(),
                rows.first().unwrap().0..=rows.last().unwrap().0,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        cards,
        [
            (
                ZOOM_FILES,
                "files.rs · function span · lines 305 to 309",
                304..=310
            ),
            (
                ZOOM_FILES,
                "files.rs · function strings · lines 418 to 422",
                417..=423
            ),
            (
                ZOOM_WORDS,
                "words.rs · method titled · lines 47 to 51",
                46..=52
            ),
        ]
    );
    let head = view.head.as_ref().unwrap();
    assert_eq!(head.title, "Read symbols");
    assert_eq!(head.beside, None);
    assert_eq!(head.outcome.as_ref().unwrap().label.as_ref(), "3 symbols");
    assert_eq!(
        view.parts.len(),
        4,
        "only the options and source cards are shown"
    );
    assert!(matches!(view.parts.first(), Some(Part::Facts(options)) if options.len() == 2));
}

#[test]
fn zoom_does_not_show_half_an_answer() {
    for bad in [
        "src/report.rs:8-10 [function report]\n\n8: fn report() {\n10: }",
        "src/report.rs:8-10 [function report]\n\n8: fn report() {\n9:     done();",
    ] {
        let answer = format!("{ZOOM_SPAN}\n\n{bad}");
        let view = zoom_batch(&answer);
        assert_eq!(output(&view), Some(answer.as_str()));
        assert!(
            !view
                .parts
                .iter()
                .any(|part| matches!(part, Part::LinesAt { .. }))
        );
    }
}

#[test]
fn zoom_shows_missing_symbols_as_notices_alongside_any_found() {
    let prefix = "Incomplete zoom results: one or more symbols failed.";
    let missing = [
        "Symbol \"record\" not found in src/station.rs",
        "Symbol \"average\" not found in src/buoy.rs: symbol 'average' not found.",
    ];
    let answer = format!(
        "{prefix}\n\n{ZOOM_SPAN}\n\n{}\n\n{ZOOM_STRINGS}\n\n{}",
        missing[0], missing[1]
    );
    for (answer, count) in [
        (answer, 2),
        (format!("{prefix}\n\n{}", missing.join("\n")), 0),
    ] {
        let view = zoom_batch(&answer);
        assert_eq!(
            view.parts
                .iter()
                .filter(|part| matches!(part, Part::LinesAt { .. }))
                .count(),
            count
        );
        assert_eq!(
            view.parts
                .iter()
                .filter_map(|part| match part {
                    Part::Hint {
                        text,
                        style: HintStyle::Info,
                    } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            missing
        );
        assert_eq!(output(&view), None);
    }
}

#[test]
fn zoom_places_each_graph_under_its_own_card() {
    let span_calls =
        "──── calls_out\n  number (line 307)\n\n──── called_by (this file)\n  outline (line 273)";
    let strings_calls = "──── calls_out\n  is_string (line 420)";
    let answer = format!("{ZOOM_SPAN}\n\n{span_calls}\n\n{ZOOM_STRINGS}\n\n{strings_calls}");
    let view = zoom_batch(&answer);
    assert!(matches!(view.parts.as_slice(), [Part::Facts(_),
        Part::LinesAt { label: span, .. }, Part::Caption { label: first_calls, .. }, Part::Output { text: first, .. },
        Part::LinesAt { label: strings, .. }, Part::Caption { label: second_calls, .. }, Part::Output { text: second, .. }]
        if span == "function span · lines 305 to 309" && first_calls == "CALLS" && first == span_calls
            && strings == "function strings · lines 418 to 422" && second_calls == "CALLS" && second == strings_calls));
}

#[test]
fn status_shows_queue_state_without_inventing_a_command_or_output() {
    for detail in [
        "The remote job is waiting for a free build host (2m 9s so far): waiting for a host with 4 free vCPUs.",
        "queued on the runner (6 s, position 2)",
    ] {
        let result = format!(
            "Task {TASK}: running · remote job 01234567-5678-9876-1234-012345678901 · {detail}\nA completion reminder will be delivered automatically; don't poll."
        );
        let view = built(&call(
            "bash_status",
            json!({"taskId":TASK}),
            Some(&result),
            "completed",
        ));
        assert!(
            matches!(view.parts.first(), Some(Part::State { beside: Some(id), words, .. }) if id == TASK && words.contains(detail))
        );
        assert_eq!(output(&view), None);
        let words = view.copy_text().unwrap();
        assert!(words.contains(TASK) && !words.contains("poll"), "{words}");
    }
}

#[test]
fn wait_ended_and_command_ended_are_distinct() {
    let args = json!({"taskId":TASK,"timeoutMs":12000});
    let running = format!(
        "Task {TASK}: running\nWaited 8230ms (limit 12000ms); timeout reached without match. The command is still running; this is not a failure. Watch again, do other work, or end your turn: the completion reminder wakes you.\nAFT kills this task at 2026-12-01 10:03:00.000Z, when it has run 90s (the `timeout` you passed); about 1 minute remain."
    );
    let view = built(&call(
        "bash_watch",
        args.clone(),
        Some(&running),
        "completed",
    ));
    assert!(
        view.head
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap()
            .running
    );
    assert_eq!(output(&view), None);
    let words = view.copy_text().unwrap();
    assert!(words.contains("The wait ended first. The command goes on."));
    assert!(
        !words.contains("end your turn") && !words.contains("AFT"),
        "{words}"
    );
    let done = format!(
        "Task {TASK}: completed (exit 0) 15s\nWaited 5432ms (limit 12000ms); task exited (completed, exit 0).\nWeather read finished.\n"
    );
    let view = built(&call("bash_watch", args, Some(&done), "completed"));
    assert!(
        !view
            .head
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap()
            .running
    );
    assert_eq!(output(&view), Some("Weather read finished.\n"));
    assert!(view.copy_text().unwrap().contains("15s"));
}

#[test]
fn kill_shows_only_known_task_facts() {
    let result = format!("Task {TASK}: killed");
    let view = built(&call(
        "bash_kill",
        json!({"taskId":TASK}),
        Some(&result),
        "completed",
    ));
    assert!(
        matches!(&view.parts[..], [Part::Table { rows, .. }] if rows.len() == 2 && rows[0].name == "Task" && rows[0].text == TASK)
    );
    assert!(view.copy_text().unwrap().contains("Killed"));
}

#[test]
fn adapters_do_not_print_unknown_parameters_or_repeat_their_description() {
    for (tool, mut input, _) in cases() {
        input["description"] = json!("Look at the sample station");
        input["unrecognizedOption"] = json!("A field not meant for the table");
        let view = built(&call(
            tool,
            input,
            Some("Station report is ready."),
            "completed",
        ));
        assert_eq!(
            view.head.as_ref().unwrap().title,
            "Look at the sample station",
            "{tool}"
        );
        assert!(
            !view
                .copy_text()
                .unwrap()
                .contains("A field not meant for the table"),
            "{tool}"
        );
    }
    let view = built(&call(
        "aft_move",
        json!({"description":"weather/station.rs","path":"station.rs","destination":"weather/station.rs"}),
        None,
        "running",
    ));
    assert_eq!(
        rows(&view).map(|row| row.name.as_str()).collect::<Vec<_>>(),
        ["From"]
    );
}

#[test]
fn zoom_names_a_single_lookup_in_the_header_and_lists_multiple_in_words() {
    let single = json!({"batch":[{"target":"src/daily.rs","symbols":"rain"}]});
    let answer = "src/daily.rs:6-6 [function rain]\n\n6: fn rain() {}";
    let view = built(&call("aft_zoom", single, Some(answer), "completed"));
    let head = view.head.as_ref().unwrap();
    assert_eq!(head.title, "rain");
    assert_eq!(head.beside.as_deref(), Some("src/daily.rs"));
    assert!(matches!(view.parts.as_slice(), [Part::LinesAt { .. }]));

    let mixed = json!({"batch":[
        {"target":"src/daily.rs","symbols":["rain",{"name":"Unknown"},"wind"]},
        {"target":"src/report.rs","symbols":"write_report"},
        {"target":7,"symbols":"Broken"},
        {"target":"not-a-lookup.rs","other":"Bad"}
    ]});
    let view = built(&call("aft_zoom", mixed, None, "running"));
    let found = rows(&view)
        .map(|row| (row.name.as_str(), row.text.as_str(), row.code.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            ("Symbol", "rain", Some("src/daily.rs")),
            ("Symbol", "wind", Some("src/daily.rs")),
            ("Symbol", "write_report", Some("src/report.rs")),
        ]
    );

    let view = built(&call(
        "aft_zoom",
        json!({"batch":{"unreadable":true}}),
        Some("No source read."),
        "completed",
    ));
    assert!(rows(&view).next().is_none());
    assert_eq!(output(&view), Some("No source read."));
}

#[test]
fn shell_tables_distinguish_the_task_id_from_the_command_and_spell_keys() {
    let killed = format!("Task {TASK}: killed");
    let part = call(
        "bash_kill",
        json!({"taskId":TASK}),
        Some(&killed),
        "completed",
    );
    let detail = json!({"command":"weather --quit", "runDurationMs":7100});
    let Shown::Built { view } = choose(&Call {
        detail: Some(&detail),
        now: 6000,
        ..part.call()
    }) else {
        panic!("a stop has a page");
    };
    super::readable::check(&part, &view);
    assert_eq!(
        view.head.as_ref().unwrap().beside.as_deref(),
        Some("weather --quit")
    );
    assert_eq!(
        rows(&view)
            .map(|row| (row.name.as_str(), row.text.as_str()))
            .collect::<Vec<_>>(),
        [("Task", TASK), ("Had run", "7.1 s"), ("Ended", "Killed"),]
    );
    let view = built(&call(
        "bash_write",
        json!({"taskId":TASK,"input":["rain gauge",{"key":"enter"},{"key":"ctrl-c"}]}),
        Some("Rain gauge selected."),
        "completed",
    ));
    assert_eq!(
        rows(&view)
            .map(|row| (row.name.as_str(), row.text.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Task", TASK),
            ("Input", "rain gauge · Press Enter · Press Ctrl+C"),
        ]
    );
}

#[test]
fn a_returned_wait_uses_the_ended_mark_and_words_for_a_person() {
    let input = json!({"taskId":TASK,"timeoutMs":12000});
    let sentence = "Waited 5432ms (limit 12000ms); task exited (completed, exit 0).";
    let reply =
        format!("Task {TASK}: completed (exit 0) 15s\n{sentence}\nThe station report is ready.");
    let view = built(&call("bash_watch", input.clone(), Some(&reply), "running"));
    assert!(
        view.parts
            .iter()
            .filter_map(|part| match part {
                Part::State { kind, words, .. } => Some((*kind, words.as_str())),
                _ => None,
            })
            .eq([(
                StateKind::Ended(CompletionMark::Check),
                "The command ended while the Fonso waited."
            )])
    );

    let sentence = "Waited 12000ms (limit 12000ms); timeout reached without match. The command is still running; this is not a failure. Watch again, do other work, or end your turn: the completion reminder wakes you.";
    let reply = format!("Task {TASK}: running\n{sentence}");
    let view = built(&call("bash_watch", input, Some(&reply), "completed"));
    assert!(
        view.head
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap()
            .running
    );
    assert!(view.parts.iter().any(
        |part| matches!(part, Part::State { kind: StateKind::Ended(CompletionMark::Check), words, .. } if &**words == "The wait ended first. The command goes on.")
    ));
}
