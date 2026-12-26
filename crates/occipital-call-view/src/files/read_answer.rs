//! What the read tool answered, taken apart: the file's lines with their
//! numbers, and what was said below them about the lines that are missing.
//!
//! The tool puts a number before every line of the file. So a line without
//! one is never the file's own: it was put there by the tool, or by whoever
//! kept the answer. Only the shapes known from their answers are taken for
//! that. An answer with any other line in it isn't taken apart, and the page
//! shows it as it came.

use crate::{request::numbered, words::number};

/// The tool says this of every long file, also when it returned the whole of
/// it, so nothing is known to be missing.
const LONG_FILE: &str = "This is a long file. The tool may have shown only part of it.";
const END_LEFT_OUT: &str = "This file was too long to keep whole, so its end was left out.";
const PART_KEPT: &str = "Only part of the read was kept.";

pub(super) struct ReadAnswer<'a> {
    /// The file's lines. Their numbers go up by one, except where the middle
    /// of the answer was left out.
    pub rows: Vec<(u64, &'a str)>,
    /// What stands below the lines.
    pub note: Option<String>,
    /// Whether some of the file's lines are certainly missing.
    pub lacks_lines: bool,
}

/// `shortened` says that the answer was longer than the text that was kept.
pub(super) fn read(text: &str, shortened: bool) -> Option<ReadAnswer<'_>> {
    let mut lines: Vec<&str> = text.lines().collect();
    let mut note = None;
    let runner_cut = last(&mut lines).is_some_and(is_runner_note);
    if runner_cut {
        lines.pop();
        note = Some(END_LEFT_OUT.to_owned());
    }
    if (runner_cut || shortened) && last(&mut lines).is_some_and(is_cut_through) {
        lines.pop();
    }
    let mut lacks_lines = runner_cut || shortened;
    if let Some(footer) = last(&mut lines).and_then(Footer::of) {
        lines.pop();
        if matches!(footer, Footer::Showed { .. })
            && last(&mut lines).is_some_and(|line| Footer::of(line) == Some(Footer::TooLong))
        {
            lines.pop();
        }
        lacks_lines |= footer.lacks_lines();
        note = note.or_else(|| footer.note());
    }
    if shortened {
        note = note.or_else(|| Some(PART_KEPT.into()));
    }
    last(&mut lines);
    let rows = rows(&lines)?;
    lacks_lines |= rows
        .windows(2)
        .any(|pair| matches!(pair, [a, b] if a.0.checked_add(1) != Some(b.0)));
    Some(ReadAnswer {
        rows,
        note,
        lacks_lines,
    })
}

/// The last line that isn't empty; the empty ones after it are taken away.
fn last<'a>(lines: &mut Vec<&'a str>) -> Option<&'a str> {
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.last().copied()
}

/// The numbered lines. One line without a number may stand between two of
/// them, with empty lines around it, where the numbers jump ahead: it says
/// that the middle of the answer was left out.
fn rows<'a>(lines: &[&'a str]) -> Option<Vec<(u64, &'a str)>> {
    let mut rows: Vec<(u64, &str)> = Vec::with_capacity(lines.len());
    let (mut empty, mut said) = (false, false);
    for line in lines {
        if let Some((number, text)) = numbered(line) {
            let next = match rows.last() {
                Some((before, _)) => before.checked_add(1)?,
                None => number,
            };
            let goes_on = if said {
                !rows.is_empty() && number > next
            } else {
                !empty && number == next
            };
            if !goes_on {
                return None;
            }
            rows.push((number, text));
            (empty, said) = (false, false);
        } else if line.trim().is_empty() {
            empty = true;
        } else if said || !gap_note(line.trim()) {
            return None;
        } else {
            said = true;
        }
    }
    (!rows.is_empty() && !said).then_some(rows)
}

// A jump alone is not permission to hide an unfamiliar remark.
fn gap_note(line: &str) -> bool {
    matches!(Footer::of(line), Some(Footer::NotShown(_)))
        || line == "<the middle was left out>"
        || line
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(" lines were left out]"))
            .and_then(number)
            .is_some_and(|n| n > 0)
}

