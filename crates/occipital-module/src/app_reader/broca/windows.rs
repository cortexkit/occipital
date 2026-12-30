//! Numbered transcript ranges and the rows served from them.
use super::*;

/// The read of `limit` messages from ordinal `next`, asking for every member
/// the runner declares. A runner declaring `rich_ui_stamp` adds each stamped
/// assistant entry's stamp when asked, one declaring `reply_method` the reply
/// method recorded with it, one declaring `turn_end_stamp` what its plan said
/// about the word that ends a turn, and one declaring `read_display_facts` each
/// entry's client message id and its calls' times. Any other runner refuses
/// those fields, so each is asked for only where declared. One declaring
/// `media_refs` serves each stored photo or file as a reference instead of a
/// text marker, when asked. One declaring `sealed_history` may keep the chat's
/// older messages as closed rows, and refuses a page of them unless asked for
/// that form.
pub(super) fn range_request(describe: Option<&RoleDescribe>, next: u64, limit: u64) -> ReadRequest {
    let declares = |group: &str| describe.is_some_and(|describe| describe.declares(group));
    let request = ReadRequest::range(next)
        .with_limit(limit)
        .with_max_bytes(2_097_152)
        .with_include_rich_ui(declares("rich_ui_stamp"))
        .with_include_reply_method(declares(capabilities::REPLY_METHOD))
        .with_include_turn_end_word(declares(capabilities::TURN_END_STAMP))
        .with_include_display_facts(declares("read_display_facts"))
        .with_include_sealed(declares(capabilities::SEALED_HISTORY));
    let (media, tool_media) = stored_media(describe);
    let request = match media {
        Some(media) => request.with_media(media),
        None => request,
    };
    match tool_media {
        Some(tool_media) => request.with_tool_media(tool_media),
        None => request,
    }
}

/// Where a window may start when the chat's sealed history can't be read up to
/// the message it was asked from. The messages after that part still can be.
#[derive(Clone, Copy)]
pub(super) enum Start {
    /// After the part: a page back holds fewer messages, and the next one
    /// back is refused until the part can be read.
    Later,
    /// After the part, when that is still at or before this message.
    Before(u64),
    /// Only at the message asked for, so the read is refused.
    Exact,
}

impl Start {
    fn allows(self, first: u64) -> bool {
        match self {
            Self::Later => true,
            Self::Before(message) => first <= message,
            Self::Exact => false,
        }
    }
}

/// Stored messages as the runner answered them, none of them drawn yet.
pub(super) struct RawWindow {
    older_unavailable: Option<Value>,
    pub(super) entries: Vec<Value>,
    pub(super) pruned_reasoning: Vec<PrunedReasoning>,
    /// How many of the entries were asked for. Those after them can hold the
    /// results of their calls.
    pub(super) served: usize,
    /// The number the window begins at, a later one than asked after a sealed
    /// part that can't be read.
    from: u64,
}

impl BrocaSource {
    /// The head again, after entries were read from the history `head` names:
    /// an error when it changed meanwhile.
    pub(super) async fn unchanged(&self, head: &Head) -> Result<Head, ReadError> {
        let after = self.read_head().await?;
        if after.history_version != head.history_version || after.incarnation != head.incarnation {
            return Err(unstable());
        }
        Ok(after)
    }

    /// Project entries read from the history `head` names, which the caller has
    /// checked page by page, once a second head read shows that history unchanged.
    pub(super) async fn project_window(
        &self,
        head: Head,
        served: usize,
        mut entries: Vec<Value>,
        pruned_reasoning: Vec<PrunedReasoning>,
        older: bool,
    ) -> Result<Snapshot, ReadError> {
        self.unchanged(&head).await?;
        let (mut rows, ahead) = crate::app_reader::observe::synchronous("projection", || {
            self.rows_in_window(&entries, served, false, &pruned_reasoning)
        })?;
        entries.truncate(served);
        self.size_images(&mut rows).await;
        self.settle_say(&mut rows, &entries).await;
        let at_start = entries
            .first()
            .and_then(|entry| entry["ordinal"].as_u64())
            .is_some_and(|ordinal| ordinal <= FIRST_ORDINAL);
        self.mark_turns(&head, &mut rows, &entries, ahead, at_start)
            .await;
        self.close_turns(&mut rows, &entries).await;
        self.size_say_videos(&mut rows).await;
        self.mark_hand_offs(&mut rows).await;
        // The apps draw every system row as a prompt card that opens on tap, so
        // one with nothing in it, such as the entry the Pi runner writes when a
        // session starts, is left out of pages. So is the user entry a runner wrote for a
        // send it delivered with a tool result: the model read that text inside
        // the tool's result, never as a message, and the apps would draw it as
        // the person's own. The rows kept keep their ordinals, and whether the
        // page reached the start comes from the runner's page.
        let rides = tool_result_rides(&entries);
        rows.retain(|row| {
            !is_empty_system_row(&row.display)
                && !(rides.contains(&row.mid) && row.display["role"] == "user")
        });
        let mut seen = HashSet::new();
        let mut last = None;
        let mut numbered = false;
        for row in &rows {
            if !seen.insert(row.mid.clone())
                || (row.ordinal.is_none() && numbered)
                || row
                    .ordinal
                    .is_some_and(|ordinal| last.is_some_and(|previous| ordinal <= previous))
            {
                return Err(invalid(
                    "Broca session.read returned overlapping or unordered identities",
                ));
            }
            if let Some(ordinal) = row.ordinal {
                last = Some(ordinal);
                numbered = true;
            }
        }
        let resolved = self.resolved.guard();
        for row in &mut rows {
            row.display["network"] = json!(resolved.network_at(row.written_at));
        }
        Ok(Snapshot {
            older_unavailable: None,
            rows,
            head,
            entries,
            begins: None,
            older,
        })
    }

