//! Where each turn ends, and whether it sent a `say` message.
//!
//! A reply's method says how it was meant to reach the person
//! ([`crate::reply_method`]). When a turn's method is unknown, the plain text
//! of its last row is the answer to the person only when the turn sent no
//! `say` message. So a row that ends a turn is marked, and one whose method
//! is unknown also says whether its turn sent a `say` message, once the whole
//! turn was read. Without that second mark it's undecided, never "no".
//!
//! A turn is a run, as the runner attributes each message to one
//! (`run: {run_id, final}`, llm-runner §6): its row is the message the runner
//! marks as ending the run. History imported from another source, as when an
//! agent changes to another harness, can have no
//! run ids. There a turn runs from a person's message to the last reply
//! before the next person's message or the next message of a run. A message a
//! module sent starts one, too, when no turn goes on: at the history's start,
//! or after a reply that called no tool, which ended its turn. It is known
//! to have ended once that next message is read, or once the history ends on
//! it with no run going, since nothing can join it then.
//!
//! [`scan`] finds the turns in a stretch of history; the module reads further
//! back while a turn crosses the stretch's start.

use occipital_lang::chat::who::{self, Speaker};
use serde_json::Value;

/// The marks on a row that ends a turn, and on one whose turn's method is
/// unknown whether it sent a `say` message, which tell a turn's final answer
/// from its notes. They never reach the apps
/// ([`crate::simple::clear_ask_marks`] removes them).
pub(crate) const TURN_FINAL: &str = "_turnFinal";
pub(crate) const SAID: &str = "_turnSaid";
pub(crate) const PLAIN_ANSWER: &str = "_plainAnswer";

/// A final reply written under a message-tool plan may itself be the answer.
/// Check only after removing the closing line. A step that called a tool is
/// not a plain answer, even when it also contains progress notes.
pub fn plain_candidate(display: &Value) -> bool {
    display["replyMethod"] == "say"
        && display["parts"].as_array().is_some_and(|parts| {
            parts
                .iter()
                .all(|p| matches!(p["type"].as_str(), Some("reasoning" | "text")))
                && parts.iter().any(|p| {
                    p["type"] == "text" && p["text"].as_str().is_some_and(|s| !s.trim().is_empty())
                })
        })
}

/// The caller verified that the run completed without sending a message or question.
pub fn mark_plain_answer(display: &mut Value) {
    display[PLAIN_ANSWER] = Value::Bool(true);
}

/// The most messages read back from a stretch's start to find where a turn
/// started. A longer turn stays undecided.
pub const READ_BACK: u64 = 2_000;

/// One message of a stretch of history, as [`scan`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub mid: String,
    /// The run the runner attributes the message to, when it names one.
    pub run: Option<String>,
    /// Whether the runner marks it as its run's last message.
    pub ends_run: bool,
    /// Whether it is the person's own message.
    pub person: bool,
    /// Whether it is a reply.
    pub reply: bool,
    /// Whether its row holds a `say` message.
    pub said: bool,
    /// Whether this step filed a question for the person.
    pub asked: bool,
    /// Whether it is a reply that called a tool, so its turn went on.
    pub calls: bool,
    /// Whether a module sent it.
    pub sent: bool,
}

impl Message {
    /// The message read from a stored entry (`run` beside its body) and the
    /// row built from it.
    pub fn new(entry: &Value, display: &Value) -> Option<Self> {
        let mid = entry["mid"].as_str()?.to_owned();
        let run = entry["run"]["run_id"].as_str().map(str::to_owned);
        let parts = display["parts"].as_array();
        Some(Self {
            mid,
            ends_run: run.is_some() && entry["run"]["final"].as_bool() == Some(true),
            run,
            person: who::speaker(display, false) == Speaker::Person,
            reply: display["role"] == "assistant",
            said: parts.is_some_and(|parts| parts.iter().any(|part| part["type"] == "message")),
            asked: parts.is_some_and(|parts| parts.iter().any(crate::simple::files_ask)),
            calls: parts.is_some_and(|parts| {
                let mut kinds = parts.iter().map(|part| part["type"].as_str());
                kinds.any(|kind| matches!(kind, Some("message" | "tool")))
            }),
            sent: ["notice", "sentBy", "speaksFor"]
                .iter()
                .any(|mark| display.get(*mark).is_some()),
        })
    }
}

/// A row that ends a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub mid: String,
    /// The turn's run, when it is one.
    pub run: Option<String>,
    /// Whether the turn sent a `say` message, when the stretch holds the
    /// whole turn.
    pub said: Option<bool>,
}

/// The turns found in a stretch.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Scan {
    /// Each row that ends a turn, oldest first.
    pub ends: Vec<End>,
    /// An end above belongs to the turn of the stretch's first message, which
    /// reaches back past it, so reading earlier history would decide it.
    pub open_at_start: bool,
    /// Each reply of a turn that sent a `say` message, as far as the stretch shows.
    pub said: Vec<String>,
}

