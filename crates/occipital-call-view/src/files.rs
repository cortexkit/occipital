//! Files and folders read, and the outline and the symbols of source files.

use serde_json::Value;

use crate::{
    Call, Text,
    fields::{field, output},
    request::{Request, fact, filename, folder, numbered, title_outcome},
    sizes::size,
    view::{Fold, Format, HintStyle, Icon, Part, Row, StoredFile, View},
    words::{count, line_count, number, word},
};

const RANGE: &[(&str, &str)] = &[
    ("path", "Path"),
    ("startLine", "First line"),
    ("endLine", "Last line"),
    ("offset", "Start at"),
    ("limit", "Limit"),
];

pub(crate) fn read(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let path = req.word("path")?;
    if RANGE
        .iter()
        .skip(1)
        .any(|(key, _)| req.input.contains_key(key) && req.uint(key).filter(|n| *n > 0).is_none())
    {
        return None;
    }
    let listing = path.ends_with(['/', '\\']) || matches!(path, "." | "..");
    let text = req.answer();
    let picture = if req.failed() {
        None
    } else {
        read_picture(call, path, text)
    };
    let mark = if picture.is_some() {
        Icon::Image
    } else if listing {
        Icon::Folder
    } else {
        Icon::File
    };
    let mut view = req.view(
        mark,
        filename(path),
        folder(path.trim_end_matches(['/', '\\'])),
    );
    if let Some((file, dimensions, pictured_text)) = picture {
        req.extra(&mut view, RANGE, &["path"]);
        if let Some((w, h)) = dimensions {
            title_outcome(&mut view, format!("{w} × {h}"), false);
        }
        view.parts.push(Part::Picture(file));
        if !pictured_text {
            req.written(&mut view);
        }
        return Some(view);
    }
    if let Some(text) = text {
        if listing && let Some(rows) = directory(&req, text) {
            title_outcome(
                &mut view,
                count(rows.len() as u64, "entry", "entries"),
                false,
            );
            req.extra(&mut view, RANGE, &[]);
            view.parts.push(Part::Rows(rows));
            return Some(view);
        }
        let (source, cut) = read_cut(text);
        if !listing && let Some((first, lines)) = ranged_lines(&req, source) {
            let more = cut.map(str::to_owned).or_else(|| {
                call.output
                    .bytes
                    .filter(|n| *n > text.len() as u64)
                    .map(|_| "Only part of the read was kept.".into())
            });
            title_outcome(&mut view, count(lines.len() as u64, "line", "lines"), false);
            let last = first.saturating_add(lines.len().saturating_sub(1) as u64);
            let mut shown = vec!["path"];
            // Skip an endpoint only when the numbered card already shows it.
            if req.uint("startLine") == Some(first) {
                shown.push("startLine");
            }
            if req.uint("endLine") == Some(last) {
                shown.push("endLine");
            }
            req.extra(&mut view, RANGE, &shown);
            view.parts.push(Part::Lines {
                path: path.into(),
                first,
                lines,
                more,
            });
            return Some(view);
        }
    }
    req.extra(&mut view, RANGE, &[]);
    req.written(&mut view);
    Some(view)
}

fn read_cut(text: &str) -> (&str, Option<&str>) {
    let Some((source, last)) = text.trim_end_matches(['\n', '\r']).rsplit_once('\n') else {
        return (text, None);
    };
    // Only an unnumbered footer in the tool's shape is a cut, not the same
    // words after a line number in the file itself.
    let footer = last.trim();
    let hidden = footer
        .strip_prefix("… ")
        .or_else(|| footer.strip_prefix("... "))
        .and_then(|count| count.strip_suffix(" lines not shown"))
        .and_then(number);
    if hidden.is_some_and(|n| n > 0) {
        (source.trim_end_matches(['\n', '\r']), Some(footer))
    } else {
        (text, None)
    }
}