/// What the tool puts below the lines of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer<'a> {
    /// "… 8 lines not shown", which reads well as it is.
    NotShown(&'a str),
    /// "(File is large; …)", with advice to an agent on how to read the rest.
    Long,
    /// "(Showing lines 1-40 of 90. …)", the last line of an answer that ran
    /// into the tool's own limit.
    Showed { first: u64, last: u64, total: u64 },
    /// "... (output truncated at 50KB, …)", which stands above `Showed`.
    TooLong,
}

const NOT_SHOWN: &str = " lines not shown";
const LONG: &str = "(File is large";
const SHOWED: &str = "(Showing lines ";
const TOO_LONG: &str = "... (output truncated at ";

impl<'a> Footer<'a> {
    fn of(line: &'a str) -> Option<Self> {
        let line = line.trim();
        let left_out = ["… ", "... "]
            .iter()
            .find_map(|dots| line.strip_prefix(dots))
            .and_then(|count| number(count.strip_suffix(NOT_SHOWN)?));
        if left_out.is_some_and(|count| count > 0) {
            return Some(Self::NotShown(line));
        }
        if !line.ends_with(')') {
            return None;
        }
        if line.starts_with(LONG) {
            return Some(Self::Long);
        }
        if line.starts_with(TOO_LONG) {
            return Some(Self::TooLong);
        }
        let (lines, _) = line.strip_prefix(SHOWED)?.split_once('.')?;
        let (range, total) = lines.split_once(" of ")?;
        let (first, last) = range.split_once('-')?;
        Some(Self::Showed {
            first: number(first)?,
            last: number(last)?,
            total: number(total)?,
        })
    }

    fn lacks_lines(self) -> bool {
        match self {
            Self::NotShown(_) | Self::TooLong => true,
            Self::Long => false,
            Self::Showed { first, last, total } => first > 1 || last < total,
        }
    }

    fn note(self) -> Option<String> {
        match self {
            Self::NotShown(words) => Some(words.into()),
            Self::Long => Some(LONG_FILE.into()),
            Self::Showed { first, last, total } => self
                .lacks_lines()
                .then(|| format!("The tool showed lines {first} to {last} of {total}.")),
            Self::TooLong => Some(END_LEFT_OUT.into()),
        }
    }
}

/// The line that the program that runs the agent puts at the end of an answer
/// it cut off. How much it left out isn't read from it, because its words
/// aren't promised to stay as they are.
fn is_runner_note(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("[The runner cut this result: ") && line.ends_with(']')
}

