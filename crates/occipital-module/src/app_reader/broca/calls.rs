//! Naming every tool call of a chat, for the move of its agent
//! (`crate::moves`).
//!
//! A tool's record names its call and never the chat, so this module learns
//! whose it is when it reads the call. Pages teach it only the calls some app
//! looked at. What an agent did since would stay behind when it moves, so a
//! move reads the whole chat here first.

use super::*;
use crate::display::store::{now_ms, DisplayStore};

/// How much longer than its oldest record a chat is read back. A record is
/// written when its call ends, which can be long after its message was stored.
const LONGEST_CALL_MS: i64 = 24 * 60 * 60 * 1_000;

/// How far the calls of one chat were named. A chat is read from its newest
/// message back, a window at a time, so reading that was cut short goes on
/// where it stopped, and reading again costs only what was added since.
#[derive(Debug, Default)]
pub struct NamedCalls {
    log: Option<String>,
    /// Every message from `low` to `high` was read; both 0 before the first.
    low: u64,
    high: u64,
    /// Nothing below `low` is needed.
    whole: bool,
}

impl BrocaSource {
    /// File every call of the chat under it in `store`, back to the messages
    /// written about when the oldest record was (`oldest`, in ms).
    pub(super) async fn name_calls(
        &self,
        oldest: i64,
        named: &mut NamedCalls,
        store: &Arc<DisplayStore>,
    ) -> Result<(), ReadError> {
        let describe = self.describe().await.ok_or_else(|| {
            ReadError::new(
                "provider_unavailable",
                "this session's runner can't describe itself now",
            )
        })?;
        if !describe.declares("read_display_facts") {
            return Ok(());
        }
        let head = self.head().await?;
        // Another log numbers its messages anew.
        if named.log != head.incarnation {
            *named = NamedCalls {
                log: head.incarnation.clone(),
                ..Default::default()
            };
        }
        let Some(last) = head.last_ordinal else {
            return Ok(());
        };
        if named.high == 0 {
            (named.low, named.high) = (last + 1, last);
        }
        while named.high < last {
            let end = (named.high + 1 + READ_LIMIT).min(last + 1);
            self.name_window(&describe, named.high + 1, end, store)
                .await?;
            named.high = end - 1;
        }
        while !named.whole && named.low > FIRST_ORDINAL {
            let from = named.low.saturating_sub(READ_LIMIT).max(FIRST_ORDINAL);
            let written = self.name_window(&describe, from, named.low, store).await?;
            named.low = from;
            named.whole = written.is_some_and(|at| at < oldest - LONGEST_CALL_MS);
        }
        named.whole = true;
        Ok(())
    }

    /// File the calls of the messages from `from` up to `end`. Answers the
    /// stored time of the first of them that has one.
    async fn name_window(
        &self,
        describe: &RoleDescribe,
        from: u64,
        end: u64,
        store: &Arc<DisplayStore>,
    ) -> Result<Option<i64>, ReadError> {
        let reference = self.resolved.guard().reference.clone();
        let mut next = from;
        let mut written = None;
        while next < end {
            let request = windows::range_request(Some(describe), next, end - next);
            let value = self.remote_read(ReadOp::Read, json_of(&request)?).await?;
            let mut page = RawPage::read(value)?;
            self.name_old_calls(&mut page.messages).await;
            let (mut pinned, mut followed) = (Vec::new(), Vec::new());
            for entry in &page.messages {
                if entry["ordinal"].as_u64().is_none_or(|at| at >= end) {
                    continue;
                }
                written = written.or(entry["written_at"].as_i64());
                for call in entry["tool_times"].as_array().into_iter().flatten() {
                    let Some(key) = call["call_key"].as_str() else {
                        continue;
                    };
                    let minted_by = call["call_carrier"].as_str().unwrap_or(&reference.runner);
                    let (runner, key, session) = (
                        minted_by.to_owned(),
                        key.to_owned(),
                        reference.session.clone(),
                    );
                    match call["schema_pin"].as_str() {
                        Some(pin) => pinned.push((runner, key, session, pin.to_owned())),
                        None => followed.push((runner, key, session)),
                    }
                }
            }
            let store = store.clone();
            tokio::task::spawn_blocking(move || {
                store.keep_call_pins(&pinned, now_ms())?;
                store.follow_calls(&followed)
            })
            .await
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?
            .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?;
            match page.next_from_ordinal {
                Some(cursor) if cursor <= next => {
                    return Err(invalid("the runner's session.read repeated its cursor"));
                }
                Some(cursor) => next = cursor,
                None => break,
            }
        }
        Ok(written)
    }
}