fn ranged_lines(req: &Request<'_>, text: &str) -> Option<(u64, Vec<Text>)> {
    let entries = text.lines().map(numbered).collect::<Option<Vec<_>>>()?;
    let &(first, _) = entries.first()?;
    if first
        != req
            .uint("startLine")
            .or_else(|| req.uint("offset"))
            .unwrap_or(1)
        || entries
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a.0.checked_add(1) != Some(b.0)))
        || req
            .uint("endLine")
            .is_some_and(|end| entries.last().is_some_and(|last| last.0 > end))
        || req
            .uint("limit")
            .is_some_and(|limit| entries.len() as u64 > limit)
    {
        return None;
    }
    Some((
        first,
        entries
            .into_iter()
            .map(|(_, line)| req.shared(line))
            .collect(),
    ))
}

fn directory(req: &Request<'_>, text: &str) -> Option<Vec<Row>> {
    // The read tool lists one sorted entry per line, appending a slash to a
    // folder. Only apply that layout when the request explicitly names a folder.
    let names: Vec<_> = text.lines().collect();
    if names.is_empty()
        || !names.is_sorted()
        || names.iter().any(|name| {
            name.is_empty()
                || name.trim() != *name
                || name.trim_end_matches('/').contains(['/', '\\', ':'])
                || matches!(*name, "." | ".." | "/")
        })
    {
        return None;
    }
    Some(
        names
            .into_iter()
            .map(|name| row(req.shared(name)))
            .collect(),
    )
}

type ReadPicture = (StoredFile, Option<(u32, u32)>, bool);

