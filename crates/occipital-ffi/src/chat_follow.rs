//! One chat as an app holds and follows it, for the phone: `occ_chat_follow_new`,
//! `occ_chat_follow_handle`, `occ_chat_follow_keep` and `occ_chat_follow_free`. What to ask for and
//! what to draw are cortexkit-occipital-chat-list's; this file only decodes and
//! encodes.

use std::ffi::c_char;

use occipital_chat_list::calls;
use occipital_chat_list::follow::{
    Ask, AskId, Event, Failure as Trouble, Follow, Found, Limits, Need, Output, Screen, Sees,
    Target, What,
};
use occipital_chat_list::{Change, Cut, Drawn, Entry, Held, Stretch, View};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::boundary::{buffer, handle_entry, json_arg, string_entry, void_entry, Failure};
use crate::output::to_json;

/// The phone shows a chat in one place.
const SCREEN: Screen = Screen(0);

/// An opaque handle (`OccChatFollow` in the header): one chat as an app holds it,
/// what is asked for it, and the rows its screen shows.
pub struct OccChatFollow {
    follow: Follow,
    drawn: Drawn,
    /// The view on the screen.
    view: View,
    /// The view the screen changes to as soon as it's held.
    next: View,
    chat_rev: Option<u64>,
    end_rev: Option<u64>,
    began: bool,
}

#[derive(Deserialize)]
struct LimitsJson {
    read: u32,
    ahead: usize,
    held: usize,
}

/// What happened. A notice and an answer come with their bytes beside it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum EventJson {
    Shows {
        view: View,
        #[serde(default, rename = "atEnd")]
        at_end: bool,
        #[serde(default)]
        between: Option<(String, String)>,
    },
    Leaves,
    Rests(usize),
    Watch(bool),
    Connection(bool),
    Find(TargetJson),
    Notice(u64),
    Ended {
        ask: u64,
        #[serde(default)]
        failure: Option<TroubleJson>,
    },
    Answer(u64),
    Failed {
        ask: u64,
        failure: TroubleJson,
    },
    Tick,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum TargetJson {
    Entry(String),
    Message(String),
    Call(String),
}

/// Why a question failed.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum TroubleJson {
    Refused {
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<Value>,
    },
    RouteDead,
    Other(String),
}

impl From<TroubleJson> for Trouble {
    fn from(trouble: TroubleJson) -> Self {
        match trouble {
            TroubleJson::Refused {
                code,
                message,
                detail,
            } => Self::Refused {
                code,
                message,
                detail,
            },
            TroubleJson::RouteDead => Self::RouteDead,
            TroubleJson::Other(line) => Self::Other(line),
        }
    }
}

impl From<&Trouble> for TroubleJson {
    fn from(trouble: &Trouble) -> Self {
        match trouble.clone() {
            Trouble::Refused {
                code,
                message,
                detail,
            } => Self::Refused {
                code,
                message,
                detail,
            },
            Trouble::RouteDead => Self::RouteDead,
            Trouble::Other(line) => Self::Other(line),
        }
    }
}

#[derive(Serialize)]
struct AskJson {
    ask: u64,
    need: &'static str,
    watch: bool,
    method: &'static str,
    members: Map<String, Value>,
}

