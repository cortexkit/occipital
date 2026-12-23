//! Which messages ended their run, as the runner attributes each one
//! (`run: {run_id, episode, final}`, llm-runner §6): what `turnEnds` names
//! for an app that asks with `acceptTurnEnds`.
//!
//! A source notes the attribution of every entry it reads, so an answer can
//! name the ends of messages it covers without returning them, such as a held
//! row whose run just ended under a `matched` claim. Only a run's newest
//! message changes, from `final: false` to `true` when its end is stored, and
//! every read of the newest messages notes it again.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

/// How many messages a source keeps attributions for, newest first. More than
/// any answer covers: a newest page and a claim's window are 100 messages, a
/// Simple read 500.
const KEPT: usize = 4096;

/// What a source knows of each message's run: by ordinal, its id and whether
/// it ended its run (`None` when the runner didn't attribute it).
#[derive(Debug, Default)]
pub(super) struct TurnEnds {
    /// The history the notes were read under: its counter and log identity.
    history: Option<(u64, String)>,
    by_ordinal: BTreeMap<u64, (String, Option<bool>)>,
    ordinals: HashMap<String, u64>,
    /// The run each message belongs to, where the runner says so.
    runs: HashMap<String, String>,
}

impl TurnEnds {
    /// The history a head read found. Under another than the notes', they
    /// are dropped: a rewrite can give an ordinal another message, or none.
    pub(super) fn history(&mut self, version: u64, incarnation: &str) {
        let same = self
            .history
            .as_ref()
            .is_some_and(|(held, log)| *held == version && log == incarnation);
        if !same {
            self.by_ordinal.clear();
            self.ordinals.clear();
            self.runs.clear();
            self.history = Some((version, incarnation.to_owned()));
        }
    }

    /// Note the attribution of each read entry, replacing what was noted for
    /// its ordinal.
    pub(super) fn note(&mut self, entries: &[Value]) {
        for entry in entries {
            let (Some(mid), Some(ordinal)) = (entry["mid"].as_str(), entry["ordinal"].as_u64())
            else {
                continue;
            };
            let ended = entry["run"]["final"].as_bool();
            if let Some((old, _)) = self.by_ordinal.insert(ordinal, (mid.to_owned(), ended)) {
                if old != mid {
                    self.ordinals.remove(&old);
                }
            }
            self.ordinals.insert(mid.to_owned(), ordinal);
            match entry["run"]["run_id"].as_str() {
                Some(run) => self.runs.insert(mid.to_owned(), run.to_owned()),
                None => self.runs.remove(mid),
            };
        }
        while self.by_ordinal.len() > KEPT {
            if let Some((_, (mid, _))) = self.by_ordinal.pop_first() {
                self.ordinals.remove(&mid);
                self.runs.remove(&mid);
            }
        }
    }

    /// The run the message `mid` belongs to.
    pub(super) fn run_of(&self, mid: &str) -> Option<String> {
        self.runs.get(mid).cloned()
    }

    /// The ends among `rows` and every message from `from` on, oldest first.
    /// `None` when none of them is attributed to a run.
    pub(super) fn covering(&self, rows: &HashSet<&str>, from: Option<&str>) -> Option<Vec<String>> {
        let from = from.and_then(|mid| self.ordinals.get(mid)).copied();
        let mut covered: BTreeMap<u64, (&str, Option<bool>)> = rows
            .iter()
            .filter_map(|mid| {
                let ordinal = *self.ordinals.get(*mid)?;
                let (_, ended) = self.by_ordinal.get(&ordinal)?;
                Some((ordinal, (*mid, *ended)))
            })
            .collect();
        if let Some(from) = from {
            covered.extend(
                self.by_ordinal
                    .range(from..)
                    .map(|(ordinal, (mid, ended))| (*ordinal, (mid.as_str(), *ended))),
            );
        }
        if covered.values().all(|(_, ended)| ended.is_none()) {
            return None;
        }
        Some(
            covered
                .into_values()
                .filter(|(_, ended)| *ended == Some(true))
                .map(|(mid, _)| mid.to_owned())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(ordinal: u64, mid: &str, ended: Option<bool>) -> Value {
        let mut entry = json!({"mid": mid, "ordinal": ordinal});
        if let Some(ended) = ended {
            entry["run"] = json!({"run_id": "run_1", "episode": "e1", "final": ended});
        }
        entry
    }

    #[test]
    fn an_answer_names_the_ends_it_covers_and_a_flip_replaces_the_note() {
        let mut ends = TurnEnds::default();
        ends.note(&[
            entry(1, "m1", Some(false)),
            entry(2, "m2", Some(true)),
            entry(3, "m3", Some(false)),
            entry(4, "m4", Some(false)),
        ]);
        let rows: HashSet<&str> = ["m1", "m2"].into();
        assert_eq!(ends.covering(&rows, None), Some(vec!["m2".to_owned()]));
        // A claim from m3 returns no rows; its run hasn't ended yet.
        assert_eq!(ends.covering(&HashSet::new(), Some("m3")), Some(vec![]));
        // Its end is stored, and the next read notes it.
        ends.note(&[entry(4, "m4", Some(true))]);
        assert_eq!(
            ends.covering(&HashSet::new(), Some("m3")),
            Some(vec!["m4".to_owned()])
        );
        assert_eq!(
            ends.covering(&HashSet::new(), Some("m1")),
            Some(vec!["m2".to_owned(), "m4".to_owned()])
        );
    }

    #[test]
    fn messages_no_run_owns_are_unknown_and_a_rewrite_replaces_ids() {
        let mut ends = TurnEnds::default();
        ends.note(&[entry(1, "m1", None), entry(2, "m2", None)]);
        let rows: HashSet<&str> = ["m1", "m2"].into();
        assert_eq!(ends.covering(&rows, None), None);
        // An id this source never read is unknown too.
        assert_eq!(ends.covering(&["mX"].into(), Some("mX")), None);
        ends.note(&[entry(2, "m2b", Some(true))]);
        assert_eq!(ends.covering(&["m2"].into(), None), None);
        assert_eq!(
            ends.covering(&["m1", "m2b"].into(), None),
            Some(vec!["m2b".to_owned()])
        );
    }

    #[test]
    fn another_history_drops_the_notes() {
        let mut ends = TurnEnds::default();
        ends.history(7, "inc-a");
        ends.note(&[entry(1, "m1", Some(false)), entry(2, "m2", Some(true))]);
        ends.history(7, "inc-a");
        assert_eq!(
            ends.covering(&HashSet::new(), Some("m1")),
            Some(vec!["m2".to_owned()])
        );
        // The rewrite dropped m2; a read from m1 now must not name it.
        ends.history(8, "inc-a");
        ends.note(&[entry(1, "m1", Some(true))]);
        assert_eq!(
            ends.covering(&HashSet::new(), Some("m1")),
            Some(vec!["m1".to_owned()])
        );
        ends.history(8, "inc-b");
        assert_eq!(ends.covering(&HashSet::new(), Some("m1")), None);
    }

    #[test]
    fn only_the_newest_messages_are_kept() {
        let mut ends = TurnEnds::default();
        let entries: Vec<Value> = (0..KEPT as u64 + 10)
            .map(|ordinal| entry(ordinal, &format!("m{ordinal}"), Some(true)))
            .collect();
        ends.note(&entries);
        assert_eq!(ends.by_ordinal.len(), KEPT);
        assert_eq!(ends.ordinals.len(), KEPT);
        assert!(!ends.ordinals.contains_key("m0"));
    }
}
