//! Whose words a row holds, as Chat Views serves the row.
//!
//! Chat Views' chat list names each entry by its speaker, and its Simple view shows only
//! what [`speaker`] names as the person's, a hand-off, the agent's or an ask
//! answer.

use serde_json::Value;

/// Whose words a row holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    /// The person's own message: role `user`, none of the marks that make it
    /// someone else's words, and still some text, a file or an unreadable
    /// part once host-written parts are left out.
    Person,
    /// What a voice call hands the agent: a row Chat Views marked `handOff`
    /// that still holds some text.
    HandOff,
    /// The person's answer to an ask: a wake row whose wake record holds it.
    AskAnswer,
    /// The agent's row: role `assistant`.
    Agent,
    /// Anything else: another agent's words, a module's notice, a wake that
    /// isn't an answer, or a row with nothing of the person's left in it.
    Other,
}

/// Marks Chat Views puts on a `user` row that holds someone else's words.
const OTHERS: [&str; 3] = ["speaksFor", "sentBy", "origin"];

/// Whose words `row` holds. `answers_ask` says the row is a wake whose record
/// holds the person's answer to an ask, which only the wake record says.
pub fn speaker(row: &Value, answers_ask: bool) -> Speaker {
    if row.get("notice").is_some() {
        return if answers_ask {
            Speaker::AskAnswer
        } else {
            Speaker::Other
        };
    }
    match row["role"].as_str() {
        Some("user") if row["handOff"] == true => {
            if parts(row).iter().any(hand_off_text) {
                Speaker::HandOff
            } else {
                Speaker::Other
            }
        }
        Some("user") => {
            if OTHERS.iter().any(|mark| row.get(*mark).is_some()) {
                return Speaker::Other;
            }
            if parts(row).iter().any(persons_own) {
                Speaker::Person
            } else {
                Speaker::Other
            }
        }
        Some("assistant") => Speaker::Agent,
        _ => Speaker::Other,
    }
}

fn parts(row: &Value) -> &[Value] {
    row["parts"].as_array().map_or(&[], Vec::as_slice)
}

/// A text part of a hand-off: words the voice-call module wrote, whatever
/// spans they hold, but never a part the host wrote.
pub fn hand_off_text(part: &Value) -> bool {
    matches!(part["type"].as_str(), Some("text" | "injected"))
        && part["host"] != true
        && part["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
}

/// A part of a person's row that is theirs: text that is still there once
/// tagged spans a host put in are taken out, a file, or an unreadable part,
/// which the apps draw as a small "couldn't be read" marker. A text block
/// that starts with such a span is served `injected` whole, so the person's
/// words after it count too; a part the host wrote (`host`) never does.
pub fn persons_own(part: &Value) -> bool {
    let words = || {
        part["text"]
            .as_str()
            .is_some_and(|text| outside_spans(text, |words| !words.trim().is_empty()))
    };
    match part["type"].as_str() {
        Some("text") => words(),
        Some("injected") => part["host"] != true && words(),
        Some("file" | "unreadable") => true,
        _ => false,
    }
}

/// Whether an `ask` call with this input files an ask: its input names no
/// action, or names `create`. Any other action reads or changes asks already
/// filed.
pub fn files_ask(input: &Value) -> bool {
    match input.get("action") {
        None | Some(Value::Null) => true,
        Some(action) => action == "create",
    }
}

/// A part of an agent's row that the person reads as said to them: a `say`
/// message, or an `ask` call that files an ask.
pub fn said_to_person(part: &Value) -> bool {
    match part["type"].as_str() {
        Some("message") => true,
        Some("tool") => part["tool"] == "ask" && files_ask(&part["input"]),
        _ => false,
    }
}

/// `text` with each balanced `<name …>…</name>` span taken out, as the apps
/// strip blocks a host put into the person's text (a `<system-reminder>`, for
/// one). A `<` that opens no such span stays.
pub fn without_tagged_spans(text: &str) -> String {
    let mut kept = String::new();
    outside_spans(text, |words| {
        kept.push_str(words);
        false
    });
    kept
}

/// Goes through what `text` holds outside such spans, until `ends` says so.
/// Answers whether it did.
fn outside_spans<'a>(text: &'a str, mut ends: impl FnMut(&'a str) -> bool) -> bool {
    // The names that no tag closes from here on. Pasted HTML can have thousands
    // of `<br>`, and each would be looked for to the end.
    let mut unclosed: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let (words, next) = match tagged_span(&rest[open..], &mut unclosed) {
            Some(length) => (&rest[..open], open + length),
            None => (&rest[..=open], open + 1),
        };
        if ends(words) {
            return true;
        }
        rest = &rest[next..];
    }
    ends(rest)
}

/// The length of the `<name …>…</name>` span `text` starts with, if it starts
/// with one: a name of letters, digits, `-` and `_` that starts with a
/// letter, then `>` or a space, and the first matching closing tag. A name that
/// has none goes to `unclosed`.
fn tagged_span<'a>(text: &'a str, unclosed: &mut Vec<&'a str>) -> Option<usize> {
    let after = text.strip_prefix('<')?;
    let name_length = after
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        .count();
    let name = &after[..name_length];
    if !name.bytes().next()?.is_ascii_alphabetic() {
        return None;
    }
    let tag = &after[name_length..];
    if !(tag.starts_with('>') || tag.starts_with(char::is_whitespace)) {
        return None;
    }
    if unclosed.contains(&name) {
        return None;
    }
    let close = format!("</{name}>");
    let body = 1 + name_length + tag.find('>').map_or(tag.len(), |at| at + 1);
    let Some(end) = text[body..].find(&close) else {
        unclosed.push(name);
        return None;
    };
    Some(body + end + close.len())
}

/// Whether the agent's row `row` speaks to the person in its plain text, so
/// every text part it holds is shown at every level, by how the row was
/// written: its recorded reply method (`replyMethod`) is `text`. A row that
/// records none (older history) speaks in text only when it ends a turn that
/// sent no `say` message (`ends_silent_turn`), the one row whose way of
/// answering is known. The chat's method today never decides an old row.
pub fn speaks_by_method(row: &Value, ends_silent_turn: bool) -> bool {
    match row.get("replyMethod").and_then(Value::as_str) {
        Some(method) => method == "text",
        None => ends_silent_turn,
    }
}
