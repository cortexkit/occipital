//! Which page a call gets.

use super::*;

const PAGES: [ModulePage; 3] = [ModulePage::None, ModulePage::Reading, ModulePage::Drawable];

fn read() -> Stored {
    tool(json!({
        "tool":"read", "status":"completed", "arguments":{"path":"station.rs"},
        "content":"1: fn main() {}",
    }))
}

fn has_head(shown: &Shown) -> bool {
    matches!(shown, Shown::Built { view } if view.head.is_some())
}

#[test]
fn a_modules_page_goes_first_unless_the_app_and_the_list_say_otherwise() {
    let read = read();
    let unlisted = tool(json!({
        "tool":"room_wait", "status":"completed", "arguments":{"room_id":"rm_weather"},
        "content":"No posts.",
    }));
    let unknown = tool(json!({"tool":"other", "arguments":{"name":"sample"}, "content":"Read."}));
    for page in PAGES {
        for builder_first in [false, true] {
            let shown = |part: &Stored| {
                choose(&Call {
                    page,
                    builder_first,
                    ..part.call()
                })
            };
            let said = format!("{page:?}, builder first: {builder_first}");
            match page {
                ModulePage::Reading => {
                    for part in [&read, &unlisted, &unknown] {
                        assert_eq!(shown(part), Shown::Reading, "{said}");
                    }
                }
                ModulePage::None => {
                    assert!(has_head(&shown(&read)), "{said}");
                    assert!(has_head(&shown(&unlisted)), "{said}");
                    assert!(is_plain(&shown(&unknown)), "{said}");
                }
                ModulePage::Drawable => {
                    assert_eq!(has_head(&shown(&read)), builder_first, "{said}");
                    assert_eq!(shown(&read) == Shown::Page, !builder_first, "{said}");
                    assert_eq!(shown(&unlisted), Shown::Page, "{said}");
                    assert_eq!(shown(&unknown), Shown::Page, "{said}");
                }
            }
        }
    }
}

#[test]
fn every_tool_in_the_list_has_a_builder() {
    for tool in BUILDER_FIRST {
        assert!(tools().any(|known| known == *tool), "{tool}");
    }
}

/// A builder that can't read its call leaves the module's page.
#[test]
fn a_listed_tool_whose_input_was_cut_keeps_its_modules_page() {
    let mut read = read();
    read.input.shortened = true;
    let shown = choose(&Call {
        page: ModulePage::Drawable,
        builder_first: true,
        ..read.call()
    });
    assert_eq!(shown, Shown::Page);
}

/// The module says in one sentence that the person declined. The builder would
/// say "Did" of something that wasn't done.
#[test]
fn a_declined_control_keeps_its_modules_page() {
    let part = tool(json!({
        "tool":"computer_use", "status":"refused", "arguments":{"action":"click"},
        "content":"Declined.",
    }));
    let declined = json!({"outcome":"error", "reason":"consent_declined"});
    let shown = |completion: Option<&Value>| {
        choose(&Call {
            completion,
            page: ModulePage::Drawable,
            builder_first: true,
            ..part.call()
        })
    };
    assert_eq!(shown(Some(&declined)), Shown::Page);
    assert!(has_head(&shown(None)));
}

/// Only the shell module has the lines a command prints while it runs.
#[test]
fn a_running_command_with_its_row_goes_before_the_modules_page() {
    let running = tool(json!({"status":"running", "arguments":{"command":COMMAND}}));
    let launched =
        tool(json!({"arguments":{"command":COMMAND}, "content":LAUNCH, "status":"completed"}));
    let text = Text::from("count 1\n");
    let row = recorded_row(|row| row["task_id"] = json!(TASK));
    let ended = CommandRow {
        running: false,
        ending: Some(Ending::Code(0)),
        ..row.clone()
    };
    let held = |row| Some(ShellRow::Held(LiveShell { row, text: &text }));
    for (part, shell, prints) in [
        (&running, held(&row), true),
        (&running, Some(ShellRow::Awaited), true),
        (&running, None, false),
        // A command moved to the background goes on after its call has ended.
        (&launched, held(&row), true),
        (&launched, held(&ended), false),
        (&launched, Some(ShellRow::Awaited), false),
    ] {
        let shown = choose(&Call {
            shell,
            runs: runs(part),
            page: ModulePage::Drawable,
            ..part.call()
        });
        assert_eq!(has_head(&shown), prints, "{shell:?}: {shown:?}");
        assert_eq!(shown == Shown::Page, !prints, "{shell:?}: {shown:?}");
    }
}

#[test]
fn a_harness_prefix_and_an_old_name_find_the_same_builder() {
    for name in [
        "bash",
        "mcp__aft__bash",
        "aft__bash",
        "aft_bash",
        "aft.bash",
        "functions.bash",
    ] {
        let bash = tool(json!({"tool":name,"arguments":{"command":COMMAND}}));
        let Shown::Built { view } = choose(&call(&bash, None, None)) else {
            panic!("{name}");
        };
        assert_eq!(outputs(&view), [COMMAND], "{name}");
    }
}

#[test]
fn a_call_that_says_nothing_shows_nothing() {
    let empty = tool(json!({"tool":"other"}));
    assert_eq!(choose(&call(&empty, None, None)), Shown::Nothing);
}

