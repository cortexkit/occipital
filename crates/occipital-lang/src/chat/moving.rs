//! The line that says what the agent does now, in the open chat while it
//! works: the newest running call's words, from Chat Views' `running` fact.

use serde::{Deserialize, Serialize};

use super::words::Words;

/// What a running thing is longest shown as, in characters.
const WHAT_CHARACTERS: usize = 60;

/// The moving line's words: "Reading" and, when the call names it,
/// "display.rs" or "display.rs and 2 more".
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MovingLine {
    /// What the agent does: "Reading", or "Thinking".
    pub now: String,
    /// What it acts on, when the call names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
}

/// The moving line for the running call with `words`, or "Thinking" while no
/// call runs.
pub fn moving_line(words: Option<&Words>) -> MovingLine {
    let Some(words) = words else {
        return MovingLine {
            now: "Thinking".into(),
            what: None,
        };
    };
    let what = words.what.as_deref().map(|what| {
        let shown: String = what
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let mut shown = shown.trim().to_owned();
        if shown.chars().count() > WHAT_CHARACTERS {
            shown = shown.chars().take(WHAT_CHARACTERS - 1).collect::<String>() + "…";
        }
        match words.what_more {
            0 => shown,
            more => format!("{shown} and {more} more"),
        }
    });
    MovingLine {
        now: words.now.clone(),
        what: what.filter(|what| !what.is_empty()),
    }
}