impl From<Ask> for AskJson {
    fn from(ask: Ask) -> Self {
        let (method, members) = calls::request(&ask.what);
        Self {
            ask: ask.id.number(),
            need: match ask.need {
                Need::OnScreen => "onScreen",
                Need::Near => "near",
                Need::Later => "later",
            },
            watch: matches!(ask.what, What::Watch { .. }),
            method,
            members,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum FoundJson {
    Here(String),
    Gone,
    Failed(TroubleJson),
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
#[serde(rename_all = "camelCase")]
struct EndJson<'a> {
    log: &'a str,
    as_of: u64,
}

#[derive(Serialize)]
struct Drawing<'a> {
    view: View,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<EndJson<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut: Option<CutJson<'a>>,
    runs: Vec<RunJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<&'a Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trouble: Option<TroubleJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refused: Option<TroubleJson>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputJson<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    drop: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    asks: Vec<AskJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<FoundJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wake_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    log: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drawing: Option<Drawing<'a>>,
}

impl OccChatFollow {
    fn handle(&mut self, event: Event, now_ms: u64) -> Result<String, Failure> {
        if let Event::Shows(_, sees) = &event {
            self.next = sees.view;
        }
        let output = self.follow.handle(event, now_ms);
        let turned = self.turn();
        let drawing = self.draw(output.draw || turned)?;
        encode(output, drawing)
    }

    /// Changes over to the view that was asked for, once the chat's end is
    /// held in it. Until then the screen keeps what it shows.
    fn turn(&mut self) -> bool {
        if self.view == self.next {
            return false;
        }
        let held = self.follow.held();
        let is_held = held
            .runs(self.next)
            .last()
            .is_some_and(|run| run.stretch.before.is_none());
        if !is_held && !held.runs(self.view).is_empty() {
            return false;
        }
        self.view = self.next;
        true
    }

    /// What became different since the last drawing.
    fn draw(&mut self, changed: bool) -> Result<Option<Drawing<'_>>, Failure> {
        // A disconnect can invalidate the end without changing a single row.
        let end = self.follow.watched_end(self.view);
        let rev = end.map(|(_, rev)| rev);
        if self.began && !changed && self.end_rev == rev {
            return Ok(None);
        }
        self.end_rev = rev;
        self.began = true;
        let held = self.follow.held();
        let runs = held.runs(self.view);
        let cut = self.drawn.next(held, &runs);
        let chat = held.chat();
        let before = std::mem::replace(&mut self.chat_rev, chat.map(|chat| chat.rev));
        Ok(Some(Drawing {
            view: self.view,
            end: end.map(|(log, as_of)| EndJson { log, as_of }),
            cut: cut.map(CutJson::try_from).transpose()?,
            runs: runs
                .iter()
                .map(|run| RunJson {
                    rows: run.entries.len(),
                    old: run.old,
                    stretch: run.stretch.clone(),
                })
                .collect(),
            chat: chat.filter(|chat| Some(chat.rev) != before),
            trouble: self.follow.trouble().map(TroubleJson::from),
            refused: self.follow.refused().map(TroubleJson::from),
        }))
    }
}

fn encode(output: Output, drawing: Option<Drawing<'_>>) -> Result<String, Failure> {
    to_json(&OutputJson {
        drop: output.drop.into_iter().map(AskId::number).collect(),
        asks: output.asks.into_iter().map(AskJson::from).collect(),
        found: output.found.map(|found| match found {
            Found::Here(id) => FoundJson::Here(id),
            Found::Gone => FoundJson::Gone,
            Found::Failed(trouble) => FoundJson::Failed(TroubleJson::from(&trouble)),
        }),
        wake_at_ms: output.wake_at,
        log: output.log,
        drawing,
    })
}

/// A chat the app holds nothing of, or what it kept of it: `kept` (`len`
/// bytes) from [`occ_chat_follow_keep`]. Bytes in another version's form read as
/// nothing. `limits_json` is `{"read", "ahead", "held"}`, numbers of entries.
/// The handle must be freed with [`occ_chat_follow_free`].
///
/// # Safety
///
/// `kept` must be valid for reading `len` bytes (or anything when `len` is 0),
/// `limits_json` NULL or a NUL-terminated string, and `out` NULL or valid for
/// writing one pointer, all for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_follow_new(
    kept: *const u8,
    len: usize,
    limits_json: *const c_char,
    out: *mut *mut OccChatFollow,
) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantees are those of `buffer` and
        // `json_arg`.
        let (kept, limits) = unsafe { (buffer(kept, len)?, json_arg::<LimitsJson>(limits_json)?) };
        let limits = Limits {
            read: limits.read,
            ahead: limits.ahead,
            held: limits.held,
        };
        Ok(OccChatFollow {
            follow: Follow::new(Held::from_kept(kept), limits),
            drawn: Drawn::new(),
            view: View::Full,
            next: View::Full,
            chat_rev: None,
            end_rev: None,
            began: false,
        })
    };
    // SAFETY: the caller's guarantee about `out` is `handle_entry`'s.
    unsafe { handle_entry(out, body) }
}

