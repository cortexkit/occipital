use super::*;
use crate::{DiagnosticSpan, HostProjection, Operation, Schema, ToolInputs};
use serde_json::json;

fn schema(value: Json) -> Schema {
    serde_json::from_value(value).unwrap()
}

fn context(profile: Profile) -> CheckContext {
    let mut context = CheckContext::new(profile);
    context.registry.0.insert("status".into(), Operation::Query {
        arguments: schema(json!({"type":"object", "properties":{"id":{"type":"string"}}, "required":["id"]})),
        result: schema(json!({"type":"object", "properties":{"running":{"type":"boolean"}}, "required":["running"]})),
    });
    context.registry.0.insert(
        "events".into(),
        Operation::Watch {
            arguments: schema(json!({"type":"object"})),
            item: schema(json!({"type":"string"})),
            resume: true,
            replay: false,
        },
    );
    context.registry.0.insert("lines".into(), Operation::Paged {
        arguments: schema(json!({"type":"object"})),
        page: schema(json!({"type":"object", "properties":{"items":{"type":"array","items":{"type":"string"}}, "next":{"type":"string","nullable":true},"total":{"type":"number"}},"required":["items","next"]})),
        item_key: None,
    });
    context
}

/// A context for a tool template naming the tool catalog 1.1.
fn tool(profile: Profile) -> CheckContext {
    let mut context = context(profile);
    context.catalog = crate::CatalogVersion::Tool1_1;
    context
}

fn codes(source: &str, context: &CheckContext) -> Vec<Code> {
    check(source.as_bytes(), context)
        .unwrap()
        .diagnostics
        .iter()
        .map(Diagnostic::code)
        .collect()
}
fn assert_code(source: &str, code: Code) {
    let result = check(source.as_bytes(), &context(Profile::ShowUi)).unwrap();
    assert!(
        result.diagnostics.iter().any(|d| d.code() == code),
        "{source}: {:?}",
        result.diagnostics
    );
    for d in &result.diagnostics {
        assert!(matches!(d.span(), Some(DiagnosticSpan::Source(_))), "{d:?}");
        assert_eq!(d.phase(), DiagnosticPhase::Check);
    }
}
fn clean(source: &str, profile: Profile) {
    clean_in(source, &context(profile));
}
fn clean_in(source: &str, context: &CheckContext) {
    let diagnostics = check(source.as_bytes(), context).unwrap().diagnostics;
    assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
}

#[test]
fn literal_diff_hunks_obey_their_own_record_shape() {
    let page = tool(Profile::ToolPage);
    clean_in(
        r#"<Diff hunks={[{lines: [{kind: "add", text: "new"}]}]} />"#,
        &page,
    );
    assert!(codes(r#"<Diff hunks={[{key: "x", label: "X"}]} />"#, &page).contains(&Code::PropType));
}

/// A tool row is measured once and never resized, so whatever changes while
/// it is on screen (the call's view, the time) must sit in a Slot's fixed box,
/// whether it is read directly or through declarations.
#[test]
fn a_tool_row_reads_the_view_and_the_time_only_inside_a_slot() {
    let row = tool(Profile::ToolRow);
    let unslotted = |source: &str| {
        codes(source, &row)
            .iter()
            .filter(|code| **code == Code::UnslottedRead)
            .count()
    };
    assert_eq!(unslotted("<Badge text={view.call.phase} />"), 1);
    assert_eq!(unslotted("<Card>{now}</Card>"), 1);
    assert_eq!(
        unslotted("export const phase = view.call.phase\nexport const label = \"Phase \" + phase\n\n<Badge text={label} />"),
        1,
        "through a chain of declarations, reported once where it is drawn"
    );
    assert_eq!(
        unslotted("{view.call.phase == \"running\" ? <Badge text=\"Running\" /> : null}"),
        1,
        "a choice between parts changes the row's height too"
    );
    // A Slot is a block, so it stands on its own lines.
    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<Slot width=\"short\">\n<Badge text={view.call.phase} />\n</Slot>",
        &row,
    );
    clean_in(
        "export const phase = view.call.phase\n\n<ToolHeader icon=\"tool\" title=\"x\" />\n\n<Slot width=\"medium\" lines={2}>\n<Badge text={phase} />\n</Slot>",
        &row,
    );
    clean_in(
        "export const status = <Slot width=\"long\" needs={view.record}><Badge text=\"Done\" /></Slot>\n\n<ToolHeader icon=\"tool\" title=\"x\" />\n\n<Card direction=\"row\">\n{status}\n</Card>",
        &row,
    );
    // The input never changes once the row is drawn, and a page is measured
    // again each time it opens.
    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<Badge text={input.command} />",
        &row,
    );
    clean_in("<Badge text={view.call.phase} />", &tool(Profile::ToolPage));
    // A row written for catalog 1.0 has no Slot to put things in, so the rule
    // doesn't apply to it.
    clean("<Badge text={view.call.phase} />", Profile::ToolRow);
}

/// ToolHeader's `failed` only colours the icon, so it may read the view outside
/// a Slot, directly or through a declaration, while its other props may not.
#[test]
fn a_failure_mark_reads_the_view_outside_a_slot() {
    let row = tool(Profile::ToolRow);
    clean_in(
        "<ToolHeader icon=\"terminal\" title={input.command} failed={(view.record.exitCode ?? 0) != 0} />",
        &row,
    );
    clean_in(
        "export const failed = view.call.isError == true\n\n<ToolHeader icon=\"terminal\" title={input.command} failed={failed} />",
        &row,
    );
    let title = codes(
        "<ToolHeader icon=\"terminal\" title={view.call.phase} failed={view.call.isError == true} />",
        &row,
    );
    assert_eq!(
        title
            .iter()
            .filter(|code| **code == Code::UnslottedRead)
            .count(),
        1,
        "the title still sets what the row shows: {title:?}"
    );
    assert!(codes(
        "<ToolHeader icon=\"terminal\" title=\"x\" failed=\"yes\" />",
        &row
    )
    .contains(&Code::PropType));
}

/// A natural ToolText takes its own width in a row; inline Markdown is drawn
/// and measured by the app, so it can't be natural.
#[test]
fn a_natural_tool_text_is_plain() {
    let row = tool(Profile::ToolRow);
    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<Card direction=\"row\" gap=\"s\">\n<ToolText width=\"natural\" text=\"edit\" />\n<ToolText text={input.path} />\n</Card>",
        &row,
    );
    assert!(codes(
        "<ToolText width=\"natural\" markdown={true} text=\"x\" />",
        &row
    )
    .contains(&Code::PropType));
    assert!(codes("<ToolText width=\"wide\" text=\"x\" />", &row).contains(&Code::Enum));
}

