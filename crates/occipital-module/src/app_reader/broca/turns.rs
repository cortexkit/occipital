//! Each read's turn ends, and whether the turn sent a `say` message for those
//! whose reply method is unknown (`occipital_app_reader::turns`).
//!
//! A turn can start pages before the row that ends it, so when a read's
//! first message belongs to a turn that ends in the read with no recorded
//! method, the turn is read back from the runner until its start or
//! [`turns::READ_BACK`] messages: first the [`FIRST_STEP`] messages before
//! the read, since most turns start close by, then a window at a time. What
//! a whole turn decided is kept per run (per ending row for history with no
//! run ids), and so is how far back a turn longer than the bound was read, so
//! a chat reads each turn back once. A reply marked `say` also needs this
//! check if the final step wrote plain words instead of calling the tool.

use std::collections::{HashMap, HashSet, VecDeque};

use occipital_app_reader::turns::{self, Message};

use super::windows::range_request;
use super::*;

/// How many turns' answers are kept for a chat.
const KEPT: usize = 4_096;
/// The messages the first read back covers.
const FIRST_STEP: u64 = 100;

/// What a chat's reads learned of its turns: whether each sent a `say` message.
#[derive(Debug, Default)]
pub(super) struct TurnsSaid {
    /// The history they were read under: its counter and log identity.
    history: Option<(u64, String)>,
    said: HashMap<String, bool>,
    asked: HashSet<String>,
    completed: HashMap<String, bool>,
    order: VecDeque<String>,
    /// The oldest ordinal a turn was read back to without finding its start.
    /// Reading back no further than that can't decide it either.
    unfound: HashMap<String, u64>,
}

impl TurnsSaid {
    /// Under another history than the answers', they are dropped: a rewrite
    /// can give a turn other messages.
    fn history(&mut self, version: Option<u64>, incarnation: Option<&str>) {
        let now = version.map(|version| (version, incarnation.unwrap_or_default().to_owned()));
        if self.history != now || now.is_none() {
            self.said.clear();
            self.asked.clear();
            self.completed.clear();
            self.order.clear();
            self.unfound.clear();
            self.history = now;
        }
    }

    fn get(&self, end: &turns::End) -> Option<bool> {
        self.said.get(&key(end)).copied()
    }

    /// Whether the turn was read back at least to `ordinal` in vain.
    fn unfound_at(&self, end: &turns::End, ordinal: u64) -> bool {
        self.unfound
            .get(&key(end))
            .is_some_and(|reached| *reached <= ordinal)
    }

    /// Keep that reading the turn back to `ordinal` didn't find its start.
    fn keep_unfound(&mut self, end: &turns::End, ordinal: u64) {
        // Only turns longer than the bound are kept, so this stays small; a
        // chat with this many starts over rather than keeping an order.
        if self.unfound.len() >= KEPT {
            self.unfound.clear();
        }
        self.unfound.insert(key(end), ordinal);
    }

    fn keep(&mut self, end: &turns::End, said: bool) {
        let key = key(end);
        if self.said.insert(key.clone(), said).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > KEPT {
            if let Some(oldest) = self.order.pop_front() {
                self.said.remove(&oldest);
                self.asked.remove(&oldest);
                self.completed.remove(&oldest);
            }
        }
    }
}

/// A turn's key: its run, or the row that ends it when it has none.
fn key(end: &turns::End) -> String {
    match &end.run {
        Some(run) => run_key(run),
        None => format!("row\u{1f}{}", end.mid),
    }
}

fn run_key(run: &str) -> String {
    format!("run\u{1f}{run}")
}

/// Whether `entries` end at the newest message of the history `head` names,
/// with no run going and the history fully taken in, so nothing can join the
/// last turn (`turns::scan`'s `settled_end`). A run state this build doesn't
/// know counts as going.
fn settled_end(head: &Head, entries: &[Value]) -> bool {
    use cortexkit_role_llm_runner::run::states;
    let newest = entries.last().and_then(|entry| entry["ordinal"].as_u64());
    let ended = head.last_run.as_ref().is_none_or(|run| {
        [
            states::COMPLETED,
            states::MAX_STEPS,
            states::BUDGET_EXHAUSTED,
            states::CONTEXT_CEILING,
            states::CANCELLED,
            states::ERROR,
            states::INTERRUPTED,
        ]
        .contains(&run.state.as_str())
    });
    newest.is_some() && newest == head.last_ordinal && ended && !head.history_intake
}

/// The messages of `entries` with the rows built from them. An entry whose
/// row a read leaves out still counts, as neither the person's nor a reply.
pub(super) fn messages(entries: &[Value], rows: &[Row]) -> Vec<Message> {
    let displays: HashMap<&str, &Value> = rows
        .iter()
        .map(|row| (row.mid.as_str(), &row.display))
        .collect();
    entries
        .iter()
        .filter_map(|entry| {
            let display = entry["mid"]
                .as_str()
                .and_then(|mid| displays.get(mid).copied())
                .unwrap_or(&Value::Null);
            Message::new(entry, display)
        })
        .collect()
}

