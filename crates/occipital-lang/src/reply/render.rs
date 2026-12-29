use std::collections::BTreeMap;

use cortexkit_rich_ui_syntax::{Display as D, DisplayNode, Expression, Kind, Node};

use crate::eval::{
    snapshot::{self, ParseKey},
    tree::{MarkdownKind as M, Tree, TreeNode as T, TreeValue as V},
};
use crate::fallback::reply::{Content, Replacement};
use crate::prepare::resolve::Resolved;
use crate::{CheckContext, DiagnosticSpan, DisplayText, Severity, SourceSpan};

pub(super) fn promotion_fuel(picture: &cortexkit_rich_ui_syntax::Revision) -> u64 {
    fn cost(n: &DisplayNode) -> u64 {
        let scalars = match &n.kind {
            D::Text(s) | D::Literal(s) | D::Code(s) => s.chars().count() as u64,
            _ => 0,
        };
        1 + scalars.div_ceil(8) + n.children.iter().map(|n| cost(n)).sum::<u64>()
    }
    picture.nodes.iter().map(|n| cost(n)).sum()
}

/// A provisional revision's readable text: the words of its tree so far, with
/// an empty line between blocks. A box says its title and a badge its words, as
/// the stored reply's text does, so they don't appear only when it ends. A
/// chart's or a map's line comes with the stored reply, which knows their data.
pub(super) fn provisional_text(tree: &Tree) -> DisplayText {
    /// Ends what was written with `breaks`, unless nothing was.
    fn end(out: &mut String, breaks: usize) {
        let written = out.len() - out.trim_end_matches('\n').len();
        if out.len() > written {
            out.extend(std::iter::repeat_n('\n', breaks.saturating_sub(written)));
        }
    }
    fn walk(nodes: &[T], out: &mut String) {
        for node in nodes {
            match node {
                T::Text(s) => out.push_str(s.as_str()),
                T::Markdown { kind, children } => {
                    match kind {
                        M::Code(s) | M::CodeBlock { text: s, .. } => out.push_str(s.as_str()),
                        M::SoftBreak | M::HardBreak => out.push('\n'),
                        _ => {}
                    }
                    walk(children, out);
                    match kind {
                        M::Item | M::TableRow => end(out, 1),
                        M::Paragraph
                        | M::Heading(_)
                        | M::CodeBlock { .. }
                        | M::List { .. }
                        | M::Table => end(out, 2),
                        _ => {}
                    }
                }
                T::Component {
                    name,
                    props,
                    children,
                    ..
                } => {
                    let words = |wanted: &str| {
                        props.iter().find_map(|(key, value)| match value {
                            V::String(words) if key.as_str() == wanted => Some(words.as_str()),
                            _ => None,
                        })
                    };
                    match name.as_str() {
                        "Callout" => {
                            end(out, 2);
                            if let Some(title) = words("title") {
                                out.push_str(title);
                                out.push_str(": ");
                            }
                            match words("description") {
                                Some(description) => out.push_str(description),
                                None => walk(children, out),
                            }
                            end(out, 2);
                        }
                        "Badge" => match words("text") {
                            Some(label) => out.push_str(label),
                            None => walk(children, out),
                        },
                        _ => walk(children, out),
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = String::new();
    walk(&tree.blocks, &mut out);
    DisplayText::new(out.trim_end())
}

/// The tree a streaming reply's picture draws. Each component carries
/// [`Streaming`](crate::Streaming): where its tag starts, and whether it is a
/// block whose closing tag hasn't arrived. Only a block the reply catalog lets
/// replies hold with block children draws open; any other open tag's body is
/// drawn in its place with no component, since the stored reply may refuse
/// the tag.
pub(super) fn provisional(picture: &cortexkit_rich_ui_syntax::Revision) -> Tree {
    fn nodes(list: &[std::sync::Arc<DisplayNode>]) -> Vec<T> {
        let mut out = Vec::with_capacity(list.len());
        for n in list {
            match &n.kind {
                D::OpenTag { name, .. } if !opens(name) => out.extend(nodes(&n.children)),
                _ => out.push(node(n)),
            }
        }
        out
    }
    fn component(
        n: &DisplayNode,
        name: &str,
        props: &[cortexkit_rich_ui_syntax::Prop],
        open: bool,
    ) -> T {
        // The props the stored reply's check would also pass; the syntax
        // crate already left out every prop that isn't a literal.
        let props: Vec<(String, crate::Value)> = props
            .iter()
            .map(|prop| (prop.name.clone(), crate::eval::literal(&prop.value)))
            .collect();
        T::Component {
            name: DisplayText::new(name),
            props: crate::eval::tree::provisional_props(name, &props),
            children: nodes(&n.children),
            streaming: Some(crate::Streaming {
                key: n.span.start as u64,
                open,
            }),
        }
    }
    fn node(n: &DisplayNode) -> T {
        let kind = match &n.kind {
            D::Text(s) | D::Literal(s) => return T::Text(DisplayText::new(s)),
            D::PendingReference => return T::Reference(DisplayText::new("pending")),
            D::Tag { name, props, .. } => return component(n, name, props, false),
            D::OpenTag { name, props, .. } => return component(n, name, props, true),
            D::Paragraph => M::Paragraph,
            D::Heading(n) => M::Heading(*n),
            D::ThematicBreak => M::ThematicBreak,
            // The syntax crate gives a streaming block's code as its children.
            // The stored reply's tree has it in `text`, and so has this one.
            D::CodeBlock { language } => {
                let code: String = n
                    .children
                    .iter()
                    .filter_map(|child| match &child.kind {
                        D::Text(code) | D::Literal(code) => Some(code.as_str()),
                        _ => None,
                    })
                    .collect();
                return T::Markdown {
                    kind: M::CodeBlock {
                        language: DisplayText::new(language),
                        text: DisplayText::new(&code),
                    },
                    children: vec![],
                };
            }
            D::Quote => M::Quote,
            D::List { start } => M::List { start: *start },
            D::Item => M::Item,
            D::Task(checked) => M::Task(*checked),
            D::Table => M::Table,
            D::TableHead => M::TableHead,
            D::TableRow => M::TableRow,
            D::TableCell => M::TableCell,
            D::Emphasis => M::Emphasis,
            D::Strong => M::Strong,
            D::Strikethrough => M::Strikethrough,
            D::Code(s) => M::Code(DisplayText::new(s)),
            D::Link { image } => M::Link {
                destination: DisplayText::new(""),
                title: DisplayText::new(""),
                image: *image,
            },
            D::SoftBreak | D::HardBreak => M::HardBreak,
            _ => return T::Text(DisplayText::new("")),
        };
        T::Markdown {
            kind,
            children: nodes(&n.children),
        }
    }
    Tree {
        blocks: nodes(&picture.nodes),
    }
}

/// Whether an open `name` tag draws as its component while it streams: the
/// reply catalog lets replies hold it as a block whose children are blocks
/// (today, `Callout`).
fn opens(name: &str) -> bool {
    crate::catalog::Catalog::v1()
        .components
        .get(name)
        .is_some_and(|schema| {
            schema.profiles.iter().any(|profile| profile == "reply")
                && schema.flow == "block"
                && schema.kids.kind == "block"
        })
}

/// Catalog failures make an entire tag opaque, including its children (§2.1).
pub(super) fn literalize(program: &mut Resolved, source: &[u8]) {
    fn visit(
        node: &mut Node,
        failures: &[SourceSpan],
        source: &str,
        positions: &crate::prepare::Positions,
    ) {
        let extent = positions.span(node.span);
        if matches!(node.kind, Kind::Tag { .. })
            && failures.iter().any(|span| {
                (span.line, span.column) >= (extent.line, extent.column)
                    && (span.line, span.column) < (extent.end_line, extent.end_column)
            })
        {
            node.kind = Kind::Literal(
                source
                    .get(node.span.start..node.span.end)
                    .unwrap_or("")
                    .to_owned(),
            );
            node.children.clear();
            return;
        }
        for child in &mut node.children {
            visit(child, failures, source, positions);
        }
    }
    let failures: Vec<_> = program
        .diagnostics
        .iter()
        .filter(|d| d.severity() == Severity::Error)
        .filter_map(|d| match d.span() {
            Some(DiagnosticSpan::Source(span)) => Some(span),
            _ => None,
        })
        .collect();
    let source = String::from_utf8_lossy(crate::prepare::source_prefix(
        source,
        cortexkit_rich_ui_syntax::REPLY_BYTES,
    ));
    for node in &mut program.parsed.document.nodes {
        visit(node, &failures, &source, &program.parsed.positions);
    }
}

pub(super) fn literal_spans(program: &Resolved) -> Vec<SourceSpan> {
    fn visit(node: &Node, program: &Resolved, out: &mut Vec<SourceSpan>) {
        if matches!(node.kind, Kind::Literal(_)) {
            out.push(program.parsed.positions.span(node.span));
        }
        for child in &node.children {
            visit(child, program, out);
        }
    }
    let mut out = vec![];
    for node in &program.parsed.document.nodes {
        visit(node, program, &mut out);
    }
    out
}

pub(crate) fn parse_span(program: &Resolved, key: &ParseKey) -> Option<SourceSpan> {
    fn find(node: &Node, key: &ParseKey) -> Option<cortexkit_rich_ui_syntax::Span> {
        if matches!(&node.kind, Kind::Expression(Expression::Call(name)) if name == "Parse")
            && matches!(node.children.len(), 2 | 3)
            && snapshot::parse_key(node).as_ref() == Ok(key)
        {
            return Some(node.span);
        }
        if let Kind::Tag { props, .. } = &node.kind {
            for prop in props {
                if let Some(span) = find(&prop.value, key) {
                    return Some(span);
                }
            }
        }
        node.children.iter().find_map(|node| find(node, key))
    }
    let span = program
        .parsed
        .document
        .nodes
        .iter()
        .find_map(|n| find(n, key))?;
    Some(program.parsed.positions.span(span))
}

pub(super) fn finish_tree(
    tree: &mut Tree,
    context: &CheckContext,
    fetched: &BTreeMap<u64, Result<Vec<u8>, ()>>,
) {
    fn value(v: &mut V, context: &CheckContext, fetched: &BTreeMap<u64, Result<Vec<u8>, ()>>) {
        match v {
            V::Snapshot {
                record_id, state, ..
            } => {
                if state.as_str() == "resolved"
                    && record_id
                        .as_str()
                        .parse::<u64>()
                        .ok()
                        .is_some_and(|n| !fetched.contains_key(&n))
                {
                    *state = DisplayText::new("loading");
                }
            }
            V::Handle(id) => {
                let ready = context.handles.iter().any(|h| {
                    h.record_id == id.as_str()
                        && h.available
                        && h.resource_id.is_some()
                        && h.version.is_some()
                });
                *v = V::Snapshot {
                    record_id: id.clone(),
                    state: DisplayText::new(if ready { "resolved" } else { "unavailable" }),
                    value: None,
                };
            }
            V::List(values) => {
                for v in values {
                    value(v, context, fetched);
                }
            }
            V::Record(fields) => {
                for (_, v) in fields {
                    value(v, context, fetched);
                }
            }
            V::Node(n) => node(n, context, fetched),
            _ => (),
        }
    }
    fn node(n: &mut T, context: &CheckContext, fetched: &BTreeMap<u64, Result<Vec<u8>, ()>>) {
        match n {
            T::Component {
                props, children, ..
            } => {
                for (_, v) in props {
                    value(v, context, fetched);
                }
                for n in children {
                    node(n, context, fetched);
                }
            }
            T::Markdown { kind, children } => {
                // Preserve written lines only in reply output. The evaluator
                // also serves tools, where a soft break still wraps prose.
                if matches!(kind, M::SoftBreak) {
                    *kind = M::HardBreak;
                }
                for n in children {
                    node(n, context, fetched);
                }
            }
            T::Reference(id) => {
                let number = id.as_str().parse::<u64>().ok();
                let record = number.and_then(|n| context.references.get(&n));
                let state = match record.map(|r| r.state) {
                    Some(crate::ReferenceState::Resolved) => {
                        match number.and_then(|n| fetched.get(&n)) {
                            Some(Ok(_)) => "resolved",
                            Some(Err(())) => "unavailable",
                            None => "loading",
                        }
                    }
                    Some(crate::ReferenceState::Held) => "held",
                    _ => "unavailable",
                };
                *n = T::Component {
                    name: DisplayText::new("ReferenceChip"),
                    props: vec![(
                        DisplayText::new("source"),
                        V::Snapshot {
                            record_id: id.clone(),
                            state: DisplayText::new(state),
                            value: None,
                        },
                    )],
                    children: vec![],
                    streaming: None,
                };
            }
            _ => (),
        }
    }
    for n in &mut tree.blocks {
        node(n, context, fetched);
    }
}

pub(super) fn render_limits(tree: &Tree, diagnostics: &mut Vec<crate::Diagnostic>) {
    fn visit(node: &T, diagnostics: &mut Vec<crate::Diagnostic>) {
        match node {
            T::Component {
                name,
                props,
                children,
                ..
            } => {
                if crate::geometry::render_state(name.as_str(), props)
                    == crate::geometry::RenderState::Error(crate::DiagnosticCode::RenderLimit)
                {
                    diagnostics.push(
                        crate::Diagnostic::new(
                            crate::DiagnosticCode::RenderLimit,
                            crate::DiagnosticPhase::Evaluate,
                        )
                        .with_subject(name.as_str()),
                    );
                }
                for child in children {
                    visit(child, diagnostics);
                }
            }
            T::Markdown { children, .. } => {
                for child in children {
                    visit(child, diagnostics);
                }
            }
            _ => (),
        }
    }
    for node in &tree.blocks {
        visit(node, diagnostics);
    }
}

/// The reply's plain-text export (the language specification's §11.3), and
/// its readable text: the same export with
/// a table as its rows and a badge as its bare label, for an app that draws
/// the reply without its catalog.
/// The readable text of a retired `<Table>` whose rows the reply doesn't hold
/// (see `retired_table` in [`plain_text`]).
pub(super) const UNSHOWN_TABLE: &str = "A table from a tool result is not shown.";

pub(super) fn plain_text(
    program: &Resolved,
    source: &[u8],
    tree: &Tree,
    context: &CheckContext,
) -> (DisplayText, DisplayText) {
    fn components<'a>(nodes: &'a [T], out: &mut Vec<&'a T>) {
        for node in nodes {
            match node {
                T::Component { name, children, .. } => {
                    if name.as_str() != "ReferenceChip" {
                        out.push(node);
                    }
                    components(children, out);
                }
                T::Markdown { children, .. } => components(children, out),
                _ => (),
            }
        }
    }
    fn text(nodes: &[T]) -> String {
        let mut out = String::new();
        for node in nodes {
            match node {
                T::Text(s) => out.push_str(s.as_str()),
                T::Markdown {
                    kind: M::Code(s), ..
                } => out.push_str(s.as_str()),
                T::Markdown {
                    kind: M::SoftBreak | M::HardBreak,
                    ..
                } => out.push('\n'),
                T::Component {
                    name,
                    props,
                    children,
                    ..
                } if name.as_str() == "Badge" => {
                    if let Some(label) = props.iter().find_map(|(key, value)| match value {
                        V::String(label) if key.as_str() == "text" => Some(label),
                        _ => None,
                    }) {
                        out.push_str(label.as_str());
                    } else {
                        out.push_str(&text(children));
                    }
                }
                T::Component { children, .. } | T::Markdown { children, .. } => {
                    out.push_str(&text(children))
                }
                _ => (),
            }
        }
        out
    }
    /// A cell as one line of text: tabs and line breaks inside it become
    /// spaces, so each row stays one line and each cell one column.
    fn cell(v: &V) -> String {
        let text = match v {
            V::Null => String::new(),
            V::Number(n) => n.to_string(),
            V::String(s) | V::Handle(s) | V::Site(s) => s.as_str().to_owned(),
            V::Boolean(b) => b.to_string(),
            V::List(items) => items.iter().map(cell).collect::<Vec<_>>().join(", "),
            V::Snapshot { value: Some(v), .. } => cell(v),
            V::Node(node) => text(std::slice::from_ref(node.as_ref())),
            _ => String::new(),
        };
        text.replace(['\t', '\n', '\r'], " ")
    }
    /// `columns` as `(key, header)` pairs: a key stands for itself, a record
    /// names its `key` and `label`.
    fn table_columns(v: &V) -> Vec<(String, String)> {
        let V::List(entries) = v else { return vec![] };
        entries
            .iter()
            .filter_map(|entry| match entry {
                V::String(key) => Some((key.as_str().to_owned(), key.as_str().to_owned())),
                V::Record(members) => {
                    let member = |name: &str| {
                        members
                            .iter()
                            .find(|(k, _)| k.as_str() == name)
                            .map(|(_, v)| cell(v))
                    };
                    let key = member("key")?;
                    Some((key.clone(), member("label").unwrap_or(key)))
                }
                _ => None,
            })
            .collect()
    }
    /// A table's rows for reading without its catalog: the header, then one
    /// line per row, cells separated by tabs. With no columns named, the first
    /// row's keys are the columns. Long tables stop after [`READABLE_ROWS`]
    /// rows with a line saying how many were left out.
    fn table_rows(data: Option<&V>, mut columns: Vec<(String, String)>) -> String {
        let records: &[V] = match data {
            Some(V::List(rows)) => rows,
            Some(V::Snapshot { value: Some(v), .. }) => match v.as_ref() {
                V::List(rows) => rows,
                _ => &[],
            },
            _ => &[],
        };
        fn fields(record: &V) -> &[(DisplayText, V)] {
            match record {
                V::Record(members) => members,
                _ => &[],
            }
        }
        if columns.is_empty() {
            columns = records
                .first()
                .map(|first| {
                    fields(first)
                        .iter()
                        .map(|(k, _)| (k.as_str().to_owned(), k.as_str().to_owned()))
                        .collect()
                })
                .unwrap_or_default();
        }
        let mut lines = vec![columns
            .iter()
            .map(|(_, header)| header.replace(['\t', '\n', '\r'], " "))
            .collect::<Vec<_>>()
            .join("\t")];
        for record in records.iter().take(READABLE_ROWS) {
            // Index borrowed fields once. Unselected columns can hold entire
            // lists or records that the export need not copy or traverse.
            let mut members = std::collections::HashMap::new();
            for (key, value) in fields(record) {
                members.entry(key.as_str()).or_insert(value);
            }
            lines.push(
                columns
                    .iter()
                    .map(|(key, _)| {
                        members
                            .get(key.as_str())
                            .map(|v| cell(v))
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        if records.len() > READABLE_ROWS {
            lines.push(format!("…and {} more rows", records.len() - READABLE_ROWS));
        }
        lines.join("\n")
    }
    /// How many rows `v` holds, or `None` when it is a snapshot whose data
    /// hasn't loaded (unresolved, too large or held), whose count is unknown.
    fn rows(v: &V) -> Option<usize> {
        match v {
            V::List(values) => Some(values.len()),
            V::Snapshot { value: Some(v), .. } => rows(v),
            V::Snapshot { value: None, .. } => None,
            _ => Some(0),
        }
    }
    /// What a `<Table>` the check left as its source text reads as, for the
    /// readable text only. Replies held tables until the catalog took them out
    /// of the reply profile, and the apps draw a reply stamped with an older
    /// catalog from its readable text, so such a table must never show its
    /// tag source to the person. Written rows read as the rows. Rows a tool's
    /// output supplied can't: a retired tag's references are never asked
    /// for, so the output isn't here, and such a table reads as one line
    /// saying so. The reply value grammar allows no other source of rows; a
    /// tag outside that grammar fails to parse and keeps its source, as any
    /// tag does.
    fn retired_table(source: &str) -> Option<String> {
        let document = cortexkit_rich_ui_syntax::parse_bytes(
            source.as_bytes(),
            cortexkit_rich_ui_syntax::Mode::Reply,
        );
        // The source is one tag, which the parse may wrap in a paragraph.
        let mut nodes = document.nodes.as_slice();
        let tag = loop {
            match nodes {
                [node] if matches!(node.kind, Kind::Tag { .. }) => break node,
                [node] => nodes = &node.children,
                _ => return None,
            }
        };
        let Kind::Tag { name, props, .. } = &tag.kind else {
            return None;
        };
        if name != "Table" {
            return None;
        }
        let prop = |wanted: &str| props.iter().find(|p| p.name == wanted).map(|p| &p.value);
        let written = || {
            let data = literal(prop("data")?)?;
            let columns = match prop("columns") {
                Some(columns) => table_columns(&literal(columns)?),
                None => vec![],
            };
            Some(table_rows(Some(&data), columns))
        };
        Some(written().unwrap_or_else(|| UNSHOWN_TABLE.to_owned()))
    }
    /// A written value: strings, numbers, booleans, null, and lists and
    /// records of those. Anything computed gives `None`.
    fn literal(node: &Node) -> Option<V> {
        let Kind::Expression(expression) = &node.kind else {
            return None;
        };
        match expression {
            Expression::String(s) => Some(V::String(DisplayText::new(s))),
            Expression::Number(n) => crate::Decimal::from_literal(n).ok().map(V::Number),
            Expression::Unary(op) if op == "-" => match node.children.as_slice() {
                [Node {
                    kind: Kind::Expression(Expression::Number(n)),
                    ..
                }] => crate::Decimal::from_literal(&format!("-{n}"))
                    .ok()
                    .map(V::Number),
                _ => None,
            },
            Expression::Boolean(b) => Some(V::Boolean(*b)),
            Expression::Null => Some(V::Null),
            Expression::List => node
                .children
                .iter()
                .map(literal)
                .collect::<Option<Vec<_>>>()
                .map(V::List),
            Expression::Record(keys) if keys.len() == node.children.len() => keys
                .iter()
                .zip(&node.children)
                .map(|(key, value)| Some((DisplayText::new(key), literal(value)?)))
                .collect::<Option<Vec<_>>>()
                .map(V::Record),
            _ => None,
        }
    }
    struct Owned {
        start: usize,
        end: usize,
        name: String,
        fields: Vec<(String, String)>,
        tool: Option<Option<String>>,
    }
    fn visit(
        node: &Node,
        tree: &[&T],
        index: &mut usize,
        context: &CheckContext,
        out: &mut Vec<Owned>,
        citations: &mut Vec<String>,
    ) {
        match &node.kind {
            Kind::Tag { name, .. } => {
                let Some(T::Component {
                    props, children, ..
                }) = tree.get(*index).copied()
                else {
                    return;
                };
                *index += 1;
                let mut fields = vec![];
                for (key, value) in props {
                    if let V::String(s) = value {
                        fields.push((key.as_str().to_owned(), s.as_str().to_owned()));
                    }
                }
                let get = |key: &str| {
                    props
                        .iter()
                        .find(|(k, _)| k.as_str() == key)
                        .map(|(_, v)| v)
                };
                let body = match (name.as_str(), get("description")) {
                    ("Callout", Some(V::String(description))) => description.to_string(),
                    _ => text(children),
                };
                fields.extend([
                    ("children".into(), body.clone()),
                    ("body".into(), body.clone()),
                ]);
                if name == "Badge" {
                    let label = fields
                        .iter()
                        .find(|(k, _)| k == "text")
                        .map(|(_, v)| v.clone())
                        .unwrap_or(body);
                    fields.push(("label".into(), label));
                }
                let count = if name == "ImageGroup" {
                    get("images").map_or(Some(0), rows)
                } else {
                    get(if name == "Map" { "places" } else { "data" }).map_or(Some(0), rows)
                };
                // An unknown count is left out, so the text form says the data
                // hasn't loaded rather than writing 0.
                if let Some(count) = count {
                    fields.push(("n".into(), count.to_string()));
                    fields.push(("N".into(), count.to_string()));
                }
                if name == "Citation" {
                    let identity = match get("source") {
                        Some(V::Snapshot { record_id, .. }) => record_id.as_str().to_owned(),
                        _ => String::new(),
                    };
                    if !citations.contains(&identity) {
                        citations.push(identity.clone());
                    }
                    fields.push((
                        "index".into(),
                        (citations.iter().position(|id| id == &identity).unwrap_or(0) + 1)
                            .to_string(),
                    ));
                }
                out.push(Owned {
                    start: node.span.start,
                    end: node.span.end,
                    name: name.clone(),
                    fields,
                    tool: None,
                });
                // The parent's catalog form already includes its children.
                let mut ignored = vec![];
                for child in &node.children {
                    visit(child, tree, index, context, &mut ignored, citations);
                }
            }
            Kind::Literal(source) => {
                if let Some(rows) = retired_table(source) {
                    out.push(Owned {
                        start: node.span.start,
                        end: node.span.end,
                        name: "Table".into(),
                        fields: vec![("rows".into(), rows)],
                        tool: None,
                    });
                }
            }
            Kind::Reference { n } => out.push(Owned {
                start: node.span.start,
                end: node.span.end,
                name: String::new(),
                fields: vec![],
                tool: Some(
                    n.parse::<u64>()
                        .ok()
                        .and_then(|n| context.references.get(&n))
                        .and_then(|r| r.tool.clone()),
                ),
            }),
            _ => {
                for child in &node.children {
                    visit(child, tree, index, context, out, citations);
                }
            }
        }
    }
    let mut nodes = vec![];
    components(&tree.blocks, &mut nodes);
    let mut owned = vec![];
    let mut index = 0;
    let mut citations = vec![];
    for node in &program.parsed.document.nodes {
        visit(
            node,
            &nodes,
            &mut index,
            context,
            &mut owned,
            &mut citations,
        );
    }
    // Syntax addresses repaired UTF-8; the fallback scanner addresses raw bytes.
    // Translate just the replacement boundaries in one forward repair pass, so
    // malformed bytes neither shift a later tag nor consume its raw-source cap.
    let mut offsets: BTreeMap<usize, usize> = owned
        .iter()
        .flat_map(|o| [(o.start, 0), (o.end, 0)])
        .collect();
    let (mut repaired, mut raw) = (0, 0);
    for chunk in
        crate::prepare::source_prefix(source, cortexkit_rich_ui_syntax::REPLY_BYTES).utf8_chunks()
    {
        let valid = chunk.valid().len();
        for (offset, position) in offsets.range_mut(repaired..=repaired + valid) {
            *position = raw + (*offset - repaired);
        }
        raw += valid;
        repaired += valid;
        if !chunk.invalid().is_empty() {
            for (_, position) in offsets.range_mut(repaired + 1..=repaired + 3) {
                *position = raw + chunk.invalid().len();
            }
            raw += chunk.invalid().len();
            repaired += 3;
        }
    }
    for o in &mut owned {
        // Every start and end was inserted as a key above, so both lookups hit.
        let (Some(&start), Some(&end)) = (offsets.get(&o.start), offsets.get(&o.end)) else {
            continue;
        };
        o.start = start;
        o.end = end;
    }
    let fields: Vec<Vec<(&str, &str)>> = owned
        .iter()
        .map(|o| {
            o.fields
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect()
        })
        .collect();
    let replacements: Vec<_> = owned
        .iter()
        .zip(&fields)
        .map(|(o, fields)| Replacement {
            start: o.start,
            end: o.end,
            content: if let Some(tool) = &o.tool {
                Content::Reference {
                    tool: tool.as_deref(),
                }
            } else {
                Content::Tag {
                    name: &o.name,
                    fields,
                }
            },
        })
        .collect();
    (
        crate::fallback::reply::plain_text(source, &replacements, false).text,
        crate::fallback::reply::plain_text(source, &replacements, true).text,
    )
}

/// How many rows of a table the readable text keeps (see
/// [`Revision::readable_text`](crate::reply::Revision::readable_text)).
const READABLE_ROWS: usize = 200;

/// A value can pass the static prop type check but fail evaluation (for example,
/// an address with a forbidden scheme). Replies keep that tag's source opaque,
/// rather than adopting the program evaluator's generic error cell (§2.1).
pub(super) fn failed_cells(program: &mut Resolved, tree: &mut Tree, source: &[u8]) -> bool {
    fn tags(node: &Node, out: &mut Vec<(String, cortexkit_rich_ui_syntax::Span)>) {
        if let Kind::Tag { name, .. } = &node.kind {
            out.push((name.clone(), node.span));
        }
        for child in &node.children {
            tags(child, out);
        }
    }
    fn visit(
        node: &mut T,
        tags: &[(String, cortexkit_rich_ui_syntax::Span)],
        index: &mut usize,
        failed: &mut Vec<cortexkit_rich_ui_syntax::Span>,
        source: &str,
    ) {
        match node {
            T::Component { name, children, .. } => {
                if tags
                    .get(*index)
                    .is_some_and(|(tag, _)| tag == name.as_str())
                {
                    *index += 1;
                }
                for child in children {
                    visit(child, tags, index, failed, source);
                }
            }
            T::ErrorCell { name, .. } => {
                if let Some((_, span)) = tags.get(*index).filter(|(tag, _)| tag == name.as_str()) {
                    *index += 1;
                    failed.push(*span);
                    *node = T::Text(DisplayText::new(
                        source.get(span.start..span.end).unwrap_or(""),
                    ));
                    while tags
                        .get(*index)
                        .is_some_and(|(_, child)| child.start < span.end)
                    {
                        *index += 1;
                    }
                }
            }
            T::Markdown { children, .. } => {
                for child in children {
                    visit(child, tags, index, failed, source);
                }
            }
            _ => (),
        }
    }
    fn replace(node: &mut Node, failed: &[cortexkit_rich_ui_syntax::Span], source: &str) {
        if failed.contains(&node.span) && matches!(node.kind, Kind::Tag { .. }) {
            node.kind = Kind::Literal(
                source
                    .get(node.span.start..node.span.end)
                    .unwrap_or("")
                    .to_owned(),
            );
            node.children.clear();
        } else {
            for child in &mut node.children {
                replace(child, failed, source);
            }
        }
    }
    let mut source_tags = vec![];
    for node in &program.parsed.document.nodes {
        tags(node, &mut source_tags);
    }
    let source = String::from_utf8_lossy(crate::prepare::source_prefix(
        source,
        cortexkit_rich_ui_syntax::REPLY_BYTES,
    ));
    let mut failed = vec![];
    let mut index = 0;
    for node in &mut tree.blocks {
        visit(node, &source_tags, &mut index, &mut failed, &source);
    }
    for node in &mut program.parsed.document.nodes {
        replace(node, &failed, &source);
    }
    !failed.is_empty()
}
