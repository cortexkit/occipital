//! A different computer's backup must not replace this computer's quick chats.
//! Ownership is known only after Agent Coordination starts. The paths to the
//! outgoing databases stay outside backups and go away on Undo.

use serde::{Deserialize, Serialize};
use serde_json::Value;
mod merge;
mod outgoing;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Default)]
pub(crate) struct Gate {
    pending: Arc<AtomicBool>,
    task: std::sync::OnceLock<tokio::task::JoinHandle<()>>,
}

impl Drop for Gate {
    fn drop(&mut self) {
        if let Some(task) = self.task.get() {
            task.abort();
        }
    }
}

impl Gate {
    pub(crate) fn waiting(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    pub(crate) fn problem(&self) -> Option<&'static str> {
        if !self.waiting() {
            return None;
        }
        if self.task.get().is_none_or(|task| task.is_finished()) {
            Some("Quick sessions could not be restored. Restart Chat Views to try again.")
        } else {
            Some("Quick sessions are unavailable until Chat Views can verify the local copies with Agent Coordination.")
        }
    }

    pub(crate) fn hold(&self, params: &Value) -> bool {
        if !self.waiting() {
            return false;
        }
        let is_quick = |v: &Value| v["session"].as_str().is_some_and(merge::quick);
        is_quick(params)
            || is_quick(&params["subject"])
            || params["chats"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(is_quick))
    }

    pub(crate) fn arm(&self, home: &Path) -> Result<(), crate::Error> {
        self.pending
            .store(pending(home)?.is_some(), Ordering::Release);
        Ok(())
    }

    pub(crate) fn start(
        self: &Arc<Self>,
        home: PathBuf,
        stores: Arc<crate::moves::Stores>,
        calls: Arc<crate::display::daemon::DaemonCalls>,
    ) {
        if !self.waiting() {
            return;
        }
        self.task.get_or_init(|| {
            let pending = self.pending.clone();
            tokio::spawn(async move {
                let mut delay = 10;
                loop {
                    if reconcile(&home, &stores, &calls).await.is_ok() {
                        pending.store(false, Ordering::Release);
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(300);
                }
            })
        });
    }
}

async fn reconcile(
    home: &Path,
    stores: &Arc<crate::moves::Stores>,
    calls: &crate::display::daemon::DaemonCalls,
) -> Result<(), crate::Error> {
    let Some(mut state) = pending(home)? else {
        return Ok(());
    };
    let now = crate::display::store::now_ms();
    if state.forget_paths(now) {
        save(home, &state)?;
    }
    // If the owner declined a later exchange it still knows the preceding
    // one. Only an explicit unknown run lets us try that earlier decision.
    let mut selected = None;
    for (index, source) in state.outgoing.iter().enumerate() {
        let request = serde_json::json!({
            "method":"session.kept_on_restore", "params":{"restore_run":source.run}
        });
        let target = subc_protocol::RouteTarget::ManagementSurface {
            module_id: "prefrontal".into(),
        };
        match calls
            .call(target, "quick-session-restore", &request, None)
            .await
        {
            Ok(reply) => {
                state.run = source.run.clone();
                selected = Some((index, state.select(&reply)?));
                break;
            }
            Err(e) if e.code.as_deref() == Some("unknown_restore_run") => continue,
            Err(_) => return Err("session list unavailable".into()),
        }
    }
    let home = home.to_owned();
    let stores = stores.clone();
    tokio::task::spawn_blocking(move || {
        let now = crate::display::store::now_ms();
        let files = stores.files();
        state.apply_selection(&home, &files, now, selected)?;
        fs::remove_file(home.join(FILE))?;
        crate::durable::sync_dir(&home)?;
        Ok::<(), crate::Error>(())
    })
    .await??;
    Ok(())
}
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "pending-quick-sessions.json";
const MAX_AGE: i64 = 30 * 24 * 60 * 60 * 1000;
const FILES: [&str; 6] = [
    "store.db",
    crate::display::store::OLD_FILE,
    crate::display::store::OLD_DETAILS_FILE,
    crate::notices::FILE,
    crate::display::store::DETAILS_FILE,
    crate::display::store::FILE,
];

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct CopyFile {
    volume: u64,
    index: u64,
    bytes: u64,
}

impl CopyFile {
    fn identify(path: &Path) -> io::Result<Self> {
        if !fs::symlink_metadata(path)?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let file = fs::File::open(path)?;
        let (volume, index) = occipital_files::files::volume_identity(&file)?;
        Ok(Self {
            volume,
            index,
            bytes: file.metadata()?.len(),
        })
    }
}

#[derive(Serialize, Deserialize, Debug)]
struct Outgoing {
    root: PathBuf,
    restored: i64,
    run: String,
    files: BTreeMap<String, CopyFile>,
}

#[derive(Serialize, Deserialize, Debug)]
struct Pending {
    run: String,
    outgoing: Vec<Outgoing>,
    forgotten: BTreeSet<String>,
}

impl Pending {
    // Keep the run and its position, never the expired path. Removing the
    // oldest slot would promote an unmerged backup to the original computer.
    fn forget_paths(&mut self, now: i64) -> bool {
        let mut changed = false;
        for old in &mut self.outgoing {
            if old.root.as_os_str().is_empty() {
                continue;
            }
            if old.restored.saturating_add(MAX_AGE) <= now
                || matches!(fs::symlink_metadata(&old.root),Err(e) if e.kind()==io::ErrorKind::NotFound)
            {
                old.root.clear();
                old.files.clear();
                changed = true;
            }
        }
        changed
    }
}

fn real_folder(root: &Path) -> bool {
    root.is_absolute()
        && root
            .components()
            .all(|c| !matches!(c, std::path::Component::ParentDir))
        && root.ancestors().all(|p| {
            let Ok(meta) = fs::symlink_metadata(p) else {
                return false;
            };
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return false;
                }
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.uid() != 0 && meta.uid() != rustix::process::geteuid().as_raw() {
                    return false;
                }
            }
            meta.is_dir()
        })
}

