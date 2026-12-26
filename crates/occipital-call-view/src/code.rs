//! Code health and structure, imports, checkpoints, and files moved or
//! deleted.

use serde_json::Value;

use crate::{
    Call,
    fields::{field, output},
    request::{Request, fact, filename},
    view::{Fold, Format, Icon, Part, View},
    words::word,
};

pub(crate) fn callgraph(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let path = req.word("path")?;
    let symbol = req.word("symbol")?;
    let op = req.word("op")?;
    let (beside, label) = match op {
        "callers" => ("who calls it", "Callers"),
        "impact" => ("what it affects", "Impact"),
        "call_tree" => ("what it calls", "Calls"),
        "trace_to" => ("how it is reached", "Trace to symbol"),
        "trace_to_symbol" => ("how it reaches another symbol", "Trace between symbols"),
        "trace_data" => ("where a value goes", "Trace a value"),
        _ => return None,
    };
    if op == "trace_to_symbol" {
        req.word("toSymbol")?;
    }
    if op == "trace_data" {
        req.word("expression")?;
    }
    let mut view = req.view(Icon::Search, symbol, Some(beside.into()));
    let mut facts = vec![fact(None, None, label), fact(Some(Icon::File), None, path)];
    facts.extend(
        req.uint("depth")
            .map(|depth| fact(None, Some("Levels"), depth.to_string())),
    );
    view.parts.push(Part::Facts(facts));
    req.extra(
        &mut view,
        &[
            ("symbol", "Symbol"),
            ("toSymbol", "To symbol"),
            ("toPath", "In file"),
            ("expression", "Value"),
            ("includeTests", "Include tests"),
            ("includeUnresolved", "Include unresolved calls"),
        ],
        &["op", "path", "depth"],
    );
    req.written(&mut view);
    Some(view)
}

pub(crate) fn inspect(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let title = if let Some(scope) = req.word("scope") {
        format!("Health of {scope}")
    } else {
        "Check code health".into()
    };
    Some(table_answer(
        &req,
        Icon::Control,
        title,
        &[
            ("scope", "Checked"),
            ("sections", "Checks"),
            ("topK", "Limit"),
            ("offset", "Skip"),
        ],
    ))
}

pub(crate) fn conflicts(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    Some(table_answer(
        &req,
        Icon::Change,
        "Check merge conflicts",
        &[("path", "Folder")],
    ))
}

pub(crate) fn import(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let path = req.word("path")?;
    let op = match req.word("op")? {
        "add" => {
            req.word("module")?;
            "Add an import to"
        }
        "remove" => {
            req.word("module")?;
            "Remove an import from"
        }
        "organize" => "Organize imports in",
        _ => return None,
    };
    Some(table_answer(
        &req,
        Icon::File,
        format!("{op} {}", filename(path)),
        &[
            ("op", "Operation"),
            ("path", "File"),
            ("module", "Module"),
            ("names", "Names"),
            ("removeName", "Name"),
            ("typeOnly", "Type only"),
            ("defaultImport", "Default import"),
            ("importKind", "Import kind"),
            ("namespace", "Namespace"),
            ("alias", "Alias"),
            ("modifiers", "Modifiers"),
            ("validate", "Validation"),
        ],
    ))
}

pub(crate) fn replace(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let pattern = req.word("pattern")?;
    // An empty text takes the matches out.
    let rewrite = req.input.get("rewrite")?.as_str()?;
    let preview = req.input.get("dryRun").and_then(Value::as_bool) == Some(true);
    let title = if preview {
        "Preview a replacement in code"
    } else {
        "Replace a pattern in code"
    };
    let mut view = req.view(Icon::Change, title, None);
    req.extra(
        &mut view,
        &[("lang", "Language"), ("paths", "Paths"), ("globs", "Files")],
        &[],
    );
    for (label, code) in [("Pattern", pattern), ("Replaced by", rewrite)] {
        if code.is_empty() {
            view.table(vec![field(label, "Nothing, the matches are removed")]);
        } else {
            output(
                &mut view.parts,
                label.into(),
                code.into(),
                Format::Literal,
                Fold::OUTPUT,
                Vec::new(),
            );
        }
    }
    req.written(&mut view);
    Some(view)
}

pub(crate) fn safety(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let title = match req.word("op")? {
        "undo" => "Undo an edit",
        "history" => {
            req.word("path")?;
            "Show edit history"
        }
        "checkpoint" => {
            req.word("name")?;
            "Save an edit checkpoint"
        }
        "restore" => {
            req.word("name")?;
            "Restore an edit checkpoint"
        }
        "list" => "List edit checkpoints",
        "purge" => {
            req.word("path")?;
            "Delete edit backups"
        }
        _ => return None,
    };
    Some(table_answer(
        &req,
        Icon::Archive,
        title,
        &[
            ("op", "Operation"),
            ("name", "Checkpoint"),
            ("path", "Path"),
            ("files", "Files"),
        ],
    ))
}

pub(crate) fn delete(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let files = req.input.get("files").and_then(Value::as_array)?;
    let file = word(files.first()?)?;
    if files.iter().any(|path| word(path).is_none()) {
        return None;
    }
    let title = if files.len() == 1 {
        format!("Delete {}", filename(file))
    } else {
        format!("Delete {} paths", files.len())
    };
    Some(table_answer(
        &req,
        Icon::File,
        title,
        &[("files", "Paths"), ("recursive", "Include folder contents")],
    ))
}

pub(crate) fn move_file(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let path = req.word("path")?;
    req.word("destination")?;
    Some(table_answer(
        &req,
        Icon::File,
        format!("Move {}", filename(path)),
        &[("path", "From"), ("destination", "To")],
    ))
}

fn table_answer(
    req: &Request<'_>,
    icon: Icon,
    title: impl Into<String>,
    labels: &[(&str, &str)],
) -> View {
    let mut view = req.view(icon, title, None);
    req.extra(&mut view, labels, &[]);
    req.written(&mut view);
    view
}