/// Slot belongs to the tool catalog only: replies and show_ui programs are
/// checked against catalog 1.0, which has no Slot.
#[test]
fn slot_is_a_tool_template_component() {
    assert_code("<Slot width=\"short\">x</Slot>", Code::UnknownComponent);
    assert!(
        codes("<Slot width=\"short\">x</Slot>", &context(Profile::ToolRow))
            .contains(&Code::UnknownComponent)
    );
    let row = tool(Profile::ToolRow);
    let wide = codes("<Slot width=\"wide\">x</Slot>", &row);
    assert!(wide.contains(&Code::Enum), "{wide:?}");
    let tall = codes("<Slot width=\"short\" lines={4}>x</Slot>", &row);
    assert!(!tall.is_empty(), "a Slot is 1 to 3 lines");
    let no_width = codes("<Slot>x</Slot>", &row);
    assert!(no_width.contains(&Code::MissingProp), "{no_width:?}");
}

/// The tool parts for the approved rich rows: a header with one trailing Slot,
/// text in a font that has the size asked for, a code-box Slot, a diff on a
/// page, and an app page as a page's only node.
#[test]
fn the_rich_row_parts_check_their_rules() {
    let row = tool(Profile::ToolRow);
    let page = tool(Profile::ToolPage);
    clean_in(
        "<ToolHeader icon=\"edit\" title={FileName(input.path)} subtitle={Folder(input.path)} truncate=\"middle\">\n<Slot width=\"short\" needs={view.record}>\n<Badge text=\"+19\" />\n</Slot>\n</ToolHeader>",
        &row,
    );
    let other_child = codes(
        "<ToolHeader icon=\"edit\" title=\"x\">\n<Divider />\n</ToolHeader>",
        &row,
    );
    assert!(!other_child.is_empty(), "only a Slot trails the header");
    let unknown_icon = codes("<ToolHeader icon=\"rocket\" title=\"x\" />", &row);
    assert!(unknown_icon.contains(&Code::Enum), "{unknown_icon:?}");

    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<ToolText font=\"mono\" maxLines={2} text={input.command} />",
        &row,
    );
    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<ToolText font=\"serif\" size=\"large\" text={input.question} />",
        &row,
    );
    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<ToolText markdown={true} maxLines={3} text={input.message} />",
        &row,
    );
    for (font, size) in [("mono", "large"), ("serif", "small")] {
        let refused = codes(
            &format!("<ToolText font=\"{font}\" size=\"{size}\" text=\"x\" />"),
            &row,
        );
        assert!(
            refused.contains(&Code::PropType),
            "{font} {size}: {refused:?}"
        );
    }
    // Markdown text still reads only the input outside a Slot.
    assert!(codes(
        "<ToolText markdown={true} text={view.record.summary} />",
        &row
    )
    .contains(&Code::UnslottedRead));

    clean_in(
        "<ToolHeader icon=\"tool\" title=\"x\" />\n\n<Slot width=\"fill\" lines={3} box=\"code\">\n<ToolText font=\"mono\" size=\"small\" maxLines={1} text={view.record.last} />\n</Slot>",
        &row,
    );

    assert!(codes("<Diff hunks={[]} />", &row).contains(&Code::Placement));
    clean_in("<Diff hunks={view.detail.hunks} />", &page);
    clean_in(
        "<Diff path={view.detail.path} hunks={view.detail.hunks} />",
        &page,
    );

    let file = "<FileContent path={input.path} text={input.content} />";
    clean_in(file, &page);
    // A page gives the part its whole text, and the app folds it.
    assert!(codes(
        "<FileContent path={input.path} text={input.content} maxLines={3} />",
        &page
    )
    .contains(&Code::PageCut));
    assert!(codes(file, &row).contains(&Code::Placement));
    assert!(codes("<FileContent path=\"a.md\" />", &page).contains(&Code::MissingProp));

    // A shell's live output: page-only, its task optional and read from the
    // view, its content the fallback.
    let shell = "<ShellOutput task={view.completion.taskId ?? view.record.taskId}>\n<ToolText text=\"Waiting for output…\" />\n</ShellOutput>";
    clean_in(shell, &page);
    clean_in(
        "<ShellOutput>\n<ToolText text=\"Waiting for output…\" />\n</ShellOutput>",
        &page,
    );
    assert!(codes(shell, &row).contains(&Code::Placement));
    assert!(codes("<ShellOutput task={1} />", &page).contains(&Code::PropType));

    clean_in("<AppPage id={view.record.askId} />", &page);
    let beside = codes("<AppPage id=\"ask_1\" />\n\n<Divider />", &page);
    assert!(beside.contains(&Code::Placement), "{beside:?}");
    let nested = codes("<Card>\n<AppPage id=\"ask_1\" />\n</Card>", &page);
    assert!(nested.contains(&Code::Placement), "{nested:?}");
    assert!(codes("<AppPage id=\"ask_1\" />", &row).contains(&Code::Placement));
}

#[test]
fn unknown_components_props_and_required_props() {
    assert_code("<Gauge />", Code::UnknownComponent);
    assert_code("<Badge variant=\"primary\">x</Badge>", Code::UnknownProp);
    assert_code(
        "<LinkCard href=\"https://example.com\" />",
        Code::MissingProp,
    );
    assert_code("<Callout />", Code::MissingProp);
    assert_code("<Table />", Code::MissingProp);
    assert_code("<Chart kind=\"bar\" data={[]} />", Code::MissingProp);
}

#[test]
fn literal_enums_and_shared_vocabularies() {
    for source in [
        "<Badge tone=\"primary\">x</Badge>",
        "<Image image={File(\"x\")} aspect=\"3:2\" />",
        "<Card gap=\"huge\" />",
        "<Chart kind=\"pie\" data={[]} x=\"x\" y=\"y\" />",
    ] {
        assert_code(source, Code::Enum);
    }
    clean("<Styled tone=\"muted\">ok</Styled>", Profile::Reply);
    clean("<Card appearance=\"clear\" gap=\"s\" />", Profile::ShowUi);
}

#[test]
fn prop_types_cover_nested_lists_nodes_rows_handles_and_envelopes() {
    for source in [
        "<TextContent text={42} />",
        "<Table data={[1]} />",
        "<Table data={[]} columns={[true]} />",
        "<Table columns={[<Series category=\"x\" values={[1]} />]} />",
        "<Image image=\"path.png\" />",
        "<Map places={File(\"x\")} />",
        "<Buttons buttons={[<Badge>x</Badge>]} />",
        "<FormControl label=\"x\" input={<Badge>x</Badge>} />",
        "export const q = Query(\"status\", {id: \"a\"}, {})\n\n<LiveOutput source={q} />",
    ] {
        assert_code(source, Code::PropType);
    }
    clean("<Image image={File(\"x.png\")} />", Profile::ShowUi);
    clean(
        "<Table columns={[<Col label=\"x\" data={[1, true, \"a\"]} />]} />",
        Profile::ShowUi,
    );
    clean("<FormControl label=\"Width\" input={<Input value={$width} />} />\nexport let $width = \"4\"", Profile::ShowUi);
}

