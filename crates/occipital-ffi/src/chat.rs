//! The chat at a level of detail: `occ_chat_levels`, `occ_chat_items`,
//! `occ_chat_call_words`, `occ_chat_moving_line`, `occ_chat_hidden_quotes`,
//! and a fold that keeps a chat's items, `occ_chat_fold_new`,
//! `occ_chat_fold_update` and `occ_chat_fold_free`. The rules are
//! cortexkit-occipital-lang's `chat` module; this file only decodes and
//! encodes.

use std::ffi::c_char;

use occipital_lang::chat::{self, Change, Fold, Quoting, RowFacts, Settings, Words};
use serde::Deserialize;
use serde_json::Value;

use crate::boundary::{handle_entry, json_arg, string_entry, void_entry, Failure};
use crate::output::to_json;

/// An opaque fold handle (`OccChatFold` in the header): one chat's items,
/// its calls' words and its settings.
pub struct OccChatFold {
    fold: Fold,
}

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

/// The items of one row: `row_json` is the row as Chat Views serves it, and
/// `facts_json` `{"say"?: bool, "answersAsk"?: bool}`. `*out` is the items
/// as a JSON list.
///
/// # Safety
///
/// `row_json` and `facts_json` must be NULL or NUL-terminated strings, and
/// `out` NULL or valid for writing one pointer, all for the duration of the
/// call.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_items(
    row_json: *const c_char,
    facts_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantees are `json_arg`'s.
        let (row, facts) = unsafe {
            (
                json_arg::<Value>(row_json)?,
                json_arg::<RowFacts>(facts_json)?,
            )
        };
        to_json(&chat::items(&row, facts))
    };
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
/// record or start record as `session.tool_records` does. `*out` is the
/// words.
///
/// # Safety
///
/// As [`occ_chat_items`].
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
/// As [`occ_chat_items`].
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
/// As [`occ_chat_items`].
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

/// A fold for one chat, empty, under `settings_json` (`{"kinds",
/// "stretches"}`). The handle must be freed with [`occ_chat_fold_free`].
///
/// # Safety
///
/// `settings_json` must be NULL or a NUL-terminated string, and `out` NULL or
/// valid for writing one pointer, both for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_fold_new(
    settings_json: *const c_char,
    out: *mut *mut OccChatFold,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantee is `json_arg`'s.
        let settings = unsafe { json_arg::<Settings>(settings_json)? };
        Ok(OccChatFold {
            fold: Fold::new(settings),
        })
    };
    // SAFETY: the caller's guarantee about `out` is `handle_entry`'s.
    unsafe { handle_entry(out, body) }
}

/// Applies `change_json` (items replaced, prepended, appended or changed by
/// row, a reply renamed, items removed, calls' words, settings, whether the
/// agent works and whether the fold reaches the chat's start) and answers
/// `*out` `{"from", "entries", "renamed"?}`: the chat's entries from `from`
/// on, which replace the app's entries from that position.
///
/// # Safety
///
/// `fold` must be NULL or a live handle no other call is using,
/// `change_json` NULL or a NUL-terminated string, and `out` NULL or valid
/// for writing one pointer.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_fold_update(
    fold: *mut OccChatFold,
    change_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: the caller guarantees a non-NULL `fold` is live and not in
        // use elsewhere, and `json_arg`'s guarantee for `change_json`.
        let (fold, change) = unsafe {
            (
                fold.as_mut().ok_or_else(Failure::invalid)?,
                json_arg::<Change>(change_json)?,
            )
        };
        to_json(&fold.fold.update(change))
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// Frees a fold. NULL does nothing.
///
/// # Safety
///
/// `fold` must be NULL or a handle from [`occ_chat_fold_new`] that has not
/// been freed, and no other call may be using it.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_fold_free(fold: *mut OccChatFold) {
    void_entry(|| {
        if !fold.is_null() {
            // SAFETY: the caller guarantees `fold` came from
            // `occ_chat_fold_new` (a `Box::into_raw`) and is freed only once.
            drop(unsafe { Box::from_raw(fold) });
        }
    })
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use serde_json::json;

    use super::*;
    use crate::status::{OCC_INVALID_ARGUMENT, OCC_OK};
    use crate::testing::{c, call, json};

    fn settings(level: &str) -> String {
        serde_json::to_string(&Settings::level(level).unwrap()).unwrap()
    }

    #[test]
    fn a_fold_keeps_its_chat_between_updates() {
        let settings = c(&settings("work"));
        let mut fold: *mut OccChatFold = ptr::null_mut();
        // SAFETY: `settings` outlives the call; `fold` is a valid out pointer.
        assert_eq!(
            unsafe { occ_chat_fold_new(settings.as_ptr(), &mut fold) },
            OCC_OK
        );
        let update = |change: serde_json::Value| {
            let change = c(&change.to_string());
            // SAFETY: `fold` is live and used by this thread alone.
            let (status, out) =
                call(|out| unsafe { occ_chat_fold_update(fold, change.as_ptr(), out) });
            assert_eq!(status, OCC_OK);
            json(&out.unwrap())
        };
        let first = update(json!({"replace": [
            {"id": "p", "kind": "person", "messageId": "p"},
            {"id": "c1", "kind": "call", "messageId": "r",
                "call": {"key": "c1", "tool": "read"}},
        ]}));
        assert_eq!(first["from"], 0);
        assert_eq!(first["entries"][1]["phrases"], json!(["Used read"]));
        let second = update(json!({"append": [
            {"id": "c2", "kind": "call", "messageId": "r",
                "call": {"key": "c2", "tool": "read"}},
        ]}));
        assert_eq!(second["from"], 1);
        assert_eq!(
            second["entries"][0]["phrases"],
            json!(["Used read 2 times"])
        );
        // A change that isn't one is refused and leaves the fold as it was.
        let bad = c(r#"{"nope": 1}"#);
        // SAFETY: as above.
        let (status, _) = call(|out| unsafe { occ_chat_fold_update(fold, bad.as_ptr(), out) });
        assert_eq!(status, OCC_INVALID_ARGUMENT);
        assert_eq!(update(json!({}))["entries"], json!([]));
        // SAFETY: `fold` came from `occ_chat_fold_new` and is freed once.
        unsafe { occ_chat_fold_free(fold) };
    }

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

    #[test]
    fn a_null_fold_is_refused_and_freeing_null_does_nothing() {
        let change = c("{}");
        // SAFETY: a NULL fold is allowed and refused.
        let (status, out) =
            call(|out| unsafe { occ_chat_fold_update(ptr::null_mut(), change.as_ptr(), out) });
        assert_eq!((status, out), (OCC_INVALID_ARGUMENT, None));
        // SAFETY: NULL does nothing.
        unsafe { occ_chat_fold_free(ptr::null_mut()) };
    }
}