    pub(super) async fn numbered_window(
        &self,
        head: Head,
        from: u64,
        end: u64,
        start: Start,
    ) -> Result<Snapshot, ReadError> {
        let raw = self.raw_window(&head, from, end, start).await?;
        let RawWindow { served, from, .. } = raw;
        let older = from > FIRST_ORDINAL;
        let mut window = self
            .project_window(head, served, raw.entries, raw.pruned_reasoning, older)
            .await?;
        window.begins = Some(from);
        window.older_unavailable = raw.older_unavailable;
        Ok(window)
    }

    pub(super) async fn raw_window(
        &self,
        head: &Head,
        mut from: u64,
        end: u64,
        start: Start,
    ) -> Result<RawWindow, ReadError> {
        let mut next = from;
        let mut older_unavailable = None;
        let mut entries = Vec::new();
        let mut pruned_reasoning = Vec::new();
        let describe = self.describe().await;
        let display_facts = describe
            .as_ref()
            .is_some_and(|describe| describe.declares("read_display_facts"));
        // Results immediately after the page can complete calls on its last row.
        let read_end = if from < end {
            end.saturating_add(8)
                .min(head.last_ordinal.unwrap_or(0).saturating_add(1))
        } else {
            end
        };
        while next < read_end {
            let request =
                range_request(describe.as_deref(), next, (read_end - next).min(READ_LIMIT));
            let value = match self.remote_read(ReadOp::Read, json_of(&request)?).await {
                Err(error) => {
                    let first = error.sealed_through().map(|last| last.saturating_add(1));
                    let Some(first) =
                        first.filter(|first| *first > next && *first < end && start.allows(*first))
                    else {
                        return Err(error);
                    };
                    // A page never leaves a gap, so it starts after the part.
                    older_unavailable = error.detail;
                    entries.clear();
                    pruned_reasoning.clear();
                    from = first;
                    next = first;
                    continue;
                }
                Ok(value) => value,
            };
            let mut page = RawPage::read(value)?;
            if !page.agrees_with(head) {
                return Err(unstable());
            }
            // The requested ordinal window, not total transcript length, bounds the work.
            if page.next_from_ordinal.is_some_and(|cursor| cursor <= next) {
                return Err(invalid("Broca session.read repeated its cursor"));
            }
            page.messages.retain(|entry| {
                entry["ordinal"]
                    .as_u64()
                    .is_some_and(|ordinal| ordinal >= next && ordinal >= from && ordinal < read_end)
            });
            // With display facts the read already carries each message's client
            // id; without them a separate runner read fetches the ids, but only
            // for the entries this page serves, not the look-ahead ones.
            if !display_facts {
                let served = page
                    .messages
                    .partition_point(|entry| entry["ordinal"].as_u64().is_some_and(|at| at < end));
                self.echo_client_message_ids(&mut page.messages[..served])
                    .await;
            }
            self.name_old_calls(&mut page.messages).await;
            entries.extend(page.messages);
            pruned_reasoning.extend(page.pruned_reasoning);
            let Some(cursor) = page.next_from_ordinal else {
                break;
            };
            next = cursor;
        }
        let served =
            entries.partition_point(|entry| entry["ordinal"].as_u64().is_some_and(|at| at < end));
        Ok(RawWindow {
            older_unavailable,
            entries,
            pruned_reasoning,
            served,
            from,
        })
    }
}