#[test]
fn required_action_is_not_a_generic_missing_prop() {
    let result = codes("<Button label=\"Go\" />", &context(Profile::ShowUi));
    assert_eq!(result, vec![Code::ActionRequired]);
    assert_code("<Button label=\"Go\" action={42} />", Code::PropType);
    clean("<Button label=\"Go\" action={null} />", Profile::ShowUi);
}

#[test]
fn action_placement_and_step_cap() {
    assert_code("<Button label=\"x\" action={Action([1])} />", Code::ArgType);
    assert_code(
        "<Button label=\"x\" action={Action([Compose(\"x\"), 1])} />",
        Code::ArgType,
    );
    assert_code("{Compose(\"x\")}", Code::ActionPlacement);
    assert_code(
        "<TextContent text={Compose(\"x\")} />",
        Code::ActionPlacement,
    );
    let steps = std::iter::repeat_n("Compose(\"x\")", 17)
        .collect::<Vec<_>>()
        .join(",");
    assert_code(
        &format!("<Button label=\"x\" action={{Action([{steps}])}} />"),
        Code::LimitSteps,
    );
    let steps = std::iter::repeat_n("Compose(\"x\")", 16)
        .collect::<Vec<_>>()
        .join(",");
    clean(
        &format!("<Button label=\"x\" action={{Action([{steps}])}} />"),
        Profile::ShowUi,
    );
}

#[test]
fn binding_requires_bare_state_of_the_declared_kind() {
    for source in [
        "export let $n = \"1\"\n\n<Slider min={0} max={2} value={$n} />",
        "export let $n = 1\n\n<Slider min={0} max={2} value={($n)} />",
        "export let $n = 1\n\n<Slider min={0} max={2} value={$n + 0} />",
        "export let $n = 1\n\n<Toggle label=\"x\" value={$n} />",
        "export let $n = 1\n\n<Input value={$n} />",
        "export let $n = null\n\n<Input type=\"number\" value={$n} />",
    ] {
        assert_code(source, Code::Binding);
    }
    clean(
        "export let $n = 1\n\n<Input type=\"number\" value={$n} step={1} />",
        Profile::ShowUi,
    );
    clean("export let $names = []\n\n<Select multiple value={$names} items={[<SelectItem value=\"x\" label=\"X\" />]} />", Profile::ShowUi);
    assert_code(
        "export let $n = 1\n\n<Input type=\"number\" value={$n} lines={2} />",
        Code::PropType,
    );
    assert_code(
        "export let $n = 1\nexport const kind = \"number\"\n\n<Input type={kind} value={$n} />",
        Code::LiteralRequired,
    );
}

#[test]
fn flow_required_parents_and_child_kinds() {
    for source in [
        "text <Table data={[]} />",
        "<TextContent text=\"x\">content</TextContent>",
        "<Col label=\"x\" data={[]} />",
        "<ListItem title=\"x\" />",
        "<Badge>*not plain*</Badge>",
        "<Badge><Styled>x</Styled></Badge>",
        "<Callout>\n<Card />\n</Callout>",
        "<List>not a ListItem</List>",
        "<Styled>\n# Heading\n</Styled>",
    ] {
        assert_code(source, Code::Placement);
    }
    clean("<Badge>x</Badge>", Profile::ShowUi);
    clean("<Styled>*yes* `code`</Styled>", Profile::ShowUi);
    clean(
        "<Callout>\n# Heading\nSome <Badge>good</Badge> prose.\n</Callout>",
        Profile::ShowUi,
    );
    clean("<List>\n<ListItem title=\"A\" />\n</List>", Profile::ShowUi);
    assert_code(
        "<Tabs>\n<TabItem label=\"one\">x</TabItem>\n</Tabs>",
        Code::PropType,
    );
    clean("<Tabs>\n<TabItem label=\"one\">\nx\n</TabItem>\n<TabItem label=\"two\">\ny\n</TabItem>\n</Tabs>", Profile::ShowUi);
}

#[test]
fn content_alternatives_and_data_forms_are_exclusive() {
    assert_code("<Badge text=\"x\">y</Badge>", Code::PropType);
    assert_code("<Callout description=\"x\">y</Callout>", Code::PropType);
    assert_code(
        "<Table data={[]} columns={[<Col label=\"x\" data={[]} />]} />",
        Code::PropType,
    );
    assert_code("<Chart kind=\"bar\" data={[]} x=\"x\" y=\"y\" labels={[]} series={[<Series category=\"x\" values={[]} />]} />", Code::PropType);
    clean(
        "<Table data={[]} columns={[\"x\", {key: \"y\", label: \"Y\"}]} />",
        Profile::ShowUi,
    );
    assert_code(
        "<Table data={[]} columns={[{key: \"y\", label: 1}]} />",
        Code::PropType,
    );
}

#[test]
fn component_values_get_parent_checks_where_they_are_drawn() {
    clean(
        "export const col = <Col label=\"x\" data={[1]} />\n\n<Table columns={[col]} />",
        Profile::ShowUi,
    );
    assert_code(
        "export const item = <ListItem title=\"x\" />\n\n{item}",
        Code::Placement,
    );
    clean(
        "export const item = <ListItem title=\"x\" />\n\n<List>\n{item}\n</List>",
        Profile::ShowUi,
    );
}

#[test]
fn literal_and_statically_known_bounds_use_prop_type() {
    for source in [
        "<Table data={[]} displayRows={0} />", "<TextContent text=\"x\" maxLines={101} />",
        "export let $n = 0\n\n<Slider min={0} max={1} step={0} value={$n} />",
        "export const count = 1 + 50\n\n<Table data={[]} displayRows={count} />",
        "<Table data={[]} columns={[\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"]} />",
        "export const cols = [\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"]\n\n<Table data={[]} columns={cols} />",
    ] { assert_code(source, Code::PropType); }
    let nine = std::iter::repeat_n("<Series category=\"x\" values={[]} />", 9)
        .collect::<Vec<_>>()
        .join(",");
    assert_code(
        &format!("<Chart kind=\"bar\" labels={{[]}} series={{[{nine}]}} />"),
        Code::PropType,
    );
    clean("<Progress value={-200} />", Profile::ShowUi);
    clean("<Table data={[]} displayRows={50} />", Profile::ShowUi);
}

/// Replies no longer hold tables: a Markdown table draws better there.
#[test]
fn a_reply_refuses_a_table() {
    assert_eq!(
        codes(
            "<Table data={[{service: \"api\"}]} />",
            &context(Profile::Reply)
        ),
        vec![Code::ReplyForbidden]
    );
}

