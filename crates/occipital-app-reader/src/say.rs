//! `say` calls as the agent's messages to the person.
//!
//! An agent given prefrontal's `say` tool talks to the person through it: each
//! call's `text` is a message, drawn as a chat bubble rather than a tool card.
//! Whether a call named `say` is that tool isn't in the stored call (it names
//! no provider). So row building marks each `say` call's tool part with its
//! whole text under [`SAY_TEXT`], before arguments are cut to the page's size,
//! the module attaches prefrontal's message record where one exists, and then
//! settles every marked part with [`resolve`], by what the row itself says:
//! into a `message` part, or back to a plain tool part. Today's plan decides
//! only a call that still runs, never an old row, so messages an agent sent
//! with `say` stay messages after its persona drops `say`.

use serde_json::{json, Map, Value};

/// The tool's name.
pub const TOOL: &str = "say";

/// A marked part's whole message text. [`resolve`] always removes it, so it
/// never reaches the apps.
pub const SAY_TEXT: &str = "sayText";

/// Prefrontal's message record for a marked call, attached before
/// [`resolve`]: the message it answers, the verified quote, media and how the
/// message alerted. [`resolve`] always removes it too.
pub const SAY_RECORD: &str = "sayRecord";

/// The member marking a message whose `say` call hasn't been answered yet:
/// the person hasn't got it. [`resolve`] sets it to `true` and leaves it out
/// otherwise.
pub const PENDING: &str = "pending";

/// The members of a message the record decides when there is one, in place
/// of what the call's input wrote.
const RECORD_SETTINGS: [&str; 4] = ["level", "key", "done", "deliver"];

/// The alert levels `say` takes. Any other value is left out of the message.
const LEVELS: [&str; 4] = ["chat", "info", "attention", "urgent"];

/// The longest `key` a `say` call may give, in bytes. A call's `key` names a
/// standing condition the message reports (a later message with the same key
/// updates it); a longer one is left out of the message.
const KEY_BYTES: usize = 64;

/// The mark on a row whose runner names neither its run nor its reply method:
/// one that came along when its agent changed to another harness. [`resolve`]
/// removes it.
const BROUGHT: &str = "_broughtOver";

/// Marks the row `display` as one that came from another harness.
pub fn brought_over(display: &mut Value) {
    if display.get(crate::reply_method::REPLY_METHOD).is_none() {
        display[BROUGHT] = Value::Bool(true);
    }
}

/// The mark on a `message` part for when its call began, which only the chat
/// list needs. [`crate::simple::clear_ask_marks`] removes it from other pages.
pub(crate) const BEGAN: &str = "_beganAtMs";

/// Mark the tool part `part` of a call named `name` with `input`, when it's a
/// `say` with a string `text`.
pub fn mark(part: &mut Value, name: &str, input: &Value) {
    if name != TOOL {
        return;
    }
    if let Some(text) = input.get("text").and_then(Value::as_str) {
        part[SAY_TEXT] = json!(text);
        if let Some(fields) = settings(input) {
            part["saySettings"] = Value::Object(fields);
        }
    }
}

/// The call key and, for a call moved here from another runner, the runner
/// that minted it (`callCarrier`), of each marked part of one row: where
/// prefrontal filed each call's message record.
pub fn marked_calls(display: &Value) -> Vec<(String, Option<String>)> {
    display["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part.get(SAY_TEXT).is_some())
        .filter_map(|part| {
            let key = part.get("callKey")?.as_str()?.to_owned();
            let carrier = part
                .get("callCarrier")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some((key, carrier))
        })
        .collect()
}

/// Attach `record`, prefrontal's checked message record, to the marked part of
/// one row whose call key is `call_key`.
pub fn attach_record(display: &mut Value, call_key: &str, record: Value) {
    for part in display["parts"].as_array_mut().into_iter().flatten() {
        if part.get(SAY_TEXT).is_some()
            && part.get("callKey").and_then(Value::as_str) == Some(call_key)
        {
            part[SAY_RECORD] = record;
            return;
        }
    }
}

/// Whether any part of the rows' displays is marked.
pub fn any_marked<'a>(displays: impl IntoIterator<Item = &'a Value>) -> bool {
    displays.into_iter().any(|display| {
        display["parts"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|part| part.get(SAY_TEXT).is_some()))
    })
}

/// Whether a marked part of the row can be told only by the plan in force: the
/// row's reply method isn't `say`, no record is attached, and its call hasn't
/// been answered, since prefrontal writes the record just before it answers; or
/// the row came from another harness, where the call had another key, so the
/// record isn't found.
pub fn needs_plan(display: &Value) -> bool {
    let parts = display["parts"].as_array().into_iter().flatten();
    let brought = display.get(BROUGHT).is_some();
    !says(display)
        && parts.filter_map(Value::as_object).any(|part| {
            part.contains_key(SAY_TEXT) && !part.contains_key(SAY_RECORD) && (brought || runs(part))
        })
}

/// Whether the row's recorded reply method is `say`.
fn says(display: &Value) -> bool {
    display
        .get(crate::reply_method::REPLY_METHOD)
        .and_then(crate::reply_method::method)
        == Some(crate::reply_method::SAY)
}

/// Whether nothing says yet how the call of `part` ended.
fn runs(part: &Map<String, Value>) -> bool {
    ["outputBytes", "content", "isError", "unanswered"]
        .iter()
        .all(|end| !part.contains_key(*end))
}