/// What a message is part of.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Turn {
    Run(String),
    /// A turn with no run ids, numbered by the message that started it.
    Seed(usize),
    /// Messages with no run id before the stretch's first message that starts a
    /// turn: a turn that started before the stretch, unless the
    /// stretch starts the history.
    Leading,
    /// Messages with no run id after a run's message and before the next
    /// person's message: nothing says where their turn started.
    Orphan,
}

/// Find the turns in `messages`, oldest first. `at_start` says the first is
/// the history's first message, so nothing comes before it. `settled_end`
/// says the last is the history's newest and no run is going, so nothing can
/// join the last turn: a turn with no run ids that ends the history has then
/// ended, since a runner attributes every message a run writes to that run.
pub fn scan(messages: &[Message], at_start: bool, settled_end: bool) -> Scan {
    let mut turns = Vec::with_capacity(messages.len());
    let mut seeds = 0usize;
    let mut current = Turn::Leading;
    // Whether a turn goes on, which a module's message then joins.
    let mut goes_on = !at_start;
    for message in messages {
        current = match (&message.run, &current) {
            (Some(run), _) => Turn::Run(run.clone()),
            (None, _) if message.person || (message.sent && !goes_on) => {
                seeds += 1;
                Turn::Seed(seeds)
            }
            (None, Turn::Run(_)) => Turn::Orphan,
            (None, other) => other.clone(),
        };
        turns.push(current.clone());
        goes_on = !message.reply || message.calls;
    }
    // The first message's turn can begin before the stretch: a run that goes
    // on past it, or history with no run ids before a person's message.
    let crossing = |turn: &Turn| {
        !at_start && turns.first() == Some(turn) && matches!(turn, Turn::Run(_) | Turn::Leading)
    };
    let said_in = |turn: &Turn| {
        messages
            .iter()
            .zip(&turns)
            .any(|(message, of)| of == turn && message.said)
    };
    let mut said_turns: Vec<&Turn> = Vec::new();
    for (message, turn) in messages.iter().zip(&turns) {
        if message.said && *turn != Turn::Orphan && !said_turns.contains(&turn) {
            said_turns.push(turn);
        }
    }
    let mut scan = Scan::default();
    if !said_turns.is_empty() {
        let replies = messages
            .iter()
            .zip(&turns)
            .filter(|(message, turn)| message.reply && said_turns.contains(turn));
        scan.said = replies.map(|(message, _)| message.mid.clone()).collect();
    }
    for (at, message) in messages.iter().enumerate() {
        let turn = &turns[at];
        let end = message.reply
            && match turn {
                Turn::Run(_) => message.ends_run,
                // A turn with no run ids ends at its last reply, once the
                // next person's message or run message is read, or the
                // history ends settled.
                Turn::Seed(_) => closed_after(messages, &turns, at, settled_end),
                Turn::Leading => crossing(turn) && closed_after(messages, &turns, at, settled_end),
                Turn::Orphan => false,
            };
        if !end {
            continue;
        }
        let run = match turn {
            Turn::Run(run) => Some(run.clone()),
            _ => None,
        };
        let said = if crossing(turn) {
            scan.open_at_start = true;
            None
        } else {
            Some(said_in(turn))
        };
        scan.ends.push(End {
            mid: message.mid.clone(),
            run,
            said,
        });
    }
    scan
}

/// Whether the reply at `at` is its turn's last and the turn has ended: no
/// later reply of the same turn, and a message of another turn follows, or
/// the stretch ends the history settled (`settled_end`).
fn closed_after(messages: &[Message], turns: &[Turn], at: usize, settled_end: bool) -> bool {
    for (message, turn) in messages[at + 1..].iter().zip(&turns[at + 1..]) {
        if turn != &turns[at] {
            return true;
        }
        if message.reply {
            return false;
        }
    }
    settled_end
}

/// Mark the row `display` as a reply of a turn that sent a `say` message. It tells
/// the plain text of an agent that has no `say` any more from the work notes it
/// wrote while it had it.
pub fn mark_said(display: &mut Value) {
    display[SAID] = Value::Bool(true);
}

/// Mark the row `display` as ending a turn, with `said` when its method is
/// unknown and the whole turn was read.
pub fn mark(display: &mut Value, said: Option<bool>) {
    display[TURN_FINAL] = Value::Bool(true);
    let known = display
        .get(crate::reply_method::REPLY_METHOD)
        .and_then(crate::reply_method::method)
        .is_some();
    if let Some(said) = said.filter(|_| !known) {
        display[SAID] = Value::Bool(said);
    }
}

#[cfg(test)]
mod tests;
