use cortexkit_rich_ui_syntax::Markdown;

use super::*;
use crate::catalog::{Component, Prop as CatalogProp};
use crate::prepare::types::SiteKind;

impl Checker<'_> {
    pub(super) fn tag(
        &mut self,
        node: &Node,
        name: &str,
        block: bool,
        props: &[Prop],
        place: Place<'_>,
    ) {
        let Some(component) = self.catalog.components.get(name) else {
            self.report(Code::UnknownComponent, node, name, None);
            return;
        };
        // Every place below the tag starts afresh, except where it sits: inside
        // a Slot (this one included) and inside a declaration.
        let inherited = Place {
            slot: place.slot || name == "Slot",
            declared: place.declared,
            repeated: place.repeated,
            ..Place::default()
        };
        let signature = signature(name, component);
        if !component
            .profiles
            .iter()
            .any(|p| p == self.context.profile.name())
        {
            self.report(
                if self.context.profile == Profile::Reply {
                    Code::ReplyForbidden
                } else {
                    Code::Placement
                },
                node,
                name,
                Some(&signature),
            );
            return;
        }
        if place.render && component.flow == "block" && !block && place.inline {
            self.report(Code::Placement, node, name, Some(&signature));
        }
        if place.render {
            self.parent(node, &Type::Tagged(name.into()), place.parent, &signature);
        }
        let has_children =
            node.children.iter().any(meaningful) || prop(props, "children").is_some();
        for (key, schema) in &component.props {
            if schema.rules.get("req") == Some(&Json::Bool(true)) && prop(props, key).is_none() {
                self.report(
                    if schema.t == "action" {
                        Code::ActionRequired
                    } else {
                        Code::MissingProp
                    },
                    node,
                    key,
                    Some(&signature),
                );
            }
        }
        self.forms(node, component, props, has_children, &signature);
        if name == "ToolText" {
            self.tool_text(node, props, &signature);
        }
        if self.row && name == "Elapsed" {
            self.report(Code::RowTime, node, name, Some(&signature));
        }
        if self.page {
            if PAGE_CUTTERS.contains(&name) {
                if let Some(cut) = prop(props, "maxLines") {
                    self.report(Code::PageCut, cut, "maxLines", Some(&signature));
                }
            }
            if name == "OpenItem" {
                self.open_items += 1;
                if self.open_items > 1 || place.repeated {
                    self.report(Code::PageButtons, node, name, Some(&signature));
                }
            }
        }
        // A fact is drawn the same on any page, a notice's included.
        if name == "Fact" {
            self.fact(props, &signature);
        }
        for p in props {
            if p.name == "children" {
                if component.kids.kind == "none" {
                    self.report(Code::Placement, &p.value, name, Some(&signature));
                }
                self.children_value(&p.value, component, &signature);
                if let (Some([min, max]), Some(values)) = (
                    component.kids.items,
                    self.known(&p.value).and_then(|v| v.as_array().cloned()),
                ) {
                    if values.len() < min as usize || values.len() > max as usize {
                        self.report(Code::PropType, &p.value, "children", Some(&signature));
                    }
                }
                self.visit(
                    &p.value,
                    Place {
                        parent: Some(name),
                        inline: component.kids.kind == "inline",
                        ..inherited
                    },
                );
                continue;
            }
            let Some(schema) = component.props.get(&p.name) else {
                self.report(Code::UnknownProp, &p.value, &p.name, Some(&signature));
                self.visit(&p.value, inherited);
                continue;
            };
            if schema
                .rules
                .get("in")
                .and_then(Json::as_array)
                .is_some_and(|profiles| !profiles.iter().any(|p| p == self.context.profile.name()))
            {
                self.report(
                    if self.context.profile == Profile::Reply {
                        Code::ReplyForbidden
                    } else {
                        Code::Placement
                    },
                    &p.value,
                    &p.name,
                    Some(&signature),
                );
            }
            let expected = schema
                .rules
                .get("tIn")
                .and_then(|v| v.get(self.context.profile.name()))
                .and_then(Json::as_str)
                .unwrap_or(&schema.t);
            if expected.starts_with("binding") {
                self.binding(&p.value, schema, component, props, &signature);
            } else {
                let members = schema
                    .rules
                    .get("record")
                    .and_then(Json::as_str)
                    .map(crate::eval::tree::required_members);
                if members
                    .as_ref()
                    .is_some_and(|members| !record_members(&self.ty(&p.value), members))
                {
                    self.report(Code::PropType, &p.value, &p.name, Some(&signature));
                }
                if !matches_type(&self.ty(&p.value), expected)
                    || !self.literal_elements(&p.value, expected)
                {
                    self.report(Code::PropType, &p.value, &p.name, Some(&signature));
                }
                if let Some(value) = self.known(&p.value) {
                    if enum_values(self.catalog, schema)
                        .is_some_and(|values| !values.contains(&value))
                    {
                        self.report(Code::Enum, &p.value, &p.name, Some(&signature));
                    }
                    if let Some(code) = bounds(
                        name,
                        &p.name,
                        schema,
                        self.context.profile,
                        &value,
                        DiagnosticPhase::Check,
                    ) {
                        self.report(code, &p.value, &p.name, Some(&signature));
                    }
                    if members.as_ref().is_some_and(|members| {
                        value.as_array().is_some_and(|items| {
                            items.iter().any(|item| {
                                item.is_object()
                                    && !members.iter().all(|(name, kind)| {
                                        item.get(*name).is_some_and(|field| match *kind {
                                            "string" => field.is_string(),
                                            "number" => field.is_number(),
                                            k if k.starts_with("list<") => field.is_array(),
                                            _ => true,
                                        })
                                    })
                            })
                        })
                    }) {
                        self.report(Code::PropType, &p.value, &p.name, Some(&signature));
                    }
                }
                if let Some((min, max)) = schema.rules.get("items").and_then(item_range) {
                    let definition = self.definition(&p.value);
                    let count = definition.children.len() as u64;
                    if matches!(definition.kind, Kind::Expression(E::List))
                        && (count < min || count > max)
                    {
                        self.report(Code::PropType, &p.value, &p.name, Some(&signature));
                    }
                }
                if schema.rules.get("lit") == Some(&Json::Bool(true)) && !catalog_literal(&p.value)
                {
                    self.report(Code::LiteralRequired, &p.value, &p.name, Some(&signature));
                }
                if let Some(conditions) = schema.rules.get("with").and_then(Json::as_object) {
                    for (other, expected) in conditions {
                        let actual = prop(props, other)
                            .and_then(|p| self.known(p))
                            .or_else(|| component.props.get(other)?.rules.get("def").cloned());
                        if actual.as_ref().is_some_and(|actual| actual != expected) {
                            self.report(Code::PropType, &p.value, &p.name, Some(&signature));
                        }
                    }
                }
            }
            let parent = format!("{name}.{}", p.name);
            self.parent(&p.value, &self.ty(&p.value), Some(&parent), &signature);
            if schema.t == "action" && self.steps(&p.value, &mut 256).is_some_and(|n| n > 16) {
                self.report(Code::LimitSteps, &p.value, &p.name, Some(&signature));
            }
            self.visit(
                &p.value,
                Place {
                    parent: Some(&parent),
                    action: schema.t == "action",
                    // A prop that only colours, such as ToolHeader's `failed`,
                    // never changes a size, so like a Slot it may show data
                    // that arrives after the row is measured.
                    slot: inherited.slot || paint(schema),
                    ..inherited
                },
            );
        }
        if has_children && component.kids.kind == "none" {
            self.report(Code::Placement, node, name, Some(&signature));
        }
        let count = self.children_nodes(&node.children, component, &signature);
        if component.kids.items.is_some_and(|[min, max]| {
            count.is_some_and(|count| count < min as usize || count > max as usize)
        }) {
            self.report(Code::PropType, node, "children", Some(&signature));
        }
        for child in &node.children {
            self.visit(
                child,
                Place {
                    parent: Some(name),
                    inline: component.kids.kind == "inline",
                    ..inherited
                },
            );
        }
    }

    fn parent(&mut self, node: &Node, ty: &Type, parent: Option<&str>, signature: &str) {
        match ty {
            Type::Tagged(name) => {
                if self
                    .catalog
                    .components
                    .get(name)
                    .and_then(|c| c.rules.get("parent"))
                    .and_then(Json::as_array)
                    .is_some_and(|parents| !parents.iter().any(|p| p.as_str() == parent))
                {
                    self.report(Code::Placement, node, name, Some(signature));
                }
            }
            Type::List(ty) => self.parent(node, ty, parent, signature),
            Type::Union(types) => {
                for ty in types {
                    self.parent(node, ty, parent, signature);
                }
            }
            _ => {}
        }
    }

    pub(super) fn render_value(&mut self, node: &Node, ty: &Type, place: Place<'_>) {
        match ty {
            Type::Tagged(name) => {
                if let Some(component) = self.catalog.components.get(name) {
                    let signature = signature(name, component);
                    self.parent(node, ty, place.parent, &signature);
                    if place.inline && component.flow == "block" {
                        self.report(Code::Placement, node, name, Some(&signature));
                    }
                }
            }
            Type::List(item) => self.render_value(node, item, place),
            Type::Union(types) => {
                for ty in types {
                    self.render_value(node, ty, place);
                }
            }
            _ => {}
        }
    }

    fn literal_elements(&self, node: &Node, expected: &str) -> bool {
        let node = self.definition(node);
        if !matches!(node.kind, Kind::Expression(E::List)) {
            return true;
        }
        let options = split(expected);
        options.into_iter().any(|option| {
            option
                .strip_prefix("list<")
                .and_then(|s| s.strip_suffix('>'))
                .is_none_or(|inner| {
                    node.children
                        .iter()
                        .all(|n| matches_type(&self.ty(n), inner))
                })
        })
    }

    fn binding(
        &mut self,
        node: &Node,
        schema: &CatalogProp,
        component: &Component,
        props: &[Prop],
        signature: &str,
    ) {
        let required = if let Some(t) = schema
            .t
            .strip_prefix("binding<")
            .and_then(|t| t.strip_suffix('>'))
        {
            Some(t.to_owned())
        } else {
            schema.rules.get("bind").and_then(|binding| {
                let by = binding.get("by")?.as_str()?;
                let selector = prop(props, by)
                    .and_then(|p| self.known(p))
                    .or_else(|| component.props.get(by)?.rules.get("def").cloned())?;
                let key = selector
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| selector.to_string());
                Some(binding.get(&key)?.as_str()?.to_owned())
            })
        };
        let valid = if let Kind::Expression(E::State(name)) = &node.kind {
            self.resolved
                .declarations
                .iter()
                .find(|d| d.state && d.name == *name)
                .is_some_and(|d| {
                    required.as_ref().is_some_and(|required| {
                        matches_type(&schema::syntax_type(&d.expression), required)
                    })
                })
        } else {
            false
        };
        if !valid {
            self.report(Code::Binding, node, "value", Some(signature));
        }
    }

    fn forms(
        &mut self,
        node: &Node,
        component: &Component,
        props: &[Prop],
        children: bool,
        signature: &str,
    ) {
        let has = |key: &str| {
            if key == "children" {
                children
            } else {
                prop(props, key).is_some()
            }
        };
        for (rule, min, max) in [("one", 1, 1), ("atMostOne", 0, 1), ("anyOf", 1, usize::MAX)] {
            if let Some(groups) = component.rules.get(rule).and_then(Json::as_array) {
                // Every group in the embedded catalog is a list of prop names.
                for group in groups.iter().filter_map(Json::as_array) {
                    let count = group
                        .iter()
                        .filter_map(Json::as_str)
                        .filter(|key| has(key))
                        .count();
                    if count < min {
                        self.report(Code::MissingProp, node, "content", Some(signature));
                    }
                    if count > max {
                        self.report(Code::PropType, node, "content", Some(signature));
                    }
                }
            }
        }
        if let Some(forms) = component.rules.get("forms").and_then(Json::as_array) {
            let valid = forms.iter().any(|form| {
                form.get("need")
                    .and_then(Json::as_array)
                    .is_none_or(|need| need.iter().filter_map(Json::as_str).all(has))
                    && form
                        .get("deny")
                        .and_then(Json::as_array)
                        .is_none_or(|deny| {
                            deny.iter().filter_map(Json::as_str).all(|key| !has(key))
                        })
                    && form
                        .get("types")
                        .and_then(Json::as_object)
                        .is_none_or(|types| {
                            types.iter().all(|(key, t)| {
                                prop(props, key).is_none_or(|node| {
                                    // Catalog form types are type names; a
                                    // malformed one would match nothing.
                                    t.as_str().is_some_and(|t| {
                                        matches_type(&self.ty(node), t)
                                            && self.literal_elements(node, t)
                                    })
                                })
                            })
                        })
            });
            if !valid {
                let has_needs = forms.iter().any(|form| {
                    // Every catalog form lists its needs.
                    form.get("need")
                        .and_then(Json::as_array)
                        .is_none_or(|need| need.iter().filter_map(Json::as_str).all(has))
                });
                self.report(
                    if has_needs {
                        Code::PropType
                    } else {
                        Code::MissingProp
                    },
                    node,
                    "form",
                    Some(signature),
                );
            }
        }
    }

    fn children_nodes(
        &mut self,
        nodes: &[Node],
        component: &Component,
        signature: &str,
    ) -> Option<usize> {
        let mut count = Some(0);
        for node in nodes.iter().filter(|n| meaningful(n)) {
            match &node.kind {
                Kind::Markdown(Markdown::Paragraph) => {
                    let n = self.children_nodes(&node.children, component, signature);
                    count = count.zip(n).map(|(a, b)| a + b);
                }
                Kind::Tag { name, .. } => {
                    if !component.kids.only.is_empty() && !component.kids.only.contains(name) {
                        self.report(Code::Placement, node, name, Some(signature));
                    }
                    count = count.map(|n| n + 1);
                }
                Kind::Interpolation { .. } => {
                    self.children_value(&node.children[0], component, signature);
                    count = None;
                }
                Kind::Text(_) | Kind::Literal(_) => {
                    if !component.kids.only.is_empty()
                        && !component
                            .kids
                            .only
                            .iter()
                            .any(|k| matches!(k.as_str(), "text" | "markdown"))
                    {
                        self.report(Code::Placement, node, "children", Some(signature));
                    }
                    count = count.map(|n| n + 1);
                }
                Kind::Markdown(markdown) => {
                    let kind = match markdown {
                        Markdown::Emphasis | Markdown::Strong | Markdown::Strikethrough => {
                            "emphasis"
                        }
                        Markdown::Code(_) => "code",
                        Markdown::SoftBreak => continue,
                        Markdown::HardBreak => "text",
                        _ => "markdown",
                    };
                    if component.kids.kind == "inline" && kind == "markdown"
                        || !component.kids.only.is_empty()
                            && !component
                                .kids
                                .only
                                .iter()
                                .any(|k| k == kind || k == "markdown")
                    {
                        self.report(Code::Placement, node, "children", Some(signature));
                    }
                    // Markdown wrappers do not hide forbidden descendant tags.
                    self.children_nodes(&node.children, component, signature);
                    count = count.map(|n| n + 1);
                }
                Kind::Declaration { .. } => {}
                _ => {
                    if !component.kids.only.is_empty()
                        && !component.kids.only.iter().any(|k| k == "markdown")
                    {
                        self.report(Code::Placement, node, "children", Some(signature));
                    }
                    count = count.map(|n| n + 1);
                }
            }
        }
        count
    }

    fn children_value(&mut self, node: &Node, component: &Component, signature: &str) {
        let ty = self.ty(node);
        let expected = if component.kids.only.is_empty()
            || component.kids.only.iter().any(|k| k == "markdown")
        {
            "nodes".to_owned()
        } else {
            component
                .kids
                .only
                .iter()
                .map(|name| {
                    if name == "text" {
                        "string|number|boolean".to_owned()
                    } else {
                        format!("node<{name}>")
                    }
                })
                .collect::<Vec<_>>()
                .join("|")
        };
        let ty = if let Type::List(item) = &ty {
            &**item
        } else {
            &ty
        };
        if !matches_type(ty, &expected) {
            self.report(Code::Placement, node, "children", Some(signature));
        }
    }

    fn steps(&self, node: &Node, remaining: &mut usize) -> Option<usize> {
        *remaining = remaining.checked_sub(1)?;
        let node = self.definition(node);
        match &node.kind {
            Kind::Expression(E::Call(name)) if name == "Action" => {
                node.children.first().and_then(|n| self.steps(n, remaining))
            }
            Kind::Expression(E::List) => node
                .children
                .iter()
                .try_fold(0, |n, child| Some(n + self.steps(child, remaining)?)),
            Kind::Expression(E::Call(name))
                if matches!(
                    name.as_str(),
                    "Set" | "Reset" | "Refresh" | "LoadMore" | "Compose" | "Open"
                ) =>
            {
                Some(1)
            }
            _ => None,
        }
    }
}

