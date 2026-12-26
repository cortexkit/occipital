//! Searches in the files of a computer.

use regex::{Regex, RegexBuilder};

use crate::{
    Call,
    commands::display_folder,
    files::row,
    request::{Request, caption, fact, filename, hint, numbered, title_outcome},
    view::{FileMatches, Icon, MatchLine, Part, Row, View},
    words::{count, number},
};

const PARAMETERS: &[(&str, &str)] = &[
    ("pattern", "Pattern"),
    ("query", "Question"),
    ("path", "Folder"),
    ("include", "Files"),
    ("offset", "Skip"),
    ("topK", "Limit"),
    ("includeTests", "Include tests"),
    ("lang", "Language"),
    ("paths", "Paths"),
    ("globs", "Files"),
    ("contextLines", "Lines of context"),
];

#[derive(Clone, Copy)]
enum Search {
    Grep,
    Ranked,
    Ast,
}

pub(crate) fn grep(call: &Call<'_>) -> Option<View> {
    search(call, Search::Grep)
}
pub(crate) fn ranked_search(call: &Call<'_>) -> Option<View> {
    search(call, Search::Ranked)
}
pub(crate) fn ast_search(call: &Call<'_>) -> Option<View> {
    search(call, Search::Ast)
}

fn search(call: &Call<'_>, kind: Search) -> Option<View> {
    let req = Request::of(call)?;
    let pattern = req.word("pattern");
    let query = match kind {
        Search::Ranked => req.word("query"),
        _ => None,
    };
    let searched = query.or(pattern)?;
    if matches!(kind, Search::Ast) {
        req.word("lang")?;
    }
    let path = req.word("path");
    let include = req.word("include");
    for (key, word) in [("path", path), ("include", include)] {
        if req.input.contains_key(key) && word.is_none() {
            return None;
        }
    }
    let mut view = req.view(
        Icon::Search,
        searched,
        path.map(|p| format!("in {}", filename(p))),
    );
    let mut facts = vec![fact(None, None, searched)];
    facts.extend(path.map(|p| fact(Some(Icon::Folder), None, display_folder(p))));
    facts.extend(include.map(|p| fact(Some(Icon::File), None, format!("Only {p}"))));
    let shown = if query.is_some() { "query" } else { "pattern" };
    view.parts
        .push(caption("Searched for", Vec::new(), Some(searched.into())));
    view.parts.push(Part::Facts(facts));
    req.extra(&mut view, PARAMETERS, &[shown, "path", "include"]);
    let found = req.answer().and_then(|text| match kind {
        Search::Grep => grep_shape(&req, text).or_else(|| grep_page(&req, text)),
        Search::Ranked => ranked_shape(&req, text),
        Search::Ast => None,
    });
    if let Some(found) = found {
        let regex = pattern.and_then(compiled).filter(|re| !re.is_match(""));
        let mut files = found.files;
        if let Some(regex) = regex {
            for line in files.iter_mut().flat_map(|file| &mut file.lines) {
                line.spans = regex
                    .find_iter(&line.text)
                    .filter(|m| !m.is_empty())
                    .map(|m| m.range())
                    .collect();
            }
        }
        title_outcome(
            &mut view,
            format!("{} in {}", found.matches, file_count(found.total_files)),
            false,
        );
        let summary = format!(
            "{} {} {} {}",
            found.matches,
            if found.matches == 1 {
                "match"
            } else {
                "matches"
            },
            if found.total_files == 1 {
                "in"
            } else {
                "across"
            },
            file_count(found.total_files)
        );
        view.parts.push(caption("Found", vec![summary], None));
        view.parts.push(Part::Matches(files));
        view.parts.extend(found.notes.into_iter().map(hint));
    } else {
        req.written(&mut view);
    }
    Some(view)
}

/// The most memory a call's pattern may take, once compiled and while it is
/// matched. It was written by a model for another computer, and a few
/// characters can ask for gigabytes.
const PATTERN_LIMIT: usize = 1 << 20;

/// A call's own pattern. One that doesn't compile leaves the lines unmarked.
fn compiled(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern)
        .size_limit(PATTERN_LIMIT)
        .dfa_size_limit(PATTERN_LIMIT)
        .build()
        .ok()
}

