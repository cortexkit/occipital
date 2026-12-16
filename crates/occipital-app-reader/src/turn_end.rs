//! The word that only ends a turn.
//!
//! An agent that talks to the person through `say` has already said
//! everything by the time its turn ends, yet a turn still has to end with
//! some text. Its plan tells it to end such a turn with one fixed word, and
//! carries that word as display data (runner contract §9.27,
//! `turn_end_word`). A reply part that is only that word is marked
//! [`ENDS_TURN`], so both apps hide it by this one rule instead of each
//! matching words of its own.
//!
//! The part marked is a reply's last drawn part when it is text whose whole
//! text, trimmed, is the word. A reply that goes on to call a tool after its
//! text hasn't ended its turn, and a text that holds the word among other
//! words is an ordinary reply.

use serde_json::{json, Value};

/// The mark on a reply part that only ends the turn.
pub const ENDS_TURN: &str = "endsTurn";

/// The longest word a plan may carry, in bytes (§9.27).
const LONGEST_WORD: usize = 32;

/// The index and text of the part `display` may end a turn with: an
/// assistant row's last part, passing over reasoning and blank text, when
/// it is text short enough to be a plan's word.
fn closing_text(display: &Value) -> Option<(usize, &str)> {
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
    let text = part["text"].as_str()?;
    (text.trim().len() <= LONGEST_WORD).then_some((index, text))
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// Whether `display` could be marked: only then is the plan's word needed.
pub fn could_end_turn(display: &Value) -> bool {
    closing_text(display).is_some()
}

/// Mark the part of `display` that only ends its turn with `word`, if any.
pub fn mark(display: &mut Value, word: &str) {
    let Some((index, text)) = closing_text(display) else {
        return;
    };
    if text.trim() == word {
        display["parts"][index][ENDS_TURN] = json!(true);
    }
}

#[cfg(test)]
mod tests;