/// The fields of a tool view that hold a time or a duration, which a row never
/// shows: the call's own times, and the standard record and completion fields.
const ROW_TIMES: &[(&str, &str)] = &[
    ("call", "startedAtMs"),
    ("call", "finishedAtMs"),
    ("record", "durationMs"),
    ("record", "queuedMs"),
    ("record", "heldMs"),
    ("completion", "durationMs"),
    ("completion", "queuedMs"),
    ("completion", "heldMs"),
];

/// The components whose `maxLines` would cut a page's text, which the app
/// folds itself.
const PAGE_CUTTERS: &[&str] = &["ToolText", "TextContent", "CodeBlock", "FileContent"];

impl Checker<'_> {
    /// A row says how the call ended, never how long it took: the apps show a
    /// call's time themselves. So a row reads no time and formats none.
    pub(super) fn row_time(&mut self, node: &Node) {
        match &node.kind {
            Kind::Expression(E::Name(name)) if name == "now" => {
                self.report(Code::RowTime, node, name, None);
            }
            Kind::Expression(E::Call(name))
                if matches!(name.as_str(), "FormatDuration" | "FormatRelative") =>
            {
                self.report(Code::RowTime, node, name, None);
            }
            Kind::Expression(E::Member(field)) => {
                let Some(object) = node.children.first() else {
                    return;
                };
                let Kind::Expression(E::Member(part)) = &object.kind else {
                    return;
                };
                let on_view = object.children.first().is_some_and(
                    |root| matches!(&root.kind, Kind::Expression(E::Name(name)) if name == "view"),
                );
                if on_view
                    && ROW_TIMES
                        .iter()
                        .any(|(member, time)| part == member && field == time)
                {
                    self.report(Code::RowTime, node, field, None);
                }
            }
            _ => {}
        }
    }

    /// A page gives each part its whole text and the app folds it, so a page
    /// cuts no text itself.
    pub(super) fn page_cut(&mut self, node: &Node) {
        let Kind::Expression(E::Call(name)) = &node.kind else {
            return;
        };
        let cuts_text = match name.as_str() {
            "Truncate" => true,
            "Slice" => node
                .children
                .first()
                .is_some_and(|text| matches!(self.ty(text), Type::String)),
            _ => false,
        };
        if cuts_text {
            self.report(Code::PageCut, node, name, None);
        }
    }

    /// A fact table shows words: a label is written text that starts with a
    /// capital letter and is no field name of the tool's input, and a value is
    /// text, a number, a yes or no or a list of text, never an object or a
    /// value whose type isn't known.
    fn fact(&mut self, props: &[Prop], signature: &str) {
        if let Some(label) = prop(props, "label") {
            let text = self
                .known(label)
                .and_then(|value| value.as_str().map(str::to_owned));
            let field_name = |name: &str| {
                self.context
                    .tool
                    .as_ref()
                    .is_some_and(|tool| names_field(&tool.input.schema, name))
            };
            let written = text.as_deref().is_some_and(|text| {
                text.chars().next().is_some_and(char::is_uppercase)
                    && !text.contains('_')
                    && !field_name(text)
            });
            if !written {
                self.report(Code::FactLabel, label, "label", Some(signature));
            }
        }
        if let Some(value) = prop(props, "value") {
            let ty = self.ty(value);
            // A record field holds one value of its kind or a list of them,
            // and every kind but completion lines is text, a number or a
            // boolean, so a field read straight from the record passes.
            let record_field = matches!(ty, Type::Unknown) && reads_record_field(value);
            // An app draws a served template without the tool's input schema,
            // so there an input field's type isn't known. The display server
            // checked the template with that schema before serving it, so a
            // field read straight from the input passes when no schema types
            // the input; with one, the field's type decides.
            let untyped_input = self
                .context
                .tool
                .as_ref()
                .is_none_or(|tool| untyped(&tool.input.schema));
            let input_field =
                matches!(ty, Type::Unknown) && untyped_input && reads_input_field(value);
            if !fact_value(&ty) && !record_field && !input_field {
                self.report(Code::FactValue, value, "value", Some(signature));
            }
        }
    }

    /// A row's first line stands alone: the row starts with a `ToolHeader`,
    /// and at most one block, its preview, follows it. The header may sit
    /// alone in a `Slot`, so its title and subtitle can read the call's
    /// record while the line keeps one height.
    pub(super) fn row_shape(&mut self, nodes: &[Node]) {
        let roots: Vec<&Node> = nodes.iter().filter(|node| meaningful(node)).collect();
        let header =
            |node: &Node| matches!(&node.kind, Kind::Tag { name, .. } if name == "ToolHeader");
        let slotted_header = |node: &Node| {
            matches!(&node.kind, Kind::Tag { name, .. } if name == "Slot") && {
                let inside: Vec<&Node> = node.children.iter().filter(|c| meaningful(c)).collect();
                inside.len() == 1 && header(inside[0])
            }
        };
        match roots.first() {
            Some(first) if header(first) || slotted_header(first) => {}
            Some(first) => {
                self.report(Code::RowShape, first, "ToolHeader", None);
                return;
            }
            None => return,
        }
        for extra in roots.iter().skip(2) {
            self.report(Code::RowShape, extra, "preview", None);
        }
    }

    /// An `AppPage` replaces the whole page with the app's own screen, so it
    /// must be the page's only node: anything beside it would never draw.
    /// Placing it below the root is refused by its catalog `parent` rule.
    pub(super) fn app_page(&mut self, nodes: &[Node]) {
        let roots: Vec<&Node> = nodes.iter().filter(|node| meaningful(node)).collect();
        if roots.len() < 2 {
            return;
        }
        for node in roots {
            if matches!(&node.kind, Kind::Tag { name, .. } if name == "AppPage") {
                self.report(Code::Placement, node, "AppPage", None);
            }
        }
    }

    /// A `ToolText` font that has no style at the size asked for: monospace
    /// has no large size, and serif no small one.
    pub(super) fn tool_text(&mut self, node: &Node, props: &[Prop], signature: &str) {
        let literal = |key: &str| {
            prop(props, key)
                .and_then(|value| self.known(value))
                .and_then(|value| value.as_str().map(str::to_owned))
        };
        let font = literal("font").unwrap_or_else(|| "body".into());
        let size = literal("size").unwrap_or_else(|| "default".into());
        if matches!(
            (font.as_str(), size.as_str()),
            ("mono", "large") | ("serif", "small")
        ) {
            let at = prop(props, "size").unwrap_or(node);
            self.report(Code::PropType, at, "size", Some(signature));
        }
    }
}