impl BrocaSource {
    /// Mark each row of `rows` that ends a turn, and whether the turn sent a
    /// `say` message where its method is unknown and the whole turn was read.
    /// `entries` are the
    /// rows' entries, oldest first, read under `head`; `at_start` says the
    /// first is the history's first. `ahead` are the messages after them, as far
    /// as the read went, which can say that a turn is over. A turn the runner
    /// can't be read back for now, or longer than the bound, gets its end mark
    /// alone.
    pub(super) async fn mark_turns(
        &self,
        head: &Head,
        rows: &mut [Row],
        entries: &[Value],
        ahead: Vec<Message>,
        at_start: bool,
    ) {
        let settled_end = ahead.is_empty() && settled_end(head, entries);
        let ours: HashSet<String> = rows.iter().map(|row| row.mid.clone()).collect();
        let mut messages = messages(entries, rows);
        messages.extend(ahead);
        // What comes after was read for the turns of these rows only.
        let scan_for = |messages: &[Message], at_start: bool| {
            let mut scan = turns::scan(messages, at_start, settled_end);
            scan.ends.retain(|end| ours.contains(&end.mid));
            scan
        };
        let mut scan = scan_for(&messages, at_start);
        self.turns_said
            .guard()
            .history(head.history_version, head.incarnation.as_deref());
        self.mark_said(rows, &messages, &scan.said);
        if scan.ends.is_empty() {
            return;
        }
        let needs_turn: HashSet<String> = rows
            .iter()
            .filter(|row| {
                row.display
                    .get(occipital_app_reader::reply_method::REPLY_METHOD)
                    .and_then(occipital_app_reader::reply_method::method)
                    .is_none()
                    || turns::plain_candidate(&row.display)
            })
            .map(|row| row.mid.clone())
            .collect();
        let mut first = entries
            .first()
            .and_then(|entry| entry["ordinal"].as_u64())
            .unwrap_or(FIRST_ORDINAL);
        // As far back as this read may go for a turn's start.
        let bound = first.saturating_sub(turns::READ_BACK).max(FIRST_ORDINAL);
        let undecided = |scan: &turns::Scan| {
            let kept = self.turns_said.guard();
            scan.ends.iter().any(|end| {
                end.said.is_none() && needs_turn.contains(&end.mid) && !kept.unfound_at(end, bound)
            })
        };
        self.fill_kept(&mut scan);
        let mut read = 0;
        let mut at_start = at_start;
        while scan.open_at_start && undecided(&scan) && !at_start && read < turns::READ_BACK {
            let step = if read == 0 { FIRST_STEP } else { READ_LIMIT };
            let from = first
                .saturating_sub(step.min(turns::READ_BACK - read))
                .max(FIRST_ORDINAL);
            let Ok(earlier) = self.read_back(head, from, first, entries).await else {
                break;
            };
            read += first - from;
            first = from;
            at_start = from <= FIRST_ORDINAL;
            messages.splice(0..0, earlier);
            scan = scan_for(&messages, at_start);
            self.fill_kept(&mut scan);
        }
        if read > 0 {
            self.mark_said(rows, &messages, &scan.said);
        }
        let out_of_reach = scan.open_at_start && !at_start && first <= bound;
        let asked: HashSet<_> = messages
            .iter()
            .filter(|m| m.asked)
            .filter_map(|m| m.run.as_deref())
            .collect();
        for end in &scan.ends {
            let question = {
                let mut kept = self.turns_said.guard();
                match end.said {
                    Some(said) => kept.keep(end, said),
                    None if out_of_reach => kept.keep_unfound(end, first),
                    None => {}
                }
                end.run.as_deref().is_some_and(|run| {
                    if asked.contains(run) {
                        if end.said.is_some() {
                            kept.asked.insert(run_key(run));
                        }
                        true
                    } else {
                        kept.asked.contains(&run_key(run))
                    }
                })
            };
            if let Some(row) = rows.iter_mut().find(|row| row.mid == end.mid) {
                turns::mark(&mut row.display, end.said);
                if !question && end.said == Some(false) && turns::plain_candidate(&row.display) {
                    if let Some(run) = &end.run {
                        if self.completed_turn(head, run).await {
                            turns::mark_plain_answer(&mut row.display);
                        }
                    }
                }
            }
        }
    }

    /// `final` also ends cancelled and failed runs. Never promote work notes
    /// on that evidence alone, or when no matching run record is available.
    async fn completed_turn(&self, head: &Head, run: &str) -> bool {
        if let Some(last) = head.last_run.as_ref().filter(|last| last.run_id == run) {
            return last.state == "completed";
        }
        let key = run_key(run);
        if let Some(completed) = self.turns_said.guard().completed.get(&key) {
            return *completed;
        }
        if !self
            .declares(cortexkit_role_llm_runner::capabilities::RUN_STATUS)
            .await
        {
            return false;
        }
        let Ok(answer) = self
            .remote_read(ReadOp::Status, json!({"run_id": run}))
            .await
        else {
            return false;
        };
        let complete = match answer["state"].as_str() {
            Some("completed") => true,
            Some(
                "error" | "cancelled" | "interrupted" | "budget_exhausted" | "context_ceiling"
                | "max_steps",
            ) => false,
            _ => return false,
        };
        let mut kept = self.turns_said.guard();
        if kept.said.contains_key(&key)
            && kept.history
                == head
                    .history_version
                    .map(|v| (v, head.incarnation.clone().unwrap_or_default()))
        {
            kept.completed.insert(key, complete);
        }
        complete
    }

