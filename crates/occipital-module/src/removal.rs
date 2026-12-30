//! Chat Views' part when the person removes a project: what this computer keeps
//! for the chats chosen for deletion, in two groups the person picks apart.
//!
//! - `display`: the chats' tool cards with their output, and their notices.
//! - `send_records`: what Chat Views keeps about the messages sent to them
//!   (receipts and the waiting list). A message still being resent is never
//!   touched: removing a record never cancels a send.
//!
//! The desktop asks for a preview of the exact chats selected on this
//! computer. The preview counts each group and returns a review digest, which
//! the desktop puts in Agents and Projects' removal receipt with the groups
//! the person selected. Chat Views then works on its own, so the removal
//! finishes even if the desktop closes: it reads its receipts from Agents and
//! Projects, and once Agent Coordination says which of the reviewed chats it
//! deleted, it deletes those chats' rows in each selected group. A chat that
//! was kept (a message arrived after the review, or it is running again)
//! keeps everything. Only rows that existed when the preview was taken are
//! removed: each table's rows carry the time they were first kept, and the
//! review is the moment it counted, so rows written later stay.
//!
//! A single chat that Agent Coordination deletes takes the shorter way of
//! `chats.forget` (`forget`).

mod forget;
mod remote;
pub(crate) mod rows;
#[cfg(test)]
mod samples;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use cortexkit_store::{Migration, SqliteStore};
use occipital_app_reader::source::ReadError;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::chat_calls::ChatCalls;
use crate::display::daemon::CallFailure;
use crate::moves::payload::Session;

pub(crate) use remote::{DaemonRemote, Remote};
pub(crate) use rows::{DisplayCounts, Queued, SendCounts};

/// The preview of the chats selected for deletion on this computer.
pub const PREVIEW: &str = "chats.removal_preview";
/// How a removal stands for Chat Views' groups, read-only.
pub const STATUS: &str = "chats.removal_status";
pub const METHODS: [&str; 2] = [PREVIEW, STATUS];
/// Agent Coordination deletes a chat and what is kept here for it (`forget`). No
/// app may ask for it.
pub const FORGET: &str = "chats.forget";

/// The group ids the receipt's `selected` names, in the order replies list them.
pub const DISPLAY: &str = "display";
pub const SEND_RECORDS: &str = "send_records";

/// The most chats one preview takes; the desktop blocks a larger selection.
pub const MAX_CHATS: usize = 1_000;
const MAX_ID_BYTES: usize = 256;
/// The largest preview request: [`MAX_CHATS`] chats with the longest ids.
pub const MAX_BYTES: usize = 1024 * 1024;

/// How long a preview waits for the chats to be read before it answers that it
/// can't count yet. The reading goes on, so asking again soon succeeds. The
/// desktop waits 60 s for the answer.
const READ_FOR: Duration = Duration::from_secs(50);

/// How long a preview stays usable without a receipt naming it, and how long
/// a removal whose chats Agent Coordination hasn't settled is waited for.
pub const REVIEW_LIFETIME_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// How long a finished removal's status stays readable.
const RUN_LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How often open work is looked at again, besides when a preview wakes it.
const PASS_EVERY: Duration = Duration::from_secs(60);

/// The store chain, its own namespace, so a build without it still opens the
/// store after a rollback (it leaves these tables alone).
pub(crate) const NAMESPACE: &str = "chat_removal";
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: "
CREATE TABLE chat_removal_review (
    review_digest TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL,
    computer TEXT NOT NULL,
    reviewed_at_ms INTEGER NOT NULL,
    review TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE chat_removal_run (
    removal_id TEXT PRIMARY KEY NOT NULL,
    review_digest TEXT NOT NULL,
    started_at_ms INTEGER NOT NULL,
    answer TEXT NOT NULL,
    done INTEGER NOT NULL
) WITHOUT ROWID;",
}];

/// Bring the store's removal tables up to this build, refusing a store a newer
/// build already moved on.
pub(crate) fn migrate(store: &SqliteStore) -> Result<(), crate::Error> {
    if store.migrate(NAMESPACE, MIGRATIONS)?.store_ahead() {
        return Err("chat_removal_schema_ahead".into());
    }
    Ok(())
}