fn read_picture(call: &Call<'_>, path: &str, text: Option<&str>) -> Option<ReadPicture> {
    // Exact call reads can hold the picture's reference and dimensions, not
    // its bytes. Going back for the image is outside this view's job.
    let described = text.and_then(image_dimensions);
    let (format, dimensions, bytes) = match call.media {
        [] => (None, Some(described?), None),
        [file] => {
            let mime = file.mime.as_deref()?.strip_prefix("image/")?;
            let dimensions = file
                .width
                .zip(file.height)
                .filter(|(w, h)| *w > 0 && *h > 0);
            (
                Some(mime.to_ascii_uppercase()),
                dimensions.or(described),
                file.bytes,
            )
        }
        _ => return None,
    };
    let name = filename(path).to_owned();
    let (mime, sha256) = match call.media {
        [file] => (file.mime.clone(), file.sha256.clone()),
        _ => (None, None),
    };
    let detail = [
        format,
        dimensions.map(|(w, h)| format!("{w} × {h}")),
        bytes.map(size),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    Some((
        StoredFile {
            name,
            detail: (!detail.is_empty()).then_some(detail),
            mime,
            sha256,
            width: dimensions.map(|(width, _)| width),
            height: dimensions.map(|(_, height)| height),
        },
        dimensions,
        described.is_some(),
    ))
}

fn image_dimensions(text: &str) -> Option<(u32, u32)> {
    // The stored answer of an exact tool read can say "An image of 1x2."
    let (w, h) = text
        .trim_end_matches('\n')
        .strip_prefix("An image of ")?
        .strip_suffix('.')?
        .split_once('x')?;
    let (w, h) = (
        u32::try_from(number(w)?).ok()?,
        u32::try_from(number(h)?).ok()?,
    );
    (w > 0 && h > 0).then_some((w, h))
}

pub(crate) fn outline(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let target = req.input.get("target")?;
    let path = word(target);
    if path.is_none() && !strings(target) {
        return None;
    }
    let mut view = req.view(
        Icon::File,
        path.map_or("Outline files", filename),
        path.and_then(folder),
    );
    if let Some((path, rows)) = path
        .zip(req.answer())
        .and_then(|(path, text)| Some((path, outline_rows(path, text)?)))
    {
        let size = count(rows.len() as u64, "symbol", "symbols");
        title_outcome(&mut view, size.clone(), false);
        req.extra(
            &mut view,
            &[
                ("contextLines", "Lines around symbol"),
                ("includeTests", "Include tests"),
                ("files", "List files"),
            ],
            &["target"],
        );
        view.parts.push(Part::LinesAt {
            path: path.into(),
            label: format!("Outline · {size}"),
            rows,
            more: None,
        });
    } else {
        req.extra(
            &mut view,
            &[
                ("target", "Checked"),
                ("contextLines", "Lines around symbol"),
                ("includeTests", "Include tests"),
                ("files", "List files"),
            ],
            &[],
        );
        req.written(&mut view);
    }
    Some(view)
}

fn outline_rows(path: &str, text: &str) -> Option<Vec<(u64, Text)>> {
    let mut lines = text.lines();
    if lines.next()? != filename(path) {
        return None;
    }
    // A file's outline starts with its basename then indented signatures
    // ending in `start:end`. Nested declarations can move backwards in a file.
    let rows = lines
        .map(|line| {
            let line = line.strip_prefix("  ")?;
            let (signature, range) = line.rsplit_once(' ')?;
            let (start, end) = span(range)?;
            if signature.trim().is_empty() {
                return None;
            }
            // Keep the end of the tool's range as well as the start in the gutter.
            Some((start, format!("{signature}  {start}:{end}").into()))
        })
        .collect::<Option<Vec<_>>>()?;
    (!rows.is_empty()).then_some(rows)
}

fn span(text: &str) -> Option<(u64, u64)> {
    let (first, last) = text.split_once(':')?;
    let (first, last) = (number(first)?, number(last)?);
    (first > 0 && first <= last).then_some((first, last))
}

pub(crate) fn zoom(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let lookups: Vec<_> = req
        .input
        .get("batch")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|lookup| Some((lookup.get("target").and_then(word)?, lookup.get("symbols")?)))
        .flat_map(|(path, symbols)| {
            word(symbols)
                .into_iter()
                .chain(symbols.as_array().into_iter().flatten().filter_map(word))
                .map(move |symbol| (symbol, path))
        })
        .collect();
    let answer = req.answer().and_then(|text| zoom_answer(&req, text));
    let (title, beside) = match lookups.as_slice() {
        [(symbol, path)]
            if answer
                .as_ref()
                .is_none_or(|answer| answer.sections.len() <= 1) =>
        {
            (*symbol, Some((*path).into()))
        }
        _ => ("Read symbols", None),
    };
    let single = beside.is_some();
    let mut view = req.view(Icon::File, title, beside);
    if answer
        .as_ref()
        .is_none_or(|answer| answer.sections.is_empty())
    {
        view.table(
            lookups
                .into_iter()
                .map(|(symbol, path)| {
                    let mut row = field("Symbol", symbol);
                    row.code = Some(path.into());
                    row
                })
                .collect(),
        );
    }
    let options = req.table(
        &[
            ("contextLines", "Lines around symbol"),
            ("callgraph", "Include calls"),
        ],
        &[],
    );
    if !options.is_empty() {
        view.parts.push(Part::Facts(
            options
                .into_iter()
                .map(|row| fact(None, Some(&row.name), row.text))
                .collect(),
        ));
    }
    if let Some(ZoomAnswer { sections, missing }) = answer {
        if let Some(first) = sections.first() {
            let outcome = if single {
                count(first.rows.len() as u64, "line", "lines")
            } else {
                count(sections.len() as u64, "symbol", "symbols")
            };
            title_outcome(&mut view, outcome, false);
            let several_files = sections.iter().any(|section| section.path != first.path);
            for section in sections {
                let mut label = format!(
                    "{} · lines {} to {}",
                    section.role, section.from, section.to
                );
                if several_files {
                    label = format!("{} · {label}", filename(section.path));
                }
                view.parts.push(Part::LinesAt {
                    path: section.path.into(),
                    label,
                    rows: section.rows,
                    more: None,
                });
                if let Some(calls) = section.calls {
                    let lines = line_count(&calls);
                    output(
                        &mut view.parts,
                        "CALLS".into(),
                        calls,
                        Format::Literal,
                        Fold::OUTPUT,
                        vec![lines],
                    );
                }
            }
        }
        view.parts
            .extend(missing.into_iter().map(|text| Part::Hint {
                text: req.shared(text),
                style: HintStyle::Info,
            }));
    } else {
        req.written(&mut view);
    }
    Some(view)
}

