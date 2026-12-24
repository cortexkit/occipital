//! The apps' Simple view of a chat: the person's messages, what the agent says
//! through `say`, the asks it files, the person's answers to asks, and what a
//! voice call hands the agent, without the tool calls, reasoning and prose
//! between them. A read asks for it with
//! `view: "simple"`, and Occipital filters the chat for it, so the apps read
//! only the messages the view shows.
//!
//! The rule is versioned ([`RULE`]): its number is part of every Simple page's
//! version, so a changed rule makes the apps read their Simple copies again
//! while their full copies stay. Ordinals and message ids are the full
//! history's, so a message is the same message in both copies.
//!
//! [`admit`] decides a row and trims it to what the view draws; [`tails`]
//! finds a chat's Simple rows and keeps them between reads.

pub mod tails;

use occipital_lang::chat::who::{self, Speaker};
use serde_json::Value;

use crate::broca_entries::PART_KEY;

/// The value of a read's `view` member that asks for this view.
pub const VIEW: &str = "simple";
/// The rule's version. Raise it whenever [`admit`] changes what it admits or
/// keeps, so the apps drop the Simple copies an earlier rule built.
pub const RULE: u32 = 5;

/// The mark on each text part [`admit`] keeps as the agent's words to the
/// person. It never reaches the apps.
const ANSWER: &str = "_answer";

/// Internal override when projecting a call's arguments loses its actual action.
/// The full and Simple wire rows never carry this member.
const FILES_ASK: &str = "_filesAsk";

pub(crate) fn note_ask(part: &mut Value, name: &str, arguments: &Value) {
    if name == "ask" && who::files_ask(arguments) != who::files_ask(&part["input"]) {
        part[FILES_ASK] = Value::Bool(who::files_ask(arguments));
    }
}

/// Whether the tool part `part` is a call that asks the person something
/// (tool `ask`, action `create`). The action is that of the whole call, since
/// `input` can be left out or shortened on a page.
pub(crate) fn files_ask(part: &Value) -> bool {
    let marked = part[FILES_ASK].as_bool();
    part["tool"] == "ask" && marked.unwrap_or_else(|| who::files_ask(&part["input"]))
}

/// Remove the marks row building leaves for this view, which never reach the
/// apps: an ask call's real action, and the end of a turn.
pub(crate) fn clear_ask_marks(display: &mut Value) {
    if let Some(parts) = display.get_mut("parts").and_then(Value::as_array_mut) {
        for part in parts.iter_mut().filter_map(Value::as_object_mut) {
            part.remove(FILES_ASK);
            part.remove(crate::say::BEGAN);
        }
    }
    if let Some(row) = display.as_object_mut() {
        row.remove(crate::turns::TURN_FINAL);
        row.remove(crate::turns::SAID);
        row.remove(crate::broca_entries::JOINED);
        row.remove(crate::broca_entries::LIVE_ID);
        row.remove(crate::broca_entries::REPLY_MODEL);
    }
}

/// The Simple version of a page whose full version is `full`.
pub fn version(full: &str) -> String {
    format!("{full}:{VIEW}:{RULE}")
}

/// Whether `version` names a Simple page.
pub fn is_version(version: &str) -> bool {
    version.ends_with(&format!(":{VIEW}:{RULE}"))
}

/// Where the reader keeps the Simple copies it served of `session`, apart
/// from the full ones. A claim is checked against the copy its claimant was
/// served, and a chat keeps a bounded number of copies, so in one shared
/// list a busy chat's full reads would push out a Simple claimant's copy and
/// a row that changed since would go unnoticed.
pub(crate) fn claims_key(session: &str) -> String {
    format!("{session}\u{1f}{VIEW}")
}

/// Whether the Simple view shows the full row `display`, trimming it to what
/// the view draws when it does. `answers_ask` says the row is a wake whose
/// record holds the person's answer to an ask, which only the module that
/// keeps wake records knows. Whose words a row holds is decided by
/// `occipital_lang::chat::who`, the rule the apps fold a chat with, so the
/// Simple view never shows what their stretches fold away.
///
/// - The person's message: role `user`, none of the marks that make it
///   someone else's words, and still some text, a file or an unreadable part
///   once host-written parts are dropped. Its other parts stay as served.
/// - A hand-off from a voice call: a row the module marked `handOff`, the
///   message a voice-call module sent carrying to the agent what the person
///   said on the call. It keeps its text parts. The apps draw it as a line
///   from the call, never as the person's own message: its text is the
///   module's, framing the person's words. Those words alone come from the
///   notice record the voice-call module writes for the hand-off.
/// - The agent's `say` messages and the asks it files: an assistant row keeps
///   only its `message` parts and its `ask` calls that file an ask, each
///   whole, and none of its prose, reasoning or other calls.
/// - The agent's words in plain text: every text part with words of a row
///   that speaks in text, its recorded reply method being `text`, or, with
///   none recorded, its ending a turn with no `say` message in it
///   ([`crate::turns`]). A row whose method is `say` answers through its
///   messages, and one whose way of answering isn't known keeps none.
/// - The person's answer to an ask: a wake row, with no parts, since the apps
///   draw it from the wake record.
pub fn admit(display: &mut Value, answers_ask: bool) -> bool {
    match who::speaker(display, answers_ask) {
        Speaker::AskAnswer => {
            keep_parts(display, |_| false);
            true
        }
        Speaker::HandOff => keep_hand_off(display),
        Speaker::Person => {
            if let Some(parts) = display["parts"].as_array_mut() {
                parts.retain(|part| part["type"] != "injected" || who::persons_own(part));
            }
            trim_host_frames(display);
            true
        }
        Speaker::Agent => {
            mark_answer(display);
            let parts = display["parts"].as_array().cloned().unwrap_or_default();
            if !parts.iter().any(drawn_for_agent) {
                return false;
            }
            keep_parts(display, drawn_for_agent);
            if let Some(parts) = display["parts"].as_array_mut() {
                for part in parts.iter_mut().filter_map(Value::as_object_mut) {
                    part.remove(ANSWER);
                }
            }
            true
        }
        Speaker::Other => false,
    }
}