fn pending(root: &Path) -> Result<Option<Pending>, crate::Error> {
    let path = root.join(FILE);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= 16 * 1024 * 1024 => {
            Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        _ => Err("invalid quick session handoff".into()),
    }
}

fn save(root: &Path, state: &Pending) -> Result<(), crate::Error> {
    let staged = root.join(format!(".{FILE}.new"));
    match fs::remove_file(&staged) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let mut file = crate::app_reader::uploads::destination::create_private_file(&staged)?;
    file.write_all(&serde_json::to_vec(state)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(staged, root.join(FILE))?;
    crate::durable::sync_dir(root)?;
    Ok(())
}

pub(super) fn remember(root: &Path, note: &Value, restored: i64) -> Result<(), crate::Error> {
    if note["this_computer"] == true {
        return Ok(());
    }
    let Some(undo) = note["undo"].as_str().map(Path::new) else {
        return Ok(());
    };
    let run = note["restore_run"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing restore run")?;
    if !real_folder(undo) || undo == root {
        return Err("invalid outgoing folder".into());
    }
    let mut files = BTreeMap::new();
    for name in FILES {
        for path in [name.to_owned(), format!("{name}-wal")] {
            match CopyFile::identify(&undo.join(&path)) {
                Ok(id) => {
                    files.insert(path, id);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
    }
    let mut outgoing = vec![Outgoing {
        root: undo.to_owned(),
        restored,
        run: run.to_owned(),
        files,
    }];
    let mut forgotten = BTreeSet::new();
    if let Some(mut old) = pending(undo)? {
        old.forget_paths(restored);
        forgotten = old.forgotten;
        outgoing.extend(old.outgoing.into_iter().filter(|older| older.run != run));
    }
    save(
        root,
        &Pending {
            run: run.to_owned(),
            outgoing,
            forgotten,
        },
    )
}

#[derive(Deserialize)]
struct Session {
    runner: String,
    harness: String,
    session: String,
}

#[derive(Deserialize)]
struct Selection {
    restore_run: String,
    this_computer: bool,
    kept: Vec<Session>,
    suppressed: Vec<Session>,
}

impl Pending {
    fn select(&self, reply: &Value) -> Result<(BTreeSet<String>, BTreeSet<String>), crate::Error> {
        let selection: Selection = serde_json::from_value(reply["result"].clone())?;
        if selection.restore_run != self.run || selection.this_computer {
            return Err("unrelated restore result".into());
        }
        let mut skip = self.forgotten.clone();
        let mut kept = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for (listed, destination) in [
            (selection.kept, &mut kept),
            (selection.suppressed, &mut skip),
        ] {
            for item in listed {
                if !merge::quick(&item.session)
                    || !crate::app_reader::resolve::served_harnesses(&item.runner)
                        .contains(&item.harness.as_str())
                    || !seen.insert(item.session.clone())
                {
                    return Err("ambiguous quick session ownership".into());
                }
                destination.insert(item.session);
            }
        }
        kept.retain(|id| !skip.contains(id));
        Ok((kept, skip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pending_gate_does_not_hold_agent_chats() {
        let gate = Gate::default();
        let quick = json!({"session":"quick-session-0123456789abcdef0123456789abcdef"});
        assert!(!gate.hold(&quick));
        assert!(gate.problem().is_none());
        gate.pending.store(true, Ordering::Release);
        assert!(gate.problem().unwrap().contains("Restart"));
        assert!(gate.hold(&json!({"subject":quick})));
        assert!(gate.hold(&quick));
        assert!(gate.hold(&json!({"chats":[quick]})));
        assert!(!gate.hold(&json!({"session":"quick-session-not-an-address"})));
        assert!(!gate.hold(&json!({"session":"agent"})));
    }

    #[test]
    fn retained_sessions_require_a_matching_run_and_forgetting_wins() {
        let cases: Value = serde_json::from_str(include_str!(
            "../../../tests/data/session-kept-on-restore-v1/samples.json"
        ))
        .unwrap();
        let mut state = Pending {
            run: "fixture-restore".into(),
            outgoing: vec![],
            forgotten: BTreeSet::new(),
        };
        let reply = &cases["kept-and-suppressed"]["reply"];
        let (kept, skip) = state.select(reply).unwrap();
        let address = |n: u32| format!("quick-session-{n:032x}");
        assert_eq!(kept, BTreeSet::from([address(1)]));
        assert_eq!(skip, BTreeSet::from([address(2), address(3)]));
        state.forgotten.insert(address(1));
        let mut invalid = reply.clone();
        invalid["result"]["kept"][0]["session"] = json!("agent-chat");
        assert!(state.select(&invalid).is_err());
        assert!(state.select(reply).unwrap().0.is_empty());
        for name in ["same-computer", "unknown-restore-run", "not-chat-views"] {
            assert!(state.select(&cases[name]["reply"]).is_err());
        }
        let mut wrong = reply.clone();
        wrong["result"]["restore_run"] = json!("other");
        assert!(state.select(&wrong).is_err());
    }

    #[test]
    fn retained_paths_survive_a_second_restore_without_mutating_undo() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let [first, second, third] = ["first", "second", "third"].map(|s| base.join(s));
        for path in [&first, &second, &third] {
            fs::create_dir(path).unwrap();
            fs::write(path.join("store.db"), b"fixture").unwrap();
        }
        let note = json!({"undo":first,"restore_run":"one"});
        remember(&second, &note, 1).unwrap();
        let before = fs::read(second.join(FILE)).unwrap();
        let next = json!({"undo":second,"restore_run":"two"});
        for _ in 0..2 {
            remember(&third, &next, 2).unwrap();
            let p = pending(&third).unwrap().unwrap();
            assert_eq!(p.outgoing.len(), 2);
            assert_eq!(p.outgoing[0].root, second);
            assert_eq!(p.outgoing[1].root, first);
            assert_eq!(fs::read(second.join(FILE)).unwrap(), before);
        }
        remember(&third, &next, MAX_AGE + 2).unwrap();
        let mut saved = pending(&third).unwrap().unwrap();
        assert_eq!(saved.outgoing.len(), 2);
        assert_eq!(saved.outgoing[1].run, "one");
        assert!(saved.outgoing[1].root.as_os_str().is_empty());
        assert!(saved.outgoing[1].files.is_empty());
        assert!(saved.forget_paths(2 * MAX_AGE + 2));
        assert_eq!(saved.outgoing[0].run, "two");
        assert!(saved.outgoing[0].root.as_os_str().is_empty());
        assert!(!saved.forget_paths(2 * MAX_AGE + 3));
    }
}
