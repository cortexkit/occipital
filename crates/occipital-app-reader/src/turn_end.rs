//! The line that only ends a turn.
//!
//! An agent that talks to the person through `say` has already said
//! everything by the time its turn ends, yet a turn still has to end with
//! some text. Its plan tells it to end such a turn with one fixed word, and
//! carries that word as display data (runner contract §9.27,
//! `turn_end_word`). Chat Views leaves that **closing line** out of what the
//! apps draw, by this one rule, so neither app matches words of its own.
//!
//! A closing line is the last line of a reply's last drawn part, when that
//! part is text and no call follows it in the message. Trimmed, it is the
//! word, compared without letter case, optionally after a message number
//! (`§12§`, the tag a model puts before its reply) and optionally followed
//! by one period. A line that holds the word among other words ("I sent
//! it.") is ordinary text, and so is a `say` message, whatever it says.
//!
//! A stored reply is served without its closing line (see [`remove`]); the
//! runner's stored text and the model's history keep it. While a reply
//! streams, a trailing line that could still become one is held back
//! (`crate::display`), so it never shows live either.

use serde_json::{json, Value};

/// The mark on a reply part whose closing line Chat Views left out. Its text
/// is what came before that line, and empty when the part was only the line,
/// so an app tells a reply that only ended its turn from one that came back
/// empty.
pub const CLOSING_REMOVED: &str = "closingRemoved";

/// The longest a closing line can be once trimmed: the plan's word (at most
/// 32 bytes, §9.27), a message number and a period. A longer last line is
/// never one, so a row that ends with one needs no plan read.
const LONGEST_LINE: usize = 64;

/// How one line, with no line break in it, stands against the closing line
/// for a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// It can't become a closing line, whatever follows.
    No,
    /// It's the start of one, such as `se` or `§12§ `.
    Prefix,
    /// It's a whole closing line. More spaces could still follow it.
    Full,
}

/// How `line` stands against the closing line for `word`. Spaces before and
/// after it, and between a message number and the word, don't count.
pub fn form(line: &str, word: &str) -> Form {
    let mut rest = line.trim_start();
    if let Some(after_mark) = rest.strip_prefix('§') {
        let number = after_mark.trim_start_matches(|c: char| c.is_ascii_digit());
        if number.is_empty() {
            return Form::Prefix;
        }
        let Some(after_number) = number
            .strip_prefix('§')
            .filter(|_| number.len() < after_mark.len())
        else {
            return Form::No;
        };
        rest = after_number.trim_start();
    }
    let rest = rest.to_lowercase();
    let mut written = rest.chars();
    for expected in word.to_lowercase().chars() {
        match written.next() {
            None => return Form::Prefix,
            Some(char) if char == expected => {}
            Some(_) => return Form::No,
        }
    }
    let after = written.as_str();
    let after = after.strip_prefix('.').unwrap_or(after);
    if after.trim().is_empty() {
        Form::Full
    } else {
        Form::No
    }
}

/// Where `text` is cut to leave out its closing line for `word`, with the
/// blank text before and after that line: the byte length of what stays.
/// `None` when its last non-blank line isn't a closing line.
pub fn cut(text: &str, word: &str) -> Option<usize> {
    let content = text.trim_end();
    let line = content.rfind('\n').map_or(0, |at| at + 1);
    (form(&content[line..], word) == Form::Full).then(|| content[..line].trim_end().len())
}

/// The index and text of the part `display` may close its turn with: an
/// assistant row's last part, passing over reasoning and blank text, when
/// it is text. A call or a `say` message after it means the turn went on.
fn closing_part(display: &Value) -> Option<(usize, &str)> {
    if display["role"] != "assistant" {
        return None;
    }
    let parts = display["parts"].as_array()?;
    let (index, part) = parts.iter().enumerate().rev().find(|(_, part)| {
        part["type"] != "reasoning"
            && !(part["type"] == "text" && part["text"].as_str().is_some_and(blank))
    })?;
    if part["type"] != "text" {
        return None;
    }
    Some((index, part["text"].as_str()?))
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// Whether `display` could have a closing line: only then is the plan's word
/// needed.
pub fn could_close(display: &Value) -> bool {
    closing_part(display).is_some_and(|(_, text)| {
        let content = text.trim_end();
        let line = content.rfind('\n').map_or(0, |at| at + 1);
        content[line..].trim_start().len() <= LONGEST_LINE
    })
}

/// Leave the closing line for `word` out of `display`, marking the part it
/// was cut from with [`CLOSING_REMOVED`]. The row's `text`, which joins its
/// text parts, ends with that part's, so it's cut the same way.
pub fn remove(display: &mut Value, word: &str) {
    let Some((index, whole, kept)) = closing_part(display).and_then(|(index, text)| {
        cut(text, word).map(|at| (index, text.trim_end().to_owned(), text[..at].to_owned()))
    }) else {
        return;
    };
    let part = &mut display["parts"][index];
    part["text"] = json!(kept);
    part[CLOSING_REMOVED] = json!(true);
    let row_text = display["text"]
        .as_str()
        .and_then(|text| text.trim_end().strip_suffix(whole.as_str()))
        .map(|before| format!("{before}{kept}"));
    if let Some(row_text) = row_text {
        display["text"] = json!(row_text);
    }
}

#[cfg(test)]
mod tests;