/// One chat as its runner names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chat {
    pub runner: String,
    pub harness: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
}

/// What a preview counted, kept under its digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    project_id: String,
    computer: String,
    reviewed_at_ms: i64,
    chats: Vec<Chat>,
    /// The waiting-list rows the review saw, with their state: one whose
    /// state moves on is kept, counted `changed`.
    queued: Vec<Queued>,
    display: DisplayCounts,
    send_records: SendCounts,
}

impl Review {
    fn digest(&self) -> Result<String, ReadError> {
        let bytes = serde_jcs::to_vec(&json!({"v": 1, "review": self}))
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn sessions(&self, chats: impl IntoIterator<Item = Chat>) -> BTreeSet<String> {
        chats.into_iter().map(|chat| chat.session_id).collect()
    }

    fn reply(&self, digest: &str) -> Value {
        json!({
            "reviewDigest": digest,
            "computer": self.computer,
            "projectId": self.project_id,
            "groups": [
                group_counts(DISPLAY, &self.display),
                group_counts(SEND_RECORDS, &self.send_records),
            ],
        })
    }
}

fn group_counts(group: &str, counts: &impl Serialize) -> Value {
    let mut value = serde_json::to_value(counts).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("group".into(), group.into());
    }
    value
}

/// How one group ended, or that it waits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupOutcome {
    group: String,
    selected: bool,
    state: String,
    deleted: u64,
    already_gone: u64,
    changed: u64,
    kept: u64,
}

/// A removal as Chat Views follows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunAnswer {
    removal_id: String,
    state: String,
    groups: Vec<GroupOutcome>,
}

/// The files the groups live in, Agents and Projects and Agent Coordination
/// through `remote`, and the clock.
pub struct Removal {
    stores: Arc<crate::moves::Stores>,
    remote: Arc<dyn Remote>,
    calls: Arc<ChatCalls>,
    clock: fn() -> i64,
    wake: tokio::sync::Notify,
    /// Only one pass works at a time.
    pass: tokio::sync::Mutex<()>,
    /// When Agent Coordination first answered for a run that isn't finished.
    answered: std::sync::Mutex<BTreeMap<String, tokio::time::Instant>>,
}

impl Removal {
    pub(crate) fn new(
        stores: Arc<crate::moves::Stores>,
        remote: Arc<dyn Remote>,
        calls: Arc<ChatCalls>,
        clock: fn() -> i64,
    ) -> Arc<Self> {
        Arc::new(Self {
            stores,
            remote,
            calls,
            clock,
            wake: tokio::sync::Notify::new(),
            pass: tokio::sync::Mutex::new(()),
            answered: std::sync::Mutex::default(),
        })
    }

    /// Serve one of [`METHODS`], or [`FORGET`].
    pub async fn serve(self: &Arc<Self>, method: &str, params: Value) -> Result<Value, ReadError> {
        match method {
            PREVIEW => self.preview(params).await,
            FORGET => self.forget(params).await,
            _ => self.status(params).await,
        }
    }

