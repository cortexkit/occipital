//! The ordered feed: the live frames for a reader that opted in with
//! `acceptOrderedFrames`.
//!
//! A runner declaring `block_order` announces each block of an ordered message
//! before it streams, in the order the stored message will hold them
//! (`block_started`, runner contract 0.10.24). This ring sends each drawn block
//! the moment it is announced, and the block's content with its `order`, so an
//! app places every block once and never moves it. A message the runner didn't
//! order sends nothing live here until it is stored, when its stored row shows
//! it: nothing known places its blocks before then.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;
use serde_json::Value;

use super::{
    DisplayChunk, DisplayRing, DisplayStreamFrame, MessageState, MessageText, RekeyFrame,
    RunStamps, ToolFrame,
};

/// How an app draws a block of an ordered message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Text,
    Reasoning,
    /// A tool call, drawn as its card.
    Tool,
    /// A call of the chat's message tool, drawn as the agent's message.
    Message,
    /// A result the provider produced inside the message, drawn in its call's row.
    ToolResult,
    File,
    /// A block apps don't draw, such as hidden reasoning or a provider item.
    /// It is announced like any other, so every order of a message has its
    /// block frame and a reader can tell when an announcement is missing.
    Other,
}

impl BlockKind {
    /// The kind an announcement draws as.
    fn of(block: &crate::display_events::BlockStart) -> Self {
        match block.kind.as_str() {
            "text" => Self::Text,
            "reasoning" => Self::Reasoning,
            "tool_call" if block.message => Self::Message,
            "tool_call" => Self::Tool,
            "tool_result" => Self::ToolResult,
            "file" => Self::File,
            _ => Self::Other,
        }
    }
}

/// A block's place, sent before any of its content (`kind: "block"`). A second
/// one for the same message and order only updates its kind, call or tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockFrame {
    #[serde(rename = "sessionID")]
    pub session_id: String,
    #[serde(rename = "messageID")]
    pub message_id: String,
    pub order: u32,
    #[serde(rename = "blockKind")]
    pub block_kind: BlockKind,
    #[serde(rename = "callId", skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The called tool's name, for a call block when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

/// A live block on an ordered baseline: its place, its content so far, and its
/// call while that runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrderedBlockState {
    #[serde(flatten)]
    pub block: BlockFrame,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub frozen: bool,
    #[serde(rename = "richUi", skip_serializing_if = "Option::is_none")]
    pub rich_ui: Option<Value>,
    /// The running step's reply method, on a text, reasoning or message block.
    #[serde(rename = "replyMethod", skip_serializing_if = "Option::is_none")]
    pub reply_method: Option<&'static str>,
    /// A message block's call key, once its text named one, so a reader joins
    /// the message to what else names that call.
    #[serde(rename = "callKey", skip_serializing_if = "Option::is_none")]
    pub call_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call: Option<ToolFrame>,
}

struct OrderedBlock {
    frame: BlockFrame,
    text: String,
    frozen: bool,
    /// The call key a message block's text frames carried.
    call_key: Option<String>,
}

/// An unstored ordered message and its announced blocks, in order.
struct OrderedMessage {
    /// The key its frames carry: its `mid`, or its `live_id` while unstored.
    key: String,
    /// The `mid` a `live_id`-keyed message was stored under.
    stored_as: Option<String>,
    blocks: Vec<OrderedBlock>,
}

impl OrderedMessage {
    fn is(&self, key: &str) -> bool {
        self.key == key || self.stored_as.as_deref() == Some(key)
    }

    fn block_mut(&mut self, order: u32) -> Option<&mut OrderedBlock> {
        self.blocks
            .iter_mut()
            .find(|block| block.frame.order == order)
    }
}

