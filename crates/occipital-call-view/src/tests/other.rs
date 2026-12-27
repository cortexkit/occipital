//! Calls of tool programs, reminders, public search and screen control.

use serde_json::json;

use super::memory::{built, chosen, includes, lifecycle, literal_output};
use crate::*;

#[test]
fn program_shows_text_or_json_return_and_keeps_child_outcomes() {
    let code = "return await tools.read({path: 'station.txt'});";
    for (return_line, returned) in [
        ("\nNorth station: 16°C", "North station: 16°C"),
        ("{\n  \"north\": 16\n}", "{\n  \"north\": 16\n}"),
    ] {
        let result = format!(
            "completed · 412 ms · 2 calls · person wait 30 ms\n\nReturn value:\n{return_line}\n\nTool | Outcome | Waited on person | Duration (ms)\n--- | --- | --- | ---\nread | ok | false | 104\nread | error | true | 13\n"
        );
        let view = built(
            "codemode",
            json!({"code":code,"description":"Read two stations","limits":{"tool_calls":2}}),
            Some(&result),
            "completed",
        );
        assert_eq!(view.head.as_ref().unwrap().title, "Read two stations");
        assert_eq!(
            view.head.as_ref().unwrap().outcome.as_ref().unwrap().label,
            "Completed"
        );
        assert!(literal_output(&view, returned));
        includes(
            &view,
            &[
                code,
                "2 tool calls",
                "412 ms",
                returned,
                "read · 13 ms · Waited on person · Failed",
            ],
        );
        assert!(view.parts.iter().any(|part| matches!(part, Part::Rows(rows) if rows[0].detail.as_deref() == Some("104 ms") && rows[1].state == Some((Tone::Danger, "Failed".into())))));
        assert!(!view.copy_text().unwrap().contains("tool_calls"));
    }
}

#[test]
fn failed_program_result_never_draws_success() {
    let result = "failed · 112 ms · 0 calls · person wait 0 ms\nError (station_unavailable): No reading was requested.\n";
    let code = "return 'north';";
    for phase in ["completed", "error"] {
        let view = built("codemode", json!({"code":code}), Some(result), phase);
        assert_eq!(
            view.head.as_ref().unwrap().outcome.as_ref().unwrap().tone,
            Tone::Danger,
            "a failed program was drawn as success"
        );
        assert!(
            matches!(view.parts.first(), Some(Part::State { kind: StateKind::Failed, words, .. }) if words == result)
        );
        includes(&view, &[code, result]);
    }
}

/// A call that only reads on in an earlier program's result ran no program.
#[test]
fn reading_on_in_a_result_is_not_called_a_program() {
    let result = "The next part of the result.";
    let view = built(
        "codemode",
        json!({"run_id":"run-1","offset":8192}),
        Some(result),
        "completed",
    );
    assert_eq!(
        view.head.as_ref().unwrap().title,
        "Read more of a program\u{2019}s result"
    );
    includes(&view, &[result]);
}

#[test]
fn reminder_uses_confirmed_expiry_and_message() {
    let result = "Instance remind-at_1234abcdeeff5678 created from remind-at v8; expires 2026-06-20T17:19:22.000Z.";
    let view = built(
        "flow",
        json!({"action":"instantiate","template":"remind-at","params":{"at":"2026-06-19T10:45:00Z","note":"Check the next reading."},"expires_in":"3d"}),
        Some(result),
        "completed",
    );
    assert_eq!(
        view.head.as_ref().unwrap().outcome.as_ref().unwrap().label,
        "Started"
    );
    assert!(
        matches!(&view.parts[0], Part::Table { rows, refusal: None } if rows[0].code.as_deref() == Some("remind-at_1234abcdeeff5678"))
    );
    includes(
        &view,
        &["Check the next reading.", "20 June 2026, 17:19:22 UTC"],
    );
    assert_eq!(
        view.head.as_ref().unwrap().beside.as_deref(),
        Some("19 June 2026, 10:45:00 UTC")
    );
    assert!(!view.copy_text().unwrap().contains("3d"));
}

#[test]
fn missing_reminder_note_is_first_even_without_error_flag() {
    let result = "param_missing: required parameter `note` is missing for remind-at. Supply a time and note.";
    let view = built(
        "flow",
        json!({"action":"instantiate","template":"remind-at","params":{"at":"2026-06-19T10:45:00Z","text":"Check the next reading."}}),
        Some(result),
        "completed",
    );
    assert!(
        matches!(view.parts.first(), Some(Part::State { kind: StateKind::Failed, words, .. }) if words == result)
    );
    includes(&view, &[result]);
    assert!(!view.copy_text().unwrap().contains("Started a reminder"));
}

