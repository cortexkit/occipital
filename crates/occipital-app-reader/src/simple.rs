//! The apps' Simple view of a chat: the person's messages, what the agent says
//! through `say`, the asks it files, the person's answers to asks, and what a
//! voice call hands the agent, without the tool calls, reasoning and prose
//! between them. The chat list marks each entry the view shows
//! ([`crate::chat_list::stored`]); here are the marks on a row it decides by.

use occipital_lang::chat::who;
use serde_json::Value;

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
        row.remove(crate::turns::PLAIN_ANSWER);
        row.remove(crate::broca_entries::JOINED);
        row.remove(crate::broca_entries::LIVE_ID);
        row.remove(crate::broca_entries::REPLY_MODEL);
    }
}

#[cfg(test)]
mod tests;