struct ZoomAnswer<'a> {
    sections: Vec<ZoomSection<'a>>,
    missing: Vec<&'a str>,
}

struct ZoomSection<'a> {
    path: &'a str,
    role: &'a str,
    from: u64,
    to: u64,
    rows: Vec<(u64, Text)>,
    calls: Option<Text>,
}

fn zoom_answer<'a>(req: &Request<'_>, text: &'a str) -> Option<ZoomAnswer<'a>> {
    let mut blocks = text
        .split("\n\n")
        .map(|block| block.trim_matches('\n'))
        .filter(|block| !block.is_empty())
        .peekable();
    let incomplete = blocks
        .next_if_eq(&"Incomplete zoom results: one or more symbols failed.")
        .is_some();
    let mut sections = Vec::new();
    let mut missing = Vec::new();
    while let Some(block) = blocks.next() {
        if incomplete && block.lines().all(zoom_missing) {
            missing.extend(block.lines());
            continue;
        }
        let mut section = zoom_rows(req, block, blocks.next()?)?;
        // A graph can have separate blocks for outgoing and incoming calls.
        // Neither belongs to the numbered rows or the next symbol.
        while let Some(graph) = blocks.next_if(|block| {
            block.lines().next().is_some_and(|heading| {
                heading == "──── calls_out" || heading.starts_with("──── called_by")
            })
        }) {
            if let Some(calls) = &mut section.calls {
                *calls = format!("{calls}\n\n{graph}").into();
            } else if graph.contains('\n') {
                section.calls = Some(req.shared(graph));
            }
        }
        sections.push(section);
    }
    if missing.is_empty() && (incomplete || sections.is_empty()) {
        return None;
    }
    Some(ZoomAnswer { sections, missing })
}

fn zoom_missing(line: &str) -> bool {
    line.strip_prefix("Symbol \"")
        .and_then(|line| line.split_once("\" not found in "))
        .is_some_and(|(symbol, path)| !symbol.is_empty() && !path.is_empty())
}

fn zoom_rows<'a>(req: &Request<'_>, header: &'a str, source: &str) -> Option<ZoomSection<'a>> {
    let (location, role) = header.strip_suffix(']')?.rsplit_once(" [")?;
    let (path, bounds) = location.rsplit_once(':')?;
    let (from, to) = bounds.split_once('-')?;
    let (from, to) = (number(from)?, number(to)?);
    if path.is_empty() || header.contains('\n') || role.trim().is_empty() || from == 0 || to < from
    {
        return None;
    }
    let rows = source
        .lines()
        .map(|line| numbered(line).map(|(n, text)| (n, req.shared(text))))
        .collect::<Option<Vec<_>>>()?;
    if rows.first()?.0 > from
        || rows.last()?.0 < to
        || rows
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a.0.checked_add(1) != Some(b.0)))
    {
        return None;
    }
    Some(ZoomSection {
        path,
        role,
        from,
        to,
        rows,
        calls: None,
    })
}

fn strings(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|values| !values.is_empty() && values.iter().all(|v| word(v).is_some()))
}

/// A list entry that is nothing but its words.
pub(crate) fn row(label: impl Into<Text>) -> Row {
    Row {
        label: label.into(),
        agent: None,
        detail: None,
        state: None,
    }
}