#[test]
fn computed_scalar_range_uses_evaluate_prop_type() {
    let zero = crate::Value::number(Decimal::ONE.checked_sub(Decimal::ONE).unwrap());
    let diagnostic = catalog::evaluated_bounds("Slider", "step", Profile::ShowUi, &zero).unwrap();
    assert_eq!(diagnostic.code(), Code::PropType);
    assert_eq!(diagnostic.phase(), DiagnosticPhase::Evaluate);
    assert!(catalog::evaluated_bounds(
        "Slider",
        "step",
        Profile::ShowUi,
        &crate::Value::number(Decimal::ONE)
    )
    .is_none());
}

#[test]
fn computed_items_overflow_uses_evaluate_render_limit() {
    let props = crate::Value::record(vec![
        (
            crate::ScalarString::new("category"),
            crate::Value::string("x").unwrap(),
        ),
        (
            crate::ScalarString::new("values"),
            crate::Value::list(vec![]).unwrap(),
        ),
    ])
    .unwrap();
    let crate::ValueKind::Record(props) = props.kind() else {
        unreachable!()
    };
    let series = crate::Value::component("Series", props.clone(), vec![]).unwrap();
    let computed = crate::Value::list(vec![series.clone(); 9]).unwrap();
    let diagnostic =
        catalog::evaluated_bounds("Chart", "series", Profile::ShowUi, &computed).unwrap();
    assert_eq!(diagnostic.code(), Code::RenderLimit);
    assert_eq!(diagnostic.phase(), DiagnosticPhase::Evaluate);
    let valid = crate::Value::list(vec![series; 8]).unwrap();
    assert!(catalog::evaluated_bounds("Chart", "series", Profile::ShowUi, &valid).is_none());
}

#[test]
fn host_availability_and_reference_policy_match_every_profile() {
    for (profile, available) in [
        (Profile::ShowUi, ["data", "now", "zone"].as_slice()),
        (
            Profile::ToolRow,
            ["input", "view", "now", "zone"].as_slice(),
        ),
        (
            Profile::ToolPage,
            ["input", "view", "now", "zone"].as_slice(),
        ),
    ] {
        for host in ["data", "input", "view", "now", "zone"] {
            let found = codes(&format!("{{{host}}}"), &context(profile));
            assert_eq!(
                found.contains(&Code::HostValueUnavailable),
                !available.contains(&host),
                "{profile:?} {host}: {found:?}"
            );
        }
        let found = codes("$$tc(1)", &context(profile));
        assert_eq!(
            found.contains(&Code::ReferenceUnavailable),
            profile != Profile::ShowUi
        );
    }
    clean("$$tc(1)", Profile::Reply);
    for profile in [Profile::ToolRow, Profile::ToolPage] {
        assert!(
            codes("<Image image={File(\"x\")} />", &context(profile)).contains(&Code::Placement)
        );
    }
}

#[test]
fn sites_need_whole_named_declarations_and_an_admitting_profile() {
    assert_code("{Query(\"status\", {id: \"a\"}, {})}", Code::SitePlacement);
    assert_code(
        "export const q = Count([Query(\"status\", {id: \"a\"}, {})])\n\n{q}",
        Code::SitePlacement,
    );
    let source = "export const q = Query(\"status\", {id: \"a\"}, {})\n\n{q.status}";
    assert!(codes(source, &context(Profile::ToolRow)).contains(&Code::SitePlacement));
    clean(source, Profile::ShowUi);
    clean(source, Profile::ToolPage);
}

#[test]
fn site_total_watch_and_page_caps_have_boundaries() {
    for (constructor, operation, limit) in [
        ("Query", "status", 16),
        ("Watch", "events", 2),
        ("PagedList", "lines", 2),
    ] {
        let source = |n| {
            (0..n)
                .map(|i| {
                    format!(
                        "export const q{i} = {constructor}(\"{operation}\", {{id: \"a\"}}{})\n",
                        if constructor == "Query" { ", {}" } else { "" }
                    )
                })
                .collect::<String>()
        };
        assert!(!codes(&source(limit), &context(Profile::ShowUi)).contains(&Code::SiteLimit));
        assert!(codes(&source(limit + 1), &context(Profile::ShowUi)).contains(&Code::SiteLimit));
    }
}

#[test]
fn operation_membership_kind_literal_and_refresh_checks() {
    assert_code(
        "export const q = Query(\"missing\", {}, {})\n\n{q.status}",
        Code::UnknownOperation,
    );
    assert_code(
        "export const q = Query(\"events\", {}, {})\n\n{q.status}",
        Code::OperationKind,
    );
    assert_code(
        "export const op = \"status\"\nexport const q = Query(op, {}, {})\n\n{q.status}",
        Code::LiteralRequired,
    );
    assert_code(
        "export const q = Query(\"status\", {id: \"a\"}, {}, 1)\n\n{q.status}",
        Code::RefreshRange,
    );
    clean(
        "export const n = 1\nexport const q = Query(\"status\", {id: \"a\"}, {}, n)\n\n{q.status}",
        Profile::ShowUi,
    );
    assert_code(
        "export const p = PagedList(\"lines\", {}, 201)\n\n{p.status}",
        Code::SiteArgs,
    );
    clean(
        "export const q = Query(\"status\", {id: \"a\"}, {}, 2)\n\n{q.status}",
        Profile::ShowUi,
    );
    clean(
        "export const q = Query(\"status\", {id: \"a\"}, {}, 3600)\n\n{q.status}",
        Profile::ShowUi,
    );
}

#[test]
fn literal_refresh_above_3600_is_refused() {
    let source = "export const q = Query(\"status\", {id: \"a\"}, {}, 3601)\n\n{q.status}";
    assert_eq!(
        codes(source, &context(Profile::ShowUi)),
        vec![Code::RefreshRange]
    );
}

#[test]
fn paged_list_accepts_exactly_200_items_per_page() {
    clean(
        "export const p = PagedList(\"lines\", {}, 200)\n\n{p.status}",
        Profile::ShowUi,
    );
}

#[test]
fn site_args_must_be_data_schema_complete_and_at_most_8k_canonical_bytes() {
    for source in [
        "export const q = Query(\"status\", {}, {})\n\n{q.status}",
        "export const q = Query(\"status\", {id: 42}, {})\n\n{q.status}",
        "export const q = Query(\"status\", {id: File(\"x\")}, {})\n\n{q.status}",
        "export const q = Query(\"status\", {id: \"x\"}, $$tc(1))\n\n{q.status}",
    ] {
        assert_code(source, Code::SiteArgs);
    }
    for (length, invalid) in [(8183, false), (8184, true)] {
        let source = format!(
            "export const q = Query(\"status\", {{id: \"{}\"}}, {{}})\n\n{{q.status}}",
            "x".repeat(length)
        );
        assert_eq!(
            codes(&source, &context(Profile::ShowUi)).contains(&Code::SiteArgs),
            invalid
        );
    }
}

