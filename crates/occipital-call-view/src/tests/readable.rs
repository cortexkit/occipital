use super::*;

pub(crate) fn rows(view: &View) -> impl Iterator<Item = &TableRow> {
    view.parts.iter().flat_map(|part| match part {
        Part::Table { rows, .. } => rows.as_slice(),
        _ => &[],
    })
}

pub(crate) fn check(part: &Stored, view: &View) {
    let Some(head) = view.head.as_ref() else {
        return;
    };
    for row in rows(view) {
        let value = row.text.trim();
        assert!(
            !value.starts_with(['[', '{']),
            "A table showed serialized input: {row:?}"
        );
        assert!(
            row.name.starts_with(char::is_uppercase) && !row.name.contains('_'),
            "A table label was not readable: {row:?}"
        );
        assert_ne!(
            value,
            head.title.trim(),
            "A table repeated the title: {row:?}"
        );
        assert_ne!(
            Some(value),
            head.beside.as_deref().map(str::trim),
            "A table repeated the subtitle: {row:?}"
        );
        assert!(!value.is_empty(), "A table showed an empty value: {row:?}");
    }
    for item in &view.parts {
        assert!(
            !matches!(item, Part::Facts(facts) if facts.is_empty()),
            "An empty facts strip takes up space"
        );
        assert!(
            !matches!(item, Part::Rows(rows) if rows.is_empty()),
            "An empty list takes up space"
        );
    }
    // A completed lookup or launch can report on work that is still running.
    // In that case the heading must also say that its subject has not ended.
    if part.has_ended() && head.outcome.as_ref().is_none_or(|outcome| !outcome.running) {
        assert!(
            !view.parts.iter().any(|part| matches!(
                part,
                Part::State {
                    kind: StateKind::Running,
                    ..
                }
            )),
            "A finished call has a running state: {}",
            head.title
        );
    }
}

#[test]
fn renamed_calls_keep_their_native_view_without_a_provider_page() {
    let mut cases = code_tools::cases().to_vec();
    cases.push(("code_search", json!({"query":"wind_speed"}), "wind_speed"));
    for (old, new) in [
        ("aft_search", "search"),
        ("aft_outline", "outline"),
        ("aft_zoom", "zoom"),
        ("aft_callgraph", "callgraph"),
        ("aft_inspect", "inspect"),
        ("aft_conflicts", "conflicts"),
        ("aft_safety", "safety"),
        ("aft_delete", "delete"),
        ("aft_move", "move"),
        ("ast_grep_search", "ast_search"),
        ("code_search", "github_code_search"),
    ] {
        let (_, input, _) = cases.iter().find(|(name, _, _)| *name == old).unwrap();
        for (status, content) in [
            ("completed", Some("A new reply.")),
            ("running", None),
            ("failed", Some("Not available.")),
        ] {
            let draw = |name: &str| {
                let part = tool(
                    json!({"tool":name,"arguments":input,"status":status,"content":content,"startedAtMs":1000,"finishedAtMs":content.map(|_|2000)}),
                );
                choose(&call(&part, None, None))
            };
            let expected = draw(old);
            assert!(
                matches!(&expected, Shown::Built { view } if view.head.is_some()),
                "{old}"
            );
            assert_eq!(draw(new), expected, "{new}: {status}");
            assert_eq!(
                draw(&format!("functions.{new}")),
                expected,
                "functions.{new}: {status}"
            );
        }
    }
}