struct Found {
    files: Vec<FileMatches>,
    matches: u64,
    total_files: u64,
    notes: Vec<String>,
}

fn grep_shape(req: &Request<'_>, text: &str) -> Option<Found> {
    // The compact form ends in a blank line and `Found 2 matches across 2
    // files`. A fallback index can explain the read in brackets at the end.
    let (body, summary) = text.trim_end_matches('\n').rsplit_once("\n\n")?;
    let (summary, index) = summary
        .split_once(" [index: fallback; searched all ")
        .map_or((summary, None), |(summary, tail)| (summary, Some(tail)));
    if let Some(index) = index {
        number(index.strip_suffix(" files directly]")?)?;
    }
    let rest = summary.strip_prefix("Found ")?;
    let (matches, files) = rest
        .split_once(" match in ")
        .or_else(|| rest.split_once(" matches in "))
        .or_else(|| rest.split_once(" matches across "))?;
    let matches = number(matches)?;
    let total_files = files_count(files)?;
    let files = groups(req, body)?;
    if total_files != files.len() as u64 || matches != shown_lines(&files) {
        return None;
    }
    Some(Found {
        files,
        matches,
        total_files,
        notes: Vec::new(),
    })
}

fn ranked_shape(req: &Request<'_>, text: &str) -> Option<Found> {
    // The ranked regular-expression form reports all counts even if its
    // page is shorter, and names the interpretation and index states.
    let (body, summary) = text.match_indices("\n\n").find_map(|(index, _)| {
        let (body, tail) = (text.get(..index)?, text.get(index + 2..)?);
        ranked_counts(tail.lines().next()?).map(|_| (body, tail))
    })?;
    let mut tail = summary.lines();
    let (total_files, matches) = ranked_counts(tail.next()?)?;
    if tail.next()? != "[interpreted_as: regex]"
        || tail.next()? != "trigram: ready"
        || tail.next()? != "semantic: ready"
    {
        return None;
    }
    let files = groups(req, body)?;
    let shown = files.len() as u64;
    match (tail.next(), tail.next(), tail.next()) {
        (None, None, None) if shown == total_files => {}
        (Some(""), Some(page), None) if page_report(page) == Some((shown, total_files)) => {}
        _ => return None,
    }
    if matches < shown_lines(&files) || shown > total_files {
        return None;
    }
    Some(Found {
        files,
        matches,
        total_files,
        notes: (shown < total_files)
            .then(|| format!("Shows {shown} of {}.", file_count(total_files)))
            .into_iter()
            .collect(),
    })
}

fn grep_page(req: &Request<'_>, text: &str) -> Option<Found> {
    // Grep describes the paged form as a per-file count and a first page.
    // Both framing counts must agree with its footer before lifting any rows.
    let (prefix, body) = text.split_once("\n\n")?;
    let (header, counts) = prefix.split_once("\nLines per file:\n")?;
    let (matches, header) = header.split_once(" lines in ")?;
    let (files, shown) = header.split_once(" match; the first page shows ")?;
    let (matches, total_files, shown) = (
        number(matches)?,
        files_count(files)?,
        number(shown.strip_suffix('.')?)?,
    );
    let (footer, cap) = body.trim_end_matches('\n').rsplit_once("\n\n")?;
    let cap = cap
        .strip_prefix("shown ")?
        .strip_suffix(" rows (cap) · narrow: offset, path, include")?;
    let (shown_cap, all_cap) = cap.split_once(" of ")?;
    if number(shown_cap)? != shown || number(all_cap)? != matches || shown >= matches || shown == 0
    {
        return None;
    }
    let (footer, more) = footer.rsplit_once("\n\n")?;
    let offset = number(
        more.strip_prefix("(More lines; continue with offset=")?
            .strip_suffix(".)")?,
    )?;
    if offset != shown {
        return None;
    }
    let (groups_text, summary) = footer.rsplit_once("\n\n")?;
    let summary_expected = format!(
        "Found {matches} matches {} {}",
        if total_files == 1 { "in" } else { "across" },
        file_count(total_files)
    );
    if summary != summary_expected {
        return None;
    }
    let files = groups(req, groups_text)?;
    let mut listed = Vec::new();
    for line in counts.lines() {
        let (path, n) = line.rsplit_once(' ')?;
        if path.is_empty() || listed.iter().any(|(name, _)| *name == path) {
            return None;
        }
        listed.push((path, number(n)?));
    }
    let listed_lines = listed
        .iter()
        .try_fold(0u64, |sum, (_, n)| sum.checked_add(*n))?;
    if shown_lines(&files) != shown
        || listed.len() as u64 != total_files
        || listed_lines != matches
        || files.iter().any(|file| {
            !listed
                .iter()
                .any(|(path, n)| *path == file.path && *n >= file.lines.len() as u64)
        })
    {
        return None;
    }
    Some(Found {
        files,
        matches,
        total_files,
        notes: vec![
            format!("Shows the first {shown} of {matches} lines."),
            format!("Lines per file:\n{counts}"),
        ],
    })
}

