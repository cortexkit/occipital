//! What an app holds of one chat, for the phone: `occ_chat_list_new`,
//! `occ_chat_list_take`, `occ_chat_list_show`, `occ_chat_list_let_go`,
//! `occ_chat_list_keep`, `occ_chat_list_is_silent` and `occ_chat_list_free`.
//! The rule and the cuts are cortexkit-occipital-chat-list's; this file only
//! decodes, encodes and holds answers that came too early.

use std::ffi::c_char;

use occipital_chat_list::{Answer, Change, Cut, Drawn, Entry, Held, Line, Stretch, Taken, View};
use serde::{Deserialize, Serialize};

use crate::boundary::{
    buffer, handle_entry, json_arg, status_entry, string_entry, void_entry, Failure,
};
use crate::output::to_json;
use crate::status::OCC_INVALID_ARGUMENT;

/// An opaque handle (`OccChatList` in the header): one chat as an app holds
/// it, and the rows the app draws of it.
pub struct OccChatList {
    held: Held,
    drawn: Drawn,
    line: Line,
    view: View,
    /// Reads' answers that say more than the watch has told, with the opening
    /// they were asked in.
    early: Vec<(Answer, u32)>,
    chat_rev: Option<u64>,
}

/// Which answer an app got.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    /// The first one of a watch.
    Opened,
    /// A watch's notice.
    Noticed,
    /// A read's, asked for after this many openings.
    Read(u32),
}

/// One row of a cut.
#[derive(Serialize)]
#[serde(untagged)]
enum RowJson<'a> {
    Same { same: usize },
    Words { same: usize, more: &'a str },
    Entry { entry: &'a Entry },
}

#[derive(Serialize)]
struct CutJson<'a> {
    from: usize,
    gone: usize,
    rows: Vec<RowJson<'a>>,
}

impl<'a> TryFrom<Cut<'a>> for CutJson<'a> {
    type Error = Failure;

    fn try_from(cut: Cut<'a>) -> Result<Self, Failure> {
        let rows = cut.rows.into_iter().map(|change| match change {
            Change::Same(same) => Ok(RowJson::Same { same }),
            Change::Words { row: same, more } => Ok(RowJson::Words { same, more }),
            Change::Entry(entry) => Ok(RowJson::Entry { entry }),
            _ => Err(Failure::internal()),
        });
        Ok(Self {
            from: cut.from,
            gone: cut.gone,
            rows: rows.collect::<Result<_, _>>()?,
        })
    }
}

/// Rows next to each other, with nothing missing between them.
#[derive(Serialize)]
struct RunJson {
    rows: usize,
    old: bool,
    stretch: Stretch,
}

#[derive(Serialize)]
struct Resume<'a> {
    log: &'a str,
    #[serde(rename = "asOf")]
    as_of: u64,
}

#[derive(Serialize)]
struct Drawing<'a> {
    taken: &'static str,
    /// The computer's time, when this follows an answer.
    #[serde(rename = "atMs", skip_serializing_if = "Option::is_none")]
    at_ms: Option<i64>,
    openings: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<Resume<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut: Option<CutJson<'a>>,
    runs: Vec<RunJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<&'a Entry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    wanted: Vec<&'a str>,
}

impl OccChatList {
    /// What became different since the last drawing.
    fn draw(&mut self, taken: &'static str, at_ms: Option<i64>) -> Result<String, Failure> {
        let runs = self.held.runs(self.view);
        let cut = self.drawn.next(&self.held, &runs);
        let chat = self.held.chat();
        let json = to_json(&Drawing {
            taken,
            at_ms,
            openings: self.held.openings(),
            resume: self
                .held
                .resume(self.view)
                .map(|(log, as_of)| Resume { log, as_of }),
            cut: cut.map(CutJson::try_from).transpose()?,
            runs: runs
                .iter()
                .map(|run| RunJson {
                    rows: run.entries.len(),
                    old: run.old,
                    stretch: run.stretch.clone(),
                })
                .collect(),
            chat: chat.filter(|chat| Some(chat.rev) != self.chat_rev),
            wanted: self.held.wanted().collect(),
        })?;
        self.chat_rev = chat.map(|chat| chat.rev);
        Ok(json)
    }

    /// Takes the answer of a read, or puts it aside until the watch has told
    /// as much.
    fn read(&mut self, answer: Answer, openings: u32) -> Taken {
        let taken = self.held.read(&answer, openings);
        if taken == Taken::Early {
            self.early.push((answer, openings));
        }
        taken
    }

    fn read_early_ones(&mut self) {
        for (answer, openings) in std::mem::take(&mut self.early) {
            self.read(answer, openings);
        }
    }
}

/// A chat the app holds nothing of, or what it kept of it: `kept` (`len`
/// bytes) from [`occ_chat_list_keep`]. Bytes in another version's form read as
/// nothing. `view_json` is `"full"` or `"simple"`. The handle must be freed
/// with [`occ_chat_list_free`].
///
/// # Safety
///
/// `kept` must be valid for reading `len` bytes (or anything when `len` is 0),
/// `view_json` NULL or a NUL-terminated string, and `out` NULL or valid for
/// writing one pointer, all for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_new(
    kept: *const u8,
    len: usize,
    view_json: *const c_char,
    out: *mut *mut OccChatList,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantees are those of `buffer` and
        // `json_arg`.
        let (kept, view) = unsafe { (buffer(kept, len)?, json_arg::<View>(view_json)?) };
        Ok(OccChatList {
            held: Held::from_kept(kept).unwrap_or_default(),
            drawn: Drawn::new(),
            line: Line::default(),
            view,
            early: Vec::new(),
            chat_rev: None,
        })
    };
    // SAFETY: the caller's guarantee about `out` is `handle_entry`'s.
    unsafe { handle_entry(out, body) }
}