#[test]
fn other_flow_actions_show_input_table_and_literal_output() {
    let view = built(
        "flow",
        json!({"action":"list","template":"remind-at"}),
        Some("There are three reminders."),
        "completed",
    );
    assert!(matches!(
        view.parts.first(),
        Some(Part::Table { refusal: None, .. })
    ));
    includes(
        &view,
        &[
            "Action: List reminders and automations",
            "There are three reminders.",
        ],
    );
}

#[test]
fn public_searches_show_scope_without_parsing_undocumented_text() {
    let result = "1. Station guide\n  Leading space is significant.";
    for (tool, params, scope, filter) in [
        (
            "web_search",
            json!({"query":"station","recency":"month"}),
            "The public web",
            "Past month",
        ),
        (
            "github_code_search",
            json!({"query":"station","language":["Rust"],"repo":"example/weather"}),
            "Public GitHub repositories",
            "example/weather",
        ),
        (
            "code_search",
            json!({"query":"station","language":["Rust"],"repo":"example/weather"}),
            "Public GitHub repositories",
            "example/weather",
        ),
    ] {
        let view = built(tool, params, Some(result), "completed");
        assert_eq!(view.head.as_ref().unwrap().icon, Icon::Search);
        assert!(view.action.is_none());
        assert!(literal_output(&view, result));
        includes(&view, &["station", scope, filter, result]);
    }
}

#[test]
fn control_reports_target_action_and_end_from_input_and_transcript() {
    let view = built(
        "browser_use",
        json!({"action":"snapshot","url":"https://weather.example"}),
        Some("Station dashboard\n  Current readings"),
        "completed",
    );
    assert_eq!(view.head.as_ref().unwrap().title, "Read the page");
    assert!(matches!(
        view.parts.first(),
        Some(Part::Table { refusal: None, .. })
    ));
    includes(
        &view,
        &[
            "Read what is on the page",
            "Done, after 1.0 s",
            "Station dashboard",
        ],
    );
    assert_eq!(
        view.head.as_ref().unwrap().beside.as_deref(),
        Some("https://weather.example")
    );
    let view = built(
        "computer_use",
        json!({"action":"click","app":"Station viewer"}),
        Some("Refused: the screen is locked."),
        "refused",
    );
    assert_eq!(
        view.head.as_ref().unwrap().outcome.as_ref().unwrap().label,
        "Refused"
    );
    assert!(
        matches!(view.parts.first(), Some(Part::Table { refusal: Some(reason), .. }) if reason.title == "Refused: the screen is locked.")
    );
    includes(&view, &["Refused: the screen is locked."]);
    assert_eq!(
        view.head.as_ref().unwrap().beside.as_deref(),
        Some("Station viewer")
    );
}

#[test]
fn rest_adapters_handle_running_failed_cut_and_unrecognised_calls() {
    for (tool, input, asked, refusal) in [
        (
            "codemode",
            json!({"code":"return 'north';"}),
            "return 'north';",
            false,
        ),
        (
            "flow",
            json!({"action":"list"}),
            "List reminders and automations",
            false,
        ),
        (
            "web_search",
            json!({"query":"weather stations"}),
            "weather stations",
            false,
        ),
        (
            "code_search",
            json!({"query":"wind_speed"}),
            "wind_speed",
            false,
        ),
        (
            "browser_use",
            json!({"action":"snapshot","url":"https://weather.example"}),
            "https://weather.example",
            true,
        ),
        (
            "computer_use",
            json!({"action":"screenshot","app":"Station Viewer"}),
            "Station Viewer",
            true,
        ),
    ] {
        lifecycle(tool, input, asked, refusal);
    }
}

#[test]
fn media_only_control_result_is_not_called_missing_output() {
    const TEXT: &str = "The station chart is visible.";
    for (content, image, show_text) in [
        (None, true, false),
        (Some(""), true, false),
        (Some(TEXT), false, true),
        (Some(TEXT), true, true),
    ] {
        let media = if image {
            json!([{"type":"file","mime":"image/png","sha256":"a".repeat(64),"byteCount":641,"width":320,"height":240}])
        } else {
            json!([])
        };
        let view = chosen(
            json!({"type":"tool","tool":"browser_use","input":{"action":"screenshot"},"content":content,"media":media,"status":"completed"}),
        );
        assert_eq!(
            view.parts
                .iter()
                .any(|part| matches!(part, Part::Picture(file) if file.mime.as_deref() == Some("image/png") && file.sha256.as_deref() == Some("a".repeat(64).as_str()) && file.width == Some(320) && file.height == Some(240) && file.detail.as_deref() == Some("PNG · 320 × 240"))),
            image
        );
        assert_eq!(literal_output(&view, TEXT), show_text);
        assert!(!literal_output(&view, ""));
        assert!(
            !view.copy_text().unwrap().contains("No output is held"),
            "a returned picture was mistaken for missing output"
        );
    }
    let missing = built(
        "browser_use",
        json!({"action":"screenshot"}),
        None,
        "completed",
    );
    includes(&missing, &["No output is held"]);
}
