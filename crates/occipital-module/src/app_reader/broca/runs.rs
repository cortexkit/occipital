//! Which run each message belongs to, as the runner attributes it
//! (`run: {run_id, episode, final}`, llm-runner §6). The chat list groups a
//! turn's entries by it.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

/// How many messages a source keeps runs for, newest first. More than any read
/// takes at once.
const KEPT: usize = 4096;

/// The run of each message a source has read, by the message's id.
#[derive(Debug, Default)]
pub(super) struct Runs {
    /// The history the notes were read under: its counter and log identity.
    history: Option<(u64, String)>,
    by_ordinal: BTreeMap<u64, String>,
    runs: HashMap<String, String>,
}

impl Runs {
    /// The history a head read found. Under another than the notes', they
    /// are dropped: a rewrite can give an ordinal another message, or none.
    pub(super) fn history(&mut self, version: u64, incarnation: &str) {
        let same = self
            .history
            .as_ref()
            .is_some_and(|(held, log)| *held == version && log == incarnation);
        if !same {
            self.by_ordinal.clear();
            self.runs.clear();
            self.history = Some((version, incarnation.to_owned()));
        }
    }

    pub(super) fn note(&mut self, entries: &[Value]) {
        for entry in entries {
            let (Some(mid), Some(ordinal)) = (entry["mid"].as_str(), entry["ordinal"].as_u64())
            else {
                continue;
            };
            if let Some(old) = self.by_ordinal.insert(ordinal, mid.to_owned()) {
                self.runs.remove(&old);
            }
            if let Some(run) = entry["run"]["run_id"].as_str() {
                self.runs.insert(mid.to_owned(), run.to_owned());
            }
        }
        while self.by_ordinal.len() > KEPT {
            if let Some((_, mid)) = self.by_ordinal.pop_first() {
                self.runs.remove(&mid);
            }
        }
    }

    /// The run the message `mid` belongs to.
    pub(super) fn run_of(&self, mid: &str) -> Option<String> {
        self.runs.get(mid).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(ordinal: u64, run: Option<&str>) -> Value {
        let mut entry = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal});
        if let Some(run) = run {
            entry["run"] = json!({"run_id": run, "episode": "e1", "final": false});
        }
        entry
    }

    #[test]
    fn a_message_has_the_run_of_its_newest_read() {
        let mut runs = Runs::default();
        runs.history(7, "inc-a");
        runs.note(&[entry(1, None), entry(2, Some("r1"))]);
        assert_eq!(runs.run_of("m1"), None);
        assert_eq!(runs.run_of("m2").as_deref(), Some("r1"));
        runs.note(&[entry(2, Some("r2"))]);
        assert_eq!(runs.run_of("m2").as_deref(), Some("r2"));
        runs.history(7, "inc-a");
        assert!(runs.run_of("m2").is_some());
        runs.history(8, "inc-a");
        assert_eq!(runs.run_of("m2"), None);
    }

    #[test]
    fn only_the_newest_messages_are_kept() {
        let mut runs = Runs::default();
        let entries: Vec<Value> = (0..KEPT as u64 + 10)
            .map(|ordinal| entry(ordinal, Some("r1")))
            .collect();
        runs.note(&entries);
        assert_eq!((runs.by_ordinal.len(), runs.runs.len()), (KEPT, KEPT));
        assert_eq!(runs.run_of("m0"), None);
    }
}