#[test]
fn registry_schemas_type_query_watch_and_page_envelopes() {
    assert_code(
        "export const q = Query(\"status\", {id: \"a\"}, {})\n\n{Round(q.value.running)}",
        Code::ArgType,
    );
    assert_code(
        "export const q = Query(\"status\", {id: \"a\"}, {})\n\n{q.running}",
        Code::EnvelopeMember,
    );
    assert_code(
        "export const w = Watch(\"events\", {})\n\n{Round(First(w.value))}",
        Code::ArgType,
    );
    assert_code(
        "export const p = PagedList(\"lines\", {})\n\n{Round(First(p.items))}",
        Code::ArgType,
    );
    clean("export const p = PagedList(\"lines\", {})\n\n<List more={p}>\n{Each(p.items, \"line\", <ListItem title={line} />)}\n</List>", Profile::ShowUi);
}

#[test]
fn reserved_writes_are_rejected_in_every_profile_without_authority() {
    for profile in [
        Profile::Reply,
        Profile::ShowUi,
        Profile::ToolRow,
        Profile::ToolPage,
    ] {
        for call in ["Mutation(\"write\", {})", "Run(\"write\")"] {
            let source = format!("<Badge text={{{call}}} />");
            let found = codes(&source, &context(profile));
            assert!(
                found.contains(&Code::WriteNotAllowed),
                "{profile:?}: {source}"
            );
            assert_eq!(
                found
                    .iter()
                    .filter(|code| **code == Code::WriteNotAllowed)
                    .count(),
                1,
                "{profile:?}: {source}"
            );
        }
    }
}

#[test]
fn reserved_writes_are_refused_when_name_errors_skip_type_inference() {
    for profile in [Profile::ShowUi, Profile::ToolRow, Profile::ToolPage] {
        for call in ["Mutation(\"write\", {})", "Run(\"write\")"] {
            let source = format!("{{missing}}\n\n{{{call}}}");
            let result = check(source.as_bytes(), &context(profile)).unwrap();
            assert!(
                result.node_types.is_empty(),
                "type inference must not have run"
            );
            assert_eq!(
                result
                    .diagnostics
                    .iter()
                    .map(Diagnostic::code)
                    .collect::<Vec<_>>(),
                vec![Code::UnknownName, Code::WriteNotAllowed],
                "{profile:?}: {source}"
            );
        }
    }
}

#[test]
fn reply_value_grammar_accepts_only_section_3_7_forms() {
    // A written list of records passes the grammar; a chart's data in a reply
    // must still come from a tool, so only the type refuses it.
    assert_eq!(
        codes(
            "<Chart kind=\"bar\" data={[{x: -1, y: null, z: [true, \"s\"]}]} x=\"z\" y=\"x\" />",
            &context(Profile::Reply)
        ),
        vec![Code::PropType]
    );
    for source in [
        "<Chart kind=\"bar\" data={Parse($$tc(1), \"json\", {columns: {x: \"number\"}})} x=\"label\" y=\"x\" />",
        "<Image image={Artifact(\"art_1\")} />",
        "<ImageGroup images={[Artifact(\"art_1\"), $$tc(1)]} />",
    ] {
        clean(source, Profile::Reply);
    }
    for source in [
        "<Button label=\"x\" />",
        "<Badge text={name} />",
        "<Badge text={$state} />",
        "<Badge text={1 + 2} />",
        "<Badge text={(1)} />",
        "<Badge text={Upper(\"x\")} />",
        "<Table columns={[<Col label=\"x\" data={[]} />]} />",
        "<Table data={Parse(data, \"json\")} />",
        "<Button label=\"x\" action={Compose(\"x\")} />",
    ] {
        assert!(
            codes(source, &context(Profile::Reply)).contains(&Code::ReplyForbidden),
            "{source}"
        );
    }
}

#[test]
fn reply_example_16_11_keeps_exact_two_diagnostics() {
    let result = check(b"export const total = 12\n\nThe total is {total}. <Badge tone=\"success\">Stored</Badge> <Badge tone={total > 0 ? \"success\" : \"neutral\"}>Computed</Badge> <Gauge value={12} />", &context(Profile::Reply)).unwrap();
    let found: Vec<_> = result.diagnostics.iter().map(Diagnostic::code).collect();
    assert_eq!(found, vec![Code::ReplyForbidden, Code::UnknownComponent]);
    assert_eq!(
        serde_json::to_value(&result.diagnostics[1]).unwrap()["subject"],
        "Gauge"
    );
}

#[test]
fn host_projection_schemas_validate_values_and_feed_inference() {
    let mut context = context(Profile::ToolPage);
    context.tool = Some(ToolInputs {
        input: HostProjection {
            value: json!({"command":"pwd"}),
            schema: schema(
                json!({"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}),
            ),
        },
        view: HostProjection {
            value: json!({"phase":"running","exitCode":null}),
            schema: schema(
                json!({"type":"object","properties":{"phase":{"type":"string","enum":["running","finished"]},"exitCode":{"type":"number","nullable":true}},"required":["phase","exitCode"]}),
            ),
        },
        truncated: false,
        truncated_fields: vec![],
    });
    assert_eq!(
        codes("<TextContent text={input.command} />", &context),
        vec![]
    );
    assert!(codes("{Round(input.command)}", &context).contains(&Code::ArgType));
    context.tool.as_mut().unwrap().view.value = json!({"phase":"unknown","exitCode":null});
    let diagnostics = check(b"", &context).unwrap().diagnostics;
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code(), Code::ArgType);
    assert_eq!(
        serde_json::to_value(&diagnostics[0]).unwrap()["subject"],
        "view"
    );
}

#[test]
fn unused_follows_body_reachability_including_state_and_actions() {
    assert_eq!(
        codes(
            "export const a = 1\nexport const b = a\n",
            &context(Profile::ShowUi)
        ),
        vec![Code::Unused, Code::Unused]
    );
    clean(
        "export const a = 1\nexport const b = a\n\n{b}",
        Profile::ShowUi,
    );
    clean(
        "export let $a = 1\n\n<Button label=\"Set\" action={Set($a, 2)} />",
        Profile::ShowUi,
    );
}

#[test]
fn errors_suppress_unused_warnings_after_declarations_are_resolved() {
    for (source, expected) in [
        ("export const unused = 1\n\n{missing}", Code::UnknownName),
        (
            "export const unused = 1\n\n<Unknown />",
            Code::UnknownComponent,
        ),
    ] {
        let result = check(source.as_bytes(), &context(Profile::ShowUi)).unwrap();
        assert_eq!(result.declarations.len(), 1);
        assert_eq!(result.declarations[0].name, "unused");
        assert!(result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity() == crate::Severity::Error));
        assert!(
            !result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code() == Code::Unused),
            "{source}: {:?}",
            result.diagnostics
        );
        assert_eq!(
            result
                .diagnostics
                .iter()
                .map(Diagnostic::code)
                .collect::<Vec<_>>(),
            vec![expected]
        );
    }
}