/// Whether `label` is a property name of `schema`, at any depth, written as a
/// parameter: a snake_case or camelCase name, whatever the case of its first
/// letter. A plain word such as "Command" for `command` is a label.
fn names_field(schema: &crate::Schema, label: &str) -> bool {
    let parameter = |key: &str| key.contains('_') || key.chars().skip(1).any(char::is_uppercase);
    schema.properties.iter().any(|(key, inner)| {
        (key.eq_ignore_ascii_case(label) && parameter(key)) || names_field(inner, label)
    }) || schema
        .items
        .as_deref()
        .is_some_and(|items| names_field(items, label))
}

/// Whether `node` reads one field of the call's record, start record or
/// completion, possibly with a `??` fallback: `view.record.exitCode`.
fn reads_record_field(node: &Node) -> bool {
    match &node.kind {
        Kind::Expression(E::Binary(op)) if op == "??" => {
            node.children.first().is_some_and(reads_record_field)
        }
        Kind::Expression(E::Member(_)) => node.children.first().is_some_and(|object| {
            matches!(&object.kind, Kind::Expression(E::Member(written))
                if matches!(written.as_str(), "record" | "start" | "completion"))
                && object.children.first().is_some_and(
                    |root| matches!(&root.kind, Kind::Expression(E::Name(name)) if name == "view"),
                )
        }),
        _ => false,
    }
}

