//! A module draining for a restart, as a catalog reader should see it.
//!
//! While a module restarts, the daemon's catalog lists it as `restarting`, or
//! `starting`, with the roles, capabilities and version from the HELLO message
//! it last registered with, but without what the daemon vouches for once it
//! runs: `nonce_verified`, its build (`provenance`) and `ready`. They come back on its next `running`
//! entry. A reader that takes such an entry at face value treats the module as
//! gone, or unverified, for the whole drain: a call hand-off from the voice
//! module would lose its mark on the pages served meanwhile (and the apps keep
//! those pages until the chat's version moves), and a module's commands would
//! leave the list.
//!
//! [`Drains`] keeps each module's last `running` entry and stands it in for a
//! `restarting` or `starting` one. A module first heard while restarting has no
//! kept entry and is taken as listed. A stopped, disabled or failed module, or
//! one no longer listed, loses its kept entry. Nothing kept ever authorizes a
//! call: calls still go through a route the daemon opens.

use std::collections::HashMap;

use subc_client_rs::{CatalogEntry, CatalogState};

#[derive(Default)]
pub struct Drains(HashMap<String, CatalogEntry>);

impl Drains {
    /// `listed` as a reader should take it: each restarting or starting module
    /// as its last `running` entry, when one is kept.
    pub fn standing(&mut self, listed: Vec<CatalogEntry>) -> Vec<CatalogEntry> {
        let present: std::collections::HashSet<String> =
            listed.iter().map(|entry| entry.module_id.clone()).collect();
        self.0.retain(|module, _| present.contains(module));
        listed
            .into_iter()
            .map(|entry| match &entry.state {
                None | Some(CatalogState::Running) => {
                    self.0.insert(entry.module_id.clone(), entry.clone());
                    entry
                }
                Some(CatalogState::Starting | CatalogState::Restarting) => {
                    self.0.get(&entry.module_id).cloned().unwrap_or(entry)
                }
                Some(_) => {
                    self.0.remove(&entry.module_id);
                    entry
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A catalog entry for `module` in `state`; a running one carries the
    /// daemon's marks, as `catalog-state-v1` shows them.
    fn entry(module: &str, state: &str) -> CatalogEntry {
        let mut entry = json!({"module_id": module, "state": state, "roles": [],
            "control_ops": [], "module_version": "0.1.0", "ready": false});
        if state == "running" {
            entry["ready"] = json!(true);
            entry["nonce_verified"] = json!(true);
            entry["provenance"] = json!({"build_git_sha": "abc123"});
        }
        serde_json::from_value(entry).unwrap()
    }

    fn marks(entry: &CatalogEntry) -> (bool, bool, Option<String>) {
        (
            entry.ready,
            entry.nonce_verified,
            entry
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.build_git_sha.clone()),
        )
    }

    /// Through a drain the module keeps its last running entry's marks; a
    /// module first heard restarting gets none; a stopped one loses them, so a
    /// later restart doesn't bring them back.
    #[test]
    fn a_draining_module_keeps_its_last_running_marks() {
        let mut drains = Drains::default();
        let running = (true, true, Some("abc123".to_owned()));
        let bare = (false, false, None);
        assert_eq!(
            marks(&drains.standing(vec![entry("voice", "running")])[0]),
            running
        );
        for state in ["restarting", "starting"] {
            assert_eq!(
                marks(&drains.standing(vec![entry("voice", state)])[0]),
                running,
                "{state}"
            );
        }
        assert_eq!(
            marks(&drains.standing(vec![entry("new", "restarting")])[0]),
            bare
        );
        assert_eq!(
            marks(&drains.standing(vec![entry("voice", "stopped")])[0]),
            bare
        );
        assert_eq!(
            marks(&drains.standing(vec![entry("voice", "restarting")])[0]),
            bare
        );
    }

    /// A module no longer listed loses its kept entry.
    #[test]
    fn an_unlisted_module_is_forgotten() {
        let mut drains = Drains::default();
        drains.standing(vec![entry("voice", "running")]);
        drains.standing(Vec::new());
        assert!(!drains.standing(vec![entry("voice", "restarting")])[0].nonce_verified);
    }
}