#[test]
fn unsupported_execution_dialect_has_a_check_diagnostic() {
    let mut context = context(Profile::ShowUi);
    context.execution_dialect = "2.0".into();
    assert_eq!(codes("", &context), vec![Code::UnsupportedVersion]);
}

#[test]
fn every_section_12_4_check_code_is_emitted_by_a_real_check() {
    let ordinary = [
        (Code::UnknownName, "{typo}"),
        (Code::UnknownState, "{$typo}"),
        (
            Code::DuplicateName,
            "export const x = 1\nexport const x = 2",
        ),
        (Code::ReservedName, "export const input = 1"),
        (Code::HostValueUnavailable, "{input}"),
        (Code::Cycle, "export const a = b\nexport const b = a\n\n{a}"),
        (Code::UnknownFunction, "{NoSuchFunction()}"),
        (Code::Arity, "{Round()}"),
        (Code::ArgType, "{Round(true)}"),
        (Code::LiteralRequired, "<Image image={File(data)} />"),
        (Code::EachBinder, "{Each([], \"Bad\", 1)}"),
        (Code::UnknownComponent, "<Gauge />"),
        (Code::UnknownProp, "<Badge variant=\"x\">x</Badge>"),
        (Code::MissingProp, "<TextContent />"),
        (Code::Enum, "<Badge tone=\"red\">x</Badge>"),
        (Code::PropType, "<TextContent text={1} />"),
        (Code::Placement, "text <Divider />"),
        (Code::Binding, "<Slider min={0} max={1} value={1} />"),
        (Code::ActionRequired, "<Button label=\"x\" />"),
        (Code::ActionPlacement, "{Compose(\"x\")}"),
        (Code::SitePlacement, "{Query(\"status\", {id: \"a\"}, {})}"),
        (
            Code::SiteArgs,
            "export const q = Query(\"status\", {}, {})\n\n{q.status}",
        ),
        (
            Code::EnvelopeMember,
            "export const q = Query(\"status\", {id: \"a\"}, {})\n\n{q.running}",
        ),
        (
            Code::RefreshRange,
            "export const q = Query(\"status\", {id: \"a\"}, {}, 1)\n\n{q.status}",
        ),
        (
            Code::UnknownOperation,
            "export const q = Watch(\"missing\", {})\n\n{q.status}",
        ),
        (
            Code::OperationKind,
            "export const q = Watch(\"status\", {id: \"a\"})\n\n{q.status}",
        ),
        (Code::WriteNotAllowed, "{Run(\"x\")}"),
        (Code::Unused, "export const x = 1"),
    ];
    let mut covered = vec![];
    for (code, source) in ordinary {
        assert!(
            codes(source, &context(Profile::ShowUi)).contains(&code),
            "{code}: {source}"
        );
        covered.push(code);
    }
    let mut nested = "1".to_owned();
    for name in ["a", "b", "c", "d", "e"] {
        nested = format!("Each([], \"{name}\", {nested})");
    }
    let steps = std::iter::repeat_n("Compose(\"x\")", 17)
        .collect::<Vec<_>>()
        .join(",");
    let sites = (0..17)
        .map(|i| format!("export const q{i} = Query(\"status\", {{id: \"a\"}}, {{}})\n"))
        .collect::<String>();
    let refs = "$$tc(1) ".repeat(65);
    let tags = "<Badge>x</Badge> ".repeat(65);
    for (code, source, profile) in [
        (Code::EachNesting, format!("{{{nested}}}"), Profile::ShowUi),
        (
            Code::LimitSteps,
            format!("<Button label=\"x\" action={{Action([{steps}])}} />"),
            Profile::ShowUi,
        ),
        (Code::SiteLimit, sites, Profile::ShowUi),
        (Code::ReferenceLimit, refs, Profile::ShowUi),
        (
            Code::ReferenceUnavailable,
            "$$tc(1)".into(),
            Profile::ToolRow,
        ),
        (
            Code::ReplyForbidden,
            "<Badge text={name} />".into(),
            Profile::Reply,
        ),
        (Code::LimitTags, tags, Profile::Reply),
    ] {
        assert!(
            codes(&source, &context(profile)).contains(&code),
            "{code}: {source}"
        );
        covered.push(code);
    }
    let mut newer = context(Profile::ShowUi);
    newer.execution_dialect = "2.0".into();
    assert_eq!(codes("", &newer), vec![Code::UnsupportedVersion]);
    covered.push(Code::UnsupportedVersion);
    assert!(check(b"bad \xff encoding", &context(Profile::ShowUi))
        .unwrap()
        .diagnostics
        .iter()
        .any(|d| d.code() == Code::Encoding));
    covered.push(Code::Encoding);
    assert_eq!(covered.len(), 37);
}

#[test]
fn aliased_site_args_cannot_bypass_the_static_size_limit() {
    let shared = "x".repeat(4096);
    let aliases = std::iter::repeat_n("chunk", 20)
        .collect::<Vec<_>>()
        .join(",");
    let source = format!("export const chunk = \"{shared}\"\nexport const q = Query(\"status\", {{id: \"a\", extra: [{aliases}]}}, {{}})\n\n{{q.status}}");
    assert_eq!(
        codes(&source, &context(Profile::ShowUi)),
        vec![Code::SiteArgs]
    );
}

#[test]
fn schema_known_column_fields_are_checked_even_without_static_values() {
    let mut context = context(Profile::ToolPage);
    context.tool = Some(ToolInputs {
        input: HostProjection {
            value: json!({"key":"x","label":1}),
            schema: schema(
                json!({"type":"object","properties":{"key":{"type":"string"},"label":{"type":"number"}},"required":["key","label"]}),
            ),
        },
        view: HostProjection {
            value: json!({}),
            schema: Schema::default(),
        },
        truncated: false,
        truncated_fields: vec![],
    });
    assert!(codes(
        "<Table data={[]} columns={[{key: input.key, label: input.label}]} />",
        &context
    )
    .contains(&Code::PropType));
}

