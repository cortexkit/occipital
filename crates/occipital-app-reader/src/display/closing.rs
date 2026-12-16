//! Holding back a reply's closing line while it streams (`crate::turn_end`).
//!
//! A reply's words arrive in pieces, so its closing line can't be known
//! until the reply is stored. Until then, a trailing line that could still
//! become one is held back from every ring, so the apps never draw it live.
//! It's released as ordinary text once the next words rule it out, or once a
//! call or a later block of the same message starts, since then it isn't the
//! reply's last. Held words still held when their message is stored are
//! dropped: the stored row, without its closing line, replaces the live
//! words.
//!
//! Each block streams on its own (its message and, on an ordered message,
//! its order), since a stored reply's closing line is in its last part.

use std::collections::HashMap;

use super::{DisplayChunk, DisplayPartType};
use crate::turn_end::{form, Form};

#[derive(Default)]
pub(super) struct Holds {
    /// By message key and block order.
    streams: HashMap<(String, Option<u32>), Stream>,
}

struct Stream {
    session_id: String,
    /// The words held back, which start a line.
    held: String,
    /// Whether the line the words shown so far end on is blank, so the next
    /// words may start a closing line.
    blank_line: bool,
}

impl Holds {
    /// What of `chunk` to show now, holding back a trailing line that could
    /// still be the closing line for `word`, with the words held before it.
    /// `None` when all of it is held. Only reply text is held; with no word,
    /// nothing is, and whatever was held goes out.
    pub(super) fn take(
        &mut self,
        mut chunk: DisplayChunk,
        word: Option<&str>,
    ) -> Option<DisplayChunk> {
        if chunk.part_type != DisplayPartType::Text {
            return Some(chunk);
        }
        let stream = self
            .streams
            .entry((chunk.message_id.clone(), chunk.order))
            .or_insert_with(|| Stream {
                session_id: chunk.session_id.clone(),
                held: String::new(),
                blank_line: true,
            });
        let mut shown = std::mem::take(&mut stream.held);
        shown.push_str(&chunk.chunk);
        let from = word.map_or(shown.len(), |word| {
            hold_from(&shown, stream.blank_line, word)
        });
        stream.held = shown.split_off(from);
        if shown.is_empty() {
            return None;
        }
        stream.blank_line = !stream.held.is_empty() || ends_blank(&shown, stream.blank_line);
        chunk.chunk = shown;
        Some(chunk)
    }

    /// The words `message` holds back, to show now that a call or a block
    /// starts after them: every block's, or, given the order of the block
    /// that starts, those of the blocks before it. Words after a call start
    /// a new part, so a closing line may begin there again.
    pub(super) fn release(&mut self, message: &str, before: Option<u32>) -> Vec<DisplayChunk> {
        let mut released = Vec::new();
        for ((key, order), stream) in &mut self.streams {
            if key != message
                || matches!((before, order), (Some(before), Some(order)) if *order >= before)
            {
                continue;
            }
            stream.blank_line = true;
            if stream.held.is_empty() {
                continue;
            }
            released.push(DisplayChunk {
                session_id: stream.session_id.clone(),
                message_id: key.clone(),
                chunk: std::mem::take(&mut stream.held),
                part_type: DisplayPartType::Text,
                order: *order,
            });
        }
        released.sort_by_key(|chunk| chunk.order);
        released
    }

    /// `message` is stored: what it holds is its closing line or a line its
    /// stored row shows, never live words.
    pub(super) fn drop_message(&mut self, message: &str) {
        self.streams.retain(|(key, _), _| key != message);
    }

    /// The live words are gone, or the run ended.
    pub(super) fn clear(&mut self) {
        self.streams.clear();
    }
}

/// Where the words of `text` to hold back start: the start of its last
/// non-blank line, when that line could still be the closing line for
/// `word`, or a line that is one followed only by blank text; otherwise its
/// end. `blank_line` says whether `text` continues a blank line.
fn hold_from(text: &str, blank_line: bool, word: &str) -> usize {
    let content = text.trim_end();
    if content.is_empty() {
        return text.len();
    }
    let line = content.rfind('\n').map_or(0, |at| at + 1);
    if line == 0 && !blank_line {
        return text.len();
    }
    let ended = text[content.len()..].contains('\n');
    let could_close = if ended {
        form(&content[line..], word) == Form::Full
    } else {
        form(&text[line..], word) != Form::No
    };
    if could_close {
        line
    } else {
        text.len()
    }
}

/// Whether the line `shown` ends on is blank, given whether the line it
/// continues was.
fn ends_blank(shown: &str, blank_line: bool) -> bool {
    match shown.rfind('\n') {
        Some(at) => shown[at + 1..].trim().is_empty(),
        None => blank_line && shown.trim().is_empty(),
    }
}

#[cfg(test)]
mod tests;