fn ranked_counts(text: &str) -> Option<(u64, u64)> {
    let (files, matches) = text
        .strip_suffix(" matching lines); one result per file, definitions first.")?
        .split_once(" files match (")?;
    Some((number(files)?, number(matches)?))
}

fn page_report(text: &str) -> Option<(u64, u64)> {
    let (shown, rest) = text.strip_prefix("shown ")?.split_once(" of ")?;
    let total = rest.strip_suffix(" results (cap) · narrow: offset, topK, path, includeTests")?;
    Some((number(shown)?, number(total)?))
}

fn groups(req: &Request<'_>, text: &str) -> Option<Vec<FileMatches>> {
    text.split("\n\n")
        .map(|group| {
            let mut lines = group.lines();
            let path = lines.next()?;
            if path.is_empty() || path.trim() != path || numbered(path).is_some() {
                return None;
            }
            let lines = lines
                .map(|line| {
                    let (number, text) = numbered(line)?;
                    Some(MatchLine {
                        number,
                        text: req.shared(text),
                        spans: Vec::new(),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            (!lines.is_empty()).then(|| FileMatches {
                path: path.into(),
                lines,
            })
        })
        .collect()
}

fn shown_lines(files: &[FileMatches]) -> u64 {
    files.iter().map(|file| file.lines.len() as u64).sum()
}

fn files_count(text: &str) -> Option<u64> {
    let (n, unit) = text.split_once(' ')?;
    let n = number(n)?;
    (unit == if n == 1 { "file" } else { "files" }).then_some(n)
}

fn file_count(n: u64) -> String {
    count(n, "file", "files")
}

pub(crate) fn glob(call: &Call<'_>) -> Option<View> {
    let req = Request::of(call)?;
    let pattern = req.word("pattern")?;
    let path = req.word("path");
    let mut view = req.view(Icon::Search, pattern, path.map(filename).map(str::to_owned));
    let mut facts = Vec::new();
    facts.extend(path.map(|p| fact(Some(Icon::Folder), None, display_folder(p))));
    facts.push(fact(Some(Icon::File), None, pattern));
    view.parts.push(Part::Facts(facts));
    req.extra(&mut view, PARAMETERS, &["path", "pattern"]);
    if let Some(paths) = req
        .answer()
        .and_then(|text| glob_paths(&req, text, pattern))
    {
        let size = file_count(paths.len() as u64);
        title_outcome(&mut view, size.clone(), false);
        view.parts.push(caption("Found", vec![size], None));
        view.parts.push(Part::Rows(paths));
    } else {
        req.written(&mut view);
    }
    Some(view)
}

fn glob_paths(req: &Request<'_>, text: &str, pattern: &str) -> Option<Vec<Row>> {
    // Glob's heading is `3 files matching PATTERN`, then a blank line and
    // one path per line. Counts must agree or the text remains untouched.
    let (heading, body) = text.split_once("\n\n")?;
    let (total, asked) = heading.split_once(" matching ")?;
    if asked != pattern {
        return None;
    }
    let total = files_count(total)?;
    let rows = body
        .lines()
        .map(|path| (!path.is_empty() && path.trim() == path).then(|| row(req.shared(path))))
        .collect::<Option<Vec<_>>>()?;
    (total == rows.len() as u64 && total > 0).then_some(rows)
}
