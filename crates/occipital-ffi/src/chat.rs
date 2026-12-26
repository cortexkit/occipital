//! What the apps decide alike in a chat: `occ_chat_levels`,
//! `occ_chat_call_words`, `occ_chat_moving_line` and `occ_chat_hidden_quotes`.
//! The rules are cortexkit-occipital-lang's `chat` module; this file only
//! decodes and encodes.

use std::ffi::c_char;

use occipital_lang::chat::{self, Quoting, Words};
use serde::Deserialize;
use serde_json::Value;

use crate::boundary::{json_arg, string_entry};
use crate::output::to_json;

/// `*out` is the level table as the library carries it: the kinds of things
/// a chat holds, each level of detail with how it shows each kind, and the
/// level a new chat opens with.
///
/// # Safety
///
/// `out` must be NULL or valid for writing one pointer.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_levels(out: *mut *mut c_char) -> i32 {
    let body = || Ok(chat::LEVELS_JSON.to_owned());
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WordsRequest {
    tool: String,
    #[serde(default)]
    summary: Option<Value>,
    #[serde(default)]
    record: Option<Value>,
    #[serde(default)]
    start: Option<Value>,
}

/// A call's words: `request_json` is `{"tool", "summary"?, "record"?,
/// "start"?}`, its view's `summary` as `display.views` serves it and its
/// record or start record as the chat list does. `*out` is the words.
///
/// # Safety
///
/// `request_json` must be NULL or a NUL-terminated string, and `out` NULL or
/// valid for writing one pointer, both for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_call_words(
    request_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantee is `json_arg`'s.
        let request = unsafe { json_arg::<WordsRequest>(request_json)? };
        to_json(&chat::call_words(
            &request.tool,
            request.summary.as_ref(),
            request.record.as_ref(),
            request.start.as_ref(),
        ))
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// The moving line: `words_json` is the running call's words, or JSON `null`
/// while no call runs. `*out` is `{"now", "what"?}`.
///
/// # Safety
///
/// As [`occ_chat_call_words`].
#[no_mangle]
pub unsafe extern "C" fn occ_chat_moving_line(
    words_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantee is `json_arg`'s.
        let words = unsafe { json_arg::<Option<Words>>(words_json)? };
        to_json(&chat::moving_line(words.as_ref()))
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// Which `say` messages show no quote. `messages_json` is the chat's
/// messages the app holds, in chat order, each `{"id", "person"?,
/// "messageId"?, "quotes"?}`: the person's own messages and those that
/// quote one. `*out` is the ids of the messages whose quote isn't shown, as a
/// JSON list.
///
/// # Safety
///
/// As [`occ_chat_call_words`].
#[no_mangle]
pub unsafe extern "C" fn occ_chat_hidden_quotes(
    messages_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantee is `json_arg`'s.
        let messages = unsafe { json_arg::<Vec<Quoting>>(messages_json)? };
        to_json(&chat::hidden_quotes(&messages))
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::status::{OCC_INVALID_ARGUMENT, OCC_OK};
    use crate::testing::{c, call, json};

    /// A message quoting the person's latest message hides its quote; one
    /// quoting an older message shows it.
    #[test]
    fn hidden_quotes_answers_the_ids_to_hide() {
        let messages = c(&json!([
            {"id": "p1", "person": true, "messageId": "p1"},
            {"id": "s1", "messageId": "s1", "quotes": "p1"},
            {"id": "p2", "person": true, "messageId": "p2"},
            {"id": "s2", "messageId": "s2", "quotes": "p1"},
            {"id": "p3", "person": true, "messageId": "p3"},
            {"id": "s3", "messageId": "s3", "quotes": "p3"},
        ])
        .to_string());
        // SAFETY: `messages` outlives the call.
        let (status, out) = call(|out| unsafe { occ_chat_hidden_quotes(messages.as_ptr(), out) });
        assert_eq!(status, OCC_OK);
        assert_eq!(json(&out.unwrap()), json!(["s3"]));
        let bad = c(r#"[{"nope": 1}]"#);
        // SAFETY: as above.
        let (status, _) = call(|out| unsafe { occ_chat_hidden_quotes(bad.as_ptr(), out) });
        assert_eq!(status, OCC_INVALID_ARGUMENT);
    }
}