/// Takes in what happened and says what to do: `event_json` one of
/// [`EventJson`], `body` (`len` bytes) what a notice or an answer brought, as
/// it came, and `now_ms` a clock that goes on while the device sleeps.
///
/// # Safety
///
/// `chat` must be NULL or a live handle no other call is using, `event_json`
/// NULL or a NUL-terminated string, `body` valid for reading `len` bytes (or
/// anything when `len` is 0), and `out` NULL or valid for writing one pointer.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_follow_handle(
    chat: *mut OccChatFollow,
    event_json: *const c_char,
    body: *const u8,
    len: usize,
    now_ms: u64,
    out: *mut *mut c_char,
) -> i32 {
    let run = || {
        // SAFETY: the caller guarantees a non-NULL `chat` is live and not in
        // use elsewhere, and the rest is `json_arg`'s and `buffer`'s.
        let (chat, event, body) = unsafe {
            (
                chat.as_mut().ok_or_else(Failure::invalid)?,
                json_arg::<EventJson>(event_json)?,
                buffer(body, len)?,
            )
        };
        let event = match event {
            EventJson::Shows {
                view,
                at_end,
                between,
            } => Event::Shows(
                SCREEN,
                Sees {
                    view,
                    at_end,
                    between,
                },
            ),
            EventJson::Leaves => Event::Leaves(SCREEN),
            EventJson::Rests(most) => Event::Rests(most),
            EventJson::Watch(may) => Event::Watch(may),
            EventJson::Connection(is_there) => Event::Connection(is_there),
            EventJson::Find(TargetJson::Entry(id)) => Event::Find(Target::Entry(id)),
            EventJson::Find(TargetJson::Message(id)) => Event::Find(Target::Message(id)),
            EventJson::Find(TargetJson::Call(key)) => Event::Find(Target::Call(key)),
            EventJson::Notice(ask) => Event::Notice(AskId::from_number(ask), body.to_vec()),
            EventJson::Ended { ask, failure } => Event::Ended(
                AskId::from_number(ask),
                failure.map_or(Ok(()), |failure| Err(failure.into())),
            ),
            EventJson::Answer(ask) => Event::Answer(AskId::from_number(ask), Ok(body.to_vec())),
            EventJson::Failed { ask, failure } => {
                Event::Answer(AskId::from_number(ask), Err(failure.into()))
            }
            EventJson::Tick => Event::Tick,
        };
        chat.handle(event, now_ms)
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, run) }
}

/// What to keep of the chat on disk, for [`occ_chat_follow_new`]: the newest entries,
/// at most `most_entries` and at most about `most_bytes`. An empty string when
/// there is nothing to keep.
///
/// # Safety
///
/// As [`occ_chat_follow_handle`].
#[no_mangle]
pub unsafe extern "C" fn occ_chat_follow_keep(
    chat: *mut OccChatFollow,
    most_entries: usize,
    most_bytes: usize,
    out: *mut *mut c_char,
) -> i32 {
    let body = || {
        // SAFETY: as in `occ_chat_follow_handle`.
        let chat = unsafe { chat.as_ref() }.ok_or_else(Failure::invalid)?;
        String::from_utf8(chat.follow.keep(most_entries, most_bytes))
            .map_err(|_| Failure::internal())
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

/// Frees a chat. NULL does nothing.
///
/// # Safety
///
/// `chat` must be NULL or a handle from [`occ_chat_follow_new`] that has not been
/// freed, and no other call may be using it.
#[no_mangle]
pub unsafe extern "C" fn occ_chat_follow_free(chat: *mut OccChatFollow) {
    void_entry(|| {
        if !chat.is_null() {
            // SAFETY: the caller guarantees `chat` came from `occ_chat_follow_new` (a
            // `Box::into_raw`) and is freed only once.
            drop(unsafe { Box::from_raw(chat) });
        }
    })
}

#[cfg(test)]
mod tests;