#[test]
fn registry_enum_schema_rejects_a_disjoint_host_enum() {
    let mut context = context(Profile::ToolPage);
    context.registry.0.insert("mode".into(), Operation::Query {
        arguments: schema(json!({"type":"object","properties":{"mode":{"type":"string","enum":["expected"]}},"required":["mode"]})),
        result: Schema::default(),
    });
    context.tool = Some(ToolInputs {
        input: HostProjection {
            value: json!({"mode":"other"}),
            schema: schema(
                json!({"type":"object","properties":{"mode":{"type":"string","enum":["other"]}},"required":["mode"]}),
            ),
        },
        view: HostProjection {
            value: json!({}),
            schema: Schema::default(),
        },
        truncated: false,
        truncated_fields: vec![],
    });
    assert!(codes(
        "export const q = Query(\"mode\", {mode: input.mode}, {})\n\n{q.status}",
        &context
    )
    .contains(&Code::SiteArgs));
}

#[test]
fn opaque_reply_write_span_composes_byte_offsets_into_scalar_positions() {
    let result = check(
        "é😀\n<Badge text={\n Run(\"x\")\n} />".as_bytes(),
        &context(Profile::Reply),
    )
    .unwrap();
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|d| d.code() == Code::WriteNotAllowed)
        .unwrap();
    assert_eq!(
        diagnostic.span(),
        Some(DiagnosticSpan::Source(crate::SourceSpan {
            line: 3,
            column: 2,
            end_line: 3,
            end_column: 10
        }))
    );
}

/// The checker folds a number only when every build reads its JSON form back
/// as the same decimal, so its findings never depend on whether an app's
/// serde_json keeps exact numbers.
#[test]
fn only_numbers_every_build_reads_exactly_are_folded() {
    let d = |text: &str| Decimal::parse_text(text).unwrap();
    for (text, folded) in [
        ("0.5625", true),
        ("-2.5", true),
        ("18446744073709551615", true),
        ("0.1", true),
        ("12345678901234567890.5", false),
        ("0.123456789012345678", false),
    ] {
        let number = folded_number(d(text));
        assert_eq!(number.is_some(), folded, "{text}: {number:?}");
        if let Some(Json::Number(number)) = number {
            assert_eq!(Decimal::parse_text(&number.to_string()).unwrap(), d(text));
        }
    }
}

/// A row's first line stands alone: it starts with a `ToolHeader`, alone or
/// alone in a `Slot`, and at most one block, the preview, follows it.
#[test]
fn a_tool_row_starts_with_its_header_and_one_preview() {
    let row = tool(Profile::ToolRow);
    let header = "<ToolHeader icon=\"terminal\" title={input.command} />";
    clean_in(header, &row);
    clean_in(
        &format!("{header}\n\n<ToolText font=\"mono\" text={{input.command}} />"),
        &row,
    );
    let shape = |source: &str| {
        codes(source, &row)
            .iter()
            .filter(|code| **code == Code::RowShape)
            .count()
    };
    assert_eq!(
        shape(&format!("<Divider />\n\n{header}")),
        1,
        "the header comes first"
    );
    assert_eq!(
        shape(&format!("<Card>\n{header}\n</Card>")),
        1,
        "the header stands at the top level"
    );
    assert_eq!(
        shape(&format!(
            "{header}\n\n<Divider />\n\n<Divider />\n\n<Divider />"
        )),
        2,
        "each block past the preview is refused"
    );
    // The header may sit alone in a Slot, so its title can read the record.
    clean_in(
        "<Slot width=\"fill\">\n<ToolHeader icon=\"edit\" title={view.record.path ?? \"Patch\"} />\n</Slot>",
        &row,
    );
    assert_eq!(
        shape(&format!(
            "<Slot width=\"fill\">\n{header}\n<Badge text=\"x\" />\n</Slot>"
        )),
        1,
        "the Slot holds the header alone"
    );
    assert_eq!(
        shape("<Slot width=\"fill\">\n<Badge text=\"x\" />\n</Slot>"),
        1,
        "a Slot without the header is no first line"
    );
    // A row on catalog 1.0 has no ToolHeader, so the rule doesn't apply.
    clean("<Badge text=\"x\" />", Profile::ToolRow);
}

/// Declarations on consecutive lines leave a paragraph of line breaks between
/// them, which draws nothing, so it is neither a row's first line nor a block
/// beside an `AppPage`.
#[test]
fn line_breaks_between_declarations_are_not_blocks() {
    let row = tool(Profile::ToolRow);
    let declarations = "export const title = input.description ?? input.command\nexport const line = input.status\n";
    clean_in(
        &format!("{declarations}\n<ToolHeader icon=\"terminal\" title={{title}} />\n\n<ToolText text={{line}} />\n"),
        &row,
    );
    clean_in(
        &format!("{declarations}\n<Slot width=\"fill\">\n<ToolHeader icon=\"terminal\" title={{title}} />\n</Slot>\n\n<ToolText text={{line}} />\n"),
        &row,
    );
    let page = tool(Profile::ToolPage);
    clean_in(
        "export const kind = \"ask_\"\nexport const id = kind + \"1\"\n\n<AppPage id={id} />\n",
        &page,
    );
}

/// A row says how the call ended, never how long it took: no clock, no
/// formatted duration, and no read of the call's times or the time now, even
/// inside a Slot.
#[test]
fn a_tool_row_shows_no_time() {
    let row = tool(Profile::ToolRow);
    let in_slot = |content: &str| {
        format!("<ToolHeader icon=\"terminal\" title=\"x\">\n<Slot width=\"short\" needs={{view.record}}>\n{content}\n</Slot>\n</ToolHeader>")
    };
    for content in [
        "<Elapsed start={view.call.startedAtMs ?? 0} />",
        "<Badge text={FormatDuration(1, \"compact\")} />",
        "<Badge text={FormatRelative(1, 2)} />",
        "<Badge text={Text(now)} />",
        "<Badge text={Text(view.call.finishedAtMs ?? 0)} />",
        "<Badge text={Text(view.record.durationMs ?? 0)} />",
        "<Badge text={Text(view.completion.heldMs ?? 0)} />",
        "<Badge text={Text(view.record.queuedMs ?? 0)} />",
    ] {
        let found = codes(&in_slot(content), &row);
        assert!(found.contains(&Code::RowTime), "{content}: {found:?}");
    }
    clean_in(
        &in_slot("<Badge text={view.record.outcome == \"success\" ? \"Done\" : \"Failed\"} />"),
        &row,
    );
    // A page may show time.
    clean_in(
        "<ToolText text={FormatDuration(view.record.durationMs ?? 0, \"compact\")} />",
        &tool(Profile::ToolPage),
    );
}

