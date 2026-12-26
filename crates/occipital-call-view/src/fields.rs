//! Labelled facts and output cards, as every page writes them.

use serde_json::Value;

use crate::{
    Text,
    view::{Fold, Format, Part, Refusal, TableRow},
};

pub(crate) fn field(name: &str, text: impl Into<String>) -> TableRow {
    TableRow {
        name: name.into(),
        text: text.into(),
        code: None,
    }
}

/// Only fields named by the builder can appear in a request's fact table, in
/// the order `input` gives them.
pub(crate) fn fields<'v>(
    input: impl IntoIterator<Item = (&'v str, &'v Value)>,
    labels: &[(&str, &str)],
    skip: &[&str],
) -> Vec<TableRow> {
    input
        .into_iter()
        .filter(|(key, _)| !skip.contains(key))
        .filter_map(|(key, value)| {
            let (_, label) = labels.iter().find(|(name, _)| *name == key)?;
            Some(field(label, table_value(value)?))
        })
        .collect()
}

pub(crate) fn table_value(value: &Value) -> Option<String> {
    fn scalar(value: &Value) -> Option<String> {
        match value {
            Value::String(text) => Some(text.clone()),
            Value::Bool(flag) => Some(if *flag { "Yes" } else { "No" }.into()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }
    let text = if let Some(items) = value.as_array() {
        items
            .iter()
            .map(scalar)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        scalar(value)?
    };
    (!text.trim().is_empty()).then_some(text)
}

pub(crate) fn table(rows: Vec<TableRow>, refusal: Option<Refusal>) -> Option<Part> {
    table_with_labels(rows, refusal, |name| {
        name.starts_with(char::is_uppercase) && !name.contains('_')
    })
}

pub(crate) fn table_with_labels(
    mut rows: Vec<TableRow>,
    refusal: Option<Refusal>,
    keep_label: impl Fn(&str) -> bool,
) -> Option<Part> {
    rows.retain(|row| keep_label(&row.name) && !row.text.trim().is_empty());
    (!rows.is_empty() || refusal.is_some()).then_some(Part::Table { rows, refusal })
}

/// A caption whose Copy button takes the text of the card below it.
pub(crate) fn output(
    parts: &mut Vec<Part>,
    label: String,
    text: Text,
    format: Format,
    fold: Fold,
    facts: Vec<String>,
) {
    parts.push(Part::Caption {
        label,
        facts,
        copies: Some(text.clone()),
    });
    parts.push(Part::Output { text, fold, format });
}