    /// Mark the rows of turns that sent a `say` message: those in `said`, and those
    /// of a run that a later page decided already.
    fn mark_said(&self, rows: &mut [Row], messages: &[Message], said: &[String]) {
        let said: HashSet<&str> = said.iter().map(String::as_str).collect();
        let kept = self.turns_said.guard();
        let of_run = |message: &&Message| {
            let run = message.run.as_deref();
            message.reply && run.is_some_and(|run| kept.said.get(&run_key(run)) == Some(&true))
        };
        let later = messages.iter().filter(of_run);
        let later: HashSet<&str> = later.map(|message| message.mid.as_str()).collect();
        for row in rows {
            if said.contains(row.mid.as_str()) || later.contains(row.mid.as_str()) {
                turns::mark_said(&mut row.display);
            }
        }
    }

    /// Decide the open ends of `scan` from what was kept.
    fn fill_kept(&self, scan: &mut turns::Scan) {
        let kept = self.turns_said.guard();
        for end in scan.ends.iter_mut().filter(|end| end.said.is_none()) {
            end.said = kept.get(end);
        }
    }

    /// The messages from ordinal `from` up to `to`, read under `head`, with
    /// the `say` messages their rows hold. A call's result can be stored past
    /// `to`, so the rows are built with `after`, the read's own entries, after
    /// them: a `say` call answered there is a message.
    async fn read_back(
        &self,
        head: &Head,
        from: u64,
        to: u64,
        after: &[Value],
    ) -> Result<Vec<Message>, ReadError> {
        let describe = self.describe().await;
        let mut entries = Vec::new();
        let mut next = from;
        while next < to {
            let request = range_request(describe.as_deref(), next, (to - next).min(READ_LIMIT));
            let value = self.remote_read(ReadOp::Read, json_of(&request)?).await?;
            let page = RawPage::read(value)?;
            if !page.agrees_with(head) {
                return Err(unstable());
            }
            if page.next_from_ordinal.is_some_and(|cursor| cursor <= next) {
                return Err(invalid("session.read repeated its cursor"));
            }
            entries.extend(page.messages.into_iter().filter(|entry| {
                entry["ordinal"]
                    .as_u64()
                    .is_some_and(|ordinal| ordinal >= next && ordinal < to)
            }));
            let Some(cursor) = page.next_from_ordinal else {
                break;
            };
            next = cursor;
        }
        let earlier = entries.len();
        entries.extend(after.iter().cloned());
        let mut rows = self.rows(&entries, false, &[])?;
        self.settle_say(&mut rows, &entries).await;
        Ok(messages(&entries[..earlier], &rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_kept_per_run_and_dropped_with_the_history() {
        let mut kept = TurnsSaid::default();
        kept.history(Some(7), Some("inc-a"));
        let end = turns::End {
            mid: "m9".into(),
            run: Some("run_1".into()),
            said: None,
        };
        kept.keep(&end, true);
        let other_row = turns::End {
            mid: "m12".into(),
            ..end.clone()
        };
        assert_eq!(kept.get(&other_row), Some(true));
        kept.history(Some(7), Some("inc-a"));
        assert_eq!(kept.get(&end), Some(true));
        kept.history(Some(8), Some("inc-a"));
        assert_eq!(kept.get(&end), None);
    }

    #[test]
    fn only_the_newest_answers_are_kept() {
        let mut kept = TurnsSaid::default();
        for at in 0..KEPT + 3 {
            let end = turns::End {
                mid: format!("m{at}"),
                run: None,
                said: None,
            };
            kept.keep(&end, false);
        }
        assert_eq!(kept.said.len(), KEPT);
        assert!(!kept.said.contains_key("row\u{1f}m0"));
    }

    #[test]
    fn a_turn_read_back_in_vain_is_read_again_only_when_that_could_reach_further() {
        let mut kept = TurnsSaid::default();
        kept.history(Some(7), Some("inc-a"));
        let end = turns::End {
            mid: "m9".into(),
            run: Some("run_1".into()),
            said: None,
        };
        assert!(!kept.unfound_at(&end, 500));
        kept.keep_unfound(&end, 500);
        assert!(kept.unfound_at(&end, 500));
        assert!(kept.unfound_at(&end, 540));
        assert!(!kept.unfound_at(&end, 460));
        kept.history(Some(8), Some("inc-a"));
        assert!(!kept.unfound_at(&end, 500));
    }
}