/// A page gives each part its whole text, and the app folds it, so a page cuts
/// no text: no `maxLines`, no `Truncate`, and no `Slice` of text. A list may
/// still be sliced.
#[test]
fn a_tool_page_never_cuts_text() {
    let page = tool(Profile::ToolPage);
    for source in [
        "<ToolText text={input.command} maxLines={3} />",
        "<TextContent text={input.command} maxLines={3} />",
        "<CodeBlock codeString={input.command} maxLines={3} />",
        "<ToolText text={Truncate(input.command, 10)} />",
        "<ToolText text={Slice(Text(input.command), 0, 10)} />",
    ] {
        assert!(codes(source, &page).contains(&Code::PageCut), "{source}");
    }
    clean_in("<ToolText text={input.command} />", &page);
    clean_in(
        "<ToolText text={Join(Slice(Split(input.command, \" \"), 0, 2), \" \")} />",
        &page,
    );
    // A row may still cut its preview.
    clean_in(
        "<ToolHeader icon=\"terminal\" title=\"x\" />\n\n<ToolText text={input.command} maxLines={2} />",
        &tool(Profile::ToolRow),
    );
}

/// A page holds at most one button, and never one per item of a list.
#[test]
fn a_tool_page_holds_one_button() {
    let page = tool(Profile::ToolPage);
    clean_in("<OpenItem id=\"ask_1\" label=\"Open the ask\" />", &page);
    let two = "<OpenItem id=\"ask_1\" label=\"One\" />\n\n<OpenItem id=\"ask_2\" label=\"Two\" />";
    assert_eq!(
        codes(two, &page)
            .iter()
            .filter(|code| **code == Code::PageButtons)
            .count(),
        1
    );
    let repeated = "{Each([\"ask_1\"], \"id\", <OpenItem id={id} label=\"Open\" />)}";
    assert!(codes(repeated, &page).contains(&Code::PageButtons));
}

/// A fact's label is written text that starts with a capital letter and isn't
/// a parameter name of the tool's input; its value is text, a number, a yes or
/// no or a list of text.
#[test]
fn facts_show_words() {
    let mut page = tool(Profile::ToolPage);
    let input = json!({"type": "object", "properties": {
        "command": {"type": "string"},
        "timeout_ms": {"type": "number"},
        "runInBackground": {"type": "boolean"},
        "paths": {"type": "array", "items": {"type": "string"}},
        "env": {"type": "object", "properties": {"name": {"type": "string"}}},
    }});
    page.tool = Some(ToolInputs {
        input: HostProjection {
            value: json!({"command": "ls", "timeout_ms": 5, "runInBackground": true, "paths": ["a"], "env": {"name": "x"}}),
            schema: schema(input),
        },
        view: HostProjection {
            value: json!({}),
            schema: schema(json!({"type": "object"})),
        },
        truncated: false,
        truncated_fields: vec![],
    });
    clean_in(
        "<Facts>\n<Fact label=\"Command\" value={input.command} />\n<Fact label=\"Timeout\" value={input.timeout_ms} unit=\"count\" />\n<Fact label=\"In the background\" value={input.runInBackground} />\n<Fact label=\"Paths\" value={input.paths} />\n</Facts>",
        &page,
    );
    for label in [
        "\"command\"",
        "\"Timeout_ms\"",
        "\"RunInBackground\"",
        "{input.command}",
    ] {
        let source = format!("<Facts>\n<Fact label={label} value=\"x\" />\n</Facts>");
        let found = codes(&source, &page);
        assert!(
            found.contains(&Code::FactLabel) || found.contains(&Code::LiteralRequired),
            "{label}: {found:?}"
        );
    }
    let found = codes(
        "<Facts>\n<Fact label=\"Environment\" value={input.env} />\n</Facts>",
        &page,
    );
    assert!(found.contains(&Code::FactValue), "{found:?}");
}

/// An app draws a served template with no input schema, so an input field's
/// type isn't known there. A fact value read straight from the input passes
/// then, as a record field's does; the display server's check, with the
/// schema, already decided it. A typed schema still decides.
#[test]
fn a_fact_reads_an_untyped_input_field() {
    let mut page = tool(Profile::ToolPage);
    page.tool = Some(ToolInputs {
        input: HostProjection {
            value: json!({"path": "a.rs", "env": {"name": "x"}}),
            schema: schema(json!({})),
        },
        view: HostProjection {
            value: json!({}),
            schema: schema(json!({"type": "object"})),
        },
        truncated: false,
        truncated_fields: vec![],
    });
    clean_in(
        "<Facts>\n<Fact label=\"Path\" value={input.path} />\n<Fact label=\"Folder\" value={input.folder ?? \".\"} />\n</Facts>",
        &page,
    );
    // Only a field read straight from the input: not a value made from it.
    let found = codes(
        "<Facts>\n<Fact label=\"Paths\" value={[input.path, input.env]} />\n</Facts>",
        &page,
    );
    assert!(found.contains(&Code::FactValue), "{found:?}");
}

/// The page parts for what a call did take their data as typed props, and a
/// record missing a member its part requires is refused.
#[test]
fn the_call_page_parts_check_their_shapes() {
    let page = tool(Profile::ToolPage);
    for source in [
        "<Output streams={[{name: \"out\", start: \"a\", end: \"z\", omittedLines: 3, omittedBytes: 40}]} lines={9} exitCode={0} />",
        "<Output streams={[]} running={true} />",
        "<FileChanges files={[{path: \"a.rs\", change: \"edit\", hunks: [{oldStart: 1, newStart: 1, lines: [{kind: \"add\", text: \"x\"}]}]}]} />",
        "<FileLines path=\"a.rs\" start={120} text=\"a\\nb\" total={980} />",
        "<SparseLines path=\"a.rs\" lines={[{n: 3, text: \"fn a()\"}, {n: 90, text: \"fn b()\"}]} />",
        "<Picture media=\"media-1\" />",
        "<Matches groups={[{title: \"a.rs\", lines: [{n: 4, text: \"caf\u{e9} au lait\", spans: [{start: 0, end: 5}], how: \"words\"}]}]} shown={1} total={3} />",
        "<State kind=\"ended\" text=\"Delivered, waiting to be settled\" delivery={true} />",
        "<Fold text={input.command} />",
        "<Rows rows={[{label: \"Write the tests\", state: {kind: \"ended\", text: \"Done\"}}]} />",
        "<Parties from=\"agent_1\" to={[\"agent_2\"]} note=\"Low urgency\" />",
        "<Hint text=\"No output is held for this call.\" />",
    ] {
        clean_in(source, &page);
        assert!(
            codes(source, &tool(Profile::ToolRow)).contains(&Code::Placement),
            "page only: {source}"
        );
    }
    for source in [
        "<Output streams={[{name: \"out\"}]} />",
        "<FileChanges files={[{path: \"a.rs\"}]} />",
        "<SparseLines lines={[{text: \"x\"}]} />",
        "<Matches groups={[{lines: []}]} />",
        "<State kind=\"done\" text=\"x\" />",
        "<Rows rows={[{detail: \"x\"}]} />",
    ] {
        let found = codes(source, &page);
        assert!(
            found.contains(&Code::PropType) || found.contains(&Code::Enum),
            "{source}: {found:?}"
        );
    }
}