/// Takes an answer in and says what became different: `answer` (`len` bytes)
/// as it came, `source_json` `"opened"`, `"noticed"` or `{"read": openings}`,
/// and `now_ms` a clock that goes on while the device sleeps.
///
/// # Safety
///
/// `list` must be NULL or a live handle no other call is using, `answer` valid
/// for reading `len` bytes (or anything when `len` is 0), `source_json` NULL or
/// a NUL-terminated string, and `out` NULL or valid for writing one pointer.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_take(
    list: *mut OccChatList,
    source_json: *const c_char,
    answer: *const u8,
    len: usize,
    now_ms: u64,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: the caller guarantees a non-NULL `list` is live and not in
        // use elsewhere, and the rest is `json_arg`'s and `buffer`'s.
        let (list, source, answer) = unsafe {
            (
                list.as_mut().ok_or_else(Failure::invalid)?,
                json_arg::<Source>(source_json)?,
                buffer(answer, len)?,
            )
        };
        let answer: Answer = serde_json::from_slice(answer).map_err(|_| Failure::invalid())?;
        let at_ms = answer.at_ms;
        let taken = match source {
            Source::Opened => {
                list.line.heard(now_ms);
                let taken = list.held.opened(&answer);
                // These were asked for before, so they are late now.
                list.early.clear();
                taken
            }
            Source::Noticed => {
                list.line.heard(now_ms);
                let taken = list.held.noticed(&answer);
                list.read_early_ones();
                taken
            }
            Source::Read(openings) => list.read(answer, openings),
        };
        let taken = match taken {
            Taken::Done => "done",
            Taken::Late => "late",
            Taken::Early => "early",
            Taken::Missed => "missed",
            Taken::OtherLog => "otherLog",
            _ => return Err(Failure::internal()),
        };
        list.draw(taken, Some(at_ms))
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// Draws the chat in `view_json`, `"full"` or `"simple"`, and says what became
/// different. Right after [`occ_chat_list_new`] that is all of what was kept.
///
/// # Safety
///
/// As [`occ_chat_list_take`].
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_show(
    list: *mut OccChatList,
    view_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: as in `occ_chat_list_take`.
        let (list, view) = unsafe {
            (
                list.as_mut().ok_or_else(Failure::invalid)?,
                json_arg::<View>(view_json)?,
            )
        };
        list.view = view;
        list.draw("done", None)
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// Lets a stretch go, to save memory, and says what became different.
///
/// # Safety
///
/// As [`occ_chat_list_take`].
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_let_go(
    list: *mut OccChatList,
    stretch_json: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: as in `occ_chat_list_take`.
        let (list, stretch) = unsafe {
            (
                list.as_mut().ok_or_else(Failure::invalid)?,
                json_arg::<Stretch>(stretch_json)?,
            )
        };
        list.held.let_go(&stretch);
        list.draw("done", None)
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// What to keep of the chat on disk, for [`occ_chat_list_new`]: the newest
/// entries, at most `most_entries` and at most about `most_bytes`. An empty
/// string when there is nothing to keep.
///
/// # Safety
///
/// As [`occ_chat_list_take`].
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_keep(
    list: *mut OccChatList,
    most_entries: usize,
    most_bytes: usize,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: as in `occ_chat_list_take`.
        let list = unsafe { list.as_ref() }.ok_or_else(Failure::invalid)?;
        String::from_utf8(list.held.keep(most_entries, most_bytes)).map_err(|_| Failure::internal())
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// Whether two of the watch's signs of life are missing, so that it has to be
/// opened again. `out` is 1 or 0; `now_ms` is by the clock of
/// [`occ_chat_list_take`].
///
/// # Safety
///
/// `list` must be NULL or a live handle no other call is using, and `out` NULL
/// or valid for writing one `int32_t`.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_is_silent(
    list: *mut OccChatList,
    now_ms: u64,
    out: *mut i32,
) -> i32 {
    status_entry(|| {
        // SAFETY: the caller's guarantees.
        let (Some(list), false) = (unsafe { list.as_ref() }, out.is_null()) else {
            return OCC_INVALID_ARGUMENT;
        };
        // SAFETY: `out` isn't NULL, and the caller guarantees it's valid for
        // writing one `int32_t`.
        unsafe { out.write(i32::from(list.line.is_silent(now_ms))) };
        crate::OCC_OK
    })
}

/// Frees a chat. NULL does nothing.
///
/// # Safety
///
/// `list` must be NULL or a handle from [`occ_chat_list_new`] that has not been
/// freed, and no other call may be using it.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_list_free(list: *mut OccChatList) {
    void_entry(|| {
        if !list.is_null() {
            // SAFETY: the caller guarantees `list` came from
            // `occ_chat_list_new` (a `Box::into_raw`) and is freed only once.
            drop(unsafe { Box::from_raw(list) });
        }
    })
}

#[cfg(test)]
mod tests;