/// A chat holds a shortened copy of a call, and the app reads the whole call
/// when it is opened. A tool with a view of its own builds nothing from the
/// copy while that read runs: its plain fields would be drawn first and then
/// replaced by the view built from the whole call.
#[test]
fn a_tool_with_its_own_view_waits_while_the_whole_call_is_read() {
    let shown = |part: &Stored, reading_whole| {
        choose(&Call {
            reading_whole,
            ..call(part, None, None)
        })
    };
    let shortened = tool(json!({
        "tool":"peer_send", "status":"completed", "finishedAtMs":4000,
        "input":{"agent":"WREN", "message":"Is the gauge…"}, "inputTruncatedFields":["/message"],
        "content":"queued pmid=pm_1234567890abcdef",
    }));
    assert_eq!(shown(&shortened, true), Shown::Reading);
    // Once the read has answered, what is held is all there is.
    assert!(is_plain(&shown(&shortened, false)));

    // A read whose result the chat left out, and a shell command alike.
    for name in ["read", "bash"] {
        let mut unanswered = tool(json!({
            "tool":name, "status":"completed", "finishedAtMs":4000,
            "arguments":{"path":"station.rs", "command":"date -u"}, "outputBytes":120,
        }));
        assert_eq!(shown(&unanswered, true), Shown::Reading, "{name}");
        // A result cut short is as partial as a missing one.
        unanswered.output.text = Some("1: fn main() {".into());
        assert_eq!(shown(&unanswered, true), Shown::Reading, "{name}");
    }

    // A call the chat holds whole is drawn at once.
    assert!(has_head(&shown(&read(), true)));
    // So is a running call, which has no result yet to wait for.
    let running = tool(json!({"status":"running", "arguments":{"command":COMMAND}}));
    assert!(has_head(&shown(&running, true)));
    // A page that can be drawn already doesn't wait for the call.
    let drawable = choose(&Call {
        reading_whole: true,
        page: ModulePage::Drawable,
        ..call(&shortened, None, None)
    });
    assert_eq!(drawable, Shown::Page);
}

/// A program is worth seeing even while only its start is held.
#[test]
fn codemode_adapts_a_shortened_input_and_prefers_the_whole_one() {
    const TITLE: &str = "Get the latest station reading";
    const PREVIEW: &str = "const station = 'north';\nconst reading =…";
    const WHOLE: &str =
        "const station = 'north';\nconst reading = 16;\nreturn { station, reading };";
    for (input, expected, line_count) in [
        (
            json!({
                "input":{"code": PREVIEW, "description": TITLE}, "inputTruncatedFields":["/code"]
            }),
            PREVIEW,
            "2 lines",
        ),
        (
            json!({"arguments":{"code": WHOLE, "description": TITLE}}),
            WHOLE,
            "3 lines",
        ),
    ] {
        let mut part = json!({"tool":"codemode"});
        part.as_object_mut()
            .unwrap()
            .extend(input.as_object().unwrap().clone());
        let part = tool(part);
        // It has ended; its result is left out to look at the input alone.
        let Shown::Built { view } = choose(&Call {
            runs: false,
            ..part.call()
        }) else {
            panic!("a codemode call with shortened input fell through to its plain fields");
        };
        assert_eq!(view.head.unwrap().title, TITLE);
        assert_eq!(
            view.parts,
            [
                Part::Caption {
                    label: "Program".into(),
                    facts: vec![line_count.into()],
                    copies: Some(expected.into())
                },
                Part::Output {
                    text: expected.into(),
                    fold: Fold::OUTPUT,
                    format: Format::Source("program.js")
                },
            ]
        );
    }
}

/// An output can be a few megabytes, and what a page shows of it in several
/// places is one text in memory.
#[test]
fn what_a_page_shows_of_an_output_is_that_output() {
    let whole = |part: &Stored| part.output.text.clone().unwrap();
    let shown = |part: &Stored| {
        let Shown::Built { view } = choose(&call(part, None, None)) else {
            panic!("no view");
        };
        view.parts
    };

    let read = read();
    let parts = shown(&read);
    assert!(
        matches!(&parts[..], [Part::Lines { lines, .. }] if lines[0].shares_with(&whole(&read))),
        "{parts:?}"
    );

    let grep = tool(json!({
        "tool":"grep", "status":"completed", "arguments":{"pattern":"wind"},
        "content":"station.rs\n7: wind\n\nFound 1 match in 1 file",
    }));
    let parts = shown(&grep);
    assert!(
        parts.iter().any(|part| matches!(part, Part::Matches(files)
            if files[0].lines[0].text.shares_with(&whole(&grep)))),
        "{parts:?}"
    );

    let bash = tool(json!({
        "arguments":{"command":COMMAND}, "content":format!("hello\n[task {TASK}]"),
    }));
    let parts = shown(&bash);
    let [
        ..,
        Part::Caption {
            copies: Some(copies),
            ..
        },
        Part::Output { text, .. },
    ] = &parts[..]
    else {
        panic!("{parts:?}");
    };
    assert_eq!(text, "hello");
    assert!(text.shares_with(&whole(&bash)) && copies.shares_with(text));

    let other = tool(json!({"tool":"other", "content":"Read."}));
    let parts = shown(&other);
    assert!(
        matches!(&parts[..], [_, Part::Output { text, .. }] if text.shares_with(&whole(&other))),
        "{parts:?}"
    );
}

/// A few characters of a pattern can ask for gigabytes.
#[test]
fn a_pattern_too_large_to_compile_leaves_the_lines_unmarked() {
    let grep = tool(json!({
        "tool":"grep", "status":"completed", "arguments":{"pattern":"wind|(\\w{900}){900}"},
        "content":"station.rs\n7: wind\n\nFound 1 match in 1 file",
    }));
    let Shown::Built { view } = choose(&call(&grep, None, None)) else {
        panic!("no view");
    };
    assert!(
        view.parts
            .iter()
            .any(|part| matches!(part, Part::Matches(files)
            if files[0].lines[0].text == "wind" && files[0].lines[0].spans.is_empty()))
    );
}