/// Whether `node` reads one field of the call's input, possibly with a `??`
/// fallback: `input.path`.
fn reads_input_field(node: &Node) -> bool {
    match &node.kind {
        Kind::Expression(E::Binary(op)) if op == "??" => {
            node.children.first().is_some_and(reads_input_field)
        }
        Kind::Expression(E::Member(_)) => node.children.first().is_some_and(
            |root| matches!(&root.kind, Kind::Expression(E::Name(name)) if name == "input"),
        ),
        _ => false,
    }
}

/// Whether `schema` types nothing: no type and no properties.
fn untyped(schema: &crate::Schema) -> bool {
    schema.kind.is_none() && schema.properties.is_empty() && schema.items.is_none()
}

/// Whether a fact may show a value of type `ty`: text, a number, a boolean or
/// a list of text, possibly absent.
fn fact_value(ty: &Type) -> bool {
    match ty {
        Type::String | Type::Number | Type::Boolean | Type::Null | Type::Missing => true,
        Type::Enum(inner, _) => fact_value(inner),
        Type::List(item) => {
            matches!(item.as_ref(), Type::String)
                || matches!(item.as_ref(), Type::Enum(inner, _) if matches!(inner.as_ref(), Type::String))
        }
        Type::Union(members) => members.iter().all(fact_value),
        _ => false,
    }
}