/// Keep a hand-off's text parts, whatever spans they hold, since the module
/// frames the person's words as it likes. One with no text left is not shown.
fn keep_hand_off(display: &mut Value) -> bool {
    let Some(parts) = display["parts"].as_array_mut() else {
        return false;
    };
    parts.retain(who::hand_off_text);
    if parts.is_empty() {
        return false;
    }
    trim_host_frames(display);
    true
}

/// Keep only the parts `keep` admits, and empty the row's summaries of the
/// parts it no longer holds: its text, its block summaries and its files.
/// They stay present, since every app row carries them.
fn keep_parts(display: &mut Value, keep: impl Fn(&Value) -> bool) {
    // The call summaries and named tool parts are built in the same order.
    // Match by position so older calls without a callId remain distinct.
    let mut keep_calls = Vec::new();
    if let Some(parts) = display["parts"].as_array_mut() {
        parts.retain(|part| {
            let retained = keep(part);
            if part["type"] == "tool" && part["tool"].is_string() {
                keep_calls.push(retained);
            }
            retained
        });
    }
    if let Some(calls) = display.get_mut("toolCalls").and_then(Value::as_array_mut) {
        let mut keep = keep_calls.into_iter();
        calls.retain(|_| keep.next().unwrap_or(false));
        if calls.is_empty() {
            if let Some(row) = display.as_object_mut() {
                row.remove("toolCalls");
            }
        }
    }
    if let Some(row) = display.as_object_mut() {
        row.insert("text".into(), Value::String(String::new()));
        row.insert("blockSummaries".into(), Value::Array(Vec::new()));
        if row.contains_key("files") {
            row.insert("files".into(), Value::Array(Vec::new()));
        }
    }
    trim_host_frames(display);
}

/// Keep only the `hostFrames` entries whose words part the row still holds,
/// so each names a part the apps can draw, and drop the member once none
/// does. A wrapped message whose words are all a host's tagged notice is one
/// the view leaves out.
fn trim_host_frames(display: &mut Value) {
    let held: Vec<String> = display["parts"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part[PART_KEY].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let Some(row) = display.as_object_mut() else {
        return;
    };
    let Some(frames) = row.get_mut("hostFrames").and_then(Value::as_array_mut) else {
        return;
    };
    frames.retain(|frame| {
        frame["partKey"]
            .as_str()
            .is_some_and(|key| held.iter().any(|held| held == key))
    });
    if frames.is_empty() {
        row.remove("hostFrames");
    }
}

/// Mark each text part with words of `display`, when the row speaks in text:
/// the rule `occipital_lang::chat::items::speaks_in_text` folds a chat by.
/// A part Chat Views left only the closing line out of has no words left.
fn mark_answer(display: &mut Value) {
    use crate::reply_method::{method, REPLY_METHOD, TEXT};
    let speaks = match display.get(REPLY_METHOD).and_then(method) {
        Some(method) => method == TEXT,
        None => {
            display[crate::turns::TURN_FINAL] == Value::Bool(true)
                && display[crate::turns::SAID] == Value::Bool(false)
        }
    };
    if !speaks {
        return;
    }
    for part in display["parts"].as_array_mut().into_iter().flatten() {
        let words = part["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty());
        if part["type"] == "text" && words {
            part[ANSWER] = Value::Bool(true);
        }
    }
}

/// A part of an agent's row the view draws: a `say` message, an `ask` call
/// that files an ask (its input names no other action), or the agent's words
/// in plain text.
fn drawn_for_agent(part: &Value) -> bool {
    if part[ANSWER] == Value::Bool(true) {
        return true;
    }
    match part["type"].as_str() {
        Some("message") => true,
        Some("tool") => files_ask(part),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