#[test]
fn every_registered_adapter_produces_readable_parts() {
    let mut samples = code_tools::cases()
        .into_iter()
        .chain(fonsos::cases())
        .map(|(tool, input, _)| (tool_name::view_key(tool), input))
        .collect::<Vec<_>>();
    samples.extend([
        ("bash", json!({"command":COMMAND})),
        ("ctx_search", json!({"query":"station"})),
        ("ctx_expand", json!({"start":31,"end":32})),
        (
            "ctx_memory",
            json!({"action":"write","content":"Station reading","category":"PROJECT_RULES"}),
        ),
        (
            "ctx_note",
            json!({"action":"write","content":"Station reading"}),
        ),
        ("ctx_reduce", json!({"drop":"17-22"})),
        (
            "submit_result",
            json!({"status":"completed","notes":["Read the coastal gauge."]}),
        ),
        ("codemode", json!({"code":"return 'north';"})),
        ("flow", json!({"action":"list"})),
        ("web_search", json!({"query":"weather stations"})),
        ("code_search", json!({"query":"wind_speed"})),
        (
            "browser_use",
            json!({"action":"snapshot","url":"https://weather.example"}),
        ),
        (
            "computer_use",
            json!({"action":"screenshot","app":"Station Viewer"}),
        ),
    ]);
    for (name, _) in BUILDERS {
        let (_, input) = samples
            .iter()
            .find(|(tool, _)| tool == name)
            .unwrap_or_else(|| panic!("No readable View sample for {name}"));
        for (status, content) in [
            ("completed", Some("A new reply.")),
            ("running", None),
            ("failed", Some("The station is unreachable.")),
        ] {
            let mut input = input.clone();
            input["unknown_option"] = json!("An option not meant for the View");
            let part = tool(
                json!({"tool":name,"arguments":input,"status":status,"content":content,"startedAtMs":1000,"finishedAtMs":content.map(|_| 2000)}),
            );
            let view = built(&part, None, None);
            assert!(
                view.head.is_some(),
                "{name} did not use its adapter ({status})"
            );
            // A submitted result is a report, so its reader keeps fields it has not learnt yet.
            assert_eq!(
                view.copy_text()
                    .unwrap_or_default()
                    .contains("An option not meant for the View"),
                *name == "submit_result",
                "{name} showed or hid an unknown option unexpectedly"
            );
        }
    }
}

#[test]
fn structured_input_cannot_leak_into_a_fact_table() {
    let part = tool(
        json!({"tool":"athena","status":"completed","content":"The panel is reading.",
        "arguments":{"question":"Which gauge?","evidence":[{"path":"rain.md"}]}}),
    );
    let view = built(&part, None, None);
    assert!(
        rows(&view).all(|row| row.name != "Evidence"),
        "A table serialized structured evidence"
    );

    let part = tool(
        json!({"tool":"athena","status":"completed","content":"The panel is reading.",
        "arguments":{"question":"Which gauge?","evidence":["rain.md","wind.md"]}}),
    );
    let view = built(&part, None, None);
    assert!(rows(&view).any(|row| row.name == "Evidence" && row.text == "rain.md, wind.md"));

    let input = json!({"blank":" ","empty":[],"off":false,"on":true,"details":{"id":1}});
    let allowed = [
        ("blank", "Blank"),
        ("empty", "Empty"),
        ("on", "On"),
        ("off", "Off"),
        ("details", "Details"),
    ];
    assert_eq!(
        fields(
            object::Object::read(&input.to_string()).unwrap().iter(),
            &allowed,
            &[]
        ),
        vec![field("Off", "No"), field("On", "Yes")]
    );
}

#[test]
fn fact_table_rejects_parameter_names_as_labels() {
    let Some(Part::Table { rows, .. }) = table(
        vec![
            field("title", "Read this"),
            field("Follow_up", "Read next"),
            field("Follow-up", "Keep this"),
        ],
        None,
    ) else {
        panic!("The named row was dropped");
    };
    assert_eq!(
        rows,
        vec![field("Follow-up", "Keep this")],
        "A table label was not readable"
    );
}

#[test]
fn fact_table_does_not_repeat_the_heading() {
    let part = tool(
        json!({"tool":"aft_move","status":"completed","content":"Moved.",
        "arguments":{"description":"new.md", "path":"old.md", "destination":"new.md"}}),
    );
    let view = built(&part, None, None);
    assert_eq!(
        rows(&view).map(|r| r.text.as_str()).collect::<Vec<_>>(),
        ["old.md"]
    );

    let part = tool(
        json!({"tool":"browser_use","status":"completed","content":"Open.",
        "arguments":{"action":"snapshot", "url":"https://weather.example"}}),
    );
    let view = built(&part, None, None);
    assert!(!rows(&view).any(|r| r.text == "https://weather.example"));
}

#[test]
fn finished_without_output_never_looks_running() {
    let part = tool(
        json!({"tool":"computer_use","status":"completed","finishedAtMs":1500,
        "arguments":{"action":"read_screen","app":"Station viewer"}}),
    );
    let view = built(&part, None, None);
    assert!(view.parts.iter().any(
        |part| matches!(part, Part::State { kind: StateKind::Info, words, .. }
        if words == "No output is held for this call.")
    ));
}