/// Whether `node` draws something: not blank text, not a declaration, and not
/// the paragraph of line breaks a line break between two declarations parses
/// as, which the evaluator drops ([`crate::eval::tree::insignificant`]).
fn meaningful(node: &Node) -> bool {
    !matches!(&node.kind, Kind::Text(text) if text.trim_matches([' ', '\t', '\n', '\r']).is_empty())
        && !matches!(node.kind, Kind::Declaration { .. })
        && !crate::eval::tree::insignificant(node)
}

fn catalog_literal(node: &Node) -> bool {
    match &node.kind {
        Kind::Expression(E::Number(_) | E::String(_) | E::Boolean(_) | E::Null)
        | Kind::Handle { .. }
        | Kind::Reference { .. } => true,
        Kind::Expression(E::List | E::Record(_)) => node.children.iter().all(catalog_literal),
        Kind::Expression(E::Unary(op)) if op == "-" => {
            matches!(node.children[0].kind, Kind::Expression(E::Number(_)))
        }
        _ => false,
    }
}

fn split(t: &str) -> Vec<&str> {
    let (mut depth, mut start, mut parts) = (0, 0, vec![]);
    for (i, byte) in t.bytes().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' => depth -= 1,
            b'|' if depth == 0 => {
                parts.push(&t[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&t[start..]);
    parts
}

/// Whether a prop only colours what it is on (`paint` in the catalog), so a
/// value that changes after the row is measured can't change its size.
pub(super) fn paint(schema: &CatalogProp) -> bool {
    schema.rules.get("paint") == Some(&Json::Bool(true))
}

fn matches_type(ty: &Type, t: &str) -> bool {
    if let Type::Enum(base, _) = ty {
        return matches_type(base, t);
    }
    if matches!(ty, Type::Unknown) {
        return true;
    }
    if let Type::Union(types) = ty {
        return types.iter().any(|ty| matches_type(ty, t));
    }
    split(t).into_iter().any(|t| {
        if let Some(inner) = t.strip_prefix("list<").and_then(|t| t.strip_suffix('>')) {
            return matches!(ty, Type::List(item) if matches_type(item, inner));
        }
        if let Some(inner) = t.strip_prefix("node<").and_then(|t| t.strip_suffix('>')) {
            return matches!(ty, Type::Tagged(name) if inner.split('|').any(|n| n == name));
        }
        if t.starts_with("handle<") {
            return matches!(ty, Type::Handle);
        }
        match t {
            "number" => matches!(ty, Type::Number),
            "string" | "markdown" | "address" | "enum" | "tone" | "toneText" | "aspect" | "gap" => {
                matches!(ty, Type::String)
            }
            "boolean" => matches!(ty, Type::Boolean),
            "record" => matches!(ty, Type::Record(_) | Type::OpenRecord(_) | Type::Object),
            "list" => matches!(ty, Type::List(_)),
            "snapshot" => matches!(ty, Type::Snapshot),
            "rows" => matches!(ty, Type::List(item) if matches_type(item, "record")),
            "action" => matches!(ty, Type::Action | Type::Null | Type::Missing),
            "paged" => matches!(ty, Type::Envelope(SiteKind::PagedList, _)),
            "watch" => matches!(ty, Type::Envelope(SiteKind::Watch, _)),
            "node" | "nodes" => {
                matches!(
                    ty,
                    Type::Tagged(_)
                        | Type::String
                        | Type::Number
                        | Type::Boolean
                        | Type::Null
                        | Type::Missing
                ) || matches!(ty, Type::List(item) if t == "nodes" && matches_type(item, "node"))
            }
            _ => false,
        }
    })
}

fn record_members(ty: &Type, members: &[(&str, &str)]) -> bool {
    match ty {
        Type::List(item) | Type::Enum(item, _) => record_members(item, members),
        Type::Union(types) => types.iter().all(|ty| record_members(ty, members)),
        Type::Record(_) | Type::OpenRecord(_) => members.iter().all(|(name, kind)| {
            let field = ty.member(name);
            match *kind {
                "string" | "number" => matches_type(&field, kind),
                k if k.starts_with("list<") => matches_type(&field, "list"),
                _ => field != Type::Missing,
            }
        }),
        _ => true,
    }
}

fn enum_values(catalog: &Catalog, schema: &CatalogProp) -> Option<Vec<Json>> {
    let values: Vec<_> = match schema.t.as_str() {
        "tone" => catalog.vocabulary.tone.clone(),
        "toneText" => catalog.vocabulary.tone_text.clone(),
        "aspect" => catalog.vocabulary.aspect.keys().cloned().collect(),
        "gap" => catalog.vocabulary.gap.keys().cloned().collect(),
        _ => return schema.rules.get("enum").and_then(Json::as_array).cloned(),
    };
    Some(values.into_iter().map(Json::String).collect())
}

fn signature(name: &str, component: &Component) -> String {
    let props = component
        .props
        .iter()
        .map(|(key, schema)| {
            format!(
                "{}{}: {}",
                key,
                if schema.rules.get("req") == Some(&Json::Bool(true)) {
                    ""
                } else {
                    "?"
                },
                schema.t
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("<{name} {props}> {} </{name}>", component.kids.kind)
}

/// A catalog `items` rule: the least and greatest item counts. Every such
/// rule in the embedded catalog is a pair of counts; anything else reads as
/// no rule.
fn item_range(items: &Json) -> Option<(u64, u64)> {
    match items.as_array()?.as_slice() {
        [min, max] => Some((min.as_u64()?, max.as_u64()?)),
        _ => None,
    }
}

/// Scalar range violations are prop-type errors even during evaluation. An
/// evaluated list above its item-count maximum instead exceeds a render size
/// limit, so it reports E_RENDER_LIMIT rather than E_PROP_TYPE.
pub(crate) fn bounds(
    component: &str,
    key: &str,
    schema: &CatalogProp,
    profile: Profile,
    value: &Json,
    phase: DiagnosticPhase,
) -> Option<Code> {
    bound_shape(
        component,
        key,
        schema,
        profile,
        decimal(value),
        value.as_array().map(Vec::len),
        phase,
    )
}

fn bound_shape(
    component: &str,
    key: &str,
    schema: &CatalogProp,
    profile: Profile,
    number: Option<Decimal>,
    count: Option<usize>,
    phase: DiagnosticPhase,
) -> Option<Code> {
    if let Some(number) = number {
        if schema.rules.get("int") == Some(&Json::Bool(true)) && !number.is_integer() {
            return Some(Code::PropType);
        }
        let range = schema
            .rules
            .get("rangeIn")
            .and_then(|v| v.get(profile.name()))
            .or_else(|| schema.rules.get("range"));
        if !schema.rules.contains_key("rangeRule")
            && range
                .and_then(Json::as_array)
                .and_then(|r| match r.as_slice() {
                    // Every catalog range is a pair of numbers; anything
                    // else reads as no range.
                    [min, max] => Some((decimal(min)?, decimal(max)?)),
                    _ => None,
                })
                .is_some_and(|(min, max)| number < min || number > max)
        {
            return Some(Code::PropType);
        }
        if component == "Slider" && key == "step" && number <= Decimal::ZERO {
            return Some(Code::PropType);
        }
    }
    if let (Some(count), Some((min, max))) = (count, schema.rules.get("items").and_then(item_range))
    {
        let count = count as u64;
        if count < min || count > max {
            return Some(if phase == DiagnosticPhase::Evaluate && count > max {
                Code::RenderLimit
            } else {
                Code::PropType
            });
        }
    }
    None
}

pub(crate) fn evaluated_bounds(
    component: &str,
    key: &str,
    profile: Profile,
    value: &crate::Value,
) -> Option<Diagnostic> {
    let catalog = Catalog::tool_templates();
    let schema = catalog.components.get(component)?.props.get(key)?;
    let (number, count) = match value.kind() {
        crate::ValueKind::Number(number) => (Some(*number), None),
        crate::ValueKind::List(items) => (None, Some(items.len())),
        _ => (None, None),
    };
    bound_shape(
        component,
        key,
        schema,
        profile,
        number,
        count,
        DiagnosticPhase::Evaluate,
    )
    .map(|code| Diagnostic::new(code, DiagnosticPhase::Evaluate).with_subject(key))
}