pub(super) struct Ordered {
    pub(super) ring: DisplayRing,
    /// The unstored ordered messages, oldest first.
    messages: Vec<OrderedMessage>,
    /// Unstored messages whose content came with no order: the runner didn't
    /// order them, so they show only once stored.
    unordered: HashSet<String>,
    /// Unstored ordered messages that lost frames to a gap, so an announcement
    /// may be missing: they show only once stored, or announced again after a
    /// reset.
    paused: HashSet<String>,
    /// The messages stored in this run, by every name their frames carry.
    stored: HashSet<String>,
    /// Calls whose place isn't known yet, each at its latest frame: their
    /// message is unstored, and unordered or its call block not yet announced.
    held: Vec<ToolFrame>,
    /// The calls this ring shows, each with its message and the order it was
    /// placed at, so each later frame of theirs follows at that place. A model
    /// may use a call id again in a later message, which is another call: it
    /// takes the id over once it's placed itself.
    shown: HashMap<String, (String, Option<u32>)>,
    /// The `mid` each `live_id` of this run was stored as. Frames about the
    /// message carry the `mid` from then on, calls included, whose events the
    /// projection keys by the `live_id`.
    renamed: HashMap<String, String>,
    /// Each `rekey` this ring sent, as (`live_id`, `mid`), oldest first, kept
    /// past the run's end so a page can name a stored row's live blocks when
    /// it reaches an app before the `rekey` does. A `rekey` follows at least
    /// one block frame of its message, so half the ring's capacity covers every
    /// `rekey` still in the ring: a reader further behind gets a baseline,
    /// which drops its live blocks. A runner never reuses a `live_id`, so a
    /// kept rename can never name a newer message's blocks.
    renames: VecDeque<(String, String)>,
    renames_kept: usize,
}