/// Settle every marked part of one row's `display`. `planned` says whether the
/// plan in force gives the agent prefrontal's `say`.
///
/// A marked call is prefrontal's `say` when the row's recorded reply method
/// is `say` ([`crate::reply_method`]), or when prefrontal's message record
/// for the call is attached, which only prefrontal's `say` writes. A call that
/// still runs was made under the plan in force, so `planned` tells for it.
/// Without that, an agent whose method is `text` or unknown would show its
/// message as a tool card until prefrontal answers, which takes as long as
/// prefrontal is away. `planned` also tells for a row that came from another
/// harness ([`brought_over`]): the agent is the same one, and nothing else is
/// left that says whose call it was. Such a call
/// becomes a `message` part once it's answered without an error: the person
/// got a message. While it runs it's already a `message` part, marked
/// [`PENDING`] and holding only its text: a runner stores a step once the
/// model has written it whole, often before its calls run, and the live view
/// has shown the message since its first words, so a stored copy without it
/// would take it off the screen until the call's result is stored. The
/// person hasn't got it yet, so nothing prefrontal's record says (the message
/// it answers, its media, how it alerts) joins it until it's answered. A call
/// that failed or got no answer stays a tool card, so the full view shows
/// what went wrong. Any other marked part is a plain tool part again: in a row whose
/// method is unknown or `text`, a `say` call with no record can't be told
/// from another tool of that name. Message records are kept 180 days, so an
/// unstamped row older than that shows its `say` calls as tool cards.
pub fn resolve(display: &mut Value, planned: bool) {
    let says = says(display);
    let brought = display
        .as_object_mut()
        .is_some_and(|row| row.remove(BROUGHT).is_some());
    let Some(parts) = display.get_mut("parts").and_then(Value::as_array_mut) else {
        return;
    };
    let mut gone: Vec<Option<Value>> = Vec::new();
    for part in parts.iter_mut() {
        let Some(fields) = part.as_object_mut() else {
            continue;
        };
        let Some(Value::String(text)) = fields.remove(SAY_TEXT) else {
            continue;
        };
        let settings = fields.remove("saySettings");
        let record = fields.remove(SAY_RECORD);
        if !says && record.is_none() && !(planned && (brought || runs(fields))) {
            continue;
        }
        let call_id = fields.get("callId").cloned();
        let answered = fields.contains_key("outputBytes") || fields.contains_key("content");
        let failed =
            fields.get("isError") == Some(&json!(true)) || fields.contains_key("unanswered");
        if failed {
            continue;
        }
        let mut message = Map::new();
        message.insert("type".into(), json!("message"));
        // The part's identity and its announced order, so an app keeps the
        // message where its live block was.
        for kept in ["partIndex", "partKey", "callId", "callKey", "order"] {
            if let Some(value) = fields.get(kept) {
                message.insert(kept.into(), value.clone());
            }
        }
        message.insert("text".into(), json!(text));
        if let Some(at) = fields.get("startedAtMs") {
            message.insert(BEGAN.into(), at.clone());
        }
        if !answered {
            message.insert(PENDING.into(), json!(true));
        } else {
            match record {
                Some(Value::Object(record)) => add_record(&mut message, &record),
                _ => {
                    if let Some(Value::Object(settings)) = settings {
                        message.extend(settings);
                    }
                }
            }
        }
        *part = Value::Object(message);
        gone.push(call_id);
    }
    // A message, sent or not yet, is no tool call of the row.
    if gone.is_empty() {
        return;
    }
    if let Some(calls) = display.get_mut("toolCalls").and_then(Value::as_array_mut) {
        calls.retain(|call| !gone.contains(&call.get("callId").cloned()));
        if calls.is_empty() {
            display
                .as_object_mut()
                .map(|fields| fields.remove("toolCalls"));
        }
    }
    if let Some(summaries) = display
        .get_mut("blockSummaries")
        .and_then(Value::as_array_mut)
    {
        for _ in 0..gone.len() {
            if let Some(at) = summaries.iter().position(|name| name == TOOL) {
                summaries.remove(at);
            }
        }
    }
}

/// Add what prefrontal's `record` says to `message`: the message it answers
/// (`replyTo`, with the quote prefrontal verified against the person's own
/// words), its media, and how it alerted, which the record decides instead of
/// the call's input since it says what prefrontal delivered.
fn add_record(message: &mut Map<String, Value>, record: &Map<String, Value>) {
    if let Some(id) = record.get("reply_to").and_then(Value::as_str) {
        let mut reply = json!({"messageId": id});
        if let Some(quote) = record.get("quote").and_then(Value::as_str) {
            reply["quote"] = json!(quote);
            reply["verified"] = json!(true);
        }
        message.insert("replyTo".into(), reply);
    }
    if let Some(media) = record
        .get("media")
        .filter(|media| media.as_array().is_some_and(|items| !items.is_empty()))
    {
        message.insert("media".into(), media.clone());
    }
    for setting in RECORD_SETTINGS {
        if let Some(value) = record.get(setting) {
            message.insert(setting.into(), value.clone());
        }
    }
}

/// `level`, `key` and `done` as the call wrote them, each left out when it
/// isn't what `say` takes.
fn settings(input: &Value) -> Option<Map<String, Value>> {
    let mut fields = Map::new();
    if let Some(level) = input
        .get("level")
        .and_then(Value::as_str)
        .filter(|level| LEVELS.contains(level))
    {
        fields.insert("level".into(), json!(level));
    }
    if let Some(key) = input
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty() && key.len() <= KEY_BYTES)
    {
        fields.insert("key".into(), json!(key));
        if let Some(done) = input.get("done").and_then(Value::as_bool) {
            fields.insert("done".into(), json!(done));
        }
    }
    (!fields.is_empty()).then_some(fields)
}

#[cfg(test)]
mod tests;
