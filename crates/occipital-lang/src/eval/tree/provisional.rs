//! A streamed reply's tag props, before the reply is stored.
//!
//! While a reply streams, the syntax crate gives each closed tag the literal
//! props the final parse will hold (`Display::Tag::props`). The stored reply
//! checks every prop against the catalog, so a streamed tag shows only props
//! that pass the same check, and only plain data: never an action, an address
//! (a link that could open before the reply is stored), a binding, a handle,
//! a snapshot or a node. A prop that fails is left out, never drawn as an
//! error, since the stored reply decides the component's fate.

use super::*;
use crate::prepare::resolve::Resolved;

/// The catalog prop types a streamed tag may carry: data that only colours,
/// names or sizes what is drawn, and opens nothing.
fn plain(t: &str) -> bool {
    matches!(
        t,
        "string"
            | "number"
            | "boolean"
            | "enum"
            | "tone"
            | "toneText"
            | "gap"
            | "aspect"
            | "string|number"
            | "string|list<string>"
            | "list<number>"
            | "list<string|number>"
            | "list<string|number|boolean>"
    )
}

/// Whether a reply may hold what the catalog entry's `in` names.
fn in_replies(profiles: &[String]) -> bool {
    profiles.iter().any(|profile| profile == "reply")
}

/// Of `props`, a streamed `component`'s literal props in source order, those
/// the reply catalog declares as plain data for replies and whose values pass
/// the stored reply's check (type and bounds), as its tree would carry them.
/// A component replies may not hold carries none.
pub(crate) fn provisional_props(
    component: &str,
    props: &[(String, Value)],
) -> Vec<(DisplayText, TreeValue)> {
    let Some(schema) = Catalog::v1()
        .components
        .get(component)
        .filter(|schema| in_replies(&schema.profiles))
    else {
        return Vec::new();
    };
    // Prop checks read no declarations, so an empty reply stands in for one.
    let Ok(parsed) = crate::prepare::parse(b"", cortexkit_rich_ui_syntax::Mode::Reply) else {
        return Vec::new();
    };
    let program = Resolved {
        parsed,
        declarations: Vec::new(),
        diagnostics: Vec::new(),
        node_types: Default::default(),
    };
    let inputs = super::super::Inputs::new(crate::Profile::Reply);
    let mut evaluator = Evaluator::new(&program, &inputs);
    let mut shown = Vec::with_capacity(props.len());
    for (key, value) in props {
        let Some(prop) = schema.props.get(key.as_str()).filter(|prop| {
            let replies = prop.rules.get("in").and_then(serde_json::Value::as_array);
            key != "children"
                && plain(&prop.t)
                && replies.is_none_or(|profiles| profiles.iter().any(|p| p == "reply"))
        }) else {
            continue;
        };
        if value.is_absent() || evaluator.fits(component, key, prop, value).is_some() {
            continue;
        }
        if let Ok(value) = evaluator.tree_value(value, 1) {
            shown.push((DisplayText::new(key), value));
        }
    }
    shown
}