    /// `chats.removal_preview {projectId, chats}`: count each group for the
    /// listed chats now, keep the review, and answer its digest.
    async fn preview(self: &Arc<Self>, params: Value) -> Result<Value, ReadError> {
        let (project_id, chats) = preview_params(&params)?;
        let computer = self
            .remote
            .computer()
            .await
            .map_err(|error| ReadError::new("provider_unavailable", error.message))?
            .ok_or_else(|| {
                ReadError::new(
                    "computer_unknown",
                    "this computer's id isn't known yet; try again shortly",
                )
            })?;
        // The chats can be read only now: once the person has confirmed, Agent
        // Coordination deletes them, and nothing says any more whose the cards
        // are of the calls no app read.
        let read: Vec<Session> = chats
            .iter()
            .map(|chat| Session {
                runner: chat.runner.clone(),
                harness: chat.harness.clone(),
                session: chat.session_id.clone(),
            })
            .collect();
        self.calls
            .name(&read, READ_FOR)
            .await
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
        let reviewed_at_ms = (self.clock)();
        let sessions: BTreeSet<String> = chats.iter().map(|c| c.session_id.clone()).collect();
        let stores = self.stores.clone();
        let (display, send_records, queued) = tokio::task::spawn_blocking(move || {
            rows::count(&stores.files(), &sessions, reviewed_at_ms)
        })
        .await
        .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?
        .map_err(|error| ReadError::new("provider_unavailable", error))?;
        let review = Review {
            project_id,
            computer,
            reviewed_at_ms,
            chats,
            queued,
            display,
            send_records,
        };
        let digest = review.digest()?;
        let text = serde_json::to_string(&review)
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
        self.stores
            .store
            .with_conn_fenced(|tx| {
                tx.execute(
                    "INSERT OR IGNORE INTO chat_removal_review
                     (review_digest, project_id, computer, reviewed_at_ms, review)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        digest,
                        review.project_id,
                        review.computer,
                        reviewed_at_ms,
                        text
                    ],
                )
            })
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
        self.wake.notify_one();
        Ok(review.reply(&digest))
    }

    /// `chats.removal_status {removalId}`: how the removal stands for Chat
    /// Views' groups. It reads only.
    async fn status(&self, params: Value) -> Result<Value, ReadError> {
        let removal_id = params["removalId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES)
            .ok_or_else(|| ReadError::new("invalid_params", "removalId is required"))?
            .to_owned();
        if let Some(object) = params.as_object() {
            if let Some(member) = object.keys().find(|key| *key != "removalId") {
                return Err(ReadError::new(
                    "invalid_params",
                    format!("unknown member {member}"),
                ));
            }
        }
        let answer = self
            .stores
            .store
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT answer FROM chat_removal_run WHERE removal_id = ?1",
                    [&removal_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
        if let Some(answer) = answer {
            return serde_json::from_str(&answer)
                .map_err(|error| ReadError::new("provider_unavailable", error.to_string()));
        }
        // Not followed yet: the receipt may not exist, may name a review this
        // computer no longer holds (which no pass looks for once no review is
        // open), or may have landed since the last pass, which is woken.
        let unavailable =
            |error: CallFailure| ReadError::new("provider_unavailable", error.message);
        let state = match self.remote.computer().await.map_err(unavailable)? {
            None => "no_receipt",
            Some(computer) => {
                let receipts = self.remote.receipts().await.map_err(unavailable)?;
                let entry = receipts
                    .iter()
                    .filter(|receipt| receipt.removal_id == removal_id)
                    .flat_map(|receipt| receipt.owners.iter())
                    .find(|owner| {
                        owner.module == crate::MODULE_ID
                            && owner.computer == computer
                            && owner.scope == "this_computer"
                    });
                match entry {
                    None => "no_receipt",
                    Some(entry) => match self
                        .review(&entry.review_digest)
                        .map_err(|error| ReadError::new("provider_unavailable", error))?
                    {
                        Some(_) => {
                            self.wake.notify_one();
                            "waiting"
                        }
                        None => "review_expired",
                    },
                }
            }
        };
        Ok(json!({"removalId": removal_id, "state": state, "groups": []}))
    }

    /// Work removals until stopped: on a timer while anything is open, and at
    /// once after a preview.
    pub(crate) fn start(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let removal = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(error) = removal.pass().await {
                    tracing::debug!(%error, "project removal pass didn't finish; trying again later");
                }
                tokio::select! {
                    _ = tokio::time::sleep(PASS_EVERY) => {}
                    _ = removal.wake.notified() => {}
                }
            }
        })
    }

    /// One look at the open work: drop expired reviews and old runs, start a
    /// run for each new receipt naming one of this computer's reviews, and
    /// finish each run whose chats Agent Coordination has settled.
    pub(crate) async fn pass(&self) -> Result<(), String> {
        let _working = self.pass.lock().await;
        let now = (self.clock)();
        let (open_reviews, open_runs) = self.count_open()?;
        if open_reviews == 0 && open_runs == 0 {
            return self.prune(now);
        }
        let Some(computer) = self
            .remote
            .computer()
            .await
            .map_err(|error| error.message)?
        else {
            return Ok(());
        };
        if open_reviews > 0 {
            for receipt in self
                .remote
                .receipts()
                .await
                .map_err(|error| error.message)?
            {
                self.note_receipt(&receipt, &computer, now)?;
            }
        }
        // Only now: a computer that was off for a week has just read the receipt
        // of a removal that the person confirmed before.
        self.prune(now)?;
        // One removal that can't be finished now doesn't hold up the others.
        for (removal_id, digest, started_at_ms) in self.open_runs()? {
            if let Err(error) = self.work(&removal_id, &digest, started_at_ms).await {
                tracing::debug!(%removal_id, %error, "project removal not finished; trying again later");
            }
        }
        Ok(())
    }

    /// Drops the reviews no receipt names after their lifetime, and old runs.
    fn prune(&self, now: i64) -> Result<(), String> {
        self.stores
            .store
            .with_conn_fenced(|tx| {
                tx.execute(
                    "DELETE FROM chat_removal_review WHERE reviewed_at_ms < ?1
                     AND review_digest NOT IN (SELECT review_digest FROM chat_removal_run WHERE done = 0)",
                    [now - REVIEW_LIFETIME_MS],
                )?;
                tx.execute(
                    "DELETE FROM chat_removal_run WHERE done = 1 AND started_at_ms < ?1",
                    [now - RUN_LIFETIME_MS],
                )?;
                Ok(())
            })
            .map_err(|error| error.to_string())
    }

    /// How many reviews nothing follows yet, and how many runs aren't finished.
    fn count_open(&self) -> Result<(u64, u64), String> {
        self.stores
            .store
            .with_conn(|conn| {
                let reviews: i64 = conn.query_row(
                    "SELECT count(*) FROM chat_removal_review
                     WHERE review_digest NOT IN (SELECT review_digest FROM chat_removal_run)",
                    [],
                    |row| row.get(0),
                )?;
                let runs: i64 = conn.query_row(
                    "SELECT count(*) FROM chat_removal_run WHERE done = 0",
                    [],
                    |row| row.get(0),
                )?;
                Ok((reviews.max(0) as u64, runs.max(0) as u64))
            })
            .map_err(|error| error.to_string())
    }

    /// Start following `receipt` if it names one of this computer's reviews
    /// and isn't followed yet. An entry naming a review this computer no
    /// longer holds is answered `review_expired`, and deletes nothing.
    fn note_receipt(
        &self,
        receipt: &remote::Receipt,
        computer: &str,
        now: i64,
    ) -> Result<(), String> {
        let Some(entry) = receipt.owners.iter().find(|owner| {
            owner.module == crate::MODULE_ID
                && owner.computer == computer
                && owner.scope == "this_computer"
        }) else {
            return Ok(());
        };
        let review = self.review(&entry.review_digest)?;
        let answer = match &review {
            Some(review)
                if review.project_id == receipt.project_id && review.computer == computer =>
            {
                waiting(&receipt.removal_id, &entry.selected)
            }
            _ => RunAnswer {
                removal_id: receipt.removal_id.clone(),
                state: "review_expired".into(),
                groups: Vec::new(),
            },
        };
        let done = answer.state != "waiting";
        let text = serde_json::to_string(&answer).map_err(|error| error.to_string())?;
        self.stores
            .store
            .with_conn_fenced(|tx| {
                tx.execute(
                    "INSERT OR IGNORE INTO chat_removal_run
                     (removal_id, review_digest, started_at_ms, answer, done)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![receipt.removal_id, entry.review_digest, now, text, done],
                )
            })
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn review(&self, digest: &str) -> Result<Option<Review>, String> {
        let text = self
            .stores
            .store
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT review FROM chat_removal_review WHERE review_digest = ?1",
                    [digest],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .map_err(|error| error.to_string())?;
        text.map(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
            .transpose()
    }

    fn open_runs(&self) -> Result<Vec<(String, String, i64)>, String> {
        self.stores
            .store
            .with_conn(|conn| {
                let mut statement = conn.prepare(
                    "SELECT removal_id, review_digest, started_at_ms FROM chat_removal_run
                     WHERE done = 0 ORDER BY started_at_ms",
                )?;
                let rows = statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .map_err(|error| error.to_string())
    }

    fn answer(&self, removal_id: &str) -> Result<Option<RunAnswer>, String> {
        let text = self
            .stores
            .store
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT answer FROM chat_removal_run WHERE removal_id = ?1",
                    [removal_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .map_err(|error| error.to_string())?;
        text.map(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
            .transpose()
    }

    fn save(&self, answer: &RunAnswer) -> Result<(), String> {
        let done = answer.state != "waiting";
        let text = serde_json::to_string(answer).map_err(|error| error.to_string())?;
        self.stores
            .store
            .with_conn_fenced(|tx| {
                tx.execute(
                    "UPDATE chat_removal_run SET answer = ?2, done = ?3 WHERE removal_id = ?1",
                    params![answer.removal_id, text, done],
                )
            })
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Finish the run `removal_id` once Agent Coordination has settled which
    /// reviewed chats it deleted. Each group is saved as it finishes, so a
    /// restart part way through doesn't delete a group twice.
    async fn work(&self, removal_id: &str, digest: &str, started_at_ms: i64) -> Result<(), String> {
        let Some(mut answer) = self.answer(removal_id)? else {
            return Ok(());
        };
        let Some(review) = self.review(digest)? else {
            answer.state = "review_expired".into();
            answer.groups.clear();
            return self.save(&answer);
        };
        let settled = self
            .remote
            .deleted_chats(removal_id)
            .await
            .map_err(|error| error.message)?;
        if settled.removal_id != removal_id {
            return Err("Agent Coordination answered for another removal".into());
        }
        // Agent Coordination names this computer by its own machine id, which
        // needn't match Agents and Projects' form; the call goes to this
        // computer's Agent Coordination, so only the removal is checked.
        let known = settled.receipt == "known";
        if known && settled.project_id.as_deref() != Some(review.project_id.as_str()) {
            return Err("Agent Coordination answered for another project".into());
        }
        let waits = !known || settled.groups.iter().any(|group| group.status == "pending");
        if waits {
            // Counted from the first answer that this process got, by a clock
            // that stands still while the computer sleeps: Agent Coordination
            // was off for as long as this module was. A computer that restarts
            // often gives up by the calendar.
            let first = {
                let mut answered = self.answered.lock().map_err(|error| error.to_string())?;
                *answered
                    .entry(removal_id.to_owned())
                    .or_insert_with(tokio::time::Instant::now)
            };
            let is_old = (self.clock)().saturating_sub(started_at_ms) > RUN_LIFETIME_MS;
            if first.elapsed() < Duration::from_millis(REVIEW_LIFETIME_MS as u64) && !is_old {
                return Ok(());
            }
        }
        let deleted: BTreeSet<Chat> = settled
            .groups
            .iter()
            .filter(|group| group.status == "done")
            .flat_map(|group| group.chats.iter().flatten())
            .filter(|chat| matches!(chat.outcome.as_str(), "deleted" | "already_gone"))
            .map(|chat| Chat {
                runner: chat.runner.clone(),
                harness: chat.harness.clone(),
                session_id: chat.session_id.clone(),
            })
            .collect();
        let removed: Vec<Chat> = review
            .chats
            .iter()
            .filter(|chat| deleted.contains(chat))
            .cloned()
            .collect();
        let kept: Vec<Chat> = review
            .chats
            .iter()
            .filter(|chat| !deleted.contains(chat))
            .cloned()
            .collect();
        let kept = review.sessions(kept);
        let mut removed = review.sessions(removed);
        // The rows say a chat's session and not its runner. Where a kept chat
        // has the same name as a deleted one, nobody can say whose they are.
        removed.retain(|session| !kept.contains(session));
        for index in 0..answer.groups.len() {
            if answer.groups[index].state != "waiting" {
                continue;
            }
            let group = answer.groups[index].clone();
            let finished = self.finish_group(group, &review, &removed, &kept).await?;
            answer.groups[index] = finished;
            if answer.groups.iter().all(|group| group.state != "waiting") {
                answer.state = "done".into();
            }
            self.save(&answer)?;
        }
        if answer.groups.is_empty() {
            answer.state = "done".into();
            self.save(&answer)?;
        }
        Ok(())
    }

    async fn finish_group(
        &self,
        mut group: GroupOutcome,
        review: &Review,
        removed: &BTreeSet<String>,
        kept: &BTreeSet<String>,
    ) -> Result<GroupOutcome, String> {
        let stores = self.stores.clone();
        let (name, selected, cutoff) = (group.group.clone(), group.selected, review.reviewed_at_ms);
        let any_removed = !removed.is_empty();
        let (removed, kept, queued) = (removed.clone(), kept.clone(), review.queued.clone());
        let (deleted, changed, still) = tokio::task::spawn_blocking(move || {
            let files = stores.files();
            let delete = selected && !removed.is_empty();
            match name.as_str() {
                DISPLAY => {
                    let deleted = if delete {
                        rows::delete_display(&files, &removed, cutoff)?
                    } else {
                        0
                    };
                    let left: BTreeSet<String> = if delete {
                        kept
                    } else {
                        kept.union(&removed).cloned().collect()
                    };
                    let still = rows::count(&files, &left, cutoff)?.0.items();
                    Ok::<_, String>((deleted, 0, still))
                }
                _ => {
                    let (deleted, changed) = if delete {
                        rows::delete_send_records(&files, &removed, cutoff, &queued)?
                    } else {
                        (0, 0)
                    };
                    let left: BTreeSet<String> = if delete {
                        kept
                    } else {
                        kept.union(&removed).cloned().collect()
                    };
                    let still = rows::count(&files, &left, cutoff)?.1.records;
                    Ok((deleted, changed, still))
                }
            }
        })
        .await
        .map_err(|error| error.to_string())??;
        let reviewed = match group.group.as_str() {
            DISPLAY => review.display.items(),
            _ => review.send_records.records,
        };
        group.deleted = deleted;
        group.changed = changed;
        group.kept = still;
        group.already_gone = reviewed.saturating_sub(deleted + changed + still);
        group.state = if selected && any_removed {
            "done".into()
        } else {
            "none_removed".into()
        };
        Ok(group)
    }
}

/// A run's first answer: every group waits, the unselected ones too, so each
/// reports what it kept once the chats are settled.
fn waiting(removal_id: &str, selected: &[String]) -> RunAnswer {
    RunAnswer {
        removal_id: removal_id.into(),
        state: "waiting".into(),
        groups: [DISPLAY, SEND_RECORDS]
            .into_iter()
            .map(|group| GroupOutcome {
                group: group.into(),
                selected: selected.iter().any(|name| name == group),
                state: "waiting".into(),
                ..Default::default()
            })
            .collect(),
    }
}

/// The preview's `projectId` and chats, checked: 1 to [`MAX_CHATS`] distinct
/// chats, each id non-empty and at most 256 bytes, and no other member.
fn preview_params(params: &Value) -> Result<(String, Vec<Chat>), ReadError> {
    let invalid = |message: &str| ReadError::new("invalid_params", message.to_owned());
    let object = params
        .as_object()
        .ok_or_else(|| invalid("params must be an object"))?;
    if let Some(member) = object
        .keys()
        .find(|key| !matches!(key.as_str(), "projectId" | "chats"))
    {
        return Err(invalid(&format!("unknown member {member}")));
    }
    let project_id = object
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES)
        .ok_or_else(|| invalid("projectId is required"))?
        .to_owned();
    let listed = object
        .get("chats")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("chats is required"))?;
    if listed.is_empty() || listed.len() > MAX_CHATS {
        return Err(invalid("chats must list 1 to 1,000 chats"));
    }
    let mut chats = BTreeSet::new();
    for chat in listed {
        let chat: Chat = serde_json::from_value(chat.clone())
            .map_err(|_| invalid("each chat is {runner, harness, sessionId}"))?;
        let ok = |id: &str| !id.is_empty() && id.len() <= MAX_ID_BYTES;
        if !(ok(&chat.runner) && ok(&chat.harness) && ok(&chat.session_id)) {
            return Err(invalid("each chat id must be 1 to 256 bytes"));
        }
        if !chats.insert(chat) {
            return Err(invalid("a chat is listed twice"));
        }
    }
    Ok((project_id, chats.into_iter().collect()))
}