/// Whether the end of an answer went through `line`, so that only a piece of
/// a number or of a footer is left of it. A line of the file that was cut
/// after its number is still that line.
fn is_cut_through(line: &str) -> bool {
    if numbered(line).is_some() || Footer::of(line).is_some() {
        return false;
    }
    let line = line.trim();
    number(line.strip_suffix(':').unwrap_or(line)).is_some()
        || [LONG, SHOWED, TOO_LONG]
            .iter()
            .any(|start| start.starts_with(line) || line.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNER: &str = "[The runner cut this result: 12 more lines (800 bytes) were left out.]";

    fn shown(text: &str) -> (Vec<u64>, Option<String>, bool) {
        let answer = read(text, false).unwrap_or_else(|| panic!("not taken apart: {text:?}"));
        let numbers = answer.rows.iter().map(|(number, _)| *number).collect();
        (numbers, answer.note, answer.lacks_lines)
    }

    #[test]
    fn each_known_footer_becomes_a_note_below_the_lines() {
        for (footer, note, lacks_lines) in [
            (
                "\n(File is large; use startLine/endLine or offset/limit to read a section.)",
                "This is a long file. The tool may have shown only part of it.",
                false,
            ),
            (
                "... (output truncated at 50KB, use startLine/endLine to read sections)\n\n\
                 (Showing lines 1-2 of 90. Use startLine/endLine or offset/limit to read other sections.)",
                "The tool showed lines 1 to 2 of 90.",
                true,
            ),
            (
                "(Showing lines 1-2 of 90. Use startLine/endLine or offset/limit to read other sections.)",
                "The tool showed lines 1 to 2 of 90.",
                true,
            ),
            ("\n… 8 lines not shown\n", "… 8 lines not shown", true),
            ("... 8 lines not shown", "... 8 lines not shown", true),
            (
                RUNNER,
                "This file was too long to keep whole, so its end was left out.",
                true,
            ),
        ] {
            assert_eq!(
                shown(&format!("1: # Tides\n2: \n{footer}")),
                (vec![1, 2], Some(note.into()), lacks_lines),
                "{footer}"
            );
        }
    }

    #[test]
    fn a_whole_file_has_no_note() {
        assert_eq!(shown("1: # Tides\n2: \n"), (vec![1, 2], None, false));
        assert_eq!(
            shown("1: # Tides\n2: \n(Showing lines 1-2 of 2. Read on with offset.)"),
            (vec![1, 2], None, false)
        );
    }

    #[test]
    fn a_footers_words_after_a_line_number_belong_to_the_file() {
        for words in [
            "(File is large; use startLine/endLine or offset/limit to read a section.)",
            "(Showing lines 1-2 of 90. Use startLine/endLine.)",
            "… 8 lines not shown",
            RUNNER,
        ] {
            let text = format!("1: # Tides\n2: {words}");
            let answer = read(&text, false).unwrap();
            assert_eq!(answer.rows, [(1, "# Tides"), (2, words)]);
            assert!(answer.note.is_none() && !answer.lacks_lines, "{words}");
        }
    }

    #[test]
    fn the_runner_can_cut_through_the_tools_own_footer_or_a_line_number() {
        for piece in [
            "",
            "... (output trunc",
            "... (output truncated at 50KB, use startLine/endLine to read sections)\n\n(Show",
            "... (output truncated at 50KB, use startLine/endLine to read sections)",
            "\n(File is large; use start",
            "  3",
            "  3:",
        ] {
            let (numbers, note, lacks_lines) =
                shown(&format!("  1: # Tides\n  2: \n{piece}\n{RUNNER}"));
            assert_eq!(numbers, [1, 2], "{piece:?}");
            assert_eq!(note.as_deref(), Some(END_LEFT_OUT), "{piece:?}");
            assert!(lacks_lines, "{piece:?}");
        }
        let (numbers, ..) = shown(&format!("  1: # Tides\n  2: \n  3: \n{RUNNER}"));
        assert_eq!(
            numbers,
            [1, 2, 3],
            "an empty line of the file is a whole line"
        );
        let cut = read("  1: # Tides\n  2: \n  3", true).unwrap();
        assert_eq!(cut.rows.len(), 2);
        assert_eq!(cut.note.as_deref(), Some(PART_KEPT));
        assert!(cut.lacks_lines);
        assert!(
            read("  1: # Tides\n  2: \n  3", false).is_none(),
            "a piece of a line was dropped from an answer that nobody cut"
        );
    }

    #[test]
    fn a_middle_left_out_keeps_the_lines_on_both_sides() {
        for said in [
            "… 86 lines not shown",
            "\n[86 lines were left out]\n",
            "<the middle was left out>\n",
        ] {
            assert_eq!(
                shown(&format!(
                    "1: # Tides\n2: \n{said}\n89: High water\n90: Low water\n\n(File is large; read a section.)"
                )),
                (vec![1, 2, 89, 90], Some(LONG_FILE.into()), true),
                "{said}"
            );
        }
    }

    #[test]
    fn an_unknown_line_is_never_dropped() {
        for text in [
            "",
            "Nothing here has a number.",
            "# Tides\n1: High water",
            "1: # Tides\nThe rest was removed for this export.",
            // Without a jump in the numbers nothing was left out there.
            "1: # Tides\n… 3 lines not shown\n2: High water",
            "1: # Tides\n\n2: High water",
            "1: # Tides\n9: High water",
            "1: # Tides\nunknown remark\n9: High water",
            "1: # Tides\none remark\nanother remark\n9: High water",
            "9: # Tides\n… 3 lines not shown\n1: High water",
        ] {
            assert!(read(text, false).is_none(), "{text:?}");
        }
    }
}