impl Ordered {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            ring: DisplayRing::new(capacity),
            messages: Vec::new(),
            unordered: HashSet::new(),
            paused: HashSet::new(),
            stored: HashSet::new(),
            held: Vec::new(),
            shown: HashMap::new(),
            renamed: HashMap::new(),
            renames: VecDeque::new(),
            renames_kept: capacity / 2,
        }
    }

    /// The kept rename of each of `mids`, as (`live_id`, `mid`).
    pub(super) fn renames_of(&self, mids: &HashSet<&str>) -> Vec<(String, String)> {
        self.renames
            .iter()
            .filter(|(_, mid)| mids.contains(mid.as_str()))
            .cloned()
            .collect()
    }

    /// The name this ring's frames give the message keyed `key`.
    fn named(&self, key: &str) -> String {
        self.renamed
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }

    /// `call` as this ring sends it: named by its message's `mid`.
    fn renamed_call(&self, call: &ToolFrame, order: Option<u32>) -> ToolFrame {
        ToolFrame {
            message_id: self.named(&call.message_id),
            order,
            ..call.clone()
        }
    }

    fn find(&self, key: &str) -> Option<usize> {
        self.messages.iter().position(|message| message.is(key))
    }

    /// A block announced. Returns whether a frame was sent.
    pub(super) fn announce(
        &mut self,
        session_id: &str,
        block: &crate::display_events::BlockStart,
    ) -> bool {
        if self.stored.contains(&block.mid) || self.paused.contains(&block.mid) {
            return false;
        }
        self.unordered.remove(&block.mid);
        let index = match self.find(&block.mid) {
            Some(index) => index,
            // Orders are announced from 0, so a message first heard at a later
            // order lost its first announcements to a gap: it shows only once
            // stored.
            None if block.order != 0 => {
                self.paused.insert(block.mid.clone());
                return false;
            }
            None => {
                self.messages.push(OrderedMessage {
                    key: block.mid.clone(),
                    stored_as: None,
                    blocks: Vec::new(),
                });
                self.messages.len() - 1
            }
        };
        let kind = BlockKind::of(block);
        let message = &mut self.messages[index];
        let frame = BlockFrame {
            session_id: session_id.to_owned(),
            message_id: message.key.clone(),
            order: block.order,
            block_kind: kind,
            call_id: block.call_id.clone(),
            tool: block.name.clone(),
        };
        match message.block_mut(block.order) {
            Some(known) if known.frame == frame => return false,
            Some(known) => known.frame = frame.clone(),
            None => message.blocks.push(OrderedBlock {
                frame: frame.clone(),
                text: String::new(),
                frozen: false,
                call_key: None,
            }),
        }
        self.ring.push(DisplayStreamFrame::Block(frame.clone()));
        // A call replayed before its block's announcement waits for it.
        self.release(
            |call| {
                call.message_id == frame.message_id
                    && (frame.call_id.as_deref() == Some(call.call_id.as_str())
                        || call.order == Some(frame.order))
            },
            Some(frame.order),
        );
        true
    }

    /// Reply or reasoning text. Returns whether a frame was sent.
    pub(super) fn text(&mut self, chunk: &DisplayChunk, stamps: &RunStamps) -> bool {
        let key = &chunk.message_id;
        let Some(order) = chunk.order else {
            if !self.stored.contains(key) && self.find(key).is_none() {
                self.unordered.insert(key.clone());
            }
            return false;
        };
        let Some(index) = self.find(key) else {
            return false;
        };
        let message = &mut self.messages[index];
        let message_id = message.key.clone();
        let Some(block) = message.block_mut(order).filter(|block| !block.frozen) else {
            return false;
        };
        block.text.push_str(&chunk.chunk);
        self.ring.push(DisplayStreamFrame::Display {
            session_id: chunk.session_id.clone(),
            message_id,
            chunk: chunk.chunk.clone(),
            part_type: chunk.part_type,
            rich_ui: stamps.rich_ui.clone(),
            reply_method: stamps.reply_method,
            order: Some(order),
        });
        true
    }

    /// The call `call_id` of the message keyed `key`, a call of the chat's
    /// message tool, went to its tool under `call_key`: its message block names
    /// the call key from now on, on a baseline too, as its later text frames do.
    pub(super) fn message_call_key(&mut self, key: &str, call_id: &str, call_key: Option<&str>) {
        let Some(call_key) = call_key else {
            return;
        };
        let key = self.named(key);
        for block in self
            .messages
            .iter_mut()
            .filter(|message| message.is(&key))
            .flat_map(|message| message.blocks.iter_mut())
            .filter(|block| block.frame.call_id.as_deref() == Some(call_id))
        {
            block.call_key = Some(call_key.to_owned());
        }
    }

    /// The newly written text of the agent's message, from a call of the chat's
    /// message tool. A call block announced before its tool was known becomes
    /// a message block in place. Returns whether a frame was sent.
    pub(super) fn message_text(&mut self, mut frame: MessageText, order: Option<u32>) -> bool {
        let Some(order) = order else {
            return false;
        };
        let Some(index) = self.find(&frame.message_id) else {
            return false;
        };
        let message = &mut self.messages[index];
        frame.message_id.clone_from(&message.key);
        let Some(block) = message.block_mut(order) else {
            return false;
        };
        let mut kind_changed = None;
        if block.frame.block_kind != BlockKind::Message || block.frame.call_id.is_none() {
            block.frame.block_kind = BlockKind::Message;
            block.frame.call_id = Some(frame.call_id.clone());
            kind_changed = Some(block.frame.clone());
        }
        block.text.push_str(&frame.chunk);
        if frame.call_key.is_some() {
            block.call_key.clone_from(&frame.call_key);
        }
        if let Some(block) = kind_changed {
            self.ring.push(DisplayStreamFrame::Block(block));
        }
        frame.order = Some(order);
        self.ring
            .push(DisplayStreamFrame::MessageText(Box::new(frame)));
        true
    }

    /// A live message withdrawn or frozen. Sent only when its block is placed.
    pub(super) fn message_state(&mut self, mut state: MessageState) -> bool {
        // A model may reuse a call id in a later message, so the block is the
        // one of the state's own message when it names one.
        let wanted = state.message_id.as_deref().map(|id| self.named(id));
        let call = state.call_id.clone();
        let mut blocks = self
            .messages
            .iter_mut()
            .flat_map(|message| message.blocks.iter_mut())
            .filter(|block| block.frame.call_id.as_deref() == Some(call.as_str()));
        let found = match &wanted {
            Some(wanted) => blocks.find(|block| block.frame.message_id == *wanted),
            None => blocks.next(),
        };
        let Some(block) = found else {
            return false;
        };
        state.message_id = Some(block.frame.message_id.clone());
        if state.withdrawn {
            block.text.clear();
        }
        if state.frozen {
            block.frozen = true;
        }
        state.order = Some(block.frame.order);
        self.ring.push(DisplayStreamFrame::Message(state));
        true
    }

    /// A call's frame, its start or its end. `mid` is the message as the
    /// runner names it. A call of the message tool is the agent's message here,
    /// never a card. Returns whether a frame was sent.
    pub(super) fn tool(&mut self, mut frame: ToolFrame, mid: &str, order: Option<u32>) -> bool {
        frame.message_id = self.named(&frame.message_id);
        let placed = self
            .messages
            .iter()
            .filter(|message| message.is(mid) || message.is(&frame.message_id))
            .find_map(|message| {
                message
                    .blocks
                    .iter()
                    .find(|block| {
                        block.frame.call_id.as_deref() == Some(frame.call_id.as_str())
                            || Some(block.frame.order) == order
                    })
                    .map(|block| block.frame.order)
            });
        let known = self.shown_at(&frame);
        frame.order = order.or(placed).or(known.flatten()).or(frame.order);
        let shows = known.is_some()
            || self.stored.contains(mid)
            || self.stored.contains(&frame.message_id)
            || placed.is_some();
        if !shows {
            self.held.retain(|call| {
                call.call_id != frame.call_id || call.message_id != frame.message_id
            });
            self.held.push(frame);
            return false;
        }
        if let Some(order) = placed {
            if let Some(block) = self
                .messages
                .iter_mut()
                .flat_map(|message| message.blocks.iter_mut())
                .find(|block| {
                    block.frame.order == order && block.frame.message_id == frame.message_id
                })
            {
                block
                    .frame
                    .call_id
                    .get_or_insert_with(|| frame.call_id.clone());
            }
        }
        self.show(&frame);
        self.ring.push(DisplayStreamFrame::Tool(Box::new(frame)));
        true
    }

    /// The order `call` is shown at, or `None` when this ring doesn't show it,
    /// also when it shows another message's call with the same id.
    fn shown_at(&self, call: &ToolFrame) -> Option<Option<u32>> {
        self.shown
            .get(&call.call_id)
            .filter(|(message, _)| *message == self.named(&call.message_id))
            .map(|(_, order)| *order)
    }

    /// Note where `call` is shown.
    fn show(&mut self, call: &ToolFrame) {
        self.shown
            .insert(call.call_id.clone(), (call.message_id.clone(), call.order));
    }

    /// Send each held call `select` names, at `order` when given.
    fn release(&mut self, select: impl Fn(&ToolFrame) -> bool, order: Option<u32>) -> bool {
        let (ready, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.held).into_iter().partition(select);
        self.held = waiting;
        let released = !ready.is_empty();
        for mut frame in ready {
            frame.order = order.or(frame.order);
            self.show(&frame);
            self.ring.push(DisplayStreamFrame::Tool(Box::new(frame)));
        }
        released
    }

    /// The runner stored the message `mid`, whose frames carry `key`. Its
    /// stored row now fixes every block's place, so the calls held for it go
    /// out. Returns whether a frame was sent.
    pub(super) fn stored(&mut self, mid: &str, key: &str) -> bool {
        self.stored.insert(mid.to_owned());
        self.stored.insert(key.to_owned());
        if let Some(index) = self.find(mid).or_else(|| self.find(key)) {
            let message = self.messages.remove(index);
            self.stored.insert(message.key);
        }
        for name in [mid, key] {
            self.unordered.remove(name);
            self.paused.remove(name);
        }
        self.release(
            |call| call.message_id == mid || call.message_id == key,
            None,
        )
    }

    /// The runner stored the message it streamed under `live_id` as `mid`:
    /// its blocks, and every later frame about it, are named by `mid`, and a
    /// `rekey` frame tells readers so. Returns whether a frame was sent.
    pub(super) fn rekey(&mut self, mid: &str, live_id: &str) -> bool {
        self.renamed.insert(live_id.to_owned(), mid.to_owned());
        for call in &mut self.held {
            if call.message_id == live_id {
                mid.clone_into(&mut call.message_id);
            }
        }
        for (message, _) in self.shown.values_mut() {
            if message == live_id {
                mid.clone_into(message);
            }
        }
        let Some(index) = self.find(live_id) else {
            return false;
        };
        let message = &mut self.messages[index];
        mid.clone_into(&mut message.key);
        message.stored_as = Some(live_id.to_owned());
        for block in &mut message.blocks {
            mid.clone_into(&mut block.frame.message_id);
        }
        let Some(session_id) = message
            .blocks
            .first()
            .map(|block| block.frame.session_id.clone())
        else {
            return false;
        };
        self.ring.push(DisplayStreamFrame::Rekey(RekeyFrame {
            session_id,
            live_id: live_id.to_owned(),
            message_id: mid.to_owned(),
        }));
        self.renames.push_back((live_id.to_owned(), mid.to_owned()));
        if self.renames.len() > self.renames_kept {
            self.renames.pop_front();
        }
        true
    }

    /// Frames were lost, so an announcement may be missing: every unstored
    /// ordered message waits for its stored row or a fresh announcement, and
    /// its calls wait with it. Calls of stored messages are sent again after
    /// the gap that told readers to drop what they show.
    pub(super) fn gap(&mut self, running: &[ToolFrame]) {
        let keys: Vec<String> = self
            .messages
            .iter()
            .map(|message| message.key.clone())
            .collect();
        self.withdraw_unstored(running);
        self.paused.extend(keys);
        self.resend_stored(running);
    }

    /// The runner reset its display: every unstored message's blocks are
    /// withdrawn and announced again from order 0 if its step continues. Its
    /// calls wait for their blocks again; calls of stored messages are sent
    /// again after the gap.
    pub(super) fn reset(&mut self, running: &[ToolFrame]) {
        self.withdraw_unstored(running);
        self.paused.clear();
        self.resend_stored(running);
    }

    fn withdraw_unstored(&mut self, running: &[ToolFrame]) {
        let calls: HashSet<(String, String)> = self
            .messages
            .drain(..)
            .flat_map(|message| message.blocks.into_iter())
            .filter_map(|block| Some((block.frame.message_id, block.frame.call_id?)))
            .collect();
        for call in running {
            let name = (self.named(&call.message_id), call.call_id.clone());
            if !calls.contains(&name) {
                continue;
            }
            if self.shown_at(call).is_some() {
                self.shown.remove(&call.call_id);
            }
            self.held
                .retain(|held| held.call_id != name.1 || held.message_id != name.0);
            self.held.push(call.clone());
        }
        self.ring.push(DisplayStreamFrame::DisplayGap);
    }

    fn resend_stored(&mut self, running: &[ToolFrame]) {
        for call in running {
            if let Some(order) = self.shown_at(call) {
                let frame = self.renamed_call(call, order);
                self.ring.push(DisplayStreamFrame::Tool(Box::new(frame)));
            }
        }
    }

    /// The session is followed afresh: nothing live is known any more.
    pub(super) fn restart(&mut self) {
        self.clear();
        self.ring.push(DisplayStreamFrame::DisplayGap);
    }

    /// The run ended: each call this ring showed gets its end, then the end.
    pub(super) fn end_run(&mut self, closed: &[ToolFrame]) {
        for call in closed {
            if let Some(order) = self.shown_at(call) {
                let frame = self.renamed_call(call, order);
                self.ring.push(DisplayStreamFrame::Tool(Box::new(frame)));
            }
        }
        self.clear();
    }

    fn clear(&mut self) {
        self.messages.clear();
        self.unordered.clear();
        self.paused.clear();
        self.stored.clear();
        self.held.clear();
        self.shown.clear();
        self.renamed.clear();
    }

    /// Each live block, in order, with the call running in it; and the running
    /// calls this ring shows outside them, which belong to stored messages.
    pub(super) fn baseline(
        &self,
        running: &[ToolFrame],
        stamps: &RunStamps,
        now_ms: u64,
    ) -> (Vec<OrderedBlockState>, Vec<ToolFrame>) {
        let stamped = |call: &ToolFrame| ToolFrame {
            as_of_ms: Some(now_ms),
            ..call.clone()
        };
        let mut in_blocks = HashSet::new();
        let blocks = self
            .messages
            .iter()
            .flat_map(|message| message.blocks.iter())
            .map(|block| {
                let call = block.frame.call_id.as_ref().and_then(|id| {
                    running.iter().find(|call| {
                        call.call_id == *id
                            && self.named(&call.message_id) == block.frame.message_id
                            && self.shown_at(call).is_some()
                    })
                });
                if let Some(call) = call {
                    in_blocks.insert((call.message_id.clone(), call.call_id.clone()));
                }
                let texty = matches!(
                    block.frame.block_kind,
                    BlockKind::Text | BlockKind::Reasoning | BlockKind::Message
                );
                OrderedBlockState {
                    block: block.frame.clone(),
                    text: block.text.clone(),
                    frozen: block.frozen,
                    rich_ui: if texty { stamps.rich_ui.clone() } else { None },
                    reply_method: if texty { stamps.reply_method } else { None },
                    call_key: block.call_key.clone(),
                    call: call.map(|call| ToolFrame {
                        message_id: self.named(&call.message_id),
                        order: Some(block.frame.order),
                        ..stamped(call)
                    }),
                }
            })
            .collect();
        let tools = running
            .iter()
            .filter(|call| !in_blocks.contains(&(call.message_id.clone(), call.call_id.clone())))
            .filter_map(|call| {
                let order = self.shown_at(call)?;
                Some(ToolFrame {
                    message_id: self.named(&call.message_id),
                    order,
                    ..stamped(call)
                })
            })
            .collect();
        (blocks, tools)
    }
}

#[cfg(test)]
mod tests;
